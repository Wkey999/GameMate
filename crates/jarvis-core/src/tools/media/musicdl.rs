use super::*;
use std::{cmp::Reverse, ffi::OsStr, fs};

fn user_installs(appdata: Option<&Path>) -> Vec<(u32, PathBuf)> {
    let Some(root) = appdata.map(|dir| dir.join("Python")).filter(|p| trusted_directory(p)) else {
        return Vec::new();
    };
    let mut installs: Vec<_> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let version = python_version(entry.file_name().to_str()?)?;
            let path = entry.path();
            trusted_directory(&path).then_some((version, path))
        })
        .collect();
    installs.sort_by_key(|(version, _)| Reverse(*version));
    installs
}

fn python_version(name: &str) -> Option<u32> {
    let lowered = name.to_ascii_lowercase();
    let digits = lowered.strip_prefix("python")?;
    (digits.len() >= 2 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
}

pub(super) fn detect(path: &OsStr, appdata: Option<&Path>) -> Option<PathBuf> {
    musicdl_from_path(path)
        .or_else(|| trusted_executable(&python_from_path(path)?.parent()?.join("Scripts"), "musicdl.exe"))
        .or_else(|| {
            user_installs(appdata).into_iter()
                .find_map(|(_, path)| trusted_executable(&path.join("Scripts"), "musicdl.exe"))
        })
}

pub(super) fn module_present(python: &Path, appdata: Option<&Path>) -> bool {
    let Some(home) = python.parent().filter(|dir| trusted_directory(dir)) else { return false };
    let installed = |site: &Path| {
        let package = site.join("musicdl");
        trusted_directory(&package)
            && fs::symlink_metadata(package.join("musicdl.py"))
                .is_ok_and(|m| m.is_file() && !is_reparse(&m))
    };
    if installed(&home.join("Lib").join("site-packages")) {
        return true;
    }
    let version = home.file_name().and_then(OsStr::to_str).and_then(python_version)
        .or_else(|| {
            fs::read_dir(home).ok()?.filter_map(Result::ok).filter_map(|entry| {
                let name = entry.file_name().to_str()?.to_ascii_lowercase();
                let version = python_version(name.strip_suffix(".dll")?)?;
                (version >= 30).then_some(version)
            }).max()
        });
    user_installs(appdata).iter().any(|(v, path)| {
        Some(*v) == version && installed(&path.join("site-packages"))
    })
}

#[cfg(windows)]
pub(super) fn install(python: &Path) -> Result<(), &'static str> {
    use crate::tools::{TaskState, process::run_command};
    let invocation = musicdl_install_invocation(python)?;
    let mut command = std::process::Command::new(invocation.executable);
    command.args(invocation.args)
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME");
    if let Some(directory) = python.parent() { command.current_dir(directory); }
    match run_command(command, &AtomicBool::new(false), Duration::from_secs(120)).state {
        TaskState::Succeeded => Ok(()),
        TaskState::Expired => Err("musicdl_install_timeout"),
        _ => Err("musicdl_install_failed"),
    }
}

#[derive(Deserialize)]
struct FetchReply {
    ok: bool,
    path: Option<PathBuf>,
    title: Option<String>,
    artist: Option<String>,
    lyric: Option<String>,
    reason: Option<String>,
}

fn fetch_reply(bytes: &[u8]) -> Result<FetchedMusicdlTrack, &'static str> {
    fetch_marker(bytes, "GAMEMATE_JSON:")
}

fn fetch_marker(bytes: &[u8], marker: &str) -> Result<FetchedMusicdlTrack, &'static str> {
    let stdout = std::str::from_utf8(bytes).map_err(|_| "musicdl_fetch_failed")?;
    let message = stdout.lines().rev().find_map(|line| line.strip_prefix(marker))
        .ok_or("musicdl_fetch_failed")?;
    let message: FetchReply = serde_json::from_str(message).map_err(|_| "musicdl_fetch_failed")?;
    if !message.ok {
        return Err(match message.reason.as_deref() {
            Some("missing_package") => "musicdl_package_missing",
            Some("no_track") => "musicdl_no_track",
            _ => "musicdl_fetch_failed",
        });
    }
    let clean = |value: Option<String>| value.unwrap_or_default().chars()
        .filter(|c| !c.is_control()).take(120).collect::<String>().trim().to_owned();
    let lyric = message.lyric.and_then(|raw| {
        let trimmed = raw.trim();
        (!trimmed.is_empty() && trimmed.len() <= crate::audio::lyrics::MAX_LRC_BYTES)
            .then(|| trimmed.to_owned())
    });
    Ok(FetchedMusicdlTrack {
        path: message.path.ok_or("musicdl_invalid_audio")?,
        title: clean(message.title),
        artist: clean(message.artist),
        lyric,
    })
}

