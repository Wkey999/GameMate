//! Directed-speech gate: filters barge-in stop commands, pure self-talk exclamations,
//! and enforces wake-name addressing when co-op voice chat (Discord/KOOK/YY) is active.

use crate::protocol::{AudioConfig, ListeningMode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UtteranceDecision {
    BargeInStop,
    IgnoreSelfTalk,
    IgnoreNotAddressed,
    Ask(String),
}

const STOP_WORDS: &[&str] = &[
    "停",
    "停下",
    "停一下",
    "先停",
    "闭嘴",
    "别说了",
    "不要说了",
    "安静",
    "stop",
];

const CASUAL_STOP_WORDS: &[&str] = &[
    "停",
    "停下",
    "停一下",
    "先停",
    "先停一下",
    "闭嘴",
    "别说了",
    "不要说了",
    "别播了",
    "停止播报",
    "stop",
];

const SELF_TALK_EXCLAMATIONS: &[&str] = &[
    "卧槽", "我草", "靠", "啊", "哎", "牛逼", "寄了", "妈呀", "我去",
];

const FILLER_SYLLABLES: &[char] = &['嗯', '呃', '额', '唔', '呐'];
pub const MIC_CHECK_REPLY_ZH: &str = "听得到。";
pub const MIC_CHECK_REPLY_EN: &str = "Yes, I can hear you.";

pub fn mic_check_reply(question: &str) -> Option<&'static str> {
    match normalize_for_match(question).as_str() {
        "听得到吗"
        | "听得见吗"
        | "能听见吗"
        | "能听到吗"
        | "你能听到吗"
        | "听得到我说话吗"
        | "你听得到我说话吗"
        | "能听见我说话吗"
        | "能听到我说话吗"
        | "能听得到我说话吗"
        | "说话没反应"
        | "说话没反应呢"
        | "试麦" => Some(MIC_CHECK_REPLY_ZH),
        "can you hear me" | "do you hear me" | "mic check" | "microphone check" => {
            Some(MIC_CHECK_REPLY_EN)
        }
        _ => None,
    }
}

fn normalize_for_match(input: &str) -> String {
    input
        .trim()
        .trim_matches(|c: char| {
            c.is_ascii_punctuation() || matches!(c, '，' | '。' | '！' | '？' | '、' | '～' | ' ')
        })
        .to_ascii_lowercase()
}

/// Repair known ASR variants only when they address the configured companion at the start.
pub(crate) fn normalize_voice_wake_name(text: &str, wake_name: &str) -> Option<String> {
    let wake_name = wake_name.trim();
    if wake_name != "大肥鱼" {
        return None;
    }
    let text = text.trim_start();
    ["大飞鱼", "大飞云"].into_iter().find_map(|alias| {
        let rest = text.strip_prefix(alias)?;
        (rest.is_empty() || rest.starts_with(is_wake_separator))
            .then(|| format!("{wake_name}{rest}"))
    })
}

fn is_wake_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            ',' | '，' | '：' | ':' | '、' | '。' | '！' | '？' | '.' | '!' | '?'
        )
}

pub fn evaluate_utterance(
    raw_text: &str,
    cfg: &AudioConfig,
    coop_voice_active: bool,
) -> UtteranceDecision {
    evaluate(raw_text, cfg, coop_voice_active, false, false)
}

pub(crate) fn evaluate_casual_utterance(
    raw_text: &str,
    cfg: &AudioConfig,
    coop_voice_active: bool,
    typed: bool,
) -> UtteranceDecision {
    evaluate(raw_text, cfg, coop_voice_active, true, typed)
}

