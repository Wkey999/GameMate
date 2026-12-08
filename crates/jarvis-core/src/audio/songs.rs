//! Hot-loadable local song library (`songs.json` + local audio files).
//!
//! Search priority:
//! 1. `GAMEMATE_SONGS_DIR` env (dev/custom library override)
//! 2. `%LOCALAPPDATA%\GameMate\songs`, `%LOCALAPPDATA%\GameJarvis\songs`
//! 3. `<exe_dir>\songs`, `<exe_dir>\resources\songs`
//!
//! Beyond explicit requests this supports three easter-egg layers: generic
//! song rotation, hidden trigger phrases (game filter + cooldown), and a
//! passive death-count song (e.g. Elden Ring running music).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::audio::masters::persona_to_master_key;
use crate::protocol::{LocalSongLibraryInfo, LocalSongSummary, LocalSongUpsertRequest, PersonaTone};
mod musicdl;
pub use musicdl::{delete_cached_musicdl_song, inspect_musicdl_cache, musicdl_download_dir_in, sync_downloaded_songs_in};
pub(crate) use musicdl::{
    MusicdlStaging, import_fetched_song_with_lyric_in, validated_musicdl_audio,
};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SongCatalog {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub songs: Vec<SongEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SongEntry {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub default_file: String,
    #[serde(default)]
    pub persona_files: HashMap<String, String>,
    #[serde(default)]
    pub intro_line: String,
    #[serde(default)]
    pub easter_egg_triggers: Vec<String>,
    #[serde(default)]
    pub game_filter: Vec<String>,
    #[serde(default)]
    pub cooldown_secs: u64,
    #[serde(default)]
    pub passive_death_trigger_at: Option<u32>,
    #[serde(default)]
    pub passive_intro_line: String,
}

#[derive(Debug, Clone)]
pub struct ResolvedLocalSong {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub path: PathBuf,
    pub is_wav: bool,
    pub intro_line: String,
}

#[derive(Debug, Clone)]
pub struct ResolvedStoryEasterEgg {
    pub id: String,
    pub title: String,
    pub script: String,
    pub bgm_path: Option<PathBuf>,
    pub bgm_volume: u16,
}

const DEFAULT_EASTER_EGG_COOLDOWN_SECS: u64 = 240;
const MAX_EASTER_EGG_QUERY_CHARS: usize = 24;

static GENERIC_SONG_CURSOR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn easter_egg_cooldowns() -> &'static Mutex<HashMap<String, Instant>> {
    static COOLDOWNS: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    COOLDOWNS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn candidate_song_dirs() -> Vec<PathBuf> {
    let mut dirs_list = Vec::new();
    if let Some(custom) = std::env::var_os("GAMEMATE_SONGS_DIR") {
        if !custom.is_empty() {
            dirs_list.push(PathBuf::from(custom));
        }
    }
    if let Some(local_data) = dirs::data_local_dir() {
        dirs_list.push(local_data.join("GameMate").join("songs"));
        dirs_list.push(local_data.join("GameJarvis").join("songs"));
    }
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(parent) = exe_path.parent() {
            dirs_list.push(parent.join("songs"));
            dirs_list.push(parent.join("resources").join("songs"));
        }
    }
    dirs_list
}

fn read_song_catalog_in_dir(dir: &Path) -> Option<SongCatalog> {
    read_song_catalog_status(dir).ok().flatten()
}

fn read_song_catalog_status(dir: &Path) -> Result<Option<SongCatalog>, String> {
    let path = dir.join("songs.json");
    match fs::read_to_string(&path) {
        Ok(raw) => serde_json::from_str(&raw).map(Some)
            .map_err(|e| format!("{}：songs.json 解析失败：{e}", dir.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}：songs.json 无法读取：{e}", dir.display())),
    }
}

pub fn default_user_song_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|d| d.join("GameMate").join("songs"))
}

const LOCAL_AUDIO_EXTENSIONS: [&str; 4] = ["mp3", "wav", "flac", "ogg"];
const MAX_SONG_AUDIO_BYTES: u64 = 50 * 1024 * 1024;
static SONG_CATALOG_WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Writes always target the custom/user library, never bundled resources.
pub fn writable_song_dir() -> Result<PathBuf, String> {
    let custom = std::env::var_os("GAMEMATE_SONGS_DIR").filter(|s| !s.is_empty());
    writable_song_dir_from(custom.map(PathBuf::from), default_user_song_dir())
}

/// Resolve the configured destination for display only; does not create or probe files.
pub fn writable_song_dir_path() -> Option<PathBuf> {
    std::env::var_os("GAMEMATE_SONGS_DIR").filter(|s| !s.is_empty()).map(PathBuf::from)
        .or_else(default_user_song_dir)
}

fn writable_song_dir_from(custom: Option<PathBuf>, user: Option<PathBuf>) -> Result<PathBuf, String> {
    let dir = custom.or(user)
        .ok_or("无法定位可写的本地歌单目录")?;
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建歌单目录：{e}"))?;
    static PROBE_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let probe = dir.join(format!(".gamemate-write-{}-{}.tmp", std::process::id(),
        PROBE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let file = fs::OpenOptions::new().write(true).create_new(true).open(&probe)
        .map_err(|e| format!("歌单目录不可写：{e}"))?;
    drop(file);
    fs::remove_file(&probe).map_err(|e| format!("无法清理歌单写入探测文件：{e}"))?;
    Ok(dir)
}

fn validate_song_id(id: &str) -> Result<(), String> {
    if id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') {
        return Err("曲目标识只能包含英文字母、数字、下划线和连字符".into());
    }
    Ok(())
}

fn safe_audio_file_name(name: &str) -> Result<&str, String> {
    let stem = name.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    if name.is_empty() || name.starts_with(['.', ' ']) || name.ends_with(['.', ' '])
        || name.contains("..") || reserved
        || !name.chars().all(|c| c.is_alphanumeric() || "_- .()（）".contains(c)) {
        return Err("音频文件名不安全，不能包含路径、盘符、控制字符或 ..".into());
    }
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or_default();
    if !LOCAL_AUDIO_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
        return Err("仅支持 MP3 / WAV / FLAC / OGG 音频文件".into());
    }
    Ok(name)
}

pub fn import_local_song_audio_file(src_path: &Path) -> Result<String, String> {
    import_local_song_audio_file_to(src_path, &writable_song_dir()?)
}

pub fn import_local_song_audio_file_to(src_path: &Path, dst_dir: &Path) -> Result<String, String> {
    use std::io::{Read, Write};
    if src_path.components().any(|part| part == std::path::Component::ParentDir) {
        return Err("源音频路径不能包含 ..".into());
    }
    let name = src_path.file_name().and_then(|n| n.to_str()).ok_or("音频文件名无效")?;
    safe_audio_file_name(name)?;
    let metadata = fs::symlink_metadata(src_path).map_err(|e| format!("无法读取源音频：{e}"))?;
    if !metadata.is_file() || metadata.len() <= 256 || metadata.len() > MAX_SONG_AUDIO_BYTES {
        return Err("音频必须是大于 256 字节且不超过 50 MB 的普通文件".into());
    }
    let source = fs::File::open(src_path).map_err(|e| e.to_string())?;
    fs::create_dir_all(dst_dir).map_err(|e| e.to_string())?;
    let stem = src_path.file_stem().and_then(|s| s.to_str()).ok_or("音频文件名无效")?;
    let ext = src_path.extension().and_then(|s| s.to_str()).ok_or("音频扩展名无效")?;
    // Never overwrite existing audio (including a source already in this directory).
    for suffix in 0..10_000 {
        let candidate = if suffix == 0 { name.to_string() } else { format!("{stem}_{suffix}.{ext}") };
        let target = dst_dir.join(&candidate);
        let mut output = match fs::OpenOptions::new().write(true).create_new(true).open(&target) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.to_string()),
        };
        let result = (|| {
            let copied = std::io::copy(&mut source.take(MAX_SONG_AUDIO_BYTES + 1), &mut output)
                .map_err(|e| e.to_string())?;
            if copied <= 256 || copied > MAX_SONG_AUDIO_BYTES {
                return Err("导入时音频大小发生变化，大小必须大于 256 字节且不超过 50 MB".into());
            }
            output.flush().map_err(|e| e.to_string())?;
            output.sync_all().map_err(|e| e.to_string())
        })();
        drop(output);
        if let Err(error) = result {
            let _ = fs::remove_file(target);
            return Err(error);
        }
        return Ok(candidate);
    }
    Err("同名音频过多，请重命名后重试".into())
}

