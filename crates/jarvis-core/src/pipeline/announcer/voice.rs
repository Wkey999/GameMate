//! 语音口头动态调频：仅在真实用户话轮入口识别，单轮 Rig ToolSet 校验原话与代次，
//! 走预期 revision 乐观锁原子落盘（落盘成功后再清来源队列，失败回滚不假报成功，过期代次不播确认）。
//! 通知正文永不进入这里。
use super::*;
use crate::pipeline::{fc, JarvisRuntime};
use crate::protocol::QaEvidenceRecord;
use rig_agent::tool::ToolSet;
use rig_core::{
    message::ToolName,
    tool::{DynamicTool, ToolContext, ToolOutput},
};
use serde_json::{Value, json};

const TOOL_NAME: &str = "set_announcer_control";

fn clean(q: &str) -> &str {
    q.trim().trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, '。' | '！' | '!' | '，' | ',' | '~' | '～')
    })
}

fn looks_like_question(q: &str) -> bool {
    q.contains('?')
        || q.contains('？')
        || q.ends_with('吗')
        || q.ends_with('呢')
        || ["怎么", "为什么", "能不能", "可以吗", "是不是", "什么"]
            .iter()
            .any(|w| q.contains(w))
        || ["他说", "她说", "我说过", "比如", "例如", "举例", "不要提醒", "别提醒"]
            .iter()
            .any(|w| q.contains(w))
}

fn has_negation_before(text: &str, keyword: &str) -> bool {
    let Some(idx) = text.find(keyword) else {
        return false;
    };
    let prefix = &text[..idx];
    ["不要", "不用", "不必", "不是", "别", "不准", "取消"]
        .iter()
        .any(|neg| prefix.ends_with(neg) || prefix.contains(neg))
}

fn looks_like_content_rewrite_request(text: &str) -> bool {
    [
        "这段", "这句", "这个", "文案", "文章", "内容", "复述", "改写", "总结", "帮我", "翻译",
        "润色", "把", "那段",
    ]
    .iter()
    .any(|w| text.contains(w))
}

fn matches_brief_preference_command(text: &str) -> bool {
    if looks_like_content_rewrite_request(text) {
        return false;
    }
    let normalized = text
        .trim_end_matches(['吧', '啊', '呀', '哦', '哈'])
        .trim();
    const EXACT_PHRASES: &[&str] = &[
        "说短点",
        "说简短点",
        "简短一点",
        "简短点",
        "简短一些",
        "以后说短点",
        "以后说简短点",
        "以后简短一点",
        "以后简短点",
        "以后简短一些",
        "以后都说短点",
        "以后播报说短点",
        "以后播报简短点",
        "以后播报简短一点",
        "播报说短点",
        "播报简短点",
        "播报简短一点",
        "播报简短一些",
        "通知说短点",
        "通知简短点",
        "通知简短一点",
        "提醒说短点",
        "提醒简短一点",
        "你以后说短点",
        "你以后简短一点",
        "说话说短点",
        "说话简短一点",
    ];
    EXACT_PHRASES.contains(&normalized)
}

fn parse_cn_or_digits(raw: &str) -> Option<i64> {
    match raw.trim() {
        "半" => Some(30),
        "一" => Some(1),
        "两" | "二" => Some(2),
        "三" => Some(3),
        "四" => Some(4),
        "五" => Some(5),
        "六" => Some(6),
        "七" => Some(7),
        "八" => Some(8),
        "九" => Some(9),
        "十" => Some(10),
        "十五" => Some(15),
        "二十" => Some(20),
        "三十" => Some(30),
        "四十五" => Some(45),
        "六十" => Some(60),
        "九十" => Some(90),
        "一百二十" => Some(120),
        n => n.parse::<i64>().ok(),
    }
}

