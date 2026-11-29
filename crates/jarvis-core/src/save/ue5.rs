//! Read-only Unreal Engine 4/5 (`GVAS` `.sav`) snapshot parser for titles like
//! 《影之刃零》(Phantom Blade Zero) and 《黑神话：悟空》.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use super::{SaveAdapter, SaveProgressSummary};

const GVAS_MAGIC: &[u8; 4] = b"GVAS";
const PROGRESS_KEYWORDS: &[&str] = &[
    "Quest", "Boss", "Chapter", "Stage", "Level", "Map", "Area", "Unlock", "Kill", "Checkpoint",
];

pub struct UnrealGvasAdapter {
    game_id: &'static str,
    display_name: &'static str,
}

impl UnrealGvasAdapter {
    pub const fn new(game_id: &'static str, display_name: &'static str) -> Self {
        Self {
            game_id,
            display_name,
        }
    }
}

fn read_u32_le(data: &[u8], offset: usize) -> Option<u32> {
    let s = data.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Extract the `SaveGameClassName` FString near the GVAS header (UE4/UE5 standard layout).
fn extract_gvas_class_name(data: &[u8]) -> Option<String> {
    // Search within the first 512 bytes for an ASCII FString containing "SaveGame" or "BP_" or "/Script/".
    let search_limit = data.len().min(512);
    for i in 16..search_limit.saturating_sub(8) {
        let len = i32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
        if !(8..=220).contains(&len) {
            continue;
        }
        let end = i + 4 + len as usize;
        if end > search_limit {
            continue;
        }
        let raw = &data[i + 4..end];
        if raw.last() == Some(&0) && raw[..raw.len() - 1].iter().all(|&b| (0x20..=0x7E).contains(&b))
        {
            if let Ok(s) = std::str::from_utf8(&raw[..raw.len() - 1]) {
                if s.contains("Save") || s.contains("/Script/") || s.contains("/Game/") {
                    return Some(s.to_string());
                }
            }
        }
    }
    None
}

/// Scan readable ASCII property identifiers inside GVAS snapshots matching progression keywords.
fn extract_progression_keys(data: &[u8]) -> Vec<String> {
    let mut keys = BTreeSet::new();
    let mut run = Vec::new();
    let scan_limit = data.len().min(256 * 1024);

    for &b in &data[..scan_limit] {
        if b.is_ascii_alphanumeric() || b == b'_' {
            run.push(b);
        } else {
            if (5..=64).contains(&run.len()) {
                if let Ok(token) = std::str::from_utf8(&run) {
                    if PROGRESS_KEYWORDS.iter().any(|kw| token.contains(kw))
                        && token != "SaveGameClassName"
                    {
                        keys.insert(token.to_string());
                        if keys.len() >= 8 {
                            break;
                        }
                    }
                }
            }
            run.clear();
        }
    }
    keys.into_iter().collect()
}

impl SaveAdapter for UnrealGvasAdapter {
    fn game_id(&self) -> &'static str {
        self.game_id
    }

    fn parse_snapshot(&self, snapshot_path: &Path) -> Result<SaveProgressSummary, String> {
        let data = fs::read(snapshot_path).map_err(|e| format!("read UE5 save failed: {e}"))?;
        let file_name = snapshot_path
            .file_name()
            .and_then(|n| n.to_str())
            .map(ToString::to_string);
        let size_kb = (data.len() as f64) / 1024.0;

        if data.len() >= 24 && &data[0..4] == GVAS_MAGIC {
            let save_ver = read_u32_le(&data, 4).unwrap_or(0);
            let class_name = extract_gvas_class_name(&data);
            let flags = extract_progression_keys(&data);
            let summary_line = match &class_name {
                Some(cls) => format!(
                    "{} GVAS v{save_ver} 已同步 · {} 个进度字段（{cls}）",
                    self.display_name,
                    flags.len()
                ),
                None => format!(
                    "{} GVAS v{save_ver} 已同步 · {} 个进度字段（{size_kb:.0} KB）",
                    self.display_name,
                    flags.len()
                ),
            };
            return Ok(SaveProgressSummary {
                game_id: self.game_id.to_string(),
                character_name: None,
                character_level: None,
                playtime_minutes: None,
                region_name: class_name,
                recent_graces_or_checkpoints: Vec::new(),
                key_flags: flags,
                source_file: file_name,
                summary_line,
            });
        }

        // Fallback for UE5 titles that wrap or compress inner save payloads.
        Ok(SaveProgressSummary {
            game_id: self.game_id.to_string(),
            character_name: None,
            character_level: None,
            playtime_minutes: None,
            region_name: None,
            recent_graces_or_checkpoints: Vec::new(),
            key_flags: vec![format!("UE5 SaveGames 文件监控已就绪（{size_kb:.0} KB）")],
            source_file: file_name,
            summary_line: format!(
                "{} 存档变动已捕获（{size_kb:.0} KB），配合实时搜索与画面锚定",
                self.display_name
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parses_synthetic_gvas_save_header_and_flags() {
        let mut buf = Vec::new();
        buf.extend_from_slice(GVAS_MAGIC);
        buf.extend_from_slice(&3u32.to_le_bytes()); // GVAS v3
        buf.extend_from_slice(&0u64.to_le_bytes());
        let cls = b"/Script/PBZero.PBZSaveGame\0";
        buf.extend_from_slice(&(cls.len() as u32).to_le_bytes());
        buf.extend_from_slice(cls);
        buf.extend_from_slice(b"\0Chapter02_BossDefeated\0UnlockSwordSkill\0");

        let tmp = std::env::temp_dir().join(format!(
            "jarvis_test_pb0_{}.sav",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::write(&tmp, &buf).unwrap();

        let adapter = UnrealGvasAdapter::new("phantom_blade_zero", "《影之刃零》");
        let summary = adapter.parse_snapshot(&tmp).unwrap();
        let _ = fs::remove_file(&tmp);

        assert_eq!(summary.game_id, "phantom_blade_zero");
        assert_eq!(
            summary.region_name.as_deref(),
            Some("/Script/PBZero.PBZSaveGame")
        );
        assert!(summary
            .key_flags
            .iter()
            .any(|k| k == "Chapter02_BossDefeated"));
        assert!(summary.summary_line.contains("GVAS v3"));
    }
}