fn read_song_catalog_for_write(dir: &Path) -> Result<SongCatalog, String> {
    match fs::read_to_string(dir.join("songs.json")) {
        Ok(raw) => serde_json::from_str(&raw).map_err(|e| format!("songs.json 解析失败，未覆盖原文件：{e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(SongCatalog { schema_version: 1, songs: vec![] }),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(windows)]
fn replace_catalog_file(temp: &Path, target: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    let from: Vec<u16> = temp.as_os_str().encode_wide().chain([0]).collect();
    let to: Vec<u16> = target.as_os_str().encode_wide().chain([0]).collect();
    // Same-volume atomic replacement. Never remove the original before renaming.
    // MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0x1 | 0x8) } == 0 {
        Err(std::io::Error::last_os_error())
    } else { Ok(()) }
}

#[cfg(not(windows))]
fn replace_catalog_file(temp: &Path, target: &Path) -> std::io::Result<()> {
    fs::rename(temp, target)
}

fn write_song_catalog_atomic(dir: &Path, catalog: &SongCatalog) -> Result<(), String> {
    use std::io::Write;
    let bytes = serde_json::to_vec_pretty(catalog).map_err(|e| e.to_string())?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let temp = dir.join("songs.json.tmp");
    let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&temp)
        .map_err(|e| format!("无法创建歌单临时文件（请检查是否有未完成的写入）：{e}"))?;
    let result = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = result.and_then(|()| replace_catalog_file(&temp, &dir.join("songs.json")));
    if result.is_err() { let _ = fs::remove_file(&temp); }
    result.map_err(|e| format!("保存歌单失败，原文件已保留：{e}"))
}

pub fn upsert_local_song_entry(req: LocalSongUpsertRequest, tone: &PersonaTone) -> Result<LocalSongLibraryInfo, String> {
    upsert_local_song_entry_in_dir(req, tone, &writable_song_dir()?)
}

pub fn upsert_local_song_entry_in_dir(req: LocalSongUpsertRequest, tone: &PersonaTone, dir: &Path) -> Result<LocalSongLibraryInfo, String> {
    let id = req.id.trim();
    validate_song_id(id)?;
    if !req.default_file.is_empty() { safe_audio_file_name(&req.default_file)?; }
    if req.title.trim().is_empty() { return Err("曲目标题不能为空".into()); }
    let _guard = SONG_CATALOG_WRITE_LOCK.lock().map_err(|e| e.to_string())?;
    let mut catalog = read_song_catalog_for_write(dir)?;
    let existing = catalog.songs.iter().position(|song| song.id == id);
    let persona_files = existing.map(|idx| catalog.songs[idx].persona_files.clone()).unwrap_or_default();
    let entry = SongEntry {
        id: id.to_string(), title: req.title.trim().to_string(), aliases: req.aliases,
        default_file: req.default_file, persona_files, intro_line: req.intro_line,
        easter_egg_triggers: req.easter_egg_triggers, game_filter: req.game_filter,
        cooldown_secs: req.cooldown_secs,
        passive_death_trigger_at: req.passive_death_trigger_at.filter(|count| *count > 0),
        passive_intro_line: req.passive_intro_line,
    };
    if let Some(idx) = existing { catalog.songs[idx] = entry; } else { catalog.songs.push(entry); }
    write_song_catalog_atomic(dir, &catalog)?;
    Ok(inspect_local_song_library_in_dirs(&[dir.to_path_buf()], Some(dir), tone))
}

pub fn delete_local_song_entry(song_id: &str, tone: &PersonaTone) -> Result<LocalSongLibraryInfo, String> {
    delete_local_song_entry_in_dir(song_id, tone, &writable_song_dir()?)
}

pub fn delete_local_song_entry_in_dir(song_id: &str, tone: &PersonaTone, dir: &Path) -> Result<LocalSongLibraryInfo, String> {
    validate_song_id(song_id)?;
    let _guard = SONG_CATALOG_WRITE_LOCK.lock().map_err(|e| e.to_string())?;
    let mut catalog = read_song_catalog_for_write(dir)?;
    if !catalog.songs.iter().any(|song| song.id == song_id) { return Err("未找到该曲目，请刷新歌单".into()); }
    catalog.songs.retain(|song| song.id != song_id);
    write_song_catalog_atomic(dir, &catalog)?;
    Ok(inspect_local_song_library_in_dirs(&[dir.to_path_buf()], Some(dir), tone))
}

// Bare audio libraries are inspectable and previewable even without a catalog.
fn library_entries(dir: &Path) -> Option<Vec<SongEntry>> {
    if let Some(catalog) = read_song_catalog_in_dir(dir) {
        return Some(catalog.songs);
    }
    filename_entries(dir)
}

fn filename_entries(dir: &Path) -> Option<Vec<SongEntry>> {
    let mut paths: Vec<_> = fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).collect();
    paths.sort();
    let songs: Vec<_> = paths.into_iter().filter_map(|path| {
        let file = path.file_name()?.to_str()?;
        let ext = path.extension()?.to_str()?;
        if !LOCAL_AUDIO_EXTENSIONS.iter().any(|e| ext.eq_ignore_ascii_case(e))
            || resolve_audio_candidate(dir, file).is_none() {
            return None;
        }
        let id = path.file_stem()?.to_str()?.to_string();
        Some(SongEntry { title: id.clone(), id, default_file: file.to_string(), ..Default::default() })
    }).collect();
    (!songs.is_empty()).then_some(songs)
}

pub fn inspect_local_song_library(tone: &PersonaTone) -> LocalSongLibraryInfo {
    inspect_local_song_library_in_dirs(&candidate_song_dirs(), default_user_song_dir().as_deref(), tone)
}

pub(crate) fn inspect_local_song_library_in_dirs(
    dirs: &[PathBuf], default_dir: Option<&Path>, tone: &PersonaTone,
) -> LocalSongLibraryInfo {
    let mut active = None;
    let mut info = LocalSongLibraryInfo {
        active_dir: None,
        default_dir: default_dir.map(|d| d.to_string_lossy().into_owned()),
        catalog_exists: false,
        catalog_error: None,
        fallback_filename_mode: true,
        songs: Vec::new(),
    };
    // Keep the first broken higher-priority catalog visible even if a later library works.
    for dir in dirs {
        let (entries, filename_mode) = match read_song_catalog_status(dir) {
            Ok(Some(catalog)) => (Some(catalog.songs), false),
            Ok(None) => (filename_entries(dir), true),
            Err(error) => {
                if info.catalog_error.is_none() {
                    info.catalog_error = Some(error);
                    info.active_dir = Some(dir.to_string_lossy().into_owned());
                    info.catalog_exists = true;
                }
                (filename_entries(dir), true)
            }
        };
        if let Some(entries) = entries {
            active = Some((dir, entries, filename_mode));
            break;
        }
    }
    if let Some((dir, entries, filename_mode)) = active {
        info.active_dir = Some(dir.to_string_lossy().into_owned());
        info.catalog_exists = dir.join("songs.json").exists();
        info.fallback_filename_mode = filename_mode || info.catalog_error.is_some();
        info.songs = entries.into_iter().map(|entry| {
            let audio = resolve_entry_audio_in_dir(dir, &entry, tone);
            let expected = entry.persona_files.get(tone.as_id())
                .filter(|name| !name.trim().is_empty())
                .cloned().unwrap_or_else(|| if entry.default_file.trim().is_empty() {
                    format!("{}.mp3", entry.id)
                } else { entry.default_file.clone() });
            LocalSongSummary {
                id: entry.id, title: entry.title, aliases: entry.aliases,
                easter_egg_triggers: entry.easter_egg_triggers, game_filter: entry.game_filter,
                passive_death_trigger_at: entry.passive_death_trigger_at,
                audio_ready: audio.is_some(),
                file_size_bytes: audio.as_ref().and_then(|(path, _)| fs::metadata(path).ok()).map(|meta| meta.len()),
                resolved_file_name: audio.and_then(|(p, _)| p.file_name().map(|f| f.to_string_lossy().into_owned())),
                expected_file_name: Path::new(&expected).file_name().map(|f| f.to_string_lossy().into_owned()),
                default_file: entry.default_file,
                intro_line: entry.intro_line,
                cooldown_secs: entry.cooldown_secs,
                passive_intro_line: entry.passive_intro_line,
            }
        }).collect();
    } else {
        info.catalog_exists |= default_dir.is_some_and(|d| d.join("songs.json").exists());
    }
    info
}

pub fn resolve_local_song_by_id(song_id: &str, tone: &PersonaTone) -> Option<ResolvedLocalSong> {
    resolve_local_song_by_id_in_dirs(&candidate_song_dirs(), song_id, tone)
}

pub(crate) fn resolve_local_song_by_id_in_dirs(
    dirs: &[PathBuf], song_id: &str, tone: &PersonaTone,
) -> Option<ResolvedLocalSong> {
    let id = song_id.trim();
    if id.is_empty() { return None; }
    for dir in dirs {
        for entry in library_entries(dir).unwrap_or_default() {
            if entry.id.trim().eq_ignore_ascii_case(id) {
                if let Some((path, wav)) = resolve_entry_audio_in_dir(dir, &entry, tone) {
                    return Some(to_resolved_song(&entry, path, wav, false));
                }
            }
        }
    }
    None
}

pub(crate) fn adjacent_local_song(
    dirs: Option<&[PathBuf]>, current_id: &str, backwards: bool, tone: &PersonaTone,
) -> Option<ResolvedLocalSong> {
    let tracks = local_playlist_tracks(dirs, tone);
    let index = tracks.iter().position(|track| track.id == current_id)?;
    let len = tracks.len();
    let next = if backwards { (index + len - 1) % len } else { (index + 1) % len };
    tracks.into_iter().nth(next)
}

/// Built-in or game-scoped easter egg tracks must never enter daily playlist rotation.
pub(crate) fn is_easter_egg_song(entry: &SongEntry) -> bool {
    entry.id == "365_miles"
        || entry.id == "rain_love"
        || !entry.game_filter.is_empty()
        || entry.passive_death_trigger_at.is_some()
        || (!entry.id.starts_with("musicdl_") && !entry.easter_egg_triggers.is_empty())
}

/// Ordered, deduplicated daily-rotation tracks that have playable audio (excluding easter eggs).
pub(crate) fn local_playlist_tracks(
    dirs: Option<&[PathBuf]>, tone: &PersonaTone,
) -> Vec<ResolvedLocalSong> {
    let native_dirs;
    let dirs = match dirs {
        Some(dirs) => dirs,
        None => {
            native_dirs = candidate_song_dirs();
            &native_dirs
        }
    };
    let mut seen = std::collections::HashSet::new();
    let mut tracks = Vec::new();
    for dir in dirs {
        for entry in library_entries(dir).unwrap_or_default() {
            if is_easter_egg_song(&entry) { continue; }
            if let Some((path, wav)) = resolve_entry_audio_in_dir(dir, &entry, tone) {
                if seen.insert(entry.id.to_lowercase()) {
                    tracks.push(to_resolved_song(&entry, path, wav, false));
                }
            }
        }
    }
    tracks
}

/// Auto-continue after a natural end: never replays a one-track library.
pub(crate) fn auto_next_local_song(
    dirs: Option<&[PathBuf]>, current_id: &str, tone: &PersonaTone,
) -> Option<ResolvedLocalSong> {
    let tracks = local_playlist_tracks(dirs, tone);
    if tracks.len() < 2 { return None; }
    let index = tracks.iter().position(|track| track.id == current_id)?;
    let next = (index + 1) % tracks.len();
    tracks.into_iter().nth(next)
}

/// Start an idle local playlist from its first playable track.
pub(crate) fn first_local_song(dirs: Option<&[PathBuf]>, tone: &PersonaTone) -> Option<ResolvedLocalSong> {
    local_playlist_tracks(dirs, tone).into_iter().next()
}

pub fn ensure_default_song_dir_and_template() -> Result<(PathBuf, bool), String> {
    let dir = default_user_song_dir().ok_or("无法定位本地歌单目录")?;
    ensure_song_dir_and_template_in(&dir)
}

pub(crate) fn ensure_song_dir_and_template_in(dir: &Path) -> Result<(PathBuf, bool), String> {
    use std::io::Write;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // create_new is atomic: never truncate an existing catalog, including concurrent creation.
    let mut file = match fs::OpenOptions::new().write(true).create_new(true).open(dir.join("songs.json")) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok((dir.to_path_buf(), false)),
        Err(e) => return Err(e.to_string()),
    };
    let template = serde_json::json!({"schema_version": 1, "songs": [
        {"id":"365_miles", "title":"三百六十五里路（示例，请放入音频）", "aliases":["365里路"],
         "default_file":"365_miles.mp3", "persona_files":{}, "intro_line":"跑图配乐走起！",
         "easter_egg_triggers":["交界地保平安"], "game_filter":["elden_ring"], "cooldown_secs":240,
         "passive_death_trigger_at":3, "passive_intro_line":"回赐福了，配乐走起！"},
        {"id":"rain_love", "title":"雨爱（故事背景音示例，请放入音频）", "aliases":["雨爱"],
         "default_file":"rain_love.mp3", "persona_files":{}, "intro_line":"",
         "easter_egg_triggers":[], "game_filter":[], "cooldown_secs":240,
         "passive_death_trigger_at":null, "passive_intro_line":""}
    ]});
    file.write_all(serde_json::to_string_pretty(&template).map_err(|e| e.to_string())?.as_bytes())
        .map_err(|e| e.to_string())?;
    Ok((dir.to_path_buf(), true))
}

