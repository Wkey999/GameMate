//! Bounded, explicit import of user-provided downloads; never walks the user's other libraries.
use super::*;
use crate::tools::media::is_reparse;
use std::io::{Read, Write};

static SYNC_LOCK: Mutex<()> = Mutex::new(());

pub fn musicdl_download_dir_in(songs: &Path) -> PathBuf {
    songs.join("musicdl_downloads")
}

pub fn inspect_musicdl_cache(tone: &PersonaTone) -> LocalSongLibraryInfo {
    let dir = writable_song_dir_path();
    inspect_musicdl_cache_in(dir.as_deref(), tone)
}

fn inspect_musicdl_cache_in(dir: Option<&Path>, tone: &PersonaTone) -> LocalSongLibraryInfo {
    let dirs: Vec<_> = dir.map(Path::to_path_buf).into_iter().collect();
    let mut library = inspect_local_song_library_in_dirs(&dirs, dir, tone);
    library.songs.retain(|song| !library.fallback_filename_mode && is_musicdl_cache_id(&song.id));
    library
}

pub fn delete_cached_musicdl_song(song_id: &str, tone: &PersonaTone) -> Result<LocalSongLibraryInfo, String> {
    let dir = writable_song_dir_path().ok_or("没有可用的缓存歌单目录")?;
    delete_cached_musicdl_song_in(song_id, tone, &dir)
}

pub(crate) fn delete_cached_musicdl_song_in(
    song_id: &str, tone: &PersonaTone, songs: &Path,
) -> Result<LocalSongLibraryInfo, String> {
    if !is_musicdl_cache_id(song_id) {
        return Err("只能删除由 musicdl 导入的缓存歌曲。".into());
    }
    let _sync = SYNC_LOCK.lock().map_err(|error| error.to_string())?;
    let _catalog_write = SONG_CATALOG_WRITE_LOCK.lock().map_err(|error| error.to_string())?;
    if !songs.is_absolute() || !songs.ancestors().all(plain)
        || !fs::symlink_metadata(songs.join("songs.json")).is_ok_and(|meta| meta.is_file() && !is_reparse(&meta))
    {
        return Err("缓存歌单目录不可用，或含有链接。".into());
    }

    let mut catalog = read_song_catalog_for_write(songs)?;
    let index = catalog.songs.iter().position(|song| song.id == song_id)
        .ok_or("未找到缓存歌曲，请刷新后重试。")?;
    let entry = &catalog.songs[index];
    let file = safe_audio_file_name(&entry.default_file)?;
    if Path::new(file).file_stem().and_then(|name| name.to_str()) != Some(song_id) {
        return Err("这首歌未使用受管理的缓存文件名。".into());
    }
    if catalog.songs.iter().enumerate().any(|(other_index, other)| {
        other_index != index && (
            other.id.eq_ignore_ascii_case(song_id)
            || std::iter::once(&other.default_file).chain(other.persona_files.values())
                .any(|path| path.trim().eq_ignore_ascii_case(file))
        )
    }) {
        return Err("其他曲目仍在使用这个音频文件。".into());
    }

    let path = songs.join(file);
    let exists = match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() && !is_reparse(&meta) => {
            let root = songs.canonicalize().map_err(|error| error.to_string())?;
            let resolved = path.canonicalize().map_err(|error| error.to_string())?;
            if resolved.parent() != Some(root.as_path()) { return Err("缓存文件越出歌单目录。".into()); }
            true
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        _ => return Err("缓存文件不可用，或是一个链接。".into()),
    };
    let removed = catalog.songs.remove(index);
    write_song_catalog_atomic(songs, &catalog)?;
    if exists {
        if let Err(error) = fs::remove_file(&path) {
            catalog.songs.insert(index, removed);
            return match write_song_catalog_atomic(songs, &catalog) {
                Ok(()) => Err(format!("无法删除缓存文件，歌单已恢复：{error}")),
                Err(restore) => Err(format!("无法删除缓存文件，也无法恢复歌单：{error}；{restore}")),
            };
        }
        crate::audio::lyrics::remove_sidecar_lrc(&path);
    }
    Ok(inspect_musicdl_cache_in(Some(songs), tone))
}

