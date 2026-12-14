//! Separation of rich on-screen display text from spoken TTS output and optional style instructions.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpokenStyle {
    #[default]
    Normal,
    UrgentCombat,
    Celebration,
    GentleReminder,
    PlayfulTease,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedSpeech {
    pub spoken_text: String,
    pub style_instruction: Option<&'static str>,
}

impl SpokenStyle {
    pub fn instruction(self) -> Option<&'static str> {
        match self {
            Self::Normal => None,
            Self::UrgentCombat => Some("语速稍快、语气果断紧迫"),
            Self::Celebration => Some("语气明快欣喜、带笑意"),
            Self::GentleReminder => Some("语气温和舒缓、亲切提醒"),
            Self::PlayfulTease => Some("语气俏皮打趣、轻松自然"),
        }
    }
}

pub fn supports_style_instruction(provider: &str, model: &str) -> bool {
    let prov = provider.trim().to_ascii_lowercase();
    let model = model.trim().to_ascii_lowercase();
    match prov.as_str() {
        "bailian-tts" | "bailian" => model.is_empty() || model.starts_with("cosyvoice-v3.5"),
        "mimo-tts" | "mimo" => model.is_empty() || model.starts_with("mimo-"),
        _ => false,
    }
}

pub fn prepare_for_tts_engine(
    display_text: &str,
    style: SpokenStyle,
    provider: &str,
    model: &str,
) -> PreparedSpeech {
    let mut prepared = prepare_for_tts(display_text, style);
    if !supports_style_instruction(provider, model) {
        prepared.style_instruction = None;
    }
    prepared
}

pub fn prepare_for_tts(display_text: &str, style: SpokenStyle) -> PreparedSpeech {
    let mut text = strip_markdown_links(display_text);
    text = strip_bare_urls(&text);
    text = strip_source_citations(&text);
    text = simplify_windows_paths(&text);
    text = strip_markdown_decorations(&text);
    text = strip_filename_noise(&text);
    let spoken_text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    PreparedSpeech {
        spoken_text,
        style_instruction: style.instruction(),
    }
}

fn strip_markdown_links(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        if let Some(close_bracket) = after_open.find("](") {
            let label = &after_open[..close_bracket];
            let after_paren = &after_open[close_bracket + 2..];
            if let Some(close_paren) = after_paren.find(')') {
                let url = after_paren[..close_paren].trim();
                if url.starts_with("http://") || url.starts_with("https://") {
                    out.push_str(label);
                    rest = &after_paren[close_paren + 1..];
                    continue;
                }
            }
        }
        out.push('[');
        rest = after_open;
    }
    out.push_str(rest);
    out
}

fn strip_bare_urls(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    loop {
        let http = rest.find("http://");
        let https = rest.find("https://");
        let next = match (http, https) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) | (None, Some(a)) => Some(a),
            (None, None) => None,
        };
        let Some(pos) = next else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let end = after
            .char_indices()
            .find(|(_, c)| {
                c.is_whitespace()
                    || matches!(c, ')' | '）' | ']' | '】' | '>' | '"' | '\'' | '，' | '。' | '；' | '！' | '？')
            })
            .map(|(i, _)| i)
            .unwrap_or(after.len());
        rest = &after[end..];
    }
    out
}

fn strip_source_citations(input: &str) -> String {
    let mut text = input.to_owned();
    for (open, close) in [("[来源：", "]"), ("[来源:", "]"), ("（来源：", "）"), ("(来源：", ")"), ("(来源:", ")")] {
        loop {
            let Some(start) = text.find(open) else {
                break;
            };
            let after = &text[start + open.len()..];
            let Some(rel_end) = after.find(close) else {
                break;
            };
            let end = start + open.len() + rel_end + close.len();
            text.replace_range(start..end, "");
        }
    }
    text
}

