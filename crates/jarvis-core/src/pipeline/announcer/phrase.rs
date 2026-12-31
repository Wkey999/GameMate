//! 播报口语生成：敏感脱敏、零模型人设模板、快模型提示词与输出校验。
use super::arbiter::{AnnouncerCategory, EventBatch};
use crate::protocol::AnnouncerVerbosity;
use std::sync::OnceLock;

pub const MAX_SPOKEN_CHARS: usize = 36;
pub const MAX_SNIPPET_CHARS: usize = 80;

fn pattern(slot: &'static OnceLock<regex::Regex>, pattern: &str) -> &'static regex::Regex {
    slot.get_or_init(|| regex::Regex::new(pattern).expect("static announcer regex"))
}

fn is_sensitive_json_key(key: &str) -> bool {
    let norm: String = key
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | ' ' | '\t'))
        .flat_map(|c| c.to_lowercase())
        .collect();
    if norm.is_empty() {
        return false;
    }
    matches!(
        norm.as_str(),
        "authorization"
            | "auth"
            | "authtoken"
            | "token"
            | "accesstoken"
            | "refreshtoken"
            | "idtoken"
            | "csrftoken"
            | "sessiontoken"
            | "apikey"
            | "accesskey"
            | "secret"
            | "secretkey"
            | "clientsecret"
            | "password"
            | "passwd"
            | "pwd"
            | "passphrase"
            | "cookie"
            | "setcookie"
            | "privatekey"
            | "sessionkey"
            | "credential"
            | "credentials"
            | "bearer"
            | "验证码"
            | "校验码"
            | "动态码"
            | "密码"
            | "口令"
            | "支付密码"
    ) || norm.contains("authorization")
        || norm.contains("token")
        || norm.contains("secret")
        || norm.contains("password")
        || norm.contains("passwd")
        || norm.contains("apikey")
        || norm.contains("accesskey")
        || norm.contains("privatekey")
        || norm.contains("sessionkey")
        || norm.contains("cookie")
        || norm.contains("credential")
        || norm.ends_with("pwd")
        || norm.contains("验证码")
        || norm.contains("校验码")
        || norm.contains("动态码")
        || norm.contains("密码")
        || norm.contains("口令")
}

/// 递归遍历 JSON 值，将任意敏感键的整个值（含空格、数组或嵌套对象）替换为 `[REDACTED]`。
fn redact_json_value(value: &mut serde_json::Value) -> bool {
    let mut changed = false;
    match value {
        serde_json::Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if is_sensitive_json_key(k) {
                    *v = serde_json::Value::String("[REDACTED]".into());
                    changed = true;
                } else if redact_json_value(v) {
                    changed = true;
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items.iter_mut() {
                if redact_json_value(item) {
                    changed = true;
                }
            }
        }
        serde_json::Value::String(s) => {
            let trimmed = s.trim();
            if (trimmed.starts_with('{') && trimmed.ends_with('}'))
                || (trimmed.starts_with('[') && trimmed.ends_with(']'))
            {
                if let Ok(mut nested) = serde_json::from_str::<serde_json::Value>(trimmed)
                    && redact_json_value(&mut nested)
                    && let Ok(serialized) = serde_json::to_string(&nested)
                {
                    *s = serialized;
                    changed = true;
                }
            }
        }
        _ => {}
    }
    changed
}

/// 扫描文本中的完整或内嵌 JSON 对象/数组，对其中的敏感键执行递归全值遮蔽。
fn redact_embedded_json(input: &str) -> String {
    if !input.contains('{') && !input.contains('[') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < bytes.len() {
        let ch = bytes[i];
        if ch == b'{' || ch == b'[' {
            let mut stream = serde_json::Deserializer::from_str(&input[i..])
                .into_iter::<serde_json::Value>();
            if let Some(Ok(mut val)) = stream.next() {
                let consumed = stream.byte_offset();
                if consumed > 0
                    && matches!(
                        val,
                        serde_json::Value::Object(_) | serde_json::Value::Array(_)
                    )
                    && redact_json_value(&mut val)
                    && let Ok(serialized) = serde_json::to_string(&val)
                {
                    out.push_str(&serialized);
                    i += consumed;
                    continue;
                }
            }
        }
        if let Some(c) = input[i..].chars().next() {
            out.push(c);
            i += c.len_utf8();
        } else {
            break;
        }
    }
    out
}