fn is_musicdl_cache_id(song_id: &str) -> bool {
    song_id.strip_prefix("musicdl_")
        .is_some_and(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

#[derive(Debug, Default)]
pub struct SyncResult {
    pub imported: usize,
    pub skipped: usize,
    pub unsupported: usize,
    pub failed: usize,
}
impl std::fmt::Display for SyncResult {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "扫描完成：新增 {} 首，已存在 {} 首，不支持格式 {} 个，失败 {} 个。{}",
            self.imported,
            self.skipped,
            self.unsupported,
            self.failed,
            if self.failed > 0 {
                "部分复制或登记失败，未覆盖已有文件；检查权限或歌单后可重试。"
            } else if self.imported == 0 {
                "没有新歌导入；仅支持 MP3/WAV/FLAC/OGG，可检查下载目录后重试。"
            } else {
                "已加入本地歌单。"
            }
        )
    }
}

fn plain(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| !is_reparse(&m) && !m.file_type().is_symlink())
}
fn scan(dir: &Path, root: &Path, depth: usize, files: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let meta = fs::symlink_metadata(&path)?;
        if is_reparse(&meta)
            || meta.file_type().is_symlink()
            || !path.canonicalize()?.starts_with(root)
        {
            continue;
        }
        if meta.is_dir() && depth < 2 {
            scan(&path, root, depth + 1, files)?;
        } else if meta.is_file() {
            files.push(path);
        }
    }
    Ok(())
}

pub fn sync_downloaded_songs_in(songs: &Path, tone: &PersonaTone) -> Result<SyncResult, String> {
    let _lock = SYNC_LOCK.lock().map_err(|e| e.to_string())?;
    let root = musicdl_download_dir_in(songs);
    let mut result = SyncResult::default();
    if !root.exists() {
        return Ok(result);
    }
    if !plain(&root) || !plain(songs) {
        return Err("下载目录不能是链接或重解析目录".into());
    }
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    let mut files = Vec::new();
    scan(&root, &root, 0, &mut files).map_err(|e| e.to_string())?;
    files.sort();
    for src in files {
        let ext = src
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !LOCAL_AUDIO_EXTENSIONS.contains(&ext.as_str()) {
            result.unsupported += 1;
            continue;
        }
        match import_one(&src, songs, tone, &ext, None) {
            Ok((true, _)) => result.imported += 1,
            Ok((false, _)) => result.skipped += 1,
            Err(_) => result.failed += 1,
        }
    }
    Ok(result)
}

fn musicdl_local_path(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        use std::path::{Component, Prefix};

        if path.has_root()
            && matches!(path.components().next(), Some(Component::Prefix(prefix))
                if matches!(prefix.kind(), Prefix::VerbatimDisk(_)))
        {
            let drive_path: Vec<_> = path.as_os_str().encode_wide().skip(4).collect();
            return PathBuf::from(OsString::from_wide(&drive_path));
        }
    }
    path
}

pub(crate) struct MusicdlStaging(PathBuf);

impl MusicdlStaging {
    pub(crate) fn create() -> std::io::Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let parent = musicdl_local_path(std::env::temp_dir().canonicalize()?);
        if !parent.ancestors().all(plain) {
            return Err(std::io::Error::other("musicdl temp directory is a reparse point"));
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let path = parent.join(format!(
            "gamemate-musicdl-{}-{stamp}-{}", std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        ));
        fs::create_dir(&path)?;
        let staging = Self(path);
        if !plain(staging.path()) {
            return Err(std::io::Error::other("musicdl staging directory is a reparse point"));
        }
        Ok(staging)
    }

    pub(crate) fn path(&self) -> &Path { &self.0 }
}

impl Drop for MusicdlStaging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn validated_musicdl_audio(staging: &Path, path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let staging = staging.canonicalize().ok().filter(|_| plain(staging))?;
    // Normalize drive prefixes with canonicalize, but examine every original ancestor
    // before accepting a path whose final name happens to point back into staging.
    for component in path.components() {
        match component {
            Component::Normal(part) if part.to_string_lossy().contains(':') => return None,
            Component::ParentDir | Component::CurDir => return None,
            _ => {}
        }
    }
    if !path.is_absolute() || !path.ancestors().all(plain) {
        return None;
    }
    let path = path.canonicalize().ok()?;
    if !path.starts_with(staging) || audio_extension(&path).is_none_or(|ext| !LOCAL_AUDIO_EXTENSIONS.contains(&ext.as_str())) {
        return None;
    }
    let meta = fs::symlink_metadata(&path).ok()?;
    (meta.is_file() && !is_reparse(&meta) && (257..=25 * 1024 * 1024).contains(&meta.len())).then_some(path)
}