fn has_song_negation(query: &str) -> bool {
    let compact = normalize_compact_lower(query);
    [
        "放不了",
        "播不了",
        "不能放",
        "不能播",
        "没法放",
        "放不出来",
        "不放",
        "别放",
        "不要放",
        "停放",
    ]
    .iter()
    .any(|neg| compact.contains(neg))
}

pub fn has_song_intent(query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() || has_song_negation(trimmed) {
        return false;
    }
    [
        "唱", "来首", "来一首", "来个", "来一个", "放首", "放一首", "放一下",
        "放个", "放一个", "放这首", "放那首", "播放", "点歌", "唱歌", "听歌",
        "听首", "听一首", "听一下",
    ]
    .iter()
    .any(|kw| trimmed.contains(kw))
}

fn is_generic_song_request(query: &str) -> bool {
    let norm = query.trim().to_ascii_lowercase();
    ["唱首歌", "来首歌", "唱一首", "放首歌", "唱首", "听首歌", "放一首歌", "来一首歌", "听一首歌", "放点歌"]
        .iter()
        .any(|kw| norm.contains(kw))
}

fn resolve_audio_candidate(dir: &Path, rel: &str) -> Option<(PathBuf, bool)> {
    let trimmed = rel.trim();
    safe_audio_file_name(trimmed).ok()?;
    let path = dir.join(trimmed);
    if !path.is_file() {
        return None;
    }
    let len = fs::metadata(&path).ok()?.len();
    if len <= 256 {
        return None;
    }
    let is_wav = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("wav"));
    Some((path, is_wav))
}

fn resolve_entry_audio_in_dir(
    dir: &Path,
    entry: &SongEntry,
    tone: &PersonaTone,
) -> Option<(PathBuf, bool)> {
    let pid = tone.as_id();
    let master_key = persona_to_master_key(tone);

    let mut candidates = Vec::new();
    if let Some(bound) = entry.persona_files.get(pid) {
        candidates.push(bound.clone());
    }
    let id = entry.id.trim();
    if !id.is_empty() {
        candidates.extend(LOCAL_AUDIO_EXTENSIONS.map(|ext| format!("{master_key}_{id}.{ext}")));
    }
    if !entry.default_file.trim().is_empty() {
        candidates.push(entry.default_file.clone());
    }
    if !id.is_empty() {
        candidates.extend(LOCAL_AUDIO_EXTENSIONS.map(|ext| format!("{id}.{ext}")));
    }

    for rel in candidates {
        if let Some(hit) = resolve_audio_candidate(dir, &rel) {
            return Some(hit);
        }
    }
    None
}

fn entry_matches_query(entry: &SongEntry, query_lower: &str) -> bool {
    let title = entry.title.trim().to_ascii_lowercase();
    if !title.is_empty() && query_lower.contains(&title) {
        return true;
    }
    entry
        .aliases
        .iter()
        .map(|a| a.trim().to_ascii_lowercase())
        .any(|a| !a.is_empty() && query_lower.contains(&a))
}

fn game_filter_allows(game_filter: &[String], active_game_id: Option<&str>, require_attached: bool) -> bool {
    if game_filter.is_empty() {
        return true;
    }
    match active_game_id {
        Some(active) => game_filter.iter().any(|g| g.trim().eq_ignore_ascii_case(active.trim())),
        None => !require_attached,
    }
}

fn normalize_compact_lower(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '，' | '。' | '！' | '？' | ',' | '.' | '!' | '?'))
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn entry_matches_easter_egg(entry: &SongEntry, query_compact_lower: &str) -> bool {
    entry
        .easter_egg_triggers
        .iter()
        .map(|t| normalize_compact_lower(t))
        .any(|t| !t.is_empty() && query_compact_lower.contains(&t))
}

fn cooldown_ready_and_mark(
    cooldowns: &Mutex<HashMap<String, Instant>>,
    key: &str,
    cooldown_secs: u64,
    now: Instant,
) -> bool {
    let limit = if cooldown_secs == 0 { DEFAULT_EASTER_EGG_COOLDOWN_SECS } else { cooldown_secs };
    let mut map = cooldowns.lock().unwrap();
    if let Some(last) = map.get(key) {
        if now.saturating_duration_since(*last).as_secs() < limit {
            return false;
        }
    }
    map.insert(key.to_string(), now);
    true
}

fn to_resolved_song(entry: &SongEntry, path: PathBuf, is_wav: bool, passive: bool) -> ResolvedLocalSong {
    let intro_line = if passive && !entry.passive_intro_line.trim().is_empty() {
        entry.passive_intro_line.clone()
    } else {
        entry.intro_line.clone()
    };
    ResolvedLocalSong {
        id: entry.id.clone(),
        title: entry.title.clone(),
        artist: entry.aliases.iter().filter_map(|alias| alias.split_once(" - "))
            .find(|(title, _)| *title == entry.title)
            .map_or_else(String::new, |(_, artist)| artist.to_owned()),
        path,
        is_wav,
        intro_line,
    }
}

