//! Hot-loadable local song library (`songs.json` + `.mp3`/`.wav` vocal tracks).
//!
//! Search priority:
//! 1. `%LOCALAPPDATA%\GameJarvis\songs`
//! 2. `<exe_dir>\songs`
//! 3. `d:\game\voice-lab\songs`

use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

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
}

#[derive(Debug, Clone)]
pub struct ResolvedLocalSong {
    pub id: String,
    pub title: String,
    pub path: PathBuf,
    pub is_wav: bool,
    pub intro_line: String,
}

fn candidate_song_dirs() -> Vec<PathBuf> {
    let mut dirs_list = Vec::new();
    if let Some(local_data) = dirs::data_local_dir() {
        dirs_list.push(local_data.join("GameJarvis").join("songs"));
    }
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(parent) = exe_path.parent() {
            dirs_list.push(parent.join("songs"));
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

/// Match a voice/text song request against `songs.json` and resolve an existing local `.mp3`/`.wav`.
pub fn match_song_request(query: &str, tone: &PersonaTone) -> Option<ResolvedLocalSong> {
    if !has_song_intent(query) {
        return None;
    }
    let query_lower = query.trim().to_ascii_lowercase();
    let generic = is_generic_song_request(&query_lower);

    for dir in candidate_song_dirs() {
        if !dir.is_dir() {
            continue;
        }
        let Some(catalog) = read_song_catalog_in_dir(&dir) else {
            continue;
        };
        for entry in &catalog.songs {
            if entry_matches_query(entry, &query_lower) {
                if let Some((path, is_wav)) = resolve_entry_audio_in_dir(&dir, entry, tone) {
                    return Some(ResolvedLocalSong {
                        id: entry.id.clone(),
                        title: entry.title.clone(),
                        path,
                        is_wav,
                        intro_line: entry.intro_line.clone(),
                    });
                }
            }
        }
        if generic {
            for entry in &catalog.songs {
                if let Some((path, is_wav)) = resolve_entry_audio_in_dir(&dir, entry, tone) {
                    return Some(ResolvedLocalSong {
                        id: entry.id.clone(),
                        title: entry.title.clone(),
                        path,
                        is_wav,
                        intro_line: entry.intro_line.clone(),
                    });
                }
            }
        }
    }
    None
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
}