fn audio_extension(path: &Path) -> Option<String> {
    Some(path.extension()?.to_str()?.to_ascii_lowercase())
}

#[cfg(test)]
pub(crate) fn import_fetched_song_in(
    src: &Path, songs_dir: &Path, title: &str, artist: &str, query_alias: &str, tone: &PersonaTone,
) -> Result<ResolvedLocalSong, String> {
    import_fetched_song_with_lyric_in(src, songs_dir, title, artist, query_alias, None, tone)
}

pub(crate) fn import_fetched_song_with_lyric_in(
    src: &Path, songs_dir: &Path, title: &str, artist: &str, query_alias: &str, lyric: Option<&str>, tone: &PersonaTone,
) -> Result<ResolvedLocalSong, String> {
    let _lock = SYNC_LOCK.lock().map_err(|e| e.to_string())?;
    if !songs_dir.is_absolute() || !songs_dir.ancestors().all(plain) {
        return Err("曲库目录不可用".into());
    }
    let ext = audio_extension(src).filter(|ext| LOCAL_AUDIO_EXTENSIONS.contains(&ext.as_str()))
        .ok_or("音频格式无效")?;
    let (_, id) = import_one(src, songs_dir, tone, &ext, Some((title, artist, query_alias)))?;
    let song = resolve_local_song_by_id_in_dirs(&[songs_dir.to_path_buf()], &id, tone)
        .ok_or("曲目无法加入歌单")?;
    if let Some(raw) = lyric.map(str::trim).filter(|s| !s.is_empty()) {
        let _ = crate::audio::lyrics::save_sidecar_lrc(&song.path, raw);
    }
    Ok(song)
}