/// Directory-level matching for song requests and easter-egg triggers.
///
/// With song intent: explicit title/alias match wins (unrestricted by game
/// filter), then a generic request rotates through the playable tracks of the
/// first directory that has any. Without song intent: short queries may hit a
/// hidden easter-egg trigger, gated by game filter and per-entry cooldown
/// (cooldown is never consumed when the audio file is missing).
pub(crate) fn match_song_in_dirs(
    dirs: &[PathBuf],
    query: &str,
    tone: &PersonaTone,
    active_game_id: Option<&str>,
    cursor: &std::sync::atomic::AtomicUsize,
    cooldowns: &Mutex<HashMap<String, Instant>>,
    now: Instant,
) -> Option<ResolvedLocalSong> {
    let intent = has_song_intent(query);
    let colloquial_explicit = !intent
        && !has_song_negation(query)
        && query.trim().chars().count() <= MAX_EASTER_EGG_QUERY_CHARS
        && ["放", "播", "听"].iter().any(|v| query.contains(v));
    if intent || colloquial_explicit {
        let query_lower = query.trim().to_ascii_lowercase();
        for dir in dirs {
            if !dir.is_dir() {
                continue;
            }
            let Some(catalog) = read_song_catalog_in_dir(dir) else {
                continue;
            };
            for entry in &catalog.songs {
                if entry_matches_query(entry, &query_lower) {
                    if let Some((path, is_wav)) = resolve_entry_audio_in_dir(dir, entry, tone) {
                        return Some(to_resolved_song(entry, path, is_wav, false));
                    }
                }
            }
            // Only an explicit song-intent generic request rotates the catalog;
            // a bare colloquial verb must not trigger rotation on its own.
            if intent && is_generic_song_request(&query_lower) {
                let mut playable: Vec<(&SongEntry, PathBuf, bool)> = catalog
                    .songs
                    .iter()
                    .filter_map(|entry| {
                        resolve_entry_audio_in_dir(dir, entry, tone)
                            .map(|(path, is_wav)| (entry, path, is_wav))
                    })
                    .collect();
                if !playable.is_empty() {
                    let idx = cursor.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % playable.len();
                    let (entry, path, is_wav) = playable.swap_remove(idx);
                    return Some(to_resolved_song(entry, path, is_wav, false));
                }
            }
        }
        if intent {
            return None;
        }
        // Colloquial miss (no song intent) falls through to easter-egg matching.
    }

    if query.trim().chars().count() > MAX_EASTER_EGG_QUERY_CHARS {
        return None;
    }
    let compact = normalize_compact_lower(query);
    if compact.is_empty() {
        return None;
    }
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        let Some(catalog) = read_song_catalog_in_dir(dir) else {
            continue;
        };
        for entry in &catalog.songs {
            if entry.easter_egg_triggers.is_empty() {
                continue;
            }
            if !game_filter_allows(&entry.game_filter, active_game_id, false) {
                continue;
            }
            if !entry_matches_easter_egg(entry, &compact) {
                continue;
            }
            let Some((path, is_wav)) = resolve_entry_audio_in_dir(dir, entry, tone) else {
                continue;
            };
            if !cooldown_ready_and_mark(cooldowns, &entry.id, entry.cooldown_secs, now) {
                continue;
            }
            return Some(to_resolved_song(entry, path, is_wav, false));
        }
    }
    None
}

/// Directory-level passive death song: fires exactly at the configured death
/// count when the attached game matches the entry's filter.
pub(crate) fn match_passive_death_song_in_dirs(
    dirs: &[PathBuf],
    death_count: u32,
    tone: &PersonaTone,
    active_game_id: Option<&str>,
) -> Option<ResolvedLocalSong> {
    if death_count == 0 {
        return None;
    }
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        let Some(catalog) = read_song_catalog_in_dir(dir) else {
            continue;
        };
        for entry in &catalog.songs {
            if entry.passive_death_trigger_at != Some(death_count) {
                continue;
            }
            if !game_filter_allows(&entry.game_filter, active_game_id, true) {
                continue;
            }
            let Some((path, is_wav)) = resolve_entry_audio_in_dir(dir, entry, tone) else {
                continue;
            };
            return Some(to_resolved_song(entry, path, is_wav, true));
        }
    }
    None
}

/// Match a voice/text song request against `songs.json` and resolve an existing
/// local `.mp3`/`.wav`, honoring the attached game for easter-egg entries.
pub fn match_song_request_for_game(
    query: &str,
    tone: &PersonaTone,
    active_game_id: Option<&str>,
) -> Option<ResolvedLocalSong> {
    match_song_in_dirs(
        &candidate_song_dirs(),
        query,
        tone,
        active_game_id,
        &GENERIC_SONG_CURSOR,
        easter_egg_cooldowns(),
        Instant::now(),
    )
}

pub(crate) fn match_song_with_artist(
    query: &str, artist: &str, tone: &PersonaTone,
) -> Option<(ResolvedLocalSong, String)> {
    match_song_with_artist_in_dirs(&candidate_song_dirs(), query, artist, tone)
}

pub(crate) fn match_song_with_artist_in_dirs(
    dirs: &[PathBuf], query: &str, artist: &str, tone: &PersonaTone,
) -> Option<(ResolvedLocalSong, String)> {
    let query = normalize_compact_lower(query);
    let requested_artist = normalize_compact_lower(artist);
    if query.is_empty() || requested_artist.is_empty() { return None; }
    for dir in dirs {
        let Some(catalog) = read_song_catalog_in_dir(dir) else { continue };
        for entry in catalog.songs {
            let title = normalize_compact_lower(&entry.title);
            let title_matches = title == query || ["(", "（", "[", "【", "-", "—"].iter()
                .any(|sep| title.strip_prefix(&query).is_some_and(|tail| tail.starts_with(sep)))
                || entry.aliases.iter().any(|alias| normalize_compact_lower(alias) == query);
            if !title_matches { continue; }

            // Imported tracks include an actual "title - performer" alias. Prefer that credit
            // over a search alias which may contain the requested, rather than actual, artist.
            let credit = entry.aliases.iter().filter_map(|alias| alias.split_once(" - "))
                .find(|(name, _)| normalize_compact_lower(name) == title)
                .map(|(_, performer)| performer);
            let matches = match credit {
                Some(performer) => normalize_compact_lower(performer).contains(&requested_artist),
                None => std::iter::once(&entry.title).chain(entry.aliases.iter())
                    .any(|value| normalize_compact_lower(value).contains(&requested_artist)),
            };
            if matches {
                if let Some((path, is_wav)) = resolve_entry_audio_in_dir(dir, &entry, tone) {
                    return Some((to_resolved_song(&entry, path, is_wav, false), credit.unwrap_or(artist).to_owned()));
                }
            }
        }
    }
    None
}

/// Backward-compatible wrapper without game attachment.
pub fn match_song_request(query: &str, tone: &PersonaTone) -> Option<ResolvedLocalSong> {
    match_song_request_for_game(query, tone, None)
}

/// Passive easter-egg song triggered by reaching an exact death count.
pub fn match_passive_death_song(
    death_count: u32,
    tone: &PersonaTone,
    active_game_id: Option<&str>,
) -> Option<ResolvedLocalSong> {
    match_passive_death_song_in_dirs(&candidate_song_dirs(), death_count, tone, active_game_id)
}

const SHINJUKU_STORY_SCRIPT: &str = "\
真拿你没办法，坐好喽。\n\
「苍」和「赫」互相碰撞，就是能产生假想质量爆发的「虚式·茈」。\n\
但此时空中的「赫」与当时绕场一圈击中宿傩的那次一样，在爆炸之前速度并不算快。魔虚罗只要比「赫」先一步接触到「苍」，完成适应的它就可以轻松地将这个术式消除，成功阻止「苍」和「赫」碰撞。\n\
此时已经十分接近「苍」的魔虚罗脑海中已经开始浮现「任务完成」的想法，没想到五条悟居然凭借「苍」的引力直接出现在他和「苍」之间！\n\
五条悟甚至都不需要选择术式对象，因为魔虚罗对于「苍」的适应让他完全不受引力的影响，这个千年来近乎无解的能力居然在这个时候成为五条悟逆转战局的关键！\n\
魔虚罗将退魔之剑横在面前却依然无法阻挡五条悟充满咒力的重拳，宿傩也终于在此时回到战场并摆出了「穿血」的起式，他想要在他们碰撞之前用手中射出的水流将「赫」提前引爆。\n\
五条悟瞬间出现在宿傩面前，但他的拳头却无法阻止已经射出的「穿血」！\n\
宿傩看着即将命中「赫」的水柱不忘嘲讽自己的对手：「动作太慢。」五条悟却在这个时候再次开始吟唱咒词！\n\
「位相」「黄昏」「智慧之瞳」！急促且简短的咒词瞬间恢复了「苍」的输出，巨大的引力让原本射向「赫」的水流方向直接偏转，并在片刻之后就被全力输出的「苍」直接吸收！战场中也响起了对于宿傩来说有些陌生的咒词：\n\
「九纲」「偏光」「乌与声明」「表里之间」——此时战场中再也没有任何人可以阻止「苍」和「赫」互相靠近了……\n\
「虚式·茈」！\n\
充斥天地的紫色光辉仿佛利剑一般刺入了所有人的双眼，当其中蕴含的可怕力量开始喷涌时，这座城市便在假想质量的爆发中渐渐粉碎，曾经代表着浮世繁华的高楼与街区此刻都无法阻挡来自「最强」的无差别攻击。\n\
原本能适应一切的法阵也在紫色光芒的吞噬下彻底化为齑粉。\n\
当一切归于寂静，他们所处的街区也成为一片废墟，自烟尘中踉踉跄跄走出的是已经失去了左手同时身体各处都破败不堪的宿傩，似乎是来自战场的嘲讽，就连他倚靠的半堵围墙也在此刻直接倒塌。\n\
而作为他对手的五条悟也开始了颇具嘲讽意味的「战斗复盘」：\n\
五条悟：「不指定对象，连我自己都会被卷进去的无限制的「茈」……」「但是……好像受伤的程度不太一样呢。」「看来是不是自己的咒力影响很大啊。」「不过……结果好就行了吧。」「即兴创作的远距离操作「茈」……好像完成得还不错？」「这还是我第一次自爆呢。」\n\
「也就是说……」\n\
「没错，是五条赢了。」";

