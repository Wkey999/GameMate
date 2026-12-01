//! Hot-loadable local song library (`songs.json` + `.mp3`/`.wav` vocal tracks).
//!
//! Search priority:
//! 1. `%LOCALAPPDATA%\GameMate\songs`, `%LOCALAPPDATA%\GameJarvis\songs`
//! 2. `<exe_dir>\songs`, `<exe_dir>\resources\songs`
//! 3. `d:\game\voice-lab\songs`
//!
//! Beyond explicit requests this supports three easter-egg layers: generic
//! song rotation, hidden trigger phrases (game filter + cooldown), and a
//! passive death-count song (e.g. Elden Ring running music).

use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::audio::masters::persona_to_master_key;
use crate::protocol::PersonaTone;

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SongCatalog {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub songs: Vec<SongEntry>,
}

#[derive(Debug, Clone, Deserialize, Default)]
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
    pub path: PathBuf,
    pub is_wav: bool,
    pub intro_line: String,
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
    dirs_list.push(PathBuf::from(r"d:\game\voice-lab\songs"));
    dirs_list
}

fn read_song_catalog_in_dir(dir: &Path) -> Option<SongCatalog> {
    let path = dir.join("songs.json");
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<SongCatalog>(&raw).ok()
}

pub fn has_song_intent(query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return false;
    }
    ["唱", "来首", "来一首", "放首", "放一首", "点歌", "唱歌", "听歌"]
        .iter()
        .any(|kw| trimmed.contains(kw))
}

fn is_generic_song_request(query: &str) -> bool {
    let norm = query.trim().to_ascii_lowercase();
    ["唱首歌", "来首歌", "唱一首", "放首歌", "唱首", "听首歌"]
        .iter()
        .any(|kw| norm.contains(kw))
}

fn resolve_audio_candidate(dir: &Path, rel: &str) -> Option<(PathBuf, bool)> {
    let trimmed = rel.trim();
    if trimmed.is_empty() {
        return None;
    }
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
        candidates.push(format!("{master_key}_{id}.mp3"));
        candidates.push(format!("{master_key}_{id}.wav"));
    }
    if !entry.default_file.trim().is_empty() {
        candidates.push(entry.default_file.clone());
    }
    if !id.is_empty() {
        candidates.push(format!("{id}.mp3"));
        candidates.push(format!("{id}.wav"));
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
    if has_song_intent(query) {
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
            if is_generic_song_request(&query_lower) {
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
        return None;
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

#[cfg(test)]
mod tests {
    use super::*;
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
}