/// 对文本做敏感信息脱敏（递归 JSON 敏感键全值遮蔽 / 完整 Authorization 与带空格引号凭据 /
/// 验证码 / 密码 / key=value / 短凭据 / 长密钥 / 手机号 / 身份证 / 银行卡，兼容中文紧邻数字无空格场景）。
pub fn redact_sensitive(raw: &str) -> String {
    static AUTH_HEADER: OnceLock<regex::Regex> = OnceLock::new();
    static QUOTED_SECRET_KV: OnceLock<regex::Regex> = OnceLock::new();
    static SECRET_KV: OnceLock<regex::Regex> = OnceLock::new();
    static SHORT_PREFIX_CRED: OnceLock<regex::Regex> = OnceLock::new();
    static LONG_TOKEN: OnceLock<regex::Regex> = OnceLock::new();
    static ID_CARD: OnceLock<regex::Regex> = OnceLock::new();
    static BANK_CARD: OnceLock<regex::Regex> = OnceLock::new();
    static PHONE: OnceLock<regex::Regex> = OnceLock::new();

    let text = raw.replace(['\r', '\n', '\t'], " ");
    // 1) 递归遮蔽 JSON 对象/数组中的所有敏感键整值（含空格如 "Bearer demo123"、"ab cd" 与多层嵌套）。
    let text = redact_embedded_json(&text);
    // 2) 非 JSON 文本中优先遮蔽完整 Authorization: Bearer/Basic/Token ... 头。
    let text = pattern(
        &AUTH_HEADER,
        r#"(?i)\bauthorization\s*[:=]\s*(?:bearer|basic|token|digest)\s+[^\s,;"'}\]）】]+"#,
    )
    .replace_all(&text, "Authorization: [REDACTED]");
    // 3) 优先遮蔽带引号的敏感键值对（允许引号内含空格，兼容半截 JSON 与普通文本）。
    let text = pattern(
        &QUOTED_SECRET_KV,
        r#"(?i)(['"`]?(?:验证码|校验码|动态码|密码|口令|支付密码|password|passwd|pwd|token|access[\s_-]?token|refresh[\s_-]?token|secret|api[\s_-]?key|access[\s_-]?key|auth[\s_-]?token|authorization|cookie|private[\s_-]?key|session[\s_-]?key)['"`]?\s*[:：=]\s*)(?:"([^"]*)"|'([^']*)')"#,
    )
    .replace_all(&text, |caps: &regex::Captures| {
        let prefix = &caps[1];
        format!("{prefix}\"[REDACTED]\"")
    });
    // 4) 常规无引号单 token 键值对兜底（保留已生成的 [REDACTED] 标记不被重复破坏）。
    let text = pattern(
        &SECRET_KV,
        r#"(?i)(验证码|校验码|动态码|密码|口令|支付密码|password|passwd|pwd|token|secret|api[\s_-]?key|access[\s_-]?key|auth[\s_-]?token|authorization|bearer|basic|cookie|private[\s_-]?key|session[\s_-]?key)['"`]?\s*(?:[:：=]|是为|是|为)?\s*['"`]?\s*([^\s，。、；！？,;!?'"`”’）】}\]]+)"#,
    )
    .replace_all(&text, |caps: &regex::Captures| {
        if caps[2].starts_with("[REDACTED") {
            caps[0].to_string()
        } else {
            format!("{}***", &caps[1])
        }
    });
    let text = pattern(
        &SHORT_PREFIX_CRED,
        r"(?i)\b(?:sk|pk|rk|ghp|gho|ghu|ghs|xoxb|xoxp|ak|eyJ)[A-Za-z0-9_\-\.]{6,}\b",
    )
    .replace_all(&text, "***");
    let text = pattern(&LONG_TOKEN, r"[A-Za-z0-9_\-]{24,}").replace_all(&text, "***");
    // 使用非数字边界而非 \b，以兼容中文紧邻数字（如「身份证110101...已核验」「电话13812345678请查收」）。
    let id_re = pattern(&ID_CARD, r"(?P<l>^|[^0-9])\d{17}[\dXx](?P<r>[^0-9]|$)");
    let text = id_re.replace_all(&text, "${l}***${r}");
    let text = id_re.replace_all(&text, "${l}***${r}");
    let bank_re = pattern(&BANK_CARD, r"(?P<l>^|[^0-9])\d{16,19}(?P<r>[^0-9]|$)");
    let text = bank_re.replace_all(&text, "${l}***${r}");
    let text = bank_re.replace_all(&text, "${l}***${r}");
    let phone_re = pattern(&PHONE, r"(?P<l>^|[^0-9])1[3-9]\d{9}(?P<r>[^0-9]|$)");
    let text = phone_re.replace_all(&text, "${l}1**********${r}");
    let text = phone_re.replace_all(&text, "${l}1**********${r}");
    // 剩余控制字符与多余空白折叠。
    let cleaned: String = text
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    cleaned.trim().to_string()
}