fn simplify_windows_paths(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let is_drive = i + 2 < bytes.len()
            && bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/');
        if is_drive {
            let slice = &input[i..];
            let end = slice
                .char_indices()
                .find(|(_, c)| {
                    c.is_whitespace()
                        || matches!(c, ')' | '）' | ']' | '】' | '"' | '\'' | '`' | '，' | '。' | '；' | '！' | '？')
                })
                .map(|(idx, _)| idx)
                .unwrap_or(slice.len());
            let path = &slice[..end];
            let lower = path.to_ascii_lowercase();
            if lower.contains("\\desktop\\") || lower.contains("/desktop/") {
                out.push_str("桌面文件");
            } else if let Some(name) = path.rsplit(['\\', '/']).find(|s| !s.is_empty()) {
                out.push_str(name);
            } else {
                out.push_str("本地文件");
            }
            i += end;
            continue;
        }
        let ch = input[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn strip_markdown_decorations(input: &str) -> String {
    let mut lines = Vec::new();
    for raw_line in input.lines() {
        let mut line = raw_line.trim_start();
        while let Some(rest) = line.strip_prefix('#') {
            line = rest;
        }
        line = line.trim_start();
        if let Some(rest) = line.strip_prefix("> ") {
            line = rest;
        } else if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            line = rest;
        }
        let cleaned = line
            .replace("**", "")
            .replace("__", "")
            .replace("~~", "")
            .replace('`', "");
        if !cleaned.trim().is_empty() {
            lines.push(cleaned);
        }
    }
    lines.join(" ")
}

fn strip_filename_noise(input: &str) -> String {
    use regex::Regex;
    use std::sync::LazyLock;
    static STAMP_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[-_]?\b\d{8,}(?:[-_]\d{4,6})?\b").unwrap());
    static EXT_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\.(?:md|txt|json|log|exe|zip|jar)(?:\b|$)").unwrap());
    let no_stamp = STAMP_RE.replace_all(input, "");
    EXT_RE.replace_all(&no_stamp, "").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_markdown_links_urls_citations_decorations_and_windows_paths() {
        let display = "### 今日战报\n- **Boss 已倒**：详情见 [攻略页面](https://example.com/guide?a=1) 或 https://foo.bar/baz [来源：灰机wiki]\n> 已保存至 `C:\\Users\\wkey\\Desktop\\report.md`，另一份在 `D:\\data\\notes.txt`。";
        let prepared = prepare_for_tts(display, SpokenStyle::Celebration);
        assert!(!prepared.spoken_text.contains("https://"));
        assert!(!prepared.spoken_text.contains("example.com"));
        assert!(!prepared.spoken_text.contains("来源"));
        assert!(!prepared.spoken_text.contains("**"));
        assert!(!prepared.spoken_text.contains('`'));
        assert!(!prepared.spoken_text.contains("###"));
        assert!(!prepared.spoken_text.contains("C:\\Users"));
        assert!(prepared.spoken_text.contains("攻略页面"));
        assert!(prepared.spoken_text.contains("桌面文件"));
        assert!(prepared.spoken_text.contains("notes"));
        assert!(!prepared.spoken_text.contains(".txt"));
        assert_eq!(prepared.style_instruction, Some("语气明快欣喜、带笑意"));
    }

    #[test]
    fn engine_style_instructions_only_enabled_for_supported_cloud_tts() {
        for style in [
            SpokenStyle::Normal,
            SpokenStyle::UrgentCombat,
            SpokenStyle::Celebration,
            SpokenStyle::GentleReminder,
            SpokenStyle::PlayfulTease,
        ] {
            let sapi = prepare_for_tts_engine("小心身后！", style, "local-sapi", "");
            assert_eq!(sapi.style_instruction, None);
            assert_eq!(sapi.spoken_text, "小心身后！");

            let edge = prepare_for_tts_engine("小心身后！", style, "edge-tts", "");
            assert_eq!(edge.style_instruction, None);

            let bailian = prepare_for_tts_engine("小心身后！", style, "bailian-tts", "cosyvoice-v3.5-plus");
            assert_eq!(bailian.style_instruction, style.instruction());

            let mimo = prepare_for_tts_engine("小心身后！", style, "mimo-tts", "mimo-v2.5-tts-voiceclone");
            assert_eq!(mimo.style_instruction, style.instruction());
        }
    }

    #[test]
    fn preserves_numbers_and_chinese_semantics_after_cleaning() {
        let display = "**第 3 阶段**：HP 降至 `35%` 以下时，注意 **2.5 秒** 后摇。";
        let prepared = prepare_for_tts(display, SpokenStyle::UrgentCombat);
        assert_eq!(prepared.spoken_text, "第 3 阶段：HP 降至 35% 以下时，注意 2.5 秒 后摇。");
        assert_eq!(prepared.style_instruction, Some("语速稍快、语气果断紧迫"));
    }

    #[test]
    fn simplifies_various_windows_paths_and_handles_empty_input() {
        let text = "已导出到 D:\\Games\\Desktop\\summary.md 与 E:/logs/crash-2026.txt";
        let prepared = prepare_for_tts(text, SpokenStyle::GentleReminder);
        assert_eq!(prepared.spoken_text, "已导出到 桌面文件 与 crash-2026");
        assert_eq!(prepared.style_instruction, Some("语气温和舒缓、亲切提醒"));

        let empty = prepare_for_tts("   \n  ", SpokenStyle::PlayfulTease);
        assert!(empty.spoken_text.is_empty());
        assert_eq!(empty.style_instruction, Some("语气俏皮打趣、轻松自然"));
    }

    #[test]
    fn strips_numeric_timestamps_and_extensions_without_touching_versions() {
        let a = prepare_for_tts(
            "已保存桌面文件 GameMate-整理-20261214-210147.md",
            SpokenStyle::Normal,
        );
        assert!(!a.spoken_text.contains("20261214"));
        assert!(!a.spoken_text.contains("210147"));
        assert!(!a.spoken_text.contains(".md"));

        let b = prepare_for_tts(
            "已保存 鸣潮DLSS5适配.md，当前版本 2.3.0 支持 DLSS 4.5",
            SpokenStyle::Normal,
        );
        assert!(!b.spoken_text.contains(".md"));
        assert!(b.spoken_text.contains("鸣潮DLSS5适配"));
        assert!(b.spoken_text.contains("2.3.0"));
        assert!(b.spoken_text.contains("DLSS 4.5"));
    }
}