fn is_shinjuku_story_trigger(query: &str) -> bool {
    if query.trim().chars().count() > 40 {
        return false;
    }
    let compact = normalize_compact_lower(query);
    if compact.is_empty() {
        return false;
    }
    let has_0001_story = compact.contains("故事")
        && [
            "0001秒",
            "0点001秒",
            "零点001秒",
            "零点零零一秒",
            "001秒",
            "0点01秒",
            "零点01秒",
            "零点零一秒",
        ]
        .iter()
        .any(|k| compact.contains(k));

    let has_shinjuku_story = ["新宿决战", "心宿决战", "星宿决战", "信宿决战"]
        .iter()
        .any(|k| compact.contains(k))
        && (compact.contains("故事")
            || (!has_song_intent(query)
                && (["讲", "说", "朗诵", "背"]
                    .iter()
                    .any(|k| compact.contains(k))
                    || (compact.contains("听")
                        && !compact.contains("首")
                        && !compact.contains("歌")
                        && !compact.contains("bgm")))));

    let has_that_story = [
        "讲那个故事",
        "听那个故事",
        "讲讲那个故事",
        "讲一下那个故事",
        "讲一讲那个故事",
        "听一下那个故事",
        "说说那个故事",
        "再讲一遍那个故事",
        "再说一遍那个故事",
        "放那个故事",
        "放一下那个故事",
        "播那个故事",
        "播一下那个故事",
    ]
    .iter()
    .any(|k| compact.contains(k));

    has_0001_story || has_shinjuku_story || has_that_story
}

fn resolve_bgm_in_dirs(dirs: &[PathBuf], song_id: &str, keyword: &str, tone: &PersonaTone) -> Option<PathBuf> {
    for dir in dirs {
        if !dir.is_dir() {
            continue;
        }
        if let Some(catalog) = read_song_catalog_in_dir(dir) {
            for entry in &catalog.songs {
                let matched = entry.id == song_id
                    || entry_matches_query(entry, &keyword.to_ascii_lowercase());
                if matched {
                    if let Some((path, _)) = resolve_entry_audio_in_dir(dir, entry, tone) {
                        return Some(path);
                    }
                }
            }
        }
        for candidate in [
            format!("{song_id}.mp3"),
            format!("{song_id}.wav"),
            format!("{keyword}.mp3"),
            format!("{keyword}.wav"),
        ] {
            if let Some((path, _)) = resolve_audio_candidate(dir, &candidate) {
                return Some(path);
            }
        }
    }
    None
}

pub(crate) fn match_story_easter_egg_in_dirs(
    dirs: &[PathBuf],
    query: &str,
    tone: &PersonaTone,
) -> Option<ResolvedStoryEasterEgg> {
    if !is_shinjuku_story_trigger(query) {
        return None;
    }
    Some(ResolvedStoryEasterEgg {
        id: "shinjuku_showdown".to_string(),
        title: "新宿决战（0.001秒故事暗号）".to_string(),
        script: SHINJUKU_STORY_SCRIPT.to_string(),
        bgm_path: resolve_bgm_in_dirs(dirs, "rain_love", "雨爱", tone),
        bgm_volume: 280,
    })
}

