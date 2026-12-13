//! Native media bus, fixed public lookup and an opt-in user-provided musicdl bridge.
use serde::{Deserialize, Serialize};
use std::{path::{Path, PathBuf}, sync::atomic::AtomicBool, time::Duration};

#[cfg(any(windows, test))]
mod musicdl;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaPlatform {
    #[default]
    Auto,
    Netease,
    QqMusic,
    Spotify,
    LxMusic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaAction {
    Play,
    Pause,
    Stop,
    TogglePlayPause,
    Next,
    Previous,
    NowPlaying,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaControlConfig {
    pub enabled: bool,
    pub preferred_player: MediaPlatform,
    pub allow_deeplink_in_game: bool,
    pub musicdl_bridge_enabled: bool,
    pub musicdl_auto_play: bool,
}
impl Default for MediaControlConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            preferred_player: MediaPlatform::Auto,
            allow_deeplink_in_game: false,
            musicdl_bridge_enabled: false,
            musicdl_auto_play: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaPlayerDetection {
    pub platform: MediaPlatform,
    pub installed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaStatus {
    pub available: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub source_app: String,
    pub detected_players: Vec<MediaPlayerDetection>,
    pub musicdl_installed: bool,
    pub musicdl_auto_available: bool,
    pub musicdl_download_dir: Option<String>,
}

#[derive(Debug)]
pub struct FetchedMusicdlTrack {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub lyric: Option<String>,
}

pub trait MediaBackend: Send + Sync {
    fn detect_python(&self) -> Option<PathBuf> { None }
    fn musicdl_module_present(&self, _python: &Path) -> bool { false }
    fn auto_fetch_musicdl(
        &self, _python: &Path, _query: &str, _artist: Option<&str>, _staging_dir: &Path, _timeout: Duration, _cancelled: &AtomicBool,
    ) -> Result<FetchedMusicdlTrack, &'static str> {
        Err("musicdl_unavailable")
    }
    fn install_musicdl(&self, _python: &Path) -> Result<(), &'static str> { Err("musicdl_python_missing") }
    // Host calls these only on a blocking worker. Windows objects never cross that worker.
    fn snapshot(&self) -> Result<MediaStatus, &'static str>;
    fn control(&self, action: MediaAction) -> Result<(), &'static str>;
    fn detect_players(&self) -> Vec<MediaPlayerDetection>;
    fn open_uri(&self, uri: &str) -> Result<(), &'static str>;
    fn resolve_netease_song_id(&self, _query: &str) -> Option<String> {
        None
    }
    fn detect_musicdl(&self) -> Option<PathBuf> {
        None
    }
    fn launch_musicdl(&self, _exe: &Path, _query: &str, _dir: &Path) -> Result<(), &'static str> {
        Err("musicdl_not_installed")
    }
}

pub(crate) fn is_music_stop_command(text: &str) -> bool {
    matches!(text, "停止播放" | "停止音乐" | "别放歌了" | "关掉音乐" | "关闭音乐" | "取消放歌")
}

pub(crate) fn is_music_refetch_request(text: &str) -> bool {
    ["换个版本", "换一版", "重搜", "重找", "重新搜", "重新找"].iter().any(|word| text.contains(word))
}

pub(crate) fn is_vague_music_query(text: &str) -> bool {
    is_music_refetch_request(text) || [
        "随便", "推荐", "好听的", "日文", "日语", "韩文", "韩语", "英文", "英语", "粤语",
        "中文歌", "动漫", "二次元", "摇滚", "抒情", "轻音乐", "燃一点",
    ].iter().any(|word| text.contains(word))
}

pub(crate) fn clean_music_artist(artist: &str) -> Result<String, &'static str> {
    let artist = clean_query(artist)?;
    if artist.starts_with('-') || artist.chars().count() > 80 {
        return Err("media_invalid_artist");
    }
    Ok(artist)
}

pub fn clean_download_query(query: &str) -> Result<String, &'static str> {
    let query = clean_query(query)?;
    if query.chars().count() > 120 || query.starts_with('-') {
        return Err("musicdl_invalid_query");
    }
    Ok(query)
}
pub fn musicdl_invocation(exe: &Path, query: &str) -> Result<super::Invocation, &'static str> {
    let query = clean_download_query(query)?;
    if !exe.is_absolute() || exe.file_name().is_none_or(|n| n != "musicdl.exe") {
        return Err("musicdl_not_installed");
    }
    Ok(super::Invocation {
        executable: exe.into(),
        args: vec!["-k".into(), query],
    })
}