/// 截断到 `max` 个字符（按字符而非字节），超长补省略号。
pub fn truncate_chars(text: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    if max == 1 {
        return "…".into();
    }
    let mut out: String = text.chars().take(max - 1).collect();
    out.push('…');
    out
}

/// 脱敏并截断后的摘要；空串返回 None。
pub fn sanitize_snippet(raw: &str, max_chars: usize) -> Option<String> {
    let redacted = redact_sensitive(raw);
    if redacted.is_empty() {
        None
    } else {
        Some(truncate_chars(&redacted, max_chars))
    }
}

/// 把 `who` 限制在模板里的安全长度，避免超长来源名挤掉正文。
fn who(source_display: &str, source_id: &str) -> String {
    let raw = if source_display.trim().is_empty() {
        source_id.trim()
    } else {
        source_display.trim()
    };
    truncate_chars(&redact_sensitive(raw), 10)
}

/// 零模型搭档人设模板：≤36 字、单句、无敏感正文。
pub fn template_line(
    batch: &EventBatch,
    source_display: &str,
    verbosity: AnnouncerVerbosity,
    simulated: bool,
) -> String {
    let who = who(source_display, &batch.source_id);
    let count = batch.count.max(1);
    let snippet = batch
        .snippet()
        .map(|s| truncate_chars(&redact_sensitive(s), 16))
        .filter(|s| !s.is_empty());
    let line = match (verbosity, batch.category) {
        (AnnouncerVerbosity::Brief, AnnouncerCategory::Approval) => {
            if batch.reminder {
                format!("还在等你确认，{who}。")
            } else {
                format!("{who}要确认。")
            }
        }
        (AnnouncerVerbosity::Brief, AnnouncerCategory::Failure) => format!("{who}出错。"),
        (AnnouncerVerbosity::Brief, AnnouncerCategory::TaskDone) => format!("{who}完成。"),
        (AnnouncerVerbosity::Brief, AnnouncerCategory::ImNotice) => {
            format!("{who}{count}条新消息。")
        }
        (AnnouncerVerbosity::Brief, AnnouncerCategory::SystemNotice) => format!("{who}有新提醒。"),
        (_, AnnouncerCategory::Approval) => {
            if batch.reminder {
                format!("{who}还在等你确认。")
            } else {
                format!("{who}在等你确认。")
            }
        }
        (_, AnnouncerCategory::Failure) => match batch.project_hint() {
            Some(project) if !project.trim().is_empty() => {
                let project = truncate_chars(&redact_sensitive(project), 10);
                format!("{who}在{project}里出错了。")
            }
            _ => format!("{who}执行出错了。"),
        },
        (_, AnnouncerCategory::TaskDone) => {
            if count > 1 {
                format!("{who}完成了{count}项任务。")
            } else if let Some(project) = batch.project_hint().filter(|p| !p.trim().is_empty()) {
                let project = truncate_chars(&redact_sensitive(project), 10);
                format!("{who}的{project}任务做完了。")
            } else {
                format!("{who}的任务做完了。")
            }
        }
        (_, AnnouncerCategory::ImNotice) => match snippet {
            Some(text) => format!("{who}：{text}"),
            None => {
                if count > 1 {
                    format!("{who}来了{count}条新消息。")
                } else {
                    format!("{who}来了一条新消息。")
                }
            }
        },
        (_, AnnouncerCategory::SystemNotice) => match snippet {
            Some(text) => format!("{who}：{text}"),
            None => format!("{who}有新提醒。"),
        },
    };
    let line = if simulated {
        format!("测试播报：{line}")
    } else {
        line
    };
    truncate_chars(&line, MAX_SPOKEN_CHARS)
}