/// 来源口语名 → 稳定 source_id。
pub fn resolve_source(raw: &str) -> Option<String> {
    let key = raw.trim().to_ascii_lowercase().replace(' ', "");
    let mapped = match key.as_str() {
        "微信" | "weixin" | "wechat" => "Weixin",
        "teams" | "msteams" | "microsoftteams" | "微软teams" => "MSTeams_8wekyb3d8bbwe!MSTeams",
        "qq" => "QQ",
        "飞书" | "feishu" | "lark" => "Feishu",
        "钉钉" | "dingtalk" => "DingTalk",
        "workbuddy" | "workbuddycode" => "WorkBuddy.WorkBuddy",
        "workbuddyai" | "workbuddyai工具" => "WorkBuddy.WorkBuddyAI",
        "chatgpt" => "OpenAI.Codex_2p2nqsd0c76g0!App",
        "orca" => "com.stablyai.orca",
        "muse" => "Facebook.Muse_8xx8rvfyw5nnt!App",
        "codebuddy" | "codebuddycli" => "codebuddy",
        "codex" | "codexcli" => "codex",
        "antigravity" | "agy" => "antigravity",
        "claude" | "claudecode" => "claude",
        "dsh" => "dsh",
        _ => {
            let trimmed = raw.trim();
            if ANNOUNCER_CLI_IDS.contains(&trimmed) || trimmed == "Weixin" {
                return Some(trimmed.to_string());
            }
            return None;
        }
    };
    Some(mapped.into())
}

/// 把用户原话解析成窄参数（命令 / 来源 ID / 时长）；严格拦截否定句（如「不要说短点」「不要安静半小时」）。
pub fn parse_command(q: &str) -> Option<Value> {
    let text = clean(q);
    if text.is_empty() || looks_like_question(text) {
        return None;
    }
    // 1) 太吵了 → 降一级详细度并停当前播报（排除否定句）。
    for w in ["太吵了", "太吵", "有点吵", "声音太大了", "吵死了"] {
        if (text == w || text.ends_with(w)) && !has_negation_before(text, w) {
            return Some(json!({"command": "quieter"}));
        }
    }
    // 2) 以后说短点 / 播报简短一点 → 持久化 Brief（严格整句指向播报习惯，防「把这段文案说短点」等误触发）。
    if matches_brief_preference_command(text) {
        return Some(json!({"command": "brief"}));
    }
    // 3) 别播报微信了 / 关闭 XX 播报 → 撤该来源并清排队。
    let disable = text
        .strip_prefix("别播报")
        .or_else(|| text.strip_prefix("不要播报"))
        .or_else(|| text.strip_prefix("关闭"))
        .or_else(|| text.strip_prefix("关掉"))
        .or_else(|| text.strip_prefix("停止播报"))
        .or_else(|| text.strip_prefix("停止"))
        .or_else(|| text.strip_prefix("不要再播报"));
    if let Some(rest) = disable {
        let rest = rest.trim().trim_end_matches(['了', '吧', '啊', '呀']).trim();
        let source = rest.strip_suffix("播报").unwrap_or(rest).trim();
        if let Some(source_id) = resolve_source(source) {
            return Some(json!({"command": "disable_source", "source_id": source_id}));
        }
    }
    // 4) 安静半小时 / 静音 N 分钟 → 持久化 quiet_until（排除「不要安静半小时」「不用静音」等否定句）。
    for kw in ["安静", "静音", "别说话", "别播了"] {
        if text.contains(kw) {
            if matches!(kw, "安静" | "静音") && has_negation_before(text, kw) {
                return None;
            }
            let mut minutes = None;
            if text.contains("半小时") || text.contains("半个小时") {
                minutes = Some(30);
            } else if let Some(idx) = text.find("分钟") {
                let prefix = &text[..idx];
                let digits: String = prefix
                    .chars()
                    .rev()
                    .take_while(|c| {
                        c.is_ascii_digit()
                            || matches!(
                                c,
                                '零' | '一' | '二' | '两' | '三' | '四' | '五' | '六' | '七' | '八' | '九' | '十' | '百' | '半'
                            )
                    })
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();
                minutes = parse_cn_or_digits(&digits);
            } else if text.contains("一刻钟") {
                minutes = Some(15);
            }
            if let Some(minutes) = minutes.map(|m| m.clamp(1, 480)) {
                return Some(json!({"command": "quiet_minutes", "minutes": minutes}));
            }
            break;
        }
    }
    None
}