pub fn valid_song_id(id: &str) -> bool {
    (1..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit())
}
pub fn parse_netease_song_id(raw: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let id = value.get("result")?.get("songs")?.get(0)?.get("id")?;
    let id = if let Some(id) = id.as_str() {
        id.to_string()
    } else {
        id.as_u64()?.to_string()
    };
    valid_song_id(&id).then_some(id)
}

pub const RECOMMENDED_PLUGINS: [(&str, &str); 3] = [
    ("musicdl", "https://github.com/CharlesPikachu/musicdl"),
    (
        "musicsquare",
        "https://github.com/CharlesPikachu/musicsquare",
    ),
    (
        "musicsquare_demo",
        "https://charlespikachu.github.io/musicsquare/",
    ),
];
pub fn recommended_plugin_url(id: &str) -> Option<&'static str> {
    RECOMMENDED_PLUGINS
        .iter()
        .find(|(key, _)| *key == id)
        .map(|(_, url)| *url)
}
pub fn valid_media_uri(uri: &str) -> bool {
    valid_search_uri(uri)
        || uri
            .strip_prefix("orpheus://song/")
            .and_then(|s| s.strip_suffix("/?autoplay=1"))
            .is_some_and(valid_song_id)
        || uri.strip_prefix("spotify:track:").is_some_and(|id| {
            (1..=40).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric())
        })
        || RECOMMENDED_PLUGINS.iter().any(|(_, url)| *url == uri)
}

/// Existence-only PATH lookup; never searches cwd, relative paths, scripts or PATHEXT.
pub fn musicdl_from_path(path: &std::ffi::OsStr) -> Option<PathBuf> {
    executable_from_path(path, "musicdl.exe")
}
pub fn python_from_path(path: &std::ffi::OsStr) -> Option<PathBuf> {
    executable_from_path(path, "python.exe")
}
fn executable_from_path(path: &std::ffi::OsStr, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| name != "python.exe" || !dir.components().any(|c| {
            c.as_os_str().eq_ignore_ascii_case("WindowsApps")
        }))
        .filter_map(|dir| trusted_executable(&dir, name))
        .next()
}
fn trusted_executable(dir: &Path, name: &str) -> Option<PathBuf> {
    if !trusted_directory(dir) { return None; }
    let file = dir.join(name);
    std::fs::symlink_metadata(&file)
        .is_ok_and(|m| m.is_file() && m.len() > 0 && !is_reparse(&m))
        .then_some(file)
}
fn trusted_directory(dir: &Path) -> bool {
    local_absolute_dir(dir)
        && dir.ancestors().all(|parent| {
            std::fs::symlink_metadata(parent).is_ok_and(|m| m.is_dir() && !is_reparse(&m))
        })
}
pub fn musicdl_install_invocation(python: &Path) -> Result<super::Invocation, &'static str> {
    if !python.is_absolute() || python.file_name().is_none_or(|n| n != "python.exe") { return Err("musicdl_python_missing"); }
    Ok(super::Invocation { executable: python.into(), args: ["-m", "pip", "install", "musicdl"].into_iter().map(String::from).collect() })
}
fn local_absolute_dir(path: &Path) -> bool {
    if !path.is_absolute()
        || path
            .components()
            .any(|p| p == std::path::Component::ParentDir)
    {
        return false;
    }
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
    }
    #[cfg(not(windows))]
    {
        true
    }
}
pub(crate) fn is_reparse(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

pub struct NativeMediaBackend;
/// Safe default for synthetic runtimes: it never probes or operates the user's OS.
pub struct UnavailableMediaBackend;
impl MediaBackend for UnavailableMediaBackend {
    fn snapshot(&self) -> Result<MediaStatus, &'static str> {
        Ok(MediaStatus::default())
    }
    fn control(&self, _: MediaAction) -> Result<(), &'static str> {
        Err("media_unavailable")
    }
    fn detect_players(&self) -> Vec<MediaPlayerDetection> {
        Vec::new()
    }
    fn open_uri(&self, _: &str) -> Result<(), &'static str> {
        Err("media_unavailable")
    }
}