/// 构造快模型提示词。`snippet` 只有已授权的来源才会传入。
pub fn fast_model_prompt(batch: &EventBatch, source_display: &str, verbosity: AnnouncerVerbosity) -> String {
    let who = who(source_display, &batch.source_id);
    let category = match batch.category {
        AnnouncerCategory::Approval => {
            if batch.reminder {
                "审批仍在等待确认（提醒补播）"
            } else {
                "审批请求等待用户确认"
            }
        }
        AnnouncerCategory::Failure => "任务执行失败",
        AnnouncerCategory::TaskDone => "任务完成",
        AnnouncerCategory::ImNotice => "即时消息通知",
        AnnouncerCategory::SystemNotice => "系统通知",
    };
    let detail = match batch.snippet() {
        Some(s) => truncate_chars(&redact_sensitive(s), MAX_SNIPPET_CHARS),
        None => "（未附带具体正文，只自然播报来源与有新消息或任务完成，不要说无法读取或未授权）".into(),
    };
    let length_hint = match verbosity {
        AnnouncerVerbosity::Brief => "尽量短，不超过20个字",
        _ => "不超过36个字",
    };
    format!(
        "你是桌面播报官。用一句自然、口语化的中文播报下面的事件，{length_hint}，只输出这一句话，不要引号、括号、Markdown 或换行，不要编造细节。\n类别：{category}\n来源：{who}\n条数：{}\n摘要：{detail}",
        batch.count.max(1)
    )
}