fn evaluate(
    raw_text: &str,
    cfg: &AudioConfig,
    coop_voice_active: bool,
    casual: bool,
    typed: bool,
) -> UtteranceDecision {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return UtteranceDecision::IgnoreSelfTalk;
    }

    let norm = normalize_for_match(trimmed);
    let wake = cfg.wake_name.trim();
    let addressed = trimmed
        .strip_prefix(wake)
        .filter(|_| !wake.is_empty())
        .map(|rest| rest.trim_start_matches(is_wake_separator).trim());
    // These are addressed media commands; the stop substring must not swallow them.
    let command = normalize_for_match(addressed.unwrap_or(trimmed));
    let music_control = matches!(command.as_str(), "暂停一下音乐" | "停一下歌")
        || crate::tools::media::is_music_stop_command(&command);
    let is_stop = command != "安静一天" && !music_control && if casual {
        CASUAL_STOP_WORDS.contains(&command.as_str())
    } else {
        STOP_WORDS.contains(&norm.as_str())
            || (norm.chars().count() <= 8
                && STOP_WORDS
                    .iter()
                    .any(|&w| w.chars().count() >= 2 && norm.contains(w)))
    };
    if is_stop {
        return UtteranceDecision::BargeInStop;
    }

    if typed {
        return UtteranceDecision::Ask(
            addressed
                .filter(|rest| !rest.is_empty())
                .unwrap_or(trimmed)
                .to_string(),
        );
    }

    if SELF_TALK_EXCLAMATIONS.iter().any(|&w| norm == w) || is_filler_only(&norm) {
        return UtteranceDecision::IgnoreSelfTalk;
    }

    let require_wake = cfg.mode == ListeningMode::WakeNameOnly
        || (cfg.auto_protect_coop_voice && coop_voice_active);

    if require_wake && !wake.is_empty() {
        if let Some(idx) = trimmed.find(wake) {
            let after = trimmed[idx + wake.len()..]
                .trim_start_matches(is_wake_separator)
                .trim();
            if after.is_empty() {
                return UtteranceDecision::IgnoreNotAddressed;
            }
            if !casual && is_filler_only(&normalize_for_match(after)) {
                return UtteranceDecision::IgnoreSelfTalk;
            }
            return UtteranceDecision::Ask(after.to_string());
        }
        return UtteranceDecision::IgnoreNotAddressed;
    }

    // Even in auto mode, strip optional leading wake name if present for cleaner retrieval.
    if let Some(cleaned) = addressed.filter(|rest| !rest.is_empty()) {
        if !casual && is_filler_only(&normalize_for_match(cleaned)) {
            return UtteranceDecision::IgnoreSelfTalk;
        }
        return UtteranceDecision::Ask(cleaned.to_string());
    }

    UtteranceDecision::Ask(trimmed.to_string())
}