/// Match both Win32 executable IDs and packaged AUMIDs (including vendor/package suffixes).
pub fn is_music_app(id: &str) -> bool {
    let id = id.to_ascii_lowercase();
    [
        "qqmusic",
        "cloudmusic",
        "neteasecloudmusic",
        "spotify",
        "kugou",
        "kwmusic",
        "applemusic",
        "foobar2000",
    ]
    .iter()
    .any(|needle| id.contains(needle))
        || (id.contains("tencent") && id.contains("music"))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionPlayback {
    Playing,
    Paused,
    Other,
}

pub fn session_rank(id: &str, playback: SessionPlayback, current: bool) -> u8 {
    if is_music_app(id) && playback == SessionPlayback::Playing {
        0
    } else if is_music_app(id) && playback == SessionPlayback::Paused {
        1
    } else if playback == SessionPlayback::Playing
        && ["msedge", "chrome", "firefox", "brave", "opera"]
            .iter()
            .any(|browser| id.to_ascii_lowercase().contains(browser))
    {
        2
    } else if current {
        3
    } else {
        4
    }
}

pub fn clean_query(query: &str) -> Result<String, &'static str> {
    let query: String = query.chars().filter(|c| !c.is_control()).collect();
    let query = query.trim();
    if query.is_empty() || query.len() > 1024 {
        return Err("media_empty_query");
    }
    Ok(query.to_string())
}
pub fn percent_encode(query: &str) -> String {
    let mut encoded = String::new();
    for b in query.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            encoded.push(char::from(b));
        } else {
            use std::fmt::Write;
            let _ = write!(encoded, "%{b:02X}");
        }
    }
    encoded
}
const PREFIXES: [&str; 6] = [
    "orpheus://search?q=",
    "https://music.163.com/#/search/m/?s=",
    "spotify:search:",
    "https://open.spotify.com/search/",
    "https://y.qq.com/n/ryqq/search?w=",
    "lxmusic://music/search?keywords=",
];

