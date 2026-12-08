//! LRC synced lyrics parser, safe sidecar `.lrc` cache, and lightweight lrclib.net fallback.

use std::fs;
use std::path::{Path, PathBuf};

use crate::tools::media::is_reparse;

pub const MAX_LRC_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LrcLine {
    pub time_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedLyrics {
    pub lines: Vec<LrcLine>,
}

impl ParsedLyrics {
    pub fn parse(raw: &str) -> Self {
        let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
        let mut offset_ms: i64 = 0;
        let mut entries: Vec<(i64, String)> = Vec::new();

        for line in raw.lines() {
            let mut rest = line.trim();
            if rest.is_empty() {
                continue;
            }
            let mut timestamps: Vec<i64> = Vec::new();
            let mut saw_bracket = false;
            while rest.starts_with('[') {
                let Some(end) = rest.find(']') else { break };
                let tag = &rest[1..end];
                rest = rest[end + 1..].trim_start();
                saw_bracket = true;
                if let Some(ms) = parse_timestamp_ms(tag) {
                    timestamps.push(ms);
                } else if let Some(val) = tag
                    .strip_prefix("offset:")
                    .or_else(|| tag.strip_prefix("OFFSET:"))
                {
                    if let Ok(parsed) = val.trim().parse::<i64>() {
                        offset_ms = parsed;
                    }
                }
                // Metadata tags like [ti:], [ar:], [al:], [by:] are skipped naturally.
            }
            let text = rest.trim();
            if timestamps.is_empty() || text.is_empty() {
                let _ = saw_bracket;
                continue;
            }
            for ts in timestamps {
                entries.push((ts, text.to_string()));
            }
        }

        let mut lines: Vec<LrcLine> = entries
            .into_iter()
            .map(|(ts, text)| LrcLine {
                time_ms: ts.saturating_add(offset_ms).max(0) as u64,
                text,
            })
            .collect();
        lines.sort_by_key(|line| line.time_ms);
        Self { lines }
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn first_line(&self) -> Option<&str> {
        self.lines.first().map(|line| line.text.as_str())
    }

    pub fn current_and_next(&self, pos_ms: u64) -> Option<(&str, Option<&str>)> {
        if self.lines.is_empty() {
            return None;
        }
        let idx = self.lines.partition_point(|line| line.time_ms <= pos_ms);
        if idx == 0 {
            return None;
        }
        let current = self.lines[idx - 1].text.as_str();
        let next = self.lines.get(idx).map(|line| line.text.as_str());
        Some((current, next))
    }
}

fn parse_timestamp_ms(tag: &str) -> Option<i64> {
    let tag = tag.trim();
    let (min_str, sec_part) = tag.split_once(':')?;
    if min_str.is_empty() || !min_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let minutes: i64 = min_str.parse().ok()?;
    let (sec_str, frac_ms) = match sec_part.split_once('.').or_else(|| sec_part.split_once(':')) {
        Some((s, f)) => {
            if f.is_empty() || f.len() > 3 || !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let val: i64 = f.parse().ok()?;
            let ms = match f.len() {
                1 => val * 100,
                2 => val * 10,
                3 => val,
                _ => return None,
            };
            (s, ms)
        }
        None => (sec_part, 0),
    };
    if sec_str.is_empty() || !sec_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let seconds: i64 = sec_str.parse().ok()?;
    if seconds >= 60 {
        return None;
    }
    Some(minutes * 60_000 + seconds * 1_000 + frac_ms)
}

fn plain_file_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .parent()
            .is_some_and(|parent| parent.ancestors().all(|a| fs::symlink_metadata(a).is_ok_and(|m| !is_reparse(&m) && !m.file_type().is_symlink())))
}

pub fn sidecar_lrc_path(audio_path: &Path) -> Option<PathBuf> {
    if audio_path.as_os_str().is_empty() {
        return None;
    }
    Some(audio_path.with_extension("lrc"))
}

pub fn load_sidecar_lrc(audio_path: &Path) -> Option<ParsedLyrics> {
    let lrc_path = sidecar_lrc_path(audio_path)?;
    let meta = fs::symlink_metadata(&lrc_path).ok()?;
    if !meta.is_file() || is_reparse(&meta) || meta.file_type().is_symlink() || meta.len() > MAX_LRC_BYTES as u64 {
        return None;
    }
    let bytes = fs::read(&lrc_path).ok()?;
    if bytes.len() > MAX_LRC_BYTES {
        return None;
    }
    let text = String::from_utf8_lossy(&bytes);
    let parsed = ParsedLyrics::parse(&text);
    (!parsed.is_empty()).then_some(parsed)
}

pub fn save_sidecar_lrc(audio_path: &Path, raw: &str) -> Result<PathBuf, String> {
    let lrc_path = sidecar_lrc_path(audio_path).ok_or("无效的音频路径")?;
    if !plain_file_path(&lrc_path) {
        return Err("歌词保存目录不可用或包含链接".into());
    }
    let trimmed = raw.strip_prefix('\u{feff}').unwrap_or(raw).trim();
    if trimmed.is_empty() || trimmed.len() > MAX_LRC_BYTES {
        return Err("歌词内容为空或超出长度上限".into());
    }
    if let Ok(meta) = fs::symlink_metadata(&lrc_path) {
        if is_reparse(&meta) || meta.file_type().is_symlink() || !meta.is_file() {
            return Err("目标歌词路径不是普通文件".into());
        }
    }
    fs::write(&lrc_path, trimmed.as_bytes()).map_err(|e| e.to_string())?;
    Ok(lrc_path)
}

pub fn remove_sidecar_lrc(audio_path: &Path) {
    let Some(lrc_path) = sidecar_lrc_path(audio_path) else { return };
    if let Ok(meta) = fs::symlink_metadata(&lrc_path) {
        if meta.is_file() && !is_reparse(&meta) && !meta.file_type().is_symlink() {
            let _ = fs::remove_file(&lrc_path);
        }
    }
}

fn url_encode_component(input: &str) -> String {
    url::form_urlencoded::byte_serialize(input.trim().as_bytes()).collect()
}

pub fn fetch_lrclib_lyrics(title: &str, artist: &str) -> Option<String> {
    let title = title.trim();
    if title.is_empty() {
        return None;
    }
    let artist = artist.trim();
    let get_url = format!(
        "https://lrclib.net/api/get?track_name={}&artist_name={}",
        url_encode_component(title),
        url_encode_component(artist)
    );
    if let Ok(body) = crate::brain::http::winhttp_get_text_capped(&get_url, 4_000) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&body) {
            if let Some(synced) = val.get("syncedLyrics").and_then(|v| v.as_str()) {
                if synced.contains('[') && !ParsedLyrics::parse(synced).is_empty() {
                    return Some(synced.to_string());
                }
            }
        }
    }
    let q = if artist.is_empty() {
        title.to_string()
    } else {
        format!("{title} {artist}")
    };
    let search_url = format!("https://lrclib.net/api/search?q={}", url_encode_component(&q));
    let body = crate::brain::http::winhttp_get_text_capped(&search_url, 4_000).ok()?;
    let list = serde_json::from_str::<serde_json::Value>(&body).ok()?;
    for item in list.as_array()? {
        if let Some(synced) = item.get("syncedLyrics").and_then(|v| v.as_str()) {
            if synced.contains('[') && !ParsedLyrics::parse(synced).is_empty() {
                return Some(synced.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_single_multi_timestamps_offset_metadata_and_plain_fallback() {
        let raw = "\u{feff}[ti:晴天]\n[ar:周杰伦]\n[offset:-500]\n[00:12.00][01:20.500]故事的小黄花\n[00:15.5]从出生那年就飘着\n[00:20.00]   \n";
        let parsed = ParsedLyrics::parse(raw);
        assert_eq!(
            parsed.lines,
            vec![
                LrcLine { time_ms: 11_500, text: "故事的小黄花".into() },
                LrcLine { time_ms: 15_000, text: "从出生那年就飘着".into() },
                LrcLine { time_ms: 80_000, text: "故事的小黄花".into() },
            ]
        );
        assert_eq!(parsed.first_line(), Some("故事的小黄花"));
        assert_eq!(parsed.current_and_next(0), None);
        assert_eq!(parsed.current_and_next(11_499), None);
        assert_eq!(parsed.current_and_next(11_500), Some(("故事的小黄花", Some("从出生那年就飘着"))));
        assert_eq!(parsed.current_and_next(15_000), Some(("从出生那年就飘着", Some("故事的小黄花"))));
        assert_eq!(parsed.current_and_next(80_000), Some(("故事的小黄花", None)));

        let plain = ParsedLyrics::parse("纯文本歌词\n没有时间戳");
        assert!(plain.is_empty());
        assert_eq!(plain.current_and_next(5_000), None);
    }

    #[test]
    fn sidecar_lrc_save_load_and_remove_respect_bounds() {
        let dir = crate::tools::tests::fixture_dir();
        let audio = dir.join("song.mp3");
        fs::write(&audio, b"fake").unwrap();
        assert!(load_sidecar_lrc(&audio).is_none());

        save_sidecar_lrc(&audio, "\u{feff}[00:01.00]第一句\n[00:03.00]第二句").unwrap();
        let loaded = load_sidecar_lrc(&audio).unwrap();
        assert_eq!(loaded.lines.len(), 2);
        assert_eq!(loaded.current_and_next(1_500), Some(("第一句", Some("第二句"))));

        remove_sidecar_lrc(&audio);
        assert!(load_sidecar_lrc(&audio).is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