fn is_filler_only(normalized: &str) -> bool {
    let mut has_filler = false;
    for ch in normalized.chars() {
        if ch.is_whitespace() || matches!(ch, '，' | '。' | '、' | '…' | ',' | '.') {
            continue;
        }
        if !FILLER_SYLLABLES.contains(&ch) {
            return false;
        }
        has_filler = true;
    }
    has_filler
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn casual_acknowledgements_are_not_stop_commands() {
        let cfg = AudioConfig {
            wake_name: "大肥鱼".to_string(),
            ..AudioConfig::default()
        };
        for phrase in ["知道了", "我知道了", "行了", "好了", "等一下", "这太好了"]
        {
            assert_eq!(
                evaluate_casual_utterance(phrase, &cfg, false, false),
                UtteranceDecision::Ask(phrase.to_string())
            );
            assert_eq!(
                evaluate_utterance(phrase, &cfg, false),
                UtteranceDecision::Ask(phrase.to_string())
            );
        }
        assert_eq!(
            evaluate_casual_utterance("大肥鱼，闭嘴", &cfg, false, false),
            UtteranceDecision::BargeInStop
        );
        assert_eq!(
            evaluate_casual_utterance("嗯", &cfg, false, true),
            UtteranceDecision::Ask("嗯".to_string())
        );
        assert_eq!(
            evaluate_casual_utterance("嗯", &cfg, false, false),
            UtteranceDecision::IgnoreSelfTalk
        );
    }

    #[test]
    fn voice_wake_name_accepts_observed_aliases_only_at_the_start() {
        let exact = normalize_voice_wake_name("大飞云。水鸟乱舞怎么躲？", "大肥鱼").unwrap();
        let cfg = AudioConfig {
            wake_name: "大肥鱼".into(),
            mode: ListeningMode::WakeNameOnly,
            ..Default::default()
        };
        assert_eq!(
            evaluate_utterance(&exact, &cfg, false),
            UtteranceDecision::Ask("水鸟乱舞怎么躲？".into())
        );
        assert_eq!(
            normalize_voice_wake_name("大飞鱼", "大肥鱼").as_deref(),
            Some("大肥鱼")
        );
        assert!(normalize_voice_wake_name("我叫大飞鱼", "大肥鱼").is_none());
        assert!(normalize_voice_wake_name("大飞云海", "大肥鱼").is_none());
        assert!(normalize_voice_wake_name("大飞鱼，听得到吗", "贾维斯").is_none());
    }

    #[test]
    fn ignores_filler_but_keeps_questions_and_addressing_rules() {
        let cfg = AudioConfig::default();
        for utterance in ["呃。", "嗯……嗯", "贾维斯，嗯。"] {
            assert_eq!(
                evaluate_utterance(utterance, &cfg, false),
                UtteranceDecision::IgnoreSelfTalk
            );
        }
        assert!(matches!(
            evaluate_utterance("嗯，这个护符在哪？", &cfg, false),
            UtteranceDecision::Ask(_)
        ));
        assert_eq!(
            evaluate_utterance("Can you hear me?", &cfg, true),
            UtteranceDecision::IgnoreNotAddressed
        );
        let UtteranceDecision::Ask(q) = evaluate_utterance("贾维斯，听得到我说话吗？", &cfg, true)
        else {
            panic!("an addressed mic check should pass the gate");
        };
        assert_eq!(mic_check_reply(&q), Some(MIC_CHECK_REPLY_ZH));
        assert_eq!(
            mic_check_reply("Can you hear me."),
            Some(MIC_CHECK_REPLY_EN)
        );
        assert_eq!(
            mic_check_reply("听得到我说话吗，顺便告诉我这个护符在哪"),
            None
        );
    }

    #[test]
    fn barge_in_and_self_talk_are_handled_first() {
        let cfg = AudioConfig::default();
        assert_eq!(
            evaluate_utterance("闭嘴！", &cfg, false),
            UtteranceDecision::BargeInStop
        );
        assert_eq!(
            evaluate_utterance("stop", &cfg, true),
            UtteranceDecision::BargeInStop
        );
        assert_eq!(
            evaluate_utterance("哥们别说了", &cfg, false),
            UtteranceDecision::BargeInStop
        );
        assert_eq!(
            evaluate_utterance("停一下！", &cfg, false),
            UtteranceDecision::BargeInStop
        );
        assert_eq!(
            evaluate_utterance("卧槽！", &cfg, false),
            UtteranceDecision::IgnoreSelfTalk
        );
    }

    #[test]
    fn coop_voice_enforces_wake_name_while_solo_passes_through() {
        let cfg = AudioConfig::default();
        assert_eq!(
            evaluate_utterance("左边的怪先打吗", &cfg, true),
            UtteranceDecision::IgnoreNotAddressed
        );
        assert_eq!(
            evaluate_utterance("贾维斯，这瓶药水能给涅斐丽喝吗", &cfg, true),
            UtteranceDecision::Ask("这瓶药水能给涅斐丽喝吗".to_string())
        );
        assert_eq!(
            evaluate_utterance("这瓶药水能给涅斐丽喝吗", &cfg, false),
            UtteranceDecision::Ask("这瓶药水能给涅斐丽喝吗".to_string())
        );
    }
}