#[cfg(windows)]
pub(super) fn fetch(
    python: &Path,
    query: &str,
    artist: Option<&str>,
    staging_dir: &Path,
    timeout: Duration,
    cancelled: &AtomicBool,
) -> Result<FetchedMusicdlTrack, &'static str> {
    use crate::tools::{TaskState, process::run_command};
    let query = clean_download_query(query)?;
    let artist = artist.map(clean_music_artist).transpose()?.unwrap_or_default();
    let mut command = std::process::Command::new(python);
    command.args(["-c", include_str!("musicdl_fetch.py"), &query])
        .arg(staging_dir)
        .arg(artist)
        .current_dir(staging_dir)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .env("GAMEMATE_LYRIC_FALLBACK", "1")
        .env_remove("PYTHONPATH")
        .env_remove("PYTHONHOME");
    let result = run_command(command, cancelled, timeout.min(Duration::from_secs(25)));
    match result.state {
        TaskState::Succeeded => fetch_reply(&result.output),
        TaskState::Expired => fetch_marker(&result.output, "GAMEMATE_FALLBACK:")
            .map_err(|_| "musicdl_fetch_timeout"),
        TaskState::Cancelled => Err("media_cancelled"),
        _ => Err("musicdl_fetch_failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_musicdl_marker_extracts_unicode_and_hides_upstream_errors() {
        let reply = fetch_reply("杂音\nGAMEMATE_JSON:{\"ok\":true,\"path\":\"song.wav\",\"title\":\"梨花香\\n\",\"artist\":\"歌手\"}\n".as_bytes()).unwrap();
        assert_eq!(reply.path, Path::new("song.wav"));
        assert_eq!(reply.title, "梨花香");
        assert_eq!(reply.artist, "歌手");
        let checkpoint = b"GAMEMATE_FALLBACK:{\"ok\":true,\"path\":\"live.mp3\"}\n";
        assert!(fetch_reply(checkpoint).is_err());
        assert_eq!(fetch_marker(checkpoint, "GAMEMATE_FALLBACK:").unwrap().path, Path::new("live.mp3"));
        assert!(fetch_marker(b"GAMEMATE_FALLBACK:{", "GAMEMATE_FALLBACK:").is_err());
        assert_eq!(fetch_reply(b"GAMEMATE_JSON:{\"ok\":false,\"reason\":\"private data\"}").unwrap_err(), "musicdl_fetch_failed");
        assert!(fetch_reply(b"GAMEMATE_JSON:{").is_err());
    }

    #[test]
    fn media_musicdl_prefers_real_python_and_numeric_user_install() {
        let dir = crate::tools::tests::fixture_dir();
        let write = |path: &str, data: &[u8]| {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, data).unwrap();
            path
        };
        let alias = write("Microsoft/WindowsApps/python.exe", b"fake");
        let empty = write("empty/python.exe", b"");
        let python = write("Python314/python.exe", b"real");
        let path = std::env::join_paths([alias.parent().unwrap(), empty.parent().unwrap(), python.parent().unwrap()]).unwrap();
        assert_eq!(python_from_path(&path), Some(python.clone()));
        write("appdata/Python/Python39/Scripts/musicdl.exe", b"old");
        let latest = write("appdata/Python/Python314/Scripts/musicdl.exe", b"new");
        let appdata = dir.join("appdata");
        assert_eq!(detect(&path, Some(&appdata)), Some(latest));
        write("appdata/Python/Python39/site-packages/musicdl/musicdl.py", b"old module");
        assert!(!module_present(&python, Some(&appdata)));
        write("appdata/Python/Python314/site-packages/musicdl/musicdl.py", b"module");
        assert!(module_present(&python, Some(&appdata)));
        let adjacent = write("Python314/Scripts/musicdl.exe", b"adjacent");
        assert_eq!(detect(&path, Some(&appdata)), Some(adjacent));
        fs::remove_dir_all(dir).unwrap();
    }
}