fn schema() -> Value {
    json!({
        "type": "object",
        "required": ["command"],
        "properties": {
            "command": {"enum": ["quieter", "brief", "disable_source", "quiet_minutes"]},
            "source_id": {"type": "string", "enum": [
                "Weixin", "MSTeams_8wekyb3d8bbwe!MSTeams", "QQ", "Feishu", "DingTalk",
                "WorkBuddy.WorkBuddy", "WorkBuddy.WorkBuddyAI",
                "OpenAI.Codex_2p2nqsd0c76g0!App", "com.stablyai.orca", "Facebook.Muse_8xx8rvfyw5nnt!App",
                "codebuddy", "workbuddy", "workbuddy_ai", "codex", "antigravity", "claude", "dsh"
            ]},
            "minutes": {"type": "integer", "minimum": 1, "maximum": 480}
        },
        "additionalProperties": false
    })
}

impl JarvisRuntime {
    /// 真实用户话轮入口调用：识别并执行播报调频口令。命中返回 true（已接管本轮）。
    pub(crate) async fn announcer_voice_command(
        &self,
        q: &str,
        s: &SnapshotStatus,
        generation: u64,
    ) -> bool {
        let Some(expected) = parse_command(q) else {
            return false;
        };
        let fence = fc::FcFence::new(s, generation);
        if !self.fc_fence_valid(&fence).await {
            return false;
        }
        let expected_revision = s.announcer.revision;
        let reply = self
            .execute_announcer_voice_command(&fence, &expected, q, expected_revision)
            .await;
        // 过期代次严禁补推问答记录与确认播报。
        if !self.fc_fence_valid(&fence).await {
            return true;
        }
        let now = now_ms();
        self.push_qa_record(QaEvidenceRecord {
            id: format!("announcer-cmd-{now}"),
            timestamp_ms: now as u64,
            question: q.to_string(),
            answer: reply.clone(),
            screenshot_thumb_path: None,
            evidence_sources: vec!["播报设置".into()],
            first_token_ms: 0,
            refused: false,
            failure: None,
            news_references: Vec::new(),
            persona_tone: Some(s.persona_config.tone.clone()),
            latency: None,
        })
        .await;
        self.refresh_announcer_snapshot().await;
        if self.fc_fence_valid(&fence).await {
            self.speak_with_ducking(&reply, false).await;
        }
        true
    }