/// Accept exactly a constructed search URI; no user-supplied authority/path/query structure.
pub fn valid_search_uri(uri: &str) -> bool {
    if uri
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\'' | '"'))
    {
        return false;
    }
    let Some(tail) = PREFIXES.iter().find_map(|p| uri.strip_prefix(p)) else {
        return false;
    };
    if tail.is_empty() || tail.len() > 3072 {
        return false;
    }
    let mut decoded = Vec::new();
    let mut bytes = tail.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let (Some(a), Some(b)) = (bytes.next(), bytes.next()) else {
                return false;
            };
            let (Some(a), Some(b)) = ((a as char).to_digit(16), (b as char).to_digit(16)) else {
                return false;
            };
            decoded.push((a * 16 + b) as u8);
        } else if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            decoded.push(b);
        } else {
            return false;
        }
    }
    let Ok(query) = String::from_utf8(decoded) else {
        return false;
    };
    !query.trim().is_empty()
        && !query
            .chars()
            .any(|c| c.is_control() || matches!(c, '\'' | '"'))
        && percent_encode(&query) == tail
}
pub fn search_uri(
    query: &str,
    platform: MediaPlatform,
    players: &[MediaPlayerDetection],
) -> Result<String, &'static str> {
    let encoded = percent_encode(&clean_query(query)?);
    let installed = |p| players.iter().any(|d| d.platform == p && d.installed);
    let platform = if platform == MediaPlatform::Auto {
        if installed(MediaPlatform::Netease) {
            MediaPlatform::Netease
        } else if installed(MediaPlatform::Spotify) {
            MediaPlatform::Spotify
        } else if installed(MediaPlatform::LxMusic) {
            MediaPlatform::LxMusic
        } else {
            MediaPlatform::QqMusic
        }
    } else {
        platform
    };
    let prefix = match platform {
        MediaPlatform::Netease if installed(platform) => PREFIXES[0],
        MediaPlatform::Netease => PREFIXES[1],
        MediaPlatform::Spotify if installed(platform) => PREFIXES[2],
        MediaPlatform::Spotify => PREFIXES[3],
        MediaPlatform::LxMusic => PREFIXES[5],
        _ => PREFIXES[4],
    };
    let uri = format!("{prefix}{encoded}");
    if valid_search_uri(&uri) {
        Ok(uri)
    } else {
        Err("media_invalid_uri")
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use windows::{
        Media::Control::{
            GlobalSystemMediaTransportControlsSession as Session,
            GlobalSystemMediaTransportControlsSessionManager as Manager,
            GlobalSystemMediaTransportControlsSessionPlaybackStatus as Playback,
        },
        Win32::{
            Foundation::{ERROR_SUCCESS, HWND},
            System::{
                Registry::{
                    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY,
                    KEY_WOW64_64KEY, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
                },
                WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
            },
            UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        },
        core::{PCWSTR, w},
    };

    struct Apartment;
    impl Apartment {
        fn new() -> Result<Self, &'static str> {
            // Includes S_FALSE: every successful initialization is paired on this same thread.
            unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(|_| "media_com_unavailable")?;
            Ok(Self)
        }
    }
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }

    fn select_session() -> windows::core::Result<Option<Session>> {
        let manager = Manager::RequestAsync()?.join()?;
        let current_id = manager
            .GetCurrentSession()
            .ok()
            .and_then(|s| s.SourceAppUserModelId().ok());
        let sessions = manager.GetSessions()?;
        let mut ranked = Vec::new();
        for i in 0..sessions.Size()? {
            let Ok(session) = sessions.GetAt(i) else {
                continue;
            };
            let id = session.SourceAppUserModelId().unwrap_or_default();
            let playback = session
                .GetPlaybackInfo()
                .and_then(|p| p.PlaybackStatus())
                .map(|p| {
                    if p == Playback::Playing {
                        SessionPlayback::Playing
                    } else if p == Playback::Paused {
                        SessionPlayback::Paused
                    } else {
                        SessionPlayback::Other
                    }
                })
                .unwrap_or(SessionPlayback::Other);
            ranked.push((
                session_rank(
                    &id.to_string_lossy(),
                    playback,
                    current_id.as_ref() == Some(&id),
                ),
                i,
                session,
            ));
        }
        ranked.sort_by_key(|(rank, index, _)| (*rank, *index));
        Ok(ranked.into_iter().next().map(|(_, _, s)| s))
    }
    fn registered(scheme: &str) -> bool {
        let key: Vec<u16> = format!("SOFTWARE\\Classes\\{scheme}")
            .encode_utf16()
            .chain(Some(0))
            .collect();
        for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
                let mut handle = HKEY::default();
                if unsafe {
                    RegOpenKeyExW(
                        root,
                        PCWSTR(key.as_ptr()),
                        None,
                        KEY_READ | view,
                        &mut handle,
                    )
                } == ERROR_SUCCESS
                {
                    // An empty URL Protocol value is valid. File associations alone are not protocols.
                    let result = unsafe {
                        RegQueryValueExW(handle, w!("URL Protocol"), None, None, None, None)
                    };
                    unsafe {
                        let _ = RegCloseKey(handle);
                    }
                    if result == ERROR_SUCCESS {
                        return true;
                    }
                }
            }
        }
        false
    }
    impl MediaBackend for NativeMediaBackend {
        fn detect_python(&self) -> Option<PathBuf> {
            python_from_path(&std::env::var_os("PATH").unwrap_or_default())
        }
        fn musicdl_module_present(&self, python: &Path) -> bool {
            musicdl::module_present(python, std::env::var_os("APPDATA").as_deref().map(Path::new))
        }
        fn auto_fetch_musicdl(
            &self, python: &Path, query: &str, artist: Option<&str>, staging_dir: &Path, timeout: Duration, cancelled: &AtomicBool,
        ) -> Result<FetchedMusicdlTrack, &'static str> {
            musicdl::fetch(python, query, artist, staging_dir, timeout, cancelled)
        }
        fn install_musicdl(&self, python: &Path) -> Result<(), &'static str> {
            musicdl::install(python)
        }
        fn snapshot(&self) -> Result<MediaStatus, &'static str> {
            let _apartment = Apartment::new()?;
            let session = select_session().map_err(|_| "media_unavailable")?;
            let Some(session) = session else {
                return Ok(MediaStatus::default());
            };
            let properties = session
                .TryGetMediaPropertiesAsync()
                .and_then(|op| op.join())
                .ok();
            Ok(MediaStatus {
                available: true,
                playing: session
                    .GetPlaybackInfo()
                    .and_then(|p| p.PlaybackStatus())
                    .is_ok_and(|p| p == Playback::Playing),
                title: properties
                    .as_ref()
                    .and_then(|p| p.Title().ok())
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default(),
                artist: properties
                    .as_ref()
                    .and_then(|p| p.Artist().ok())
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default(),
                source_app: session
                    .SourceAppUserModelId()
                    .map(|s| s.to_string_lossy())
                    .unwrap_or_default(),
                detected_players: Vec::new(),
                ..Default::default()
            })
        }
        fn control(&self, action: MediaAction) -> Result<(), &'static str> {
            let _apartment = Apartment::new()?;
            let session = select_session()
                .map_err(|_| "media_unavailable")?
                .ok_or("media_unavailable")?;
            let operation = match action {
                MediaAction::Play => session.TryPlayAsync(),
                MediaAction::Pause => session.TryPauseAsync(),
                MediaAction::Stop => {
                    if session.TryStopAsync().and_then(|op| op.join()).unwrap_or(false) {
                        return Ok(());
                    }
                    session.TryPauseAsync()
                }
                MediaAction::TogglePlayPause => session.TryTogglePlayPauseAsync(),
                MediaAction::Next => session.TrySkipNextAsync(),
                MediaAction::Previous => session.TrySkipPreviousAsync(),
                MediaAction::NowPlaying => return Ok(()),
            };
            if operation
                .and_then(|op| op.join())
                .map_err(|_| "media_control_failed")?
            {
                Ok(())
            } else {
                Err("media_control_unsupported")
            }
        }
        fn detect_players(&self) -> Vec<MediaPlayerDetection> {
            vec![
                MediaPlayerDetection {
                    platform: MediaPlatform::Netease,
                    installed: registered("orpheus"),
                },
                MediaPlayerDetection {
                    platform: MediaPlatform::Spotify,
                    installed: registered("spotify"),
                },
                MediaPlayerDetection {
                    platform: MediaPlatform::QqMusic,
                    installed: false,
                },
                MediaPlayerDetection {
                    platform: MediaPlatform::LxMusic,
                    installed: registered("lxmusic"),
                },
            ]
        }
        fn open_uri(&self, uri: &str) -> Result<(), &'static str> {
            if !valid_media_uri(uri) {
                return Err("media_invalid_uri");
            }
            let wide: Vec<u16> = uri.encode_utf16().chain(Some(0)).collect();
            // Direct wide Win32 API: never a command interpreter or a simulated input event.
            let result = unsafe {
                ShellExecuteW(
                    Some(HWND::default()),
                    w!("open"),
                    PCWSTR(wide.as_ptr()),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    SW_SHOWNORMAL,
                )
            };
            if result.0 as isize > 32 {
                Ok(())
            } else {
                Err("media_open_failed")
            }
        }
        fn resolve_netease_song_id(&self, query: &str) -> Option<String> {
            let url = format!(
                "https://music.163.com/api/search/get/web?csrf_token=&type=1&offset=0&limit=3&s={}",
                percent_encode(query)
            );
            parse_netease_song_id(&crate::brain::http::winhttp_get_text_capped(&url, 2_500).ok()?)
        }
        fn detect_musicdl(&self) -> Option<PathBuf> {
            musicdl::detect(
                std::env::var_os("PATH").as_deref().unwrap_or_default(),
                std::env::var_os("APPDATA").as_deref().map(Path::new),
            )
        }
        fn launch_musicdl(&self, exe: &Path, query: &str, dir: &Path) -> Result<(), &'static str> {
            use std::os::windows::process::CommandExt;
            let invocation = musicdl_invocation(exe, query)?;
            std::process::Command::new(invocation.executable)
                .args(invocation.args)
                .current_dir(dir)
                .creation_flags(0x00000010)
                .spawn()
                .map_err(|_| "musicdl_launch_failed")?;
            Ok(())
        }
    }
}
#[cfg(not(windows))]
impl MediaBackend for NativeMediaBackend {
    fn snapshot(&self) -> Result<MediaStatus, &'static str> {
        Ok(MediaStatus::default())
    }
    fn control(&self, _: MediaAction) -> Result<(), &'static str> {
        Err("media_unavailable")
    }
    fn detect_players(&self) -> Vec<MediaPlayerDetection> {
        Vec::new()
    }
    fn open_uri(&self, _: &str) -> Result<(), &'static str> {
        Err("media_unavailable")
    }
}

#[cfg(test)]
mod tests;