/// 校验快模型输出：单句、≤36 字、无代码/标记/换行，且再次脱敏。
pub fn validate_fast_line(raw: &str) -> Option<String> {
    let line = raw.trim().trim_matches(['"', '“', '”', '「', '」', '\'', '`']);
    if line.is_empty() || line.contains(['\n', '\r', '<', '>', '{', '}', '[', ']', '|', '`']) {
        return None;
    }
    if line.chars().count() > MAX_SPOKEN_CHARS {
        return None;
    }
    let redacted = redact_sensitive(line);
    if redacted.is_empty() || redacted.chars().count() > MAX_SPOKEN_CHARS {
        return None;
    }
    Some(redacted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::announcer::arbiter::AnnouncerEvent;

    fn batch(category: AnnouncerCategory, count: u32, snippet: Option<&str>) -> EventBatch {
        let mut events = Vec::new();
        for i in 0..count.max(1) {
            events.push(AnnouncerEvent {
                source_kind: "hook".into(),
                source_id: "codex".into(),
                event_id: format!("e{i}"),
                session_id: None,
                turn_id: None,
                approval_id: None,
                category,
                created_at_ms: 0,
                expires_at_ms: 120_000,
                project_hint: None,
                sanitized_snippet: snippet.map(str::to_string),
                simulated: false,
            });
        }
        EventBatch {
            events,
            category,
            source_kind: "hook".into(),
            source_id: "codex".into(),
            count: count.max(1),
            first_at_ms: 0,
            ready_at_ms: 3_000,
            approval_id: None,
            reminder: false,
            simulated: false,
        }
    }

    #[test]
    fn sensitive_values_are_redacted_including_cn_adjacent_digits_kv_and_short_creds() {
        let raw = "验证码 839201，密码：hunter2，token=sk-abcdefghijklmnopqrstuvwxyz012345，电话 13812345678";
        let out = redact_sensitive(raw);
        assert!(!out.contains("839201"), "{out}");
        assert!(!out.contains("hunter2"), "{out}");
        assert!(!out.contains("sk-abcdefghijklmnopqrstuvwxyz012345"), "{out}");
        assert!(!out.contains("13812345678"), "{out}");
        assert!(out.contains("***"), "{out}");

        // 中文紧邻数字无空格场景。
        let cn = "您的验证码654321有效，手机号13987654321请查收，身份证110101199001011234和卡号6222021234567890123已核验";
        let cn_out = redact_sensitive(cn);
        assert!(!cn_out.contains("654321"), "{cn_out}");
        assert!(!cn_out.contains("13987654321"), "{cn_out}");
        assert!(!cn_out.contains("110101199001011234"), "{cn_out}");
        assert!(!cn_out.contains("6222021234567890123"), "{cn_out}");

        // 常见 key=value 与短凭据前缀。
        let kv = "password=abc123 api_key=k9988 secret=xyz789 token=short99 sk-abc12345 ghp_12345678";
        let kv_out = redact_sensitive(kv);
        assert!(!kv_out.contains("abc123"), "{kv_out}");
        assert!(!kv_out.contains("k9988"), "{kv_out}");
        assert!(!kv_out.contains("xyz789"), "{kv_out}");
        assert!(!kv_out.contains("short99"), "{kv_out}");
        assert!(!kv_out.contains("sk-abc12345"), "{kv_out}");
        assert!(!kv_out.contains("ghp_12345678"), "{kv_out}");

        // JSON / 带引号键值对与嵌套短凭据。
        let json_like = r#"{"token":"demo123","nested":{"api_key": "abc123", "secret":"xyz", "pwd": "p99"}}"#;
        let json_out = redact_sensitive(json_like);
        assert!(!json_out.contains("demo123"), "{json_out}");
        assert!(!json_out.contains("abc123"), "{json_out}");
        assert!(!json_out.contains("xyz"), "{json_out}");
        assert!(!json_out.contains("p99"), "{json_out}");
        assert!(json_out.contains("[REDACTED]"), "{json_out}");

        // 含空格 JSON 凭据与普通文本 Authorization: Bearer/Basic 头。
        let auth_json = r#"{"authorization":"Bearer demo123","nested":{"password":"ab cd"}}"#;
        let auth_json_out = redact_sensitive(auth_json);
        assert!(!auth_json_out.contains("demo123"), "{auth_json_out}");
        assert!(!auth_json_out.contains("Bearer"), "{auth_json_out}");
        assert!(!auth_json_out.contains("ab"), "{auth_json_out}");
        assert!(!auth_json_out.contains("cd"), "{auth_json_out}");

        let plain_auth = r#"请求头 Authorization: Bearer demo123 且 password="ab cd" 失败"#;
        let plain_auth_out = redact_sensitive(plain_auth);
        assert!(!plain_auth_out.contains("demo123"), "{plain_auth_out}");
        assert!(!plain_auth_out.contains("ab cd"), "{plain_auth_out}");
    }

    #[test]
    fn event_ingestion_to_fast_model_prompt_never_leaks_json_auth_or_spaced_password() {
        let payload = serde_json::json!({
            "hook_event_name": "Stop",
            "session_id": 42,
            "message": r#"{"authorization":"Bearer demo123","nested":{"password":"ab cd"}}"#
        });
        let event = crate::pipeline::announcer::hook_install::hook_payload_to_event(
            "codex",
            &payload,
            1_000,
            60_000,
        )
        .expect("Stop 事件应映射为 AnnouncerEvent");
        let b = EventBatch {
            events: vec![event],
            category: AnnouncerCategory::TaskDone,
            source_kind: "hook".into(),
            source_id: "codex".into(),
            count: 1,
            first_at_ms: 1_000,
            ready_at_ms: 1_000,
            approval_id: None,
            reminder: false,
            simulated: false,
        };
        let prompt = fast_model_prompt(&b, "Codex CLI", AnnouncerVerbosity::Normal);
        assert!(!prompt.contains("demo123"), "prompt 不得残留 demo123: {prompt}");
        assert!(!prompt.contains("Bearer"), "prompt 不得残留 Bearer: {prompt}");
        assert!(!prompt.contains("\"ab cd\""), "prompt 不得残留带空格密码: {prompt}");
        assert!(
            !prompt.contains("ab") && !prompt.contains("cd"),
            "prompt 不得残留密码片段 ab 或 cd: {prompt}"
        );
        assert!(prompt.contains("[REDACTED]"), "prompt 应含 [REDACTED]: {prompt}");
    }

    #[test]
    fn template_lines_never_exceed_36_chars() {
        let long = "这是一段非常非常长的摘要文本，用来确认模板一定会截断到三十六个字以内不会超长";
        for category in [
            AnnouncerCategory::Approval,
            AnnouncerCategory::Failure,
            AnnouncerCategory::TaskDone,
            AnnouncerCategory::ImNotice,
            AnnouncerCategory::SystemNotice,
        ] {
            for verbosity in [AnnouncerVerbosity::Normal, AnnouncerVerbosity::Brief] {
                let line = template_line(
                    &batch(category, 3, Some(long)),
                    "一个特别特别长的来源名称",
                    verbosity,
                    true,
                );
                assert!(line.chars().count() <= MAX_SPOKEN_CHARS, "{line}");
                assert!(!line.contains('\n'));
            }
        }
    }

    #[test]
    fn source_count_only_template_never_mentions_body() {
        let b = batch(AnnouncerCategory::ImNotice, 2, None);
        let line = template_line(&b, "微信", AnnouncerVerbosity::Normal, false);
        assert!(line.contains("2条"), "{line}");
        assert!(line.chars().count() <= MAX_SPOKEN_CHARS);
    }

    #[test]
    fn fast_line_validation_rejects_bad_output() {
        assert_eq!(validate_fast_line("「好，任务做完了。」").as_deref(), Some("好，任务做完了。"));
        assert!(validate_fast_line("line1\nline2").is_none());
        assert!(validate_fast_line(&"字".repeat(37)).is_none());
        assert!(validate_fast_line("{\"a\":1}").is_none());
        assert!(validate_fast_line("   ").is_none());
    }
}