    async fn execute_announcer_voice_command(
        &self,
        fence: &fc::FcFence,
        args: &Value,
        original: &str,
        expected_revision: u64,
    ) -> String {
        let expected = args.clone();
        let original = original.to_string();
        let schema = schema();
        let rt = self.clone();
        let fence = fence.clone();
        let mut set = ToolSet::default();
        set.add_dynamic_tool(DynamicTool::new(
            ToolName::new(TOOL_NAME).expect("static tool name"),
            "仅按本轮用户明确说出的播报偏好调整播报设置（更安静/简短/关闭某来源/安静若干分钟）。",
            schema.clone(),
            move |input| {
                let rt = rt.clone();
                let fence = fence.clone();
                let expected = expected.clone();
                let original = original.clone();
                let schema = schema.clone();
                Box::pin(async move {
                    let valid = input == expected
                        && jsonschema::is_valid(&schema, &input)
                        && parse_command(&original).as_ref() == Some(&expected)
                        && rt.fc_fence_valid(&fence).await;
                    let result = if valid {
                        rt.apply_announcer_voice_command(&input, expected_revision)
                            .await
                    } else {
                        Err("invalid_command")
                    };
                    Ok(ToolOutput::json(match result {
                        Ok(reply) => json!({"ok": true, "reply": reply}),
                        Err(code) => json!({"err": code}),
                    }))
                })
            },
        ));
        let result = set
            .execute(TOOL_NAME, args.to_string(), &mut ToolContext::new())
            .await;
        let Some(value) = result.output().as_json() else {
            return "这次没有改成播报设置。".into();
        };
        if let Some(reply) = value["ok"].as_bool().and_then(|_| value["reply"].as_str()) {
            return reply.to_string();
        }
        match value["err"].as_str() {
            Some("persist_failed") => "这次没能保存播报设置，请稍后再试。".into(),
            Some("revision_conflict") => "播报设置刚在其他地方更新过，请再说一次。".into(),
            Some("unknown_source") => "没找到要关闭的播报来源。".into(),
            _ => "这次没有改成播报设置。".into(),
        }
    }