fn import_one(
    src: &Path, songs: &Path, tone: &PersonaTone, ext: &str, labels: Option<(&str, &str, &str)>,
) -> Result<(bool, String), String> {
    let metadata = fs::symlink_metadata(src).map_err(|e| e.to_string())?;
    if !metadata.is_file()
        || is_reparse(&metadata)
        || metadata.len() <= 256
        || metadata.len() > MAX_SONG_AUDIO_BYTES
    {
        return Err("音频大小或类型无效".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(src)
        .map_err(|e| e.to_string())?
        .take(MAX_SONG_AUDIO_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 != metadata.len() {
        return Err("音频复制期间发生变化".into());
    }
    if (labels.is_some() || matches!(ext, "flac" | "ogg")) && !valid_audio_header(&bytes, ext) {
        return Err("下载文件不是可识别的 MP3/WAV/FLAC/OGG".into());
    }
    // Reuse the workspace's SHA-256 dependency; identical downloads have one stable catalog ID.
    use sha2::{Digest, Sha256};
    let id = format!("musicdl_{:x}", Sha256::digest(&bytes));
    let name = format!("{id}.{ext}");
    let target = songs.join(&name);
    let catalog = read_song_catalog_for_write(songs)?;
    if let Some(entry) = catalog.songs.iter().find(|s| s.id == id) {
        let registered = songs.join(safe_audio_file_name(&entry.default_file)?);
        if !fs::symlink_metadata(&registered).is_ok_and(|m| m.is_file() && !is_reparse(&m) && m.len() == bytes.len() as u64)
            || fs::read(registered).map_err(|e| e.to_string())? != bytes {
            return Err("已有曲目标识冲突，未覆盖".into());
        }
        if let Some((title, artist, query)) = labels {
            let mut catalog = catalog;
            let entry = catalog.songs.iter_mut().find(|s| s.id == id).unwrap();
            let before = (entry.aliases.len(), entry.easter_egg_triggers.len());
            append_labels(&mut entry.aliases, title, artist, query);
            append_labels(&mut entry.easter_egg_triggers, title, artist, query);
            if before != (entry.aliases.len(), entry.easter_egg_triggers.len()) {
                write_song_catalog_atomic(songs, &catalog)?;
            }
        }
        return Ok((false, id));
    }
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
    {
        Ok(mut output) => {
            let copied = output.write_all(&bytes).and_then(|()| output.sync_all());
            drop(output);
            if let Err(error) = copied {
                let _ = fs::remove_file(&target);
                return Err(error.to_string());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            if !fs::symlink_metadata(&target).is_ok_and(|m| m.is_file() && !is_reparse(&m) && m.len() == bytes.len() as u64)
                || fs::read(&target).map_err(|e| e.to_string())? != bytes {
                return Err("已有文件冲突，未覆盖".into());
            }
        }
        Err(e) => return Err(e.to_string()),
    }
    let (title, artist, query) = labels.unwrap_or_else(|| {
        (src.file_stem().and_then(|s| s.to_str()).unwrap_or("下载曲目"), "", "")
    });
    let title = if title.trim().is_empty() { query.trim() } else { title.trim() };
    let mut aliases = Vec::new();
    append_labels(&mut aliases, title, artist, query);
    // If registration fails the complete copied file remains; retry reuses it after exact equality.
    upsert_local_song_entry_in_dir(
        LocalSongUpsertRequest {
            id: id.clone(),
            title: title.into(),
            aliases: aliases.clone(),
            default_file: name,
            intro_line: String::new(),
            easter_egg_triggers: aliases,
            game_filter: vec![],
            cooldown_secs: 0,
            passive_death_trigger_at: None,
            passive_intro_line: String::new(),
        },
        tone,
        songs,
    )?;
    Ok((true, id))
}

fn append_labels(aliases: &mut Vec<String>, title: &str, artist: &str, query: &str) {
    let credited = (!artist.trim().is_empty()).then(|| format!("{} - {}", title.trim(), artist.trim()));
    for item in [Some(title), credited.as_deref(), Some(query)].into_iter().flatten() {
        let item = item.trim();
        if !item.is_empty() && !aliases.iter().any(|existing| existing.eq_ignore_ascii_case(item)) {
            aliases.push(item.to_owned());
        }
    }
}

fn valid_audio_header(bytes: &[u8], ext: &str) -> bool {
    match ext {
        "wav" => (bytes.starts_with(b"RIFF") || bytes.starts_with(b"RF64"))
            && bytes.get(8..12) == Some(b"WAVE"),
        "mp3" => bytes.starts_with(b"ID3") || bytes.starts_with(&[0xff])
            && bytes.get(1).is_some_and(|byte| byte & 0xe0 == 0xe0),
        "flac" => bytes.starts_with(b"fLaC"),
        "ogg" => bytes.starts_with(b"OggS"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "gamemate-songs-sync-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn file(&self, relative: &str, byte: u8) {
            let path = self.0.join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, vec![byte; 512]).unwrap();
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[cfg(windows)]
    #[test]
    fn songs_musicdl_staging_uses_local_drive_paths_and_preserves_unc() {
        let unc = PathBuf::from(r"\\?\UNC\server\share\temp");
        assert_eq!(musicdl_local_path(unc.clone()), unc);
        assert_eq!(
            musicdl_local_path(PathBuf::from(r"\\?\D:\测试\音频")),
            PathBuf::from(r"D:\测试\音频")
        );

        let staging = MusicdlStaging::create().unwrap();
        assert!(!staging.path().as_os_str().to_string_lossy().starts_with(r"\\?\"));
        let track = staging.path().join("测试.wav");
        fs::write(&track, [0; 512]).unwrap();
        let canonical_track = track.canonicalize().unwrap();
        assert_eq!(validated_musicdl_audio(staging.path(), &track).as_ref(), Some(&canonical_track));
        assert_eq!(validated_musicdl_audio(staging.path(), &canonical_track).as_ref(), Some(&canonical_track));
    }

    #[test]
    fn songs_musicdl_flac_and_ogg_magic_and_local_lookup() {
        let dir = Temp::new();
        let songs = dir.0.join("library");
        fs::create_dir(&songs).unwrap();
        let tone = PersonaTone::PureTool;
        for (file, magic, title) in [
            ("无损.flac", b"fLaC", "无损"),
            ("压缩.ogg", b"OggS", "压缩"),
        ] {
            let path = dir.0.join(file);
            let mut bytes = vec![0; 512];
            bytes[..4].copy_from_slice(magic);
            fs::write(&path, bytes).unwrap();
            let track = import_fetched_song_in(&path, &songs, title, "", title, &tone).unwrap();
            assert_eq!(track.title, title);
            assert_eq!(track.path.extension(), Path::new(file).extension());
            fs::write(&path, [0; 512]).unwrap();
            assert!(import_fetched_song_in(&path, &songs, title, "", title, &tone)
                .unwrap_err().contains("下载文件不是可识别的"));
        }
    }

    #[test]
    fn songs_musicdl_sync_depth_formats_dedup_and_titles() {
        let dir = Temp::new();
        dir.file("musicdl_downloads/晴天.mp3", 1);
        dir.file("musicdl_downloads/a/另一个文件名.MP3", 1);
        dir.file("musicdl_downloads/a/b/孤勇者.WAV", 2);
        dir.file("musicdl_downloads/a/b/c/过深.mp3", 3);
        dir.file("musicdl_downloads/其他.m4a", 4);
        dir.file("musicdl_downloads/其他.aac", 5);
        let result = sync_downloaded_songs_in(&dir.0, &PersonaTone::PureTool).unwrap();
        assert_eq!(
            (
                result.imported,
                result.skipped,
                result.unsupported,
                result.failed
            ),
            (2, 1, 2, 0)
        );
        let catalog = read_song_catalog_for_write(&dir.0).unwrap();
        assert_eq!(catalog.songs.len(), 2);
        for song in catalog.songs {
            assert_eq!(song.aliases, [song.title.clone()]);
            assert_eq!(song.easter_egg_triggers, [song.title]);
        }
        let result = sync_downloaded_songs_in(&dir.0, &PersonaTone::PureTool).unwrap();
        assert_eq!((result.imported, result.skipped), (0, 3));
        assert!(result.to_string().contains("没有新歌"));
        assert_eq!(read_song_catalog_for_write(&dir.0).unwrap().songs.len(), 2);
    }

    #[test]
    fn songs_musicdl_cache_deletes_only_owned_unreferenced_audio() {
        let dir = Temp::new();
        let tone = PersonaTone::PureTool;
        dir.file("musicdl_downloads/晴天.mp3", 12);
        dir.file("manual.wav", 10);
        let original = r#"{"songs":[{"id":"manual","title":"手动","default_file":"manual.wav"}]}"#;
        fs::write(dir.0.join("songs.json"), original).unwrap();
        assert_eq!(sync_downloaded_songs_in(&dir.0, &tone).unwrap().imported, 1);

        let library = inspect_musicdl_cache_in(Some(&dir.0), &tone);
        assert_eq!(library.songs.len(), 1);
        assert_eq!(library.songs[0].file_size_bytes, Some(512));
        let id = library.songs[0].id.clone();
        let audio = dir.0.join(format!("{id}.mp3"));
        let catalog = read_song_catalog_for_write(&dir.0).unwrap();
        let mut shared = catalog.clone();
        shared.songs[0].persona_files.insert("fixture".into(), format!("{id}.mp3"));
        write_song_catalog_atomic(&dir.0, &shared).unwrap();
        assert!(delete_cached_musicdl_song_in(&id, &tone, &dir.0).unwrap_err().contains("仍在使用"));
        assert!(audio.is_file());

        let mut escaping = catalog.clone();
        escaping.songs.iter_mut().find(|song| song.id == id).unwrap().default_file =
            "../outside.mp3".to_owned();
        write_song_catalog_atomic(&dir.0, &escaping).unwrap();
        assert!(delete_cached_musicdl_song_in(&id, &tone, &dir.0).is_err());
        assert!(audio.is_file());

        write_song_catalog_atomic(&dir.0, &catalog).unwrap();
        assert!(delete_cached_musicdl_song_in("manual", &tone, &dir.0).is_err());
        assert!(delete_cached_musicdl_song_in(&id, &tone, &dir.0).unwrap().songs.is_empty());
        assert!(!audio.exists());
        assert_eq!(read_song_catalog_for_write(&dir.0).unwrap().songs[0].id, "manual");
        assert!(dir.0.join("manual.wav").is_file());
    }

    #[test]
    fn songs_musicdl_sync_no_overwrite_and_registration_retry() {
        let dir = Temp::new();
        dir.file("musicdl_downloads/晴天.mp3", 7);
        let bytes = vec![7u8; 512];
        use sha2::{Digest, Sha256};
        let id = format!("musicdl_{:x}", Sha256::digest(&bytes));
        let target = dir.0.join(format!("{id}.mp3"));
        fs::write(&target, b"existing unrelated audio").unwrap();
        let result = sync_downloaded_songs_in(&dir.0, &PersonaTone::PureTool).unwrap();
        assert_eq!(result.failed, 1);
        assert_eq!(fs::read(&target).unwrap(), b"existing unrelated audio");
        fs::remove_file(&target).unwrap();
        fs::write(dir.0.join("songs.json.tmp"), b"busy").unwrap();
        assert_eq!(
            sync_downloaded_songs_in(&dir.0, &PersonaTone::PureTool)
                .unwrap()
                .failed,
            1
        );
        assert_eq!(fs::read(&target).unwrap(), bytes);
        fs::remove_file(dir.0.join("songs.json.tmp")).unwrap();
        assert_eq!(
            sync_downloaded_songs_in(&dir.0, &PersonaTone::PureTool)
                .unwrap()
                .imported,
            1
        );
        assert_eq!(read_song_catalog_for_write(&dir.0).unwrap().songs.len(), 1);
    }
    #[test]
    fn songs_musicdl_sync_empty_unsupported_invalid_catalog_and_bad_audio() {
        let dir = Temp::new();
        assert!(
            sync_downloaded_songs_in(&dir.0, &PersonaTone::PureTool)
                .unwrap()
                .to_string()
                .contains("没有新歌")
        );
        assert!(!musicdl_download_dir_in(&dir.0).exists());
        dir.file("musicdl_downloads/unsupported.aac", 9);
        assert_eq!(
            sync_downloaded_songs_in(&dir.0, &PersonaTone::PureTool)
                .unwrap()
                .unsupported,
            1
        );
        dir.file("musicdl_downloads/safe.mp3", 9);
        fs::write(dir.0.join("songs.json"), b"invalid catalog").unwrap();
        assert_eq!(
            sync_downloaded_songs_in(&dir.0, &PersonaTone::PureTool)
                .unwrap()
                .failed,
            1
        );
        assert_eq!(
            fs::read(dir.0.join("songs.json")).unwrap(),
            b"invalid catalog"
        );
        fs::remove_file(dir.0.join("songs.json")).unwrap();
        fs::write(dir.0.join("musicdl_downloads/tiny.wav"), [0; 12]).unwrap();
        assert_eq!(
            sync_downloaded_songs_in(&dir.0, &PersonaTone::PureTool)
                .unwrap()
                .failed,
            1
        );
        assert_eq!(
            fs::read_dir(&dir.0)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().starts_with("musicdl_")
                    && e.path().is_file())
                .count(),
            1
        );
    }
    #[cfg(windows)]
    #[test]
    fn songs_musicdl_sync_skips_reparse_directories_outside_root() {
        let dir = Temp::new();
        let outside = Temp::new();
        outside.file("escape.mp3", 6);
        fs::create_dir_all(dir.0.join("musicdl_downloads")).unwrap();
        // Directory junctions need no elevation and exercise the Windows reparse boundary.
        let link = dir.0.join("musicdl_downloads/link");
        let output = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link.to_string_lossy().replace('/', "\\"))
            .arg(outside.0.to_string_lossy().replace('/', "\\"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(validated_musicdl_audio(&dir.0.join("musicdl_downloads"), &link.join("escape.mp3")).is_none());
        let result = sync_downloaded_songs_in(&dir.0, &PersonaTone::PureTool).unwrap();
        let id = format!("musicdl_{}", "b".repeat(64));
        assert!(delete_cached_musicdl_song_in(&id, &PersonaTone::PureTool, &link)
            .unwrap_err().contains("含有链接"));
        fs::remove_dir(&link).unwrap();
        assert_eq!((result.imported, result.failed), (0, 0));
        assert_eq!(
            fs::read(outside.0.join("escape.mp3")).unwrap(),
            vec![6; 512]
        );
    }
}
