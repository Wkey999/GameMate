pub(crate) fn candidate(question: &str) -> Option<&str> {
    let question = question.trim();
    let explicit = ["请帮我记住", "帮我记住", "请记住", "记住"]
        .iter()
        .find_map(|prefix| question.strip_prefix(prefix));
    let text = if let Some(rest) = explicit {
        rest.trim_start_matches([' ', '，', '：', ':', ','])
    } else {
        if question.contains(['?', '？'])
            || ["吗", "吗。", "你呢", "你呢。"]
                .iter()
                .any(|suffix| question.ends_with(suffix))
        {
            return None;
        }
        question
            .split(['，', '。', '；', '！', '\n'])
            .map(str::trim)
            .find(|part| {
                [
                    "以后叫我",
                    "以后请",
                    "以后你",
                    "以后回答",
                    "我希望以后",
                    "我更希望",
                    "我平时",
                    "我通常",
                    "我一般",
                    "我习惯",
                    "我更喜欢",
                    "我比较喜欢",
                    "我喜欢",
                    "我不喜欢",
                ]
                .iter()
                .any(|prefix| part.starts_with(prefix))
            })?
    }
    .trim()
    .trim_end_matches(['。', '！', '!', '；', ';'])
    .trim();

    let temporary = [
        "今天",
        "刚才",
        "刚刚",
        "这一次",
        "这次",
        "暂时",
        "今晚",
        "明天",
        "这周",
        "最近",
        "我朋友",
        "他喜欢",
        "她喜欢",
    ]
    .iter()
    .any(|word| text.contains(word));
    (safe_text(text) && !temporary && !text.contains(['?', '？'])).then_some(text)
}

/// Shared admission gate for auto/manual/migration and legacy prompt fallback.
/// Errors and callers must never log the rejected text.
pub(crate) fn safe_text(text: &str) -> bool {
    (5..=100).contains(&text.chars().count()) && safe_for_quote(text)
}

/// Screen the whole original utterance before extracting shorter quotes. A
/// sensitive marker in another sentence must exclude the entire utterance.
pub(crate) fn safe_for_quote(text: &str) -> bool {
    let lower = text.to_lowercase();
    let sensitive = [
        "密码",
        "口令",
        "验证码",
        "密钥",
        "身份证",
        "银行卡",
        "住址",
        "手机号",
        "api key",
        "api_key",
        "password",
        "token",
        "私钥",
        "凭证",
        "邮箱",
        "家庭住址",
        "地址",
        "真实姓名",
        "护照",
        "社保",
        "医保",
        "车牌",
        "学号",
        "工号",
        "cookie",
        "ip 地址",
        "ip地址",
        "private key",
        "credential",
        "email",
        "e-mail",
        "passport",
        "social security",
        "license plate",
        "real name",
        "home address",
        "full name",
        "student id",
        "employee id",
        "@",
    ]
    .iter()
    .any(|word| lower.contains(word));
    let has_long_number = text
        .split(|ch: char| !ch.is_numeric())
        .any(|part| part.chars().count() >= 7);
    let has_ip = lower
        .split(|ch: char| !ch.is_ascii_hexdigit() && ch != '.' && ch != ':')
        .any(|part| part.trim_matches('.').parse::<std::net::IpAddr>().is_ok());
    !sensitive
        && !has_long_number
        && !has_ip
        && !text.chars().any(char::is_control)
}

pub(crate) fn decision(question: &str) -> Option<bool> {
    match question.trim().trim_end_matches(['。', '！', '!']).trim() {
        "记住" | "记住吧" | "记下来" | "可以记住" | "可以记下来" | "保存这条" | "确认记住" => {
            Some(true)
        }
        "不用记" | "不用记了" | "不用记住" | "别记" | "忘了刚才那条" | "算了不用记"
        | "算了，不用记" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_stable_player_preferences_without_grabbing_transient_or_sensitive_details() {
        assert_eq!(candidate("以后叫我大肥鱼。"), Some("以后叫我大肥鱼"));
        assert_eq!(
            candidate("我平时喜欢听轻音乐。"),
            Some("我平时喜欢听轻音乐")
        );
        assert_eq!(
            candidate("请帮我记住：回复尽量先给结论。"),
            Some("回复尽量先给结论")
        );
        for ordinary in [
            "今天有点累",
            "我喜欢你刚才那句",
            "我喜欢猫，你呢？",
            "请记住我的密码是 1234567",
            "我朋友喜欢法环",
        ] {
            assert_eq!(candidate(ordinary), None, "{ordinary}");
        }
    }

    #[test]
    fn requires_explicit_memory_decisions() {
        assert_eq!(decision("记住。"), Some(true));
        assert_eq!(decision("不用记"), Some(false));
        for ordinary in ["好", "嗯", "知道了", "记住？", "我不确定你该不该记住"] {
            assert_eq!(decision(ordinary), None);
        }
    }
}