    /// 预期 revision 乐观锁原子落盘并应用一条语音口令；
    /// 必须落盘成功后再改内存和清来源队列，失败零副作用、不假报成功。
    async fn apply_announcer_voice_command(
        &self,
        args: &Value,
        expected_revision: u64,
    ) -> Result<String, &'static str> {
        let now = now_ms();
        let command = args["command"].as_str().unwrap_or("");
        let mut stop_all_voice = false;
        let mut cancel_source: Option<(&'static str, String)> = None;
        let reply = {
            let mut inner = self.announcer.lock();
            if inner.config.revision != expected_revision {
                return Err("revision_conflict");
            }
            let current = inner.config.clone();
            let mut next = current.clone();
            let reply: String;
            match command {
                "quieter" => {
                    let next_verbosity = current.effective_verbosity(now).quieter();
                    next.verbosity = next_verbosity;
                    next.quiet_until = None;
                    reply = match next_verbosity {
                        AnnouncerVerbosity::Brief => "好，我说简短点。".into(),
                        AnnouncerVerbosity::Muted => "好，我先不播报了。".into(),
                        AnnouncerVerbosity::Normal => "好。".into(),
                    };
                    stop_all_voice = true;
                }
                "brief" => {
                    next.verbosity = AnnouncerVerbosity::Brief;
                    reply = "好，以后说短点。".into();
                }
                "disable_source" => {
                    let source_id = args["source_id"].as_str().unwrap_or("");
                    let mut found = false;
                    let mut display = String::new();
                    let mut kind: &'static str = "hook";
                    for app in &mut next.win_notify_apps {
                        if app.app_id == source_id {
                            app.enabled = false;
                            found = true;
                            kind = "win_notify";
                            display = app.display_name.clone();
                        }
                    }
                    let paired_cli = match source_id {
                        "WorkBuddy.WorkBuddy" => Some("workbuddy"),
                        "WorkBuddy.WorkBuddyAI" => Some("workbuddy_ai"),
                        _ => None,
                    };
                    for cli in &mut next.cli_sources {
                        if cli.cli_id == source_id || paired_cli == Some(cli.cli_id.as_str()) {
                            cli.enabled = false;
                            if cli.cli_id == source_id {
                                found = true;
                                kind = "hook";
                                display = source_display_name(&current, "hook", source_id);
                            }
                        }
                    }
                    if !found {
                        return Err("unknown_source");
                    }
                    cancel_source = Some((kind, source_id.to_string()));
                    reply = format!("好，不再播报{}了。", display);
                }
                "quiet_minutes" => {
                    let minutes = args["minutes"].as_i64().unwrap_or(30).clamp(1, 480);
                    next.quiet_until = Some(now.saturating_add(minutes * 60_000));
                    stop_all_voice = true;
                    reply = if minutes == 30 {
                        "好，安静半小时。".into()
                    } else {
                        format!("好，安静{minutes}分钟。")
                    };
                }
                _ => return Err("invalid_command"),
            }
            next.revision = current.revision.saturating_add(1);
            next.validate()?;
            // 同一 revision 先落盘；失败立即回滚（内存与队列保持原样）。
            if self.announcer.persist(&next).is_err() {
                inner.last_error = Some("persist_failed".into());
                return Err("persist_failed");
            }
            if super::win_notify_policy_changed(&current, &next) {
                self.announcer.bump_win_notify_policy_gen();
            }
            inner.config = next;
            inner.last_error = None;
            let limits = ArbiterLimits::from_config(&inner.config);
            inner.arbiter.set_limits(limits);
            if stop_all_voice {
                if inner.config.effective_verbosity(now) == AnnouncerVerbosity::Muted {
                    inner.arbiter.clear();
                }
            }
            self.announcer
                .sync_policy_snapshot(&inner.config, inner.active_batch_id);
            reply
        };
        if let Some((kind, source_id)) = cancel_source {
            self.announcer_cancel_source(kind, Some(&source_id)).await;
        } else if stop_all_voice {
            self.announcer.bump_cancel_gen();
            self.stop_announcer_voice().await;
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_four_core_commands_and_rejects_questions_quotes_and_negations() {
        assert_eq!(parse_command("太吵了"), Some(json!({"command":"quieter"})));
        assert_eq!(parse_command("以后说短点"), Some(json!({"command":"brief"})));
        assert_eq!(parse_command("简短一点！"), Some(json!({"command":"brief"})));
        assert_eq!(
            parse_command("别播报微信了"),
            Some(json!({"command":"disable_source","source_id":"Weixin"}))
        );
        assert_eq!(
            parse_command("关闭 Teams 播报"),
            Some(json!({"command":"disable_source","source_id":"MSTeams_8wekyb3d8bbwe!MSTeams"}))
        );
        assert_eq!(
            parse_command("关闭 Codex 播报"),
            Some(json!({"command":"disable_source","source_id":"codex"}))
        );
        assert_eq!(
            parse_command("安静半小时"),
            Some(json!({"command":"quiet_minutes","minutes":30}))
        );
        assert_eq!(
            parse_command("静音15分钟"),
            Some(json!({"command":"quiet_minutes","minutes":15}))
        );
        // 问句、引用、提醒正文都不触发。
        assert!(parse_command("为什么这么吵？").is_none());
        assert!(parse_command("他说太吵了").is_none());
        assert!(parse_command("帮我提醒我半小时后喝水").is_none());
        assert!(parse_command("今天天气怎么样").is_none());
        assert!(parse_command("太吵了吗").is_none());
        // 龙娘 P1-4：否定句与普通文案改写请求绝不误触发配置修改。
        assert!(parse_command("不要说短点").is_none());
        assert!(parse_command("别说短点").is_none());
        assert!(parse_command("不用简短一点").is_none());
        assert!(parse_command("不要安静半小时").is_none());
        assert!(parse_command("不用静音15分钟").is_none());
        assert!(parse_command("不是太吵了").is_none());
        assert!(parse_command("把这段文案说短点").is_none());
        assert!(parse_command("帮我简短复述一下").is_none());
        assert!(parse_command("帮我把这段内容简短一点").is_none());
        // 明确指向播报偏好的整句口令仍正常触发。
        assert_eq!(parse_command("播报简短一点"), Some(json!({"command":"brief"})));
        assert_eq!(parse_command("以后播报说短点吧"), Some(json!({"command":"brief"})));
    }

    #[tokio::test]
    async fn voice_commands_use_expected_revision_and_survive_restart() {
        let dir = std::env::temp_dir().join(format!("gamemate-announcer-voice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("announcer.json");
        let rt = JarvisRuntime::new_synthetic();
        let control = Control::new_with_file(path.clone(), dir.clone(), PathBuf::from("relay.exe"));
        let rt = JarvisRuntime { announcer: std::sync::Arc::new(control), ..rt };
        // 错误 revision 冲突拒绝。
        assert_eq!(
            rt.apply_announcer_voice_command(&json!({"command":"brief"}), 99).await,
            Err("revision_conflict")
        );
        // 简短。
        assert!(
            rt.apply_announcer_voice_command(&json!({"command":"brief"}), 0)
                .await
                .unwrap()
                .contains("短")
        );
        assert_eq!(rt.announcer_test_config().await.verbosity, AnnouncerVerbosity::Brief);
        // 安静 30 分钟写入 quiet_until。
        rt.apply_announcer_voice_command(&json!({"command":"quiet_minutes","minutes":30}), 1)
            .await
            .unwrap();
        let cfg = rt.announcer_test_config().await;
        assert_eq!(cfg.revision, 2);
        assert!(cfg.quiet_until.is_some());
        // 关闭微信来源。
        rt.apply_announcer_voice_command(&json!({"command":"disable_source","source_id":"Weixin"}), 2)
            .await
            .unwrap();
        let cfg = rt.announcer_test_config().await;
        assert!(!cfg.win_notify_apps.iter().find(|a| a.app_id == "Weixin").unwrap().enabled);
        // 模拟重启：从磁盘加载保留 Brief 与来源关闭（quiet_until 也保留）。
        let reloaded = config::load_from_file(&path);
        assert_eq!(reloaded.verbosity, AnnouncerVerbosity::Brief);
        assert_eq!(reloaded.revision, 3);
        assert!(reloaded.quiet_until.is_some());
        assert!(!reloaded.win_notify_apps.iter().find(|a| a.app_id == "Weixin").unwrap().enabled);
        // 太吵了：降一级。
        let reply = rt
            .apply_announcer_voice_command(&json!({"command":"quieter"}), 3)
            .await
            .unwrap();
        assert!(reply.contains("不播报") || reply.contains("简短"));
        let cfg = rt.announcer_test_config().await;
        assert_eq!(cfg.effective_verbosity(now_ms()), AnnouncerVerbosity::Muted);
        assert!(cfg.quiet_until.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn write_failure_rolls_back_without_clearing_source_queue() {
        let dir = std::env::temp_dir().join(format!("gamemate-announcer-voice-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 目标是目录 → 写盘必然失败。
        let path = dir.join("announcer.json");
        std::fs::create_dir_all(&path).unwrap();
        let rt = JarvisRuntime::new_synthetic();
        let control = Control::new_with_file(path.clone(), dir.clone(), PathBuf::from("relay.exe"));
        let rt = JarvisRuntime { announcer: std::sync::Arc::new(control), ..rt };
        // 先入队一条 codex 事件。
        let now = now_ms();
        {
            let mut inner = rt.announcer.lock();
            inner.arbiter.ingest(
                AnnouncerEvent {
                    source_kind: "hook".into(),
                    source_id: "codex".into(),
                    event_id: "e1".into(),
                    session_id: None,
                    turn_id: None,
                    approval_id: None,
                    category: AnnouncerCategory::TaskDone,
                    created_at_ms: now,
                    expires_at_ms: now + 60_000,
                    project_hint: None,
                    sanitized_snippet: None,
                    simulated: false,
                },
                now,
            );
        }
        let err = rt
            .apply_announcer_voice_command(&json!({"command":"disable_source","source_id":"codex"}), 0)
            .await;
        assert_eq!(err, Err("persist_failed"));
        let cfg = rt.announcer_test_config().await;
        assert_eq!(cfg.revision, 0);
        assert!(cfg.cli_enabled("codex"));
        // 落盘失败后原来源队列必须保持完好。
        assert_eq!(rt.announcer.lock().arbiter.queue_len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