pub fn match_story_easter_egg(query: &str, tone: &PersonaTone) -> Option<ResolvedStoryEasterEgg> {
    match_story_easter_egg_in_dirs(&candidate_song_dirs(), query, tone)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song_upsert_request() -> LocalSongUpsertRequest {
        LocalSongUpsertRequest {
            id: "track".into(), title: "本地曲目".into(), aliases: vec!["别名".into()],
            default_file: "track.mp3".into(), intro_line: "开唱".into(),
            easter_egg_triggers: vec!["隐藏暗号".into()], game_filter: vec!["elden_ring".into()],
            cooldown_secs: 90, passive_death_trigger_at: Some(3), passive_intro_line: "又回赐福了".into(),
        }
    }

    #[test]
    fn writable_song_directory_prefers_custom_then_user_and_checks_access() {
        let dir = temp_song_dir("writable_dir");
        let custom = dir.join("custom");
        let user = dir.join("user");
        assert_eq!(writable_song_dir_from(Some(custom.clone()), Some(user.clone())).unwrap(), custom);
        assert!(!user.exists());
        assert_eq!(writable_song_dir_from(None, Some(user.clone())).unwrap(), user);
        assert_eq!(fs::read_dir(&user).unwrap().count(), 0);
        assert!(writable_song_dir_from(None, None).is_err());
        let invalid = dir.join("file");
        fs::write(&invalid, b"not a directory").unwrap();
        assert!(writable_song_dir_from(Some(invalid), Some(user)).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn legacy_song_summary_defaults_new_edit_fields() {
        let old = r#"{"id":"old","title":"老歌","aliases":[],"easter_egg_triggers":[],"game_filter":[],
            "passive_death_trigger_at":null,"audio_ready":false,"resolved_file_name":null}"#;
        let summary: LocalSongSummary = serde_json::from_str(old).unwrap();
        assert!(summary.default_file.is_empty());
        assert!(summary.intro_line.is_empty());
        assert_eq!(summary.cooldown_secs, 0);
        assert!(summary.passive_intro_line.is_empty());
    }

    #[test]
    fn audio_import_rejects_unsupported_extensions_and_unsafe_paths() {
        let dir = temp_song_dir("unsafe_import");
        for name in ["track.exe", "track.txt"] {
            fs::write(dir.join(name), [0x55; 512]).unwrap();
            assert!(import_local_song_audio_file_to(&dir.join(name), &dir.join("out")).is_err());
        }
        for name in ["../track.mp3", "..\\track.wav", "C:track.mp3", "bad\n.wav", "two..dots.mp3", "CON.mp3", "track.mp3 "] {
            assert!(safe_audio_file_name(name).is_err(), "{name:?}");
            let mut req = song_upsert_request();
            req.default_file = name.into();
            assert!(upsert_local_song_entry_in_dir(req, &PersonaTone::PureTool, &dir).is_err());
        }
        assert!(import_local_song_audio_file_to(&dir.join("../track.mp3"), &dir.join("out")).is_err());
        assert!(resolve_audio_candidate(&dir, "../track.mp3").is_none());
        assert!(!dir.join("songs.json").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn audio_import_checks_sizes_and_preserves_existing_audio() {
        let dir = temp_song_dir("import_sizes");
        let target = dir.join("out");
        let source = dir.join("track.MP3");
        assert!(import_local_song_audio_file_to(&source, &target).is_err());
        assert!(import_local_song_audio_file_to(&dir, &target).is_err());
        for size in [0, 256, MAX_SONG_AUDIO_BYTES + 1] {
            fs::File::create(&source).unwrap().set_len(size).unwrap();
            assert!(import_local_song_audio_file_to(&source, &target).is_err(), "size={size}");
        }
        fs::write(&source, [0x55; 257]).unwrap();
        assert_eq!(import_local_song_audio_file_to(&source, &target).unwrap(), "track.MP3");
        fs::write(&source, [0x66; 512]).unwrap();
        assert_eq!(import_local_song_audio_file_to(&source, &target).unwrap(), "track_1.MP3");
        assert_eq!(fs::read(target.join("track.MP3")).unwrap(), [0x55; 257]);
        assert_eq!(fs::read(target.join("track_1.MP3")).unwrap(), [0x66; 512]);
        let wav = dir.join("中文歌名.WaV");
        fs::write(&wav, [0x77; 512]).unwrap();
        assert_eq!(import_local_song_audio_file_to(&wav, &target).unwrap(), "中文歌名.WaV");
        fs::File::create(&source).unwrap().set_len(MAX_SONG_AUDIO_BYTES).unwrap();
        let boundary = import_local_song_audio_file_to(&source, &target).unwrap();
        assert_eq!(fs::metadata(target.join(boundary)).unwrap().len(), MAX_SONG_AUDIO_BYTES);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn atomic_upsert_replaces_existing_catalog_and_preserves_persona_files() {
        let dir = temp_song_dir("atomic_update");
        let tone = PersonaTone::PureTool;
        let info = upsert_local_song_entry_in_dir(song_upsert_request(), &tone, &dir).unwrap();
        assert_eq!(info.songs.len(), 1);
        let mut catalog = read_song_catalog_for_write(&dir).unwrap();
        catalog.songs[0].persona_files.insert("thanos_bro".into(), "thanos_track.wav".into());
        fs::write(dir.join("songs.json"), serde_json::to_vec(&catalog).unwrap()).unwrap();
        let mut request = song_upsert_request();
        request.title = "更新的标题".into();
        request.cooldown_secs = 42;
        let info = upsert_local_song_entry_in_dir(request.clone(), &tone, &dir).unwrap();
        let saved = read_song_catalog_for_write(&dir).unwrap();
        assert_eq!(saved.schema_version, 1);
        assert_eq!(saved.songs.len(), 1);
        assert_eq!(saved.songs[0].title, request.title);
        assert_eq!(saved.songs[0].persona_files["thanos_bro"], "thanos_track.wav");
        let summary = &info.songs[0];
        assert_eq!(summary.default_file, request.default_file);
        assert_eq!(summary.intro_line, request.intro_line);
        assert_eq!(summary.cooldown_secs, 42);
        assert_eq!(summary.passive_intro_line, request.passive_intro_line);
        assert!(!dir.join("songs.json.tmp").exists());
        request.id = "track_two".into();
        assert_eq!(upsert_local_song_entry_in_dir(request, &tone, &dir).unwrap().songs.len(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn catalog_writes_reject_invalid_ids_corrupt_json_and_existing_temp_files() {
        let dir = temp_song_dir("failed_write");
        let tone = PersonaTone::PureTool;
        for id in ["", " ", "../track", "a/b", "a\\b", "a:b", "a\nb"] {
            let mut req = song_upsert_request();
            req.id = id.into();
            assert!(upsert_local_song_entry_in_dir(req, &tone, &dir).is_err());
            assert!(delete_local_song_entry_in_dir(id, &tone, &dir).is_err());
        }
        let catalog_path = dir.join("songs.json");
        fs::write(&catalog_path, b"{invalid json").unwrap();
        assert!(upsert_local_song_entry_in_dir(song_upsert_request(), &tone, &dir).is_err());
        assert!(delete_local_song_entry_in_dir("track", &tone, &dir).is_err());
        assert_eq!(fs::read(&catalog_path).unwrap(), b"{invalid json");
        fs::remove_file(&catalog_path).unwrap();
        upsert_local_song_entry_in_dir(song_upsert_request(), &tone, &dir).unwrap();
        let original = fs::read(&catalog_path).unwrap();
        fs::write(dir.join("songs.json.tmp"), b"unfinished").unwrap();
        assert!(upsert_local_song_entry_in_dir(song_upsert_request(), &tone, &dir).is_err());
        assert_eq!(fs::read(&catalog_path).unwrap(), original);
        assert_eq!(fs::read(dir.join("songs.json.tmp")).unwrap(), b"unfinished");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn atomic_replace_failure_keeps_original_catalog_and_cleans_own_temp_file() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp_song_dir("locked_replace");
        let tone = PersonaTone::PureTool;
        upsert_local_song_entry_in_dir(song_upsert_request(), &tone, &dir).unwrap();
        let original = fs::read(dir.join("songs.json")).unwrap();
        let locked = fs::OpenOptions::new().read(true).share_mode(0).open(dir.join("songs.json")).unwrap();
        // Directly exercise replacement; the exclusive handle denies replacing the target.
        assert!(write_song_catalog_atomic(&dir, &SongCatalog::default()).is_err());
        drop(locked);
        assert_eq!(fs::read(dir.join("songs.json")).unwrap(), original);
        assert!(!dir.join("songs.json.tmp").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn deleting_entry_preserves_original_audio_and_other_entries() {
        let dir = temp_song_dir("delete_entry");
        let tone = PersonaTone::PureTool;
        let mut request = song_upsert_request();
        upsert_local_song_entry_in_dir(request.clone(), &tone, &dir).unwrap();
        request.id = "other".into();
        upsert_local_song_entry_in_dir(request, &tone, &dir).unwrap();
        write_fake_mp3(&dir, "track.mp3");
        let audio = fs::read(dir.join("track.mp3")).unwrap();
        let info = delete_local_song_entry_in_dir("track", &tone, &dir).unwrap();
        assert_eq!(info.songs.len(), 1);
        assert_eq!(info.songs[0].id, "other");
        assert_eq!(fs::read(dir.join("track.mp3")).unwrap(), audio);
        let catalog = fs::read(dir.join("songs.json")).unwrap();
        assert!(delete_local_song_entry_in_dir("track", &tone, &dir).is_err());
        assert_eq!(fs::read(dir.join("songs.json")).unwrap(), catalog);
        assert!(delete_local_song_entry_in_dir("other", &tone, &dir).unwrap().songs.is_empty());
        assert_eq!(fs::read(dir.join("track.mp3")).unwrap(), audio);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn damaged_catalog_reports_filename_fallback_and_preserves_original() {
        let dir = temp_song_dir("damaged_status");
        let tone = PersonaTone::PureTool;
        // Invalid JSON and unreadable UTF-8 both preserve the user's bytes.
        for original in [b"{broken".as_slice(), &[0xff, 0xfe]] {
            fs::write(dir.join("songs.json"), original).unwrap();
            let empty = inspect_local_song_library_in_dirs(&[dir.clone()], Some(&dir), &tone);
            assert!(empty.catalog_exists);
            assert!(empty.fallback_filename_mode);
            let error = empty.catalog_error.unwrap();
            assert!(error.contains(dir.to_str().unwrap()));
            assert!(error.contains("songs.json"));
            assert!(empty.songs.is_empty());
            write_fake_mp3(&dir, "track.mp3");
            let info = inspect_local_song_library_in_dirs(&[dir.clone()], Some(&dir), &tone);
            assert!(info.catalog_error.is_some());
            assert!(info.fallback_filename_mode);
            assert_eq!(info.songs[0].title, "track");
            assert!(info.songs[0].audio_ready);
            assert!(!ensure_song_dir_and_template_in(&dir).unwrap().1);
            assert!(upsert_local_song_entry_in_dir(song_upsert_request(), &tone, &dir).is_err());
            assert!(delete_local_song_entry_in_dir("track", &tone, &dir).is_err());
            assert_eq!(fs::read(dir.join("songs.json")).unwrap(), original);
            fs::remove_file(dir.join("track.mp3")).unwrap();
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn earlier_broken_catalog_remains_visible_when_later_library_loads() {
        let first = temp_song_dir("broken_priority");
        let second = temp_song_dir("working_priority");
        fs::write(first.join("songs.json"), "{").unwrap();
        ensure_song_dir_and_template_in(&second).unwrap();
        let info = inspect_local_song_library_in_dirs(
            &[first.clone(), second.clone()], Some(&second), &PersonaTone::PureTool,
        );
        assert!(info.catalog_error.unwrap().contains(first.to_str().unwrap()));
        assert!(info.fallback_filename_mode);
        assert_eq!(info.active_dir, Some(second.to_string_lossy().into_owned()));
        assert_eq!(info.songs.len(), 2);
        fs::remove_dir_all(first).unwrap();
        fs::remove_dir_all(second).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn locked_catalog_reports_read_failure_without_overwriting() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp_song_dir("locked_status");
        let original = b"{\"songs\":[]}";
        fs::write(dir.join("songs.json"), original).unwrap();
        let locked = fs::OpenOptions::new().read(true).share_mode(0).open(dir.join("songs.json")).unwrap();
        let info = inspect_local_song_library_in_dirs(&[dir.clone()], Some(&dir), &PersonaTone::PureTool);
        assert!(info.catalog_error.unwrap().contains("无法读取"));
        assert!(info.fallback_filename_mode);
        assert!(info.catalog_exists);
        assert!(!ensure_song_dir_and_template_in(&dir).unwrap().1);
        drop(locked);
        assert_eq!(fs::read(dir.join("songs.json")).unwrap(), original);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn studio_template_is_visible_and_never_overwrites_existing_catalog() {
        let dir = temp_song_dir("studio_template");
        assert!(ensure_song_dir_and_template_in(&dir).unwrap().1);
        let raw = fs::read(dir.join("songs.json")).unwrap();
        let info = inspect_local_song_library_in_dirs(&[dir.clone()], Some(&dir), &PersonaTone::ThanosBro);
        assert_eq!(info.active_dir, info.default_dir);
        assert!(info.catalog_exists);
        assert!(info.catalog_error.is_none());
        assert!(!info.fallback_filename_mode);
        assert_eq!(info.songs.len(), 2);
        assert!(info.songs.iter().all(|s| !s.audio_ready && s.resolved_file_name.is_none()));
        assert_eq!(info.songs[0].expected_file_name.as_deref(), Some("365_miles.mp3"));
        assert!(!ensure_song_dir_and_template_in(&dir).unwrap().1);
        assert_eq!(raw, fs::read(dir.join("songs.json")).unwrap());
        fs::write(dir.join("songs.json"), b"custom invalid catalog").unwrap();
        assert!(!ensure_song_dir_and_template_in(&dir).unwrap().1);
        assert_eq!(fs::read(dir.join("songs.json")).unwrap(), b"custom invalid catalog");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn studio_directory_priority_readiness_and_exact_id_preview() {
        let empty = temp_song_dir("studio_empty");
        let first = temp_song_dir("studio_first");
        let second = temp_song_dir("studio_second");
        ensure_song_dir_and_template_in(&first).unwrap();
        ensure_song_dir_and_template_in(&second).unwrap();
        write_fake_mp3(&first, "thanos_365_miles.mp3");
        write_fake_mp3(&second, "rain_love.mp3");
        let dirs = [empty.clone(), first.clone(), second.clone()];
        let tone = PersonaTone::ThanosBro;
        assert!(inspect_local_song_library_in_dirs(&[empty.clone()], None, &tone).active_dir.is_none());
        fs::write(empty.join("tiny.wav"), [0; 10]).unwrap();
        fs::write(empty.join("ignored.txt"), [0; 512]).unwrap();
        assert!(inspect_local_song_library_in_dirs(&[empty.clone()], None, &tone).active_dir.is_none());
        let info = inspect_local_song_library_in_dirs(&dirs, Some(&second), &tone);
        assert_eq!(info.active_dir, Some(first.to_string_lossy().into_owned()));
        assert!(info.songs[0].audio_ready);
        assert_eq!(info.songs[0].resolved_file_name.as_deref(), Some("thanos_365_miles.mp3"));
        assert!(!info.songs[1].audio_ready);
        assert_eq!(resolve_local_song_by_id_in_dirs(&dirs, " 365_MILES ", &tone).unwrap().path, first.join("thanos_365_miles.mp3"));
        assert!(resolve_local_song_by_id_in_dirs(&dirs, "365", &tone).is_none());
        assert!(resolve_local_song_by_id_in_dirs(&dirs, "unknown", &tone).is_none());
        let bare = inspect_local_song_library_in_dirs(&[second.clone()], None, &tone);
        assert!(bare.catalog_exists);
        fs::remove_file(second.join("songs.json")).unwrap();
        let bare = inspect_local_song_library_in_dirs(&[second.clone()], None, &tone);
        assert!(!bare.catalog_exists);
        assert!(bare.catalog_error.is_none());
        assert!(bare.fallback_filename_mode);
        assert!(bare.songs[0].audio_ready);
        assert!(resolve_local_song_by_id_in_dirs(&[second.clone()], "RAIN_LOVE", &tone).is_some());
        for dir in dirs { fs::remove_dir_all(dir).unwrap(); }
    }
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_song_catalog_and_detects_song_intent() {
        let raw = r#"{
          "schema_version": 1,
          "songs": [
            {
              "id": "365_miles",
              "title": "三百六十五里路（交界地跑图版）",
              "aliases": ["365", "365里路", "三百六十五里路"],
              "default_file": "365_miles.mp3",
              "persona_files": {
                "thanos_bro": "thanos_365_miles.mp3"
              },
              "intro_line": "这就开唱！"
            }
          ]
        }"#;
        let catalog: SongCatalog = serde_json::from_str(raw).unwrap();
        assert_eq!(catalog.songs.len(), 1);
        assert!(has_song_intent("灭霸唱首三百六十五里路"));
        assert!(has_song_intent("来一首歌"));
        assert!(!has_song_intent("讲个宫崎英高笑话"));
        assert!(entry_matches_query(&catalog.songs[0], "来首365里路"));
        assert!(!entry_matches_query(&catalog.songs[0], "唱首夜曲"));
    }

    #[test]
    fn resolves_song_audio_or_returns_none_when_missing() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let temp_dir = std::env::temp_dir().join(format!("jarvis_songs_test_{stamp}"));
        fs::create_dir_all(&temp_dir).unwrap();

        let entry = SongEntry {
            id: "365_miles".to_string(),
            title: "三百六十五里路".to_string(),
            aliases: vec!["365里路".to_string()],
            default_file: "365_miles.mp3".to_string(),
            persona_files: HashMap::from([(
                "thanos_bro".to_string(),
                "thanos_365_miles.mp3".to_string(),
            )]),
            intro_line: String::new(),
            ..SongEntry::default()
        };

        // Missing files must return None cleanly so callers fall through to LLM parody.
        assert!(resolve_entry_audio_in_dir(&temp_dir, &entry, &PersonaTone::ThanosBro).is_none());

        let thanos_path = temp_dir.join("thanos_365_miles.mp3");
        fs::write(&thanos_path, vec![0x55u8; 512]).unwrap();
        let resolved =
            resolve_entry_audio_in_dir(&temp_dir, &entry, &PersonaTone::ThanosBro).unwrap();
        assert_eq!(resolved.0, thanos_path);
        assert!(!resolved.1);

        let _ = fs::remove_dir_all(&temp_dir);
    }

    fn temp_song_dir(tag: &str) -> PathBuf {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("jarvis_songs_egg_{tag}_{stamp}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_fake_mp3(dir: &Path, name: &str) {
        fs::write(dir.join(name), vec![0x55u8; 512]).unwrap();
    }

    #[test]
    fn generic_song_request_rotates_across_multiple_tracks() {
        GENERIC_SONG_CURSOR.store(0, std::sync::atomic::Ordering::Relaxed);
        let dir = temp_song_dir("rotate");
        write_fake_mp3(&dir, "track_a.mp3");
        write_fake_mp3(&dir, "track_b.mp3");
        fs::write(
            dir.join("songs.json"),
            r#"{"songs":[
                {"id":"track_a","title":"曲一","default_file":"track_a.mp3"},
                {"id":"track_b","title":"曲二","default_file":"track_b.mp3"}]}"#,
        )
        .unwrap();

        let tone = PersonaTone::ThanosBro;
        let first = match_song_in_dirs(
            &[dir.clone()],
            "来首歌",
            &tone,
            None,
            &GENERIC_SONG_CURSOR,
            easter_egg_cooldowns(),
            Instant::now(),
        )
        .unwrap();
        let second = match_song_in_dirs(
            &[dir.clone()],
            "来首歌",
            &tone,
            None,
            &GENERIC_SONG_CURSOR,
            easter_egg_cooldowns(),
            Instant::now(),
        )
        .unwrap();
        let third = match_song_in_dirs(
            &[dir.clone()],
            "来首歌",
            &tone,
            None,
            &GENERIC_SONG_CURSOR,
            easter_egg_cooldowns(),
            Instant::now(),
        )
        .unwrap();
        assert_eq!(first.title, "曲一");
        assert_eq!(second.title, "曲二");
        assert_eq!(third.title, "曲一");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn easter_egg_triggers_respect_length_game_filter_and_cooldown() {
        let dir = temp_song_dir("egg");
        write_fake_mp3(&dir, "egg_song.mp3");
        fs::write(
            dir.join("songs.json"),
            r#"{"songs":[{
                "id":"egg_song","title":"彩蛋曲","default_file":"egg_song.mp3",
                "easter_egg_triggers":["交界地保平安"],
                "game_filter":["elden_ring"],
                "cooldown_secs":60}]}"#,
        )
        .unwrap();
        let tone = PersonaTone::ThanosBro;
        let now = Instant::now();

        let long_query = format!("{}交界地保平安", "很长很长的铺垫文本".repeat(3));
        assert!(long_query.chars().count() > MAX_EASTER_EGG_QUERY_CHARS);
        assert!(
            match_song_in_dirs(
                &[dir.clone()],
                &long_query,
                &tone,
                Some("elden_ring"),
                &GENERIC_SONG_CURSOR,
                easter_egg_cooldowns(),
                now
            )
            .is_none()
        );

        assert!(
            match_song_in_dirs(
                &[dir.clone()],
                "交界地保平安",
                &tone,
                Some("wuthering_waves"),
                &GENERIC_SONG_CURSOR,
                easter_egg_cooldowns(),
                now
            )
            .is_none()
        );
        let hit = match_song_in_dirs(
            &[dir.clone()],
            "交界地，保平安！",
            &tone,
            Some("elden_ring"),
            &GENERIC_SONG_CURSOR,
            easter_egg_cooldowns(),
            now,
        )
        .unwrap();
        assert_eq!(hit.id, "egg_song");

        assert!(
            match_song_in_dirs(
                &[dir.clone()],
                "交界地保平安",
                &tone,
                Some("elden_ring"),
                &GENERIC_SONG_CURSOR,
                easter_egg_cooldowns(),
                now
            )
            .is_none(),
            "cooldown window must suppress immediate retrigger"
        );

        let later = now + std::time::Duration::from_secs(61);
        let again = match_song_in_dirs(
            &[dir.clone()],
            "交界地保平安",
            &tone,
            Some("elden_ring"),
            &GENERIC_SONG_CURSOR,
            easter_egg_cooldowns(),
            later,
        )
        .unwrap();
        assert_eq!(again.id, "egg_song");

        let later2 = later + std::time::Duration::from_secs(61);
        assert!(
            match_song_in_dirs(
                &[dir.clone()],
                "交界地保平安",
                &tone,
                None,
                &GENERIC_SONG_CURSOR,
                easter_egg_cooldowns(),
                later2
            )
            .is_some(),
            "trigger without an attached game is allowed"
        );

        let missing_dir = temp_song_dir("egg_missing");
        fs::write(
            missing_dir.join("songs.json"),
            r#"{"songs":[{
                "id":"egg_missing","title":"缺文件","default_file":"nope.mp3",
                "easter_egg_triggers":["缺文件暗号"]}]}"#,
        )
        .unwrap();
        assert!(
            match_song_in_dirs(
                &[missing_dir.clone()],
                "缺文件暗号",
                &tone,
                None,
                &GENERIC_SONG_CURSOR,
                easter_egg_cooldowns(),
                now
            )
            .is_none()
        );
        assert!(
            !easter_egg_cooldowns().lock().unwrap().contains_key("egg_missing"),
            "missing audio must not consume cooldown"
        );

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&missing_dir);
    }

    #[test]
    fn passive_death_song_triggers_at_exact_count_and_respects_game_filter() {
        let dir = temp_song_dir("passive");
        write_fake_mp3(&dir, "run_map.mp3");
        fs::write(
            dir.join("songs.json"),
            r#"{"songs":[{
                "id":"run_map","title":"跑图曲","default_file":"run_map.mp3",
                "game_filter":["elden_ring"],
                "passive_death_trigger_at":3,
                "passive_intro_line":"又回赐福了，跑图配乐走起！"}]}"#,
        )
        .unwrap();
        let tone = PersonaTone::ThanosBro;

        assert!(match_passive_death_song_in_dirs(&[dir.clone()], 0, &tone, Some("elden_ring")).is_none());
        assert!(match_passive_death_song_in_dirs(&[dir.clone()], 1, &tone, Some("elden_ring")).is_none());
        assert!(match_passive_death_song_in_dirs(&[dir.clone()], 2, &tone, Some("elden_ring")).is_none());
        assert!(match_passive_death_song_in_dirs(&[dir.clone()], 3, &tone, None).is_none());
        assert!(match_passive_death_song_in_dirs(&[dir.clone()], 3, &tone, Some("wuthering_waves")).is_none());
        let hit = match_passive_death_song_in_dirs(&[dir.clone()], 3, &tone, Some("elden_ring")).unwrap();
        assert_eq!(hit.id, "run_map");
        assert_eq!(hit.intro_line, "又回赐福了，跑图配乐走起！");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_song_catalog_without_easter_egg_fields_remains_compatible() {
        let dir = temp_song_dir("legacy");
        write_fake_mp3(&dir, "old_song.mp3");
        fs::write(
            dir.join("songs.json"),
            r#"{"schema_version":1,"songs":[
                {"id":"old_song","title":"老歌","aliases":["老歌"],
                 "default_file":"old_song.mp3","intro_line":"开唱"}]}"#,
        )
        .unwrap();

        let catalog: SongCatalog =
            serde_json::from_str(&fs::read_to_string(dir.join("songs.json")).unwrap()).unwrap();
        assert_eq!(catalog.songs.len(), 1);
        assert!(catalog.songs[0].easter_egg_triggers.is_empty());
        assert!(catalog.songs[0].game_filter.is_empty());
        assert_eq!(catalog.songs[0].cooldown_secs, 0);
        assert_eq!(catalog.songs[0].passive_death_trigger_at, None);
        assert!(catalog.songs[0].passive_intro_line.is_empty());

        let tone = PersonaTone::ThanosBro;
        let hit = match_song_in_dirs(
            &[dir.clone()],
            "来一首老歌",
            &tone,
            None,
            &GENERIC_SONG_CURSOR,
            easter_egg_cooldowns(),
            Instant::now(),
        )
        .unwrap();
        assert_eq!(hit.id, "old_song");
        assert_eq!(hit.intro_line, "开唱");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn shinjuku_story_trigger_matches_asr_variants_and_fixes_all_typos() {
        let tone = PersonaTone::ThanosBro;
        for q in [
            "0.001秒没有听到那个故事",
            "0.001 秒没听到那个故事！",
            "零点零零一秒，没有听到那个故事。",
            "0.01秒没听到那个故事",
            "零点零一秒没听到那个故事",
            "我已经0.001秒没有听到过那个故事了。",
            "我要你讲那个故事。",
            "我要你讲心宿决战的故事。",
            "我要你讲新宿决战的故事",
            "给我讲一下那个故事",
            "我已经0点001秒没听过那个故事了",
            "再放一下那0.01秒的故事吧。",
            "放一下新宿决战的故事",
        ] {
            let egg = match_story_easter_egg_in_dirs(&[], q, &tone).unwrap();
            assert_eq!(egg.id, "shinjuku_showdown", "{q}");
        }
        let long_q = "诶对了我想起来啦，好的没问题，那我现在就给你讲一讲吧，就是那个零点零零一秒没有听到那个故事";
        assert!(long_q.chars().count() > 40);
        assert!(match_story_easter_egg_in_dirs(&[], long_q, &tone).is_none());
        for q in [
            "讲个宫崎英高笑话",
            "今汐的背景故事",
            "这个故事是什么游戏",
            "放首心宿决战",
            "听首新宿决战",
            "来一首新宿决战",
            "放一下心宿决战",
        ] {
            assert!(match_story_easter_egg_in_dirs(&[], q, &tone).is_none(), "{q}");
        }

        let script = match_story_easter_egg_in_dirs(&[], "0.001秒没听到那个故事", &tone)
            .unwrap()
            .script;
        for expected in ["「苍」", "术式对象", "五条悟", "对于宿傩来说", "「九纲」", "即兴创作", "没错，是五条赢了"] {
            assert!(script.contains(expected), "missing {expected}");
        }
        for typo in ["木式对象", "五条物", "「九钢」", "急性创作"] {
            assert!(!script.contains(typo), "unexpected typo {typo}");
        }
    }

    #[test]
    fn shinjuku_story_resolves_optional_rain_love_bgm_and_falls_back_cleanly() {
        let tone = PersonaTone::ThanosBro;
        let dir = temp_song_dir("shinjuku_bgm");
        let egg = match_story_easter_egg_in_dirs(&[dir.clone()], "0.001秒没听到那个故事", &tone).unwrap();
        assert!(egg.bgm_path.is_none());
        assert_eq!(egg.bgm_volume, 280);
        assert!(egg.script.contains("「虚式·茈」"));

        fs::write(dir.join("rain_love.mp3"), vec![0x55u8; 512]).unwrap();
        let egg = match_story_easter_egg_in_dirs(&[dir.clone()], "0.001秒没听到那个故事", &tone).unwrap();
        assert_eq!(egg.bgm_path.unwrap(), dir.join("rain_love.mp3"));
        assert_eq!(egg.bgm_volume, 280);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn colloquial_song_requests_play_explicit_tracks_and_negations_never_play() {
        let dir = temp_song_dir("colloquial");
        write_fake_mp3(&dir, "365_miles.mp3");
        fs::write(
            dir.join("songs.json"),
            r#"{"songs":[
                {"id":"365_miles","title":"365里路","aliases":["三百六十五里路","跑图之歌"],
                 "default_file":"365_miles.mp3","intro_line":"走起！"}]}"#,
        )
        .unwrap();
        let tone = PersonaTone::ThanosBro;

        for q in ["放一下365里路。", "帮我放365里路", "播放365里路", "听一下365里路"] {
            let hit = match_song_in_dirs(
                &[dir.clone()],
                q,
                &tone,
                None,
                &GENERIC_SONG_CURSOR,
                easter_egg_cooldowns(),
                Instant::now(),
            )
            .unwrap_or_else(|| panic!("{q} should hit 365_miles"));
            assert_eq!(hit.id, "365_miles", "{q}");
        }

        for q in ["嗯，我跑了一下，好像放不了365里路啊。", "放不了365里路"] {
            assert!(
                match_song_in_dirs(
                    &[dir.clone()],
                    q,
                    &tone,
                    None,
                    &GENERIC_SONG_CURSOR,
                    easter_egg_cooldowns(),
                    Instant::now()
                )
                .is_none(),
                "{q} must not trigger playback"
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn daily_playlist_rotation_excludes_all_easter_egg_tracks() {
        let dir = temp_song_dir("easter-egg-isolation");
        fs::write(dir.join("egg365.wav"), [0u8; 512]).unwrap();
        fs::write(dir.join("eggrain.wav"), [0u8; 512]).unwrap();
        fs::write(dir.join("m1.wav"), [0u8; 512]).unwrap();
        fs::write(dir.join("m2.wav"), [0u8; 512]).unwrap();
        fs::write(
            dir.join("songs.json"),
            r#"{"songs":[
                {"id":"365_miles","title":"三百六十五里路","default_file":"egg365.wav","game_filter":["elden_ring"],"easter_egg_triggers":["跑图"]},
                {"id":"rain_love","title":"雨爱","default_file":"eggrain.wav"},
                {"id":"musicdl_1","title":"晴天","default_file":"m1.wav","easter_egg_triggers":["晴天"]},
                {"id":"musicdl_2","title":"夜曲","default_file":"m2.wav"}
            ]}"#,
        )
        .unwrap();

        let tone = PersonaTone::PureTool;
        let tracks = local_playlist_tracks(Some(&[dir.clone()]), &tone);
        let ids: Vec<&str> = tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, vec!["musicdl_1", "musicdl_2"]);
        assert_eq!(first_local_song(Some(&[dir.clone()]), &tone).unwrap().id, "musicdl_1");
        assert_eq!(auto_next_local_song(Some(&[dir.clone()]), "musicdl_1", &tone).unwrap().id, "musicdl_2");
        assert_eq!(auto_next_local_song(Some(&[dir.clone()]), "musicdl_2", &tone).unwrap().id, "musicdl_1");
        assert_eq!(adjacent_local_song(Some(&[dir.clone()]), "musicdl_1", true, &tone).unwrap().id, "musicdl_2");
        assert_eq!(adjacent_local_song(Some(&[dir.clone()]), "musicdl_1", false, &tone).unwrap().id, "musicdl_2");
        assert!(auto_next_local_song(Some(&[dir.clone()]), "365_miles", &tone).is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn musicdl_import_saves_sidecar_lrc_and_delete_cleans_it_up() {
        let dir = temp_song_dir("musicdl-lrc-sidecar");
        let src = dir.join("raw.wav");
        let mut wav = vec![0u8; 512];
        wav[..12].copy_from_slice(b"RIFF\0\0\0\0WAVE");
        fs::write(&src, wav).unwrap();

        let tone = PersonaTone::PureTool;
        let song = import_fetched_song_with_lyric_in(
            &src,
            &dir,
            "测试歌",
            "测试歌手",
            "测试歌",
            Some("[00:01.00]歌词一\n[00:02.00]歌词二"),
            &tone,
        )
        .unwrap();
        let lrc_path = song.path.with_extension("lrc");
        assert!(lrc_path.is_file());
        assert!(crate::audio::lyrics::load_sidecar_lrc(&song.path).is_some());

        musicdl::delete_cached_musicdl_song_in(&song.id, &tone, &dir).unwrap();
        assert!(!song.path.exists());
        assert!(!lrc_path.exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
