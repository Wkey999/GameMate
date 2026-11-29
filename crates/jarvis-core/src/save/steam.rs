//! Steam `remotecache.vdf` parsing and local read-only save path discovery.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamCloudEntry {
    pub relative_path: String,
    pub size: u64,
    pub localtime: u64,
}

fn unquote(token: &str) -> String {
    let t = token.trim();
    if t.starts_with('"') && t.ends_with('"') && t.len() >= 2 {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

/// Lightweight parser for Valve VDF `remotecache.vdf` files.
pub fn parse_remotecache_vdf(raw: &str) -> Vec<SteamCloudEntry> {
    let mut entries = Vec::new();
    let mut depth: i32 = 0;
    let mut current_file: Option<String> = None;
    let mut cur_size: u64 = 0;
    let mut cur_localtime: u64 = 0;

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if trimmed == "{" {
            depth += 1;
            continue;
        }
        if trimmed == "}" {
            if depth == 2 {
                if let Some(rel) = current_file.take() {
                    entries.push(SteamCloudEntry {
                        relative_path: rel,
                        size: cur_size,
                        localtime: cur_localtime,
                    });
                }
                cur_size = 0;
                cur_localtime = 0;
            }
            depth = (depth - 1).max(0);
            continue;
        }

        // Depth 1 inside outer appid block: file key name
        if depth == 1 && trimmed.starts_with('"') && !trimmed.contains("\"\t\"") {
            let parts: Vec<&str> = trimmed.split('"').filter(|s| !s.trim().is_empty()).collect();
            if parts.len() == 1 {
                current_file = Some(parts[0].to_string());
                cur_size = 0;
                cur_localtime = 0;
            }
            continue;
        }

        // Depth 2 inside individual file entry: "key" "value"
        if depth == 2 {
            let parts: Vec<&str> = trimmed
                .split('"')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if parts.len() >= 2 {
                match parts[0].to_ascii_lowercase().as_str() {
                    "size" => cur_size = unquote(parts[1]).parse().unwrap_or(0),
                    "localtime" => cur_localtime = unquote(parts[1]).parse().unwrap_or(0),
                    _ => {}
                }
            }
        }
    }

    entries
}

fn modified_time(path: &Path) -> SystemTime {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

fn newest_file(candidates: Vec<PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().max_by_key(|p| modified_time(p))
}

pub fn discover_elden_ring_save(override_path: &str) -> Option<PathBuf> {
    let trimmed = override_path.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return Some(p);
        }
        if p.is_dir() {
            let mut in_dir = Vec::new();
            for name in ["ER0000.sl2", "ER0000.co2"] {
                let candidate = p.join(name);
                if candidate.is_file() {
                    in_dir.push(candidate);
                }
            }
            if let Some(best) = newest_file(in_dir) {
                return Some(best);
            }
        }
    }

    let appdata = dirs::config_dir()?;
    let er_root = appdata.join("EldenRing");
    if !er_root.is_dir() {
        return None;
    }

    let mut found = Vec::new();
    if let Ok(read_dir) = fs::read_dir(&er_root) {
        for entry in read_dir.flatten() {
            let sub = entry.path();
            if !sub.is_dir() {
                continue;
            }
            for name in ["ER0000.sl2", "ER0000.co2"] {
                let candidate = sub.join(name);
                if candidate.is_file() {
                    found.push(candidate);
                }
            }
        }
    }
    newest_file(found)
}

fn collect_sav_files_in_dir(dir: &Path, out: &mut Vec<PathBuf>, depth: u8) {
    if depth > 2 || !dir.is_dir() {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("sav"))
                    .unwrap_or(false)
                {
                    out.push(p);
                }
            } else if p.is_dir() {
                collect_sav_files_in_dir(&p, out, depth + 1);
            }
        }
    }
}

pub fn discover_ue5_save_file(override_dir: &str, dir_hints: &[&str]) -> Option<PathBuf> {
    let trimmed = override_dir.trim();
    if !trimmed.is_empty() {
        let p = PathBuf::from(trimmed);
        if p.is_file() {
            return Some(p);
        }
        if p.is_dir() {
            let mut found = Vec::new();
            collect_sav_files_in_dir(&p, &mut found, 0);
            if let Some(best) = newest_file(found) {
                return Some(best);
            }
        }
    }

    let local_app_data = dirs::data_local_dir()?;
    let Ok(entries) = fs::read_dir(&local_app_data) else {
        return None;
    };

    let mut candidates = Vec::new();
    for entry in entries.flatten() {
        let dir_name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !dir_hints
            .iter()
            .any(|hint| dir_name.contains(&hint.to_ascii_lowercase()))
        {
            continue;
        }
        let save_games = entry.path().join("Saved").join("SaveGames");
        if save_games.is_dir() {
            collect_sav_files_in_dir(&save_games, &mut candidates, 0);
        }
    }

    newest_file(candidates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_steam_remotecache_vdf_entries() {
        let sample = r#"
"1245620"
{
	"ER0000.sl2"
	{
		"root"		"4"
		"size"		"28340240"
		"localtime"		"1732481120"
		"syncstate"		"1"
	}
	"steam_autocloud.vdf"
	{
		"root"		"4"
		"size"		"52"
		"localtime"		"1732481000"
	}
}
"#;
        let parsed = parse_remotecache_vdf(sample);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].relative_path, "ER0000.sl2");
        assert_eq!(parsed[0].size, 28_340_240);
        assert_eq!(parsed[0].localtime, 1_732_481_120);
    }
}
