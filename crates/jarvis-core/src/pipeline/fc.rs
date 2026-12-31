//! Single-response dispatch. Model proposals cannot resolve approvals or choose native commands.
use super::*;
use crate::tools::fc::{BuiltinCall, ToolCall, ToolSpec, builtin_tool_specs, first_legal_call};

/// The model already selected an action: courtesy questions are valid proposals.
/// Only explicit vetoes and clearly quoted speech override that selection here.
fn explicit_action_veto(text: &str) -> bool {
    if [
        "别播放", "不要播放", "不用播放", "别保存", "不要保存", "不用保存",
        "别放", "不要放", "不用放", "别播", "不要播", "别切歌", "不要切歌",
        "别让", "不要让", "别叫", "不要叫", "别装", "不要装", "别下载", "不要下载",
        "别提醒", "不要提醒", "别计时", "不要定", "取消",
    ]
    .iter()
    .any(|veto| text.contains(veto))
    {
        return true;
    }
    let text = text.trim();
    let reported = ["他说", "她说", "我说过"].iter().any(|s| text.contains(s));
    [('“', '”'), ('‘', '’'), ('「', '」'), ('"', '"'), ('\'', '\'')]
        .iter()
        .any(|&(open, close)| {
            let Some((_, rest)) = text.split_once(open) else { return false; };
            rest.contains(close) && (reported || text.starts_with(open))
        })
}

/// Only blocks clear non-action discussion: reported quotes/examples or pure concept/how-to questions.
/// Never blocks polite requests with `？`/`?` or `你能`/`你可以`.
fn is_non_action_discussion(text: &str) -> bool {
    let trimmed = text.trim();
    let reported = ["他说", "她说", "我说过", "比如", "例如", "举例", "上次让", "之前让", "已经整理", "你之前", "哪份"]
        .iter()
        .any(|s| trimmed.contains(s));
    if reported {
        return true;
    }
    let quoted = [('“', '”'), ('‘', '’'), ('「', '」'), ('"', '"'), ('\'', '\'')]
        .iter()
        .any(|&(open, close)| {
            let Some((_, rest)) = trimmed.split_once(open) else { return false; };
            rest.contains(close) && trimmed.starts_with(open)
        });
    if quoted {
        return true;
    }
    [
        "怎么用", "如何使用", "怎么使用", "怎么安装", "如何安装", "怎么装", "怎么配置", "怎么写",
        "为什么", "是什么", "什么意思", "什么是",
    ]
    .iter()
    .any(|phrase| trimmed.contains(phrase))
}

#[derive(Clone)]
pub(super) struct FcFence {
    pub(super) frame: Option<Arc<crate::watcher::universal::Target>>,
    pub generation: u64,
    revision: u64,
    minecraft_selection: Option<String>,
    minecraft_directory: Option<String>,
    game: GameAttachStatus,
    scope: ConversationScope,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{
        Agent,
        media::{MediaAction, MediaBackend, MediaPlayerDetection, MediaStatus},
    };
    #[derive(Default)]
    struct FakeMedia {
        calls: std::sync::Mutex<Vec<String>>,
    }
    struct NoAgentExecutor;
    impl crate::tools::ToolExecutor for NoAgentExecutor {
        fn execute(
            &self,
            _: crate::tools::Invocation,
            _: Arc<AtomicBool>,
            _: Duration,
        ) -> crate::tools::ExecutionFuture {
            panic!("this fixture must never launch an external Agent")
        }
    }
    impl MediaBackend for FakeMedia {
        fn snapshot(&self) -> Result<MediaStatus, &'static str> {
            Ok(MediaStatus {
                available: true,
                title: "离线歌曲".into(),
                ..Default::default()
            })
        }
        fn control(&self, action: MediaAction) -> Result<(), &'static str> {
            self.calls.lock().unwrap().push(format!("{action:?}"));
            Ok(())
        }
        fn detect_players(&self) -> Vec<MediaPlayerDetection> {
            Vec::new()
        }
        fn open_uri(&self, uri: &str) -> Result<(), &'static str> {
            self.calls.lock().unwrap().push(uri.into());
            Ok(())
        }
        fn detect_musicdl(&self) -> Option<std::path::PathBuf> {
            Some(std::env::temp_dir().join("musicdl.exe"))
        }
        fn launch_musicdl(
            &self,
            _: &std::path::Path,
            _: &str,
            _: &std::path::Path,
        ) -> Result<(), &'static str> {
            panic!("L1 must not launch without a human approval")
        }
    }
    async fn fixture() -> (JarvisRuntime, Arc<FakeMedia>, FcFence, Vec<ToolSpec>) {
        let fake = Arc::new(FakeMedia::default());
        let mut rt = JarvisRuntime::with_synthetic_media(fake.clone());
        rt.agent_executor = Arc::new(NoAgentExecutor);
        *rt.agent_registry.write().await = crate::tools::tests::registry();
        let state = rt.state.read().await.clone();
        let fence = FcFence::new(&state, 0);
        let specs = builtin_tool_specs(&state.advanced_settings, true);
        (rt, fake, fence, specs)
    }
    fn call(id: &str, name: &str, args: &str) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: args.into(),
        }
    }
    fn play() -> ToolCall {
        call(
            "play",
            "media_play",
            r#"{"query":"梨花香","platform":"spotify"}"#,
        )
    }
    #[tokio::test]
    async fn fc_polite_play_and_pause_questions_dispatch() {
        for (original, proposal, expected) in [
            (
                "你能放一首晴天给我听听吗？",
                call("play", "media_play", r#"{"query":"晴天","platform":"spotify"}"#),
                "https://open.spotify.com/search/%E6%99%B4%E5%A4%A9",
            ),
            (
                "可以暂停一下音乐吗？",
                call("pause", "media_control", r#"{"action":"pause"}"#),
                "Pause",
            ),
            (
                "你能暂停音乐吗",
                call("pause", "media_control", r#"{"action":"pause"}"#),
                "Pause",
            ),
            (
                "帮我播放《晴天》好吗？",
                call("play", "media_play", r#"{"query":"晴天","platform":"spotify"}"#),
                "https://open.spotify.com/search/%E6%99%B4%E5%A4%A9",
            ),
        ] {
            let (rt, fake, fence, specs) = fixture().await;
            assert_eq!(
                rt.handle_fc_calls(&[proposal], &specs, original, &fence).await,
                FcDispatch::MediaReceipt,
                "{original}"
            );
            assert_eq!(*fake.calls.lock().unwrap(), [expected], "{original}");
        }
    }
    #[tokio::test]
    async fn fc_cannot_downgrade_explicit_download_desktop_or_orca() {
        let (rt, fake, fence, specs) = fixture().await;
        for original in ["musicdl里整首梨花香", "给桌面整点日报"] {
            assert!(matches!(
                rt.handle_fc_calls(&[play()], &specs, original, &fence)
                    .await,
                FcDispatch::Blocked(_)
            ));
        }
        let downgrade = call(
            "a",
            "delegate_external_agent",
            r#"{"agent":"codebuddy","task":"整理日报"}"#,
        );
        assert!(matches!(
            rt.handle_fc_calls(&[downgrade], &specs, "Orca那里整理一份日报", &fence)
                .await,
            FcDispatch::Blocked(_)
        ));
        assert!(fake.calls.lock().unwrap().is_empty());
        assert!(rt.agent_gate.lock().await.tasks().is_empty());
    }
    #[tokio::test]
    async fn fc_media_receipt_replaces_model_acknowledgement_and_invalid_calls_still_get_feedback() {
        for answer in ["", "可以，这就检查当前播放器。"] {
            let (rt, fake, fence, specs) = fixture().await;
            let mut outcome = crate::brain::QaOutcome {
                answer: answer.into(),
                first_token_ms: 0,
                refused: false,
                tool_calls: vec![call("p", "media_control", r#"{"action":"pause"}"#)],
                tool_calls_present: true,
            };
            let disposition = rt
                .resolve_fc_outcome(&mut outcome, &specs, "让音乐歇歇", &fence)
                .await;
            assert_eq!(
                disposition,
                FcReply::NativeReceipt
            );
            assert_eq!(outcome.answer, answer);
            assert_eq!(*fake.calls.lock().unwrap(), ["Pause"]);
            let state = rt.state.read().await;
            assert_eq!(state.recent_qa.len(), 1);
            assert_eq!(state.recent_qa[0].question, "让音乐歇歇");
            assert_eq!(state.recent_qa[0].answer, "已发送暂停。");
            assert_eq!(state.system_activities.len(), 1);
            assert!(!state.system_activities[0].summary.is_empty());
        }
        let (rt, fake, fence, specs) = fixture().await;
        let mut outcome = crate::brain::QaOutcome {
            answer: String::new(),
            first_token_ms: 0,
            refused: false,
            tool_calls: vec![call("x", "resolve_tool_approval", r#"{"accept":true}"#)],
            tool_calls_present: true,
        };
        assert_eq!(
            rt.resolve_fc_outcome(&mut outcome, &specs, "继续处理", &fence)
                .await,
            FcReply::Text
        );
        assert_ne!(outcome.answer, "这次工具请求无效或当前不可用，未执行操作。");
        assert!(outcome.answer.contains("工具参数不完整或当前扩展未就绪"));
        assert!(fake.calls.lock().unwrap().is_empty());
        assert!(rt.state.read().await.recent_qa.is_empty());
    }

    #[tokio::test]
    async fn fc_delegation_blocks_quotes_and_concept_questions_but_allows_polite_requests() {
        let (rt, _, fence, specs) = fixture().await;
        let invented = call("delegate", "delegate_external_agent",
            r#"{"agent":"orca","task":"整理 NBA 早报"}"#);
        for original in ["他说让 Orca 整理 NBA 早报", "你之前整理了哪份日报？", "Orca 怎么用？", "什么是 Orca"]
        {
            assert!(matches!(rt.handle_fc_calls(&[invented.clone()], &specs, original, &fence).await,
                FcDispatch::Blocked(_)), "{original}");
            assert!(rt.agent_gate.lock().await.tasks().is_empty());
            assert!(rt.state.read().await.pending_tool_approval.is_none());
        }
        // Polite question form with `你能` / `？` is no longer falsely blocked!
        let doubao = call("doubao-1", "delegate_external_agent",
            r#"{"agent":"doubao","task":"去 GitHub 找 DLSS5"}"#);
        for ok_msg in ["你上豆包去帮我下一下", "你能让豆包去GitHub找DLSS5吗？", "你可以帮我叫豆包装一下吗？"] {
            let (rt2, _, fence2, specs2) = fixture().await;
            let res = rt2.handle_fc_calls(&[doubao.clone()], &specs2, ok_msg, &fence2).await;
            assert!(matches!(res, FcDispatch::Handled(_)), "expected Handled for {ok_msg}, got {res:?}");
            let pending = rt2.agent_gate.lock().await.pending().expect("expected L1 approval");
            assert_eq!(pending.agent, Agent::Doubao);
            assert!(pending.task_preview.contains("DLSS5"));
        }
    }

    #[tokio::test]
    async fn fc_native_receipt_keeps_delegation_in_chat_and_switch_cancels_approval() {
        let (rt, _, fence, specs) = fixture().await;
        let mut outcome = crate::brain::QaOutcome {
            answer: String::new(),
            first_token_ms: 0,
            refused: false,
            tool_calls: vec![call("delegate", "delegate_external_agent",
                r#"{"agent":"orca","task":"整理测试日报"}"#)],
            tool_calls_present: true,
        };
        let question = "派个助手整理日报";
        assert_eq!(rt.resolve_fc_outcome(&mut outcome, &specs, question, &fence).await,
            FcReply::NativeReceipt);
        let before = rt.state.read().await;
        assert_eq!(before.recent_qa.len(), 1);
        assert_eq!(before.recent_qa[0].question, question);
        assert!(before.recent_qa[0].answer.contains("等待确认"));
        let stale_id = before.pending_tool_approval.as_ref().unwrap().task_id.clone();
        drop(before);
        assert!(rt.latest_substantive().await.is_none());

        let snapshot = rt.handle_command(CoreCommand::ClearConversation).await.unwrap();
        assert!(snapshot.pending_tool_approval.is_none());
        assert!(rt.agent_gate.lock().await.pending().is_none());
        assert_eq!(rt.agent_gate.lock().await.tasks()[0].state, crate::tools::TaskState::Cancelled);
        rt.resolve_tool_approval(&stale_id, true).await.unwrap();
        assert_eq!(rt.agent_gate.lock().await.tasks()[0].state, crate::tools::TaskState::Cancelled);
    }

    #[tokio::test]
    async fn fc_save_last_reply_closed_l1_uses_temporary_desktop() {
        let (rt, _, fence, specs) = fixture().await;
        let desktop = crate::tools::tests::fixture_dir();
        rt.agent_gate.lock().await.desktop = Some(desktop.clone());
        rt.state.write().await.recent_qa.push(QaEvidenceRecord {
            id: "qa-fc".into(),
            timestamp_ms: now_epoch_ms(),
            question: "测试问题".into(),
            answer: "# 上一轮真实回答\n离线内容".into(),
            screenshot_thumb_path: None,
            evidence_sources: vec![],
            first_token_ms: 0,
            refused: false,
            failure: None,
            news_references: vec![],
            persona_tone: None,
            latency: None,
        });
        let question = "帮我把刚才的回答存到桌面好吗？";
        let mut outcome = crate::brain::QaOutcome {
            answer: String::new(),
            first_token_ms: 0,
            refused: false,
            tool_calls: vec![call("save", "save_last_reply_to_desktop", "{}")],
            tool_calls_present: true,
        };
        assert_eq!(rt.resolve_fc_outcome(&mut outcome, &specs, question, &fence).await,
            FcReply::NativeReceipt);
        let latest = rt.state.read().await.recent_qa[0].clone();
        assert_eq!(latest.question, question);
        assert!(latest.answer.contains("桌面 Markdown"));
        assert_eq!(rt.latest_substantive().await.unwrap().id, "qa-fc");
        let pending = rt.agent_gate.lock().await.pending().unwrap();
        assert_eq!(pending.kind.as_deref(), Some("desktop_save"));
        assert_eq!(std::fs::read_dir(&desktop).unwrap().count(), 0);
        rt.resolve_tool_approval(&pending.task_id, true)
            .await
            .unwrap();
        let files = std::fs::read_dir(&desktop)
            .unwrap()
            .map(|p| p.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 1);
        assert!(
            std::fs::read_to_string(&files[0])
                .unwrap()
                .contains("上一轮真实回答")
        );
        std::fs::remove_dir_all(desktop).unwrap();
    }
    #[tokio::test]
    async fn fc_explicit_vetoes_and_quoted_reports_are_invalid() {
        let (rt, fake, fence, specs) = fixture().await;
        let desktop = crate::tools::tests::fixture_dir();
        rt.agent_gate.lock().await.desktop = Some(desktop.clone());
        // Keep saving available so Invalid proves the veto, rather than a missing answer.
        rt.state.write().await.recent_qa.push(QaEvidenceRecord {
            id: "qa-veto".into(), timestamp_ms: now_epoch_ms(),
            question: "测试问题".into(), answer: "离线回答".into(),
            screenshot_thumb_path: None, evidence_sources: vec![], first_token_ms: 0,
            refused: false, failure: None, news_references: vec![], persona_tone: None, latency: None,
        });
        for original in [
            "不要播放晴天", "别播放晴天", "别放晴天", "不用放晴天", "别切歌", "取消",
            "别保存到桌面", "不要保存到桌面",
            "他说“播放晴天”", "她说「暂停音乐」", "我说过\"保存到桌面\"",
            "“播放晴天”", "'暂停音乐'",
        ] {
            for proposal in [play(), call("save", "save_last_reply_to_desktop", "{}")] {
                assert!(matches!(
                    rt.handle_fc_calls(&[proposal], &specs, original, &fence).await,
                    FcDispatch::Blocked(_)
                ), "{original}");
            }
        }
        assert!(fake.calls.lock().unwrap().is_empty());
        assert!(rt.agent_gate.lock().await.pending().is_none());
        assert_eq!(std::fs::read_dir(&desktop).unwrap().count(), 0);
        assert_eq!(rt.state.read().await.recent_qa.len(), 1);
        std::fs::remove_dir_all(desktop).unwrap();
    }
    #[tokio::test]
    async fn fc_first_legal_exposed_only_one_and_truthful_receipt() {
        let (rt, fake, fence, specs) = fixture().await;
        let calls = [
            call("x", "unknown", "{}"),
            call("bad", "media_control", r#"{"action":"toggle_play_pause"}"#),
            call("ok", "media_control", r#"{"action":"pause"}"#),
            call("later", "media_control", r#"{"action":"next"}"#),
        ];
        assert_eq!(
            rt.handle_fc_calls(&calls, &specs, "让音乐歇歇", &fence)
                .await,
            FcDispatch::MediaReceipt
        );
        assert_eq!(*fake.calls.lock().unwrap(), ["Pause"]);
        let state = rt.state.read().await;
        assert_eq!(state.recent_qa.len(), 1);
        assert_eq!(state.recent_qa[0].answer, "已发送暂停。");
        assert_eq!(state.system_activities.len(), 1);
        assert_eq!(state.system_activities[0].summary, "已发送暂停。");
        assert!(!state.system_activities[0].summary.contains("action"));
    }
    #[tokio::test]
    async fn fc_unexposed_disabled_and_duplicate_are_not_actions() {
        let (rt, fake, fence, mut specs) = fixture().await;
        specs.retain(|s| s.name != "media_play");
        assert!(matches!(
            rt.handle_fc_calls(&[play()], &specs, "来点梨花香", &fence)
                .await,
            FcDispatch::Blocked(_)
        ));
        let bad = call(
            "dup",
            "media_control",
            r#"{"action":"pause","accept":true}"#,
        );
        let dup = call("dup", "media_control", r#"{"action":"pause"}"#);
        assert!(matches!(
            rt.handle_fc_calls(&[bad, dup], &specs, "让音乐歇歇", &fence)
                .await,
            FcDispatch::Blocked(_)
        ));
        rt.state
            .write()
            .await
            .advanced_settings
            .media_control
            .enabled = false;
        assert!(matches!(
            rt.handle_fc_calls(
                &[call("x", "media_control", r#"{"action":"pause"}"#)],
                &specs,
                "让音乐歇歇",
                &fence
            )
            .await,
            FcDispatch::Blocked(_)
        ));
        assert!(fake.calls.lock().unwrap().is_empty());
        assert!(rt.state.read().await.recent_qa.is_empty());
    }
    #[tokio::test]
    async fn fc_queued_f9_topic_game_and_pvp_fences_block_late_side_effects() {
        for change in ["F9", "topic", "game", "pvp", "disabled"] {
            let (rt, fake, fence, specs) = fixture().await;
            let serial = rt.media_gate.lock().await;
            let worker = rt.clone();
            let pending = tokio::spawn(async move {
                worker
                    .handle_fc_calls(&[play()], &specs, "来点梨花香", &fence)
                    .await
            });
            // Let the proposal queue behind the real media serialization gate.
            for _ in 0..8 {
                tokio::task::yield_now().await;
            }
            match change {
                "F9" => {
                    rt.handle_command(CoreCommand::InterruptSpeech)
                        .await
                        .unwrap();
                }
                "topic" => rt.state.write().await.conversation_revision += 1,
                "game" => {
                    rt.state.write().await.game_status = GameAttachStatus::Attached {
                        game_id: "elden_ring".into(),
                        display_name: "离线测试".into(),
                        save_tier: "fixture".into(),
                    }
                }
                "pvp" => {
                    rt.state.write().await.game_status = GameAttachStatus::PausedForPvp {
                        process_name: "fixture-pvp.exe".into(),
                    }
                }
                "disabled" => {
                    rt.state
                        .write()
                        .await
                        .advanced_settings
                        .media_control
                        .enabled = false
                }
                _ => unreachable!(),
            }
            drop(serial);
            tokio::time::timeout(Duration::from_secs(2), pending)
                .await
                .unwrap()
                .unwrap();
            assert!(fake.calls.lock().unwrap().is_empty(), "{change}");
            assert!(rt.agent_gate.lock().await.pending().is_none());
        }
    }
    #[tokio::test]
    async fn fc_game_protection_blocks_window_jump_but_allows_media_control() {
        let (rt, fake, _, specs) = fixture().await;
        rt.state.write().await.game_status = GameAttachStatus::Attached {
            game_id: "elden_ring".into(),
            display_name: "离线测试".into(),
            save_tier: "fixture".into(),
        };
        let fence = FcFence::new(&*rt.state.read().await, 0);
        rt.handle_fc_calls(&[play()], &specs, "来点梨花香", &fence)
            .await;
        assert!(fake.calls.lock().unwrap().is_empty());
        assert!(
            rt.state.read().await.system_activities[0]
                .summary
                .contains("游戏内暂不打开")
        );
        rt.handle_fc_calls(
            &[call("p", "media_control", r#"{"action":"pause"}"#)],
            &specs,
            "让音乐歇歇",
            &fence,
        )
        .await;
        assert_eq!(*fake.calls.lock().unwrap(), ["Pause"]);
    }
    #[tokio::test]
    async fn fc_orca_and_musicdl_always_stay_pending_l1() {
        let (rt, _, fence, _) = fixture().await;
        rt.state
            .write()
            .await
            .advanced_settings
            .media_control
            .musicdl_bridge_enabled = true;
        let specs = builtin_tool_specs(&rt.state.read().await.advanced_settings, true);
        let orca = call(
            "o",
            "delegate_external_agent",
            r#"{"agent":"orca","task":"整理日报","export_to_desktop":false}"#,
        );
        assert_eq!(
            rt.handle_fc_calls(&[orca], &specs, "派个助手整理日报", &fence)
                .await,
            FcDispatch::Handled("帮手任务等待确认，请查看上方确认条。".into())
        );
        let pending = rt.agent_gate.lock().await.pending().unwrap();
        assert_eq!(pending.agent, Agent::Orca);
        assert_eq!(
            rt.agent_gate.lock().await.tasks()[0].state,
            crate::tools::TaskState::PendingApproval
        );
        let fake_approval = call("approval", "resolve_tool_approval", r#"{"accept":true}"#);
        assert!(matches!(
            rt.handle_fc_calls(&[fake_approval], &specs, "确认执行", &fence)
                .await,
            FcDispatch::Blocked(_)
        ));
        assert!(rt.agent_gate.lock().await.pending().is_some());
        rt.resolve_tool_approval(&pending.task_id, false)
            .await
            .unwrap();
        rt.handle_fc_calls(
            &[call(
                "d",
                "launch_musicdl_download",
                r#"{"query":"梨花香"}"#,
            )],
            &specs,
            "扩展里下载梨花香",
            &fence,
        )
        .await;
        assert_eq!(
            rt.agent_gate
                .lock()
                .await
                .pending()
                .unwrap()
                .kind
                .as_deref(),
            Some("musicdl")
        );
    }
    #[tokio::test]
    async fn fc_queued_agent_f9_does_not_register_or_launch() {
        let (rt, _, fence, specs) = fixture().await;
        let gate = rt.agent_gate.lock().await;
        let worker = rt.clone();
        let pending = tokio::spawn(async move {
            worker
                .handle_fc_calls(
                    &[call(
                        "a",
                        "delegate_external_agent",
                        r#"{"agent":"codex","task":"整理日报"}"#,
                    )],
                    &specs,
                    "派个助手整理日报",
                    &fence,
                )
                .await
        });
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
        rt.handle_command(CoreCommand::InterruptSpeech)
            .await
            .unwrap();
        drop(gate);
        assert_eq!(pending.await.unwrap(), FcDispatch::Cancelled);
        assert!(rt.agent_gate.lock().await.tasks().is_empty());
    }
    #[tokio::test]
    async fn desktop_plugins_require_l1_approval_and_pvp_blocks_calls() {
        let (rt, _, fence, specs) = fixture().await;
        let out = rt
            .handle_fc_calls(
                &[call(
                    "dl",
                    "video_download",
                    r#"{"target":"BV1xx411c7mD"}"#,
                )],
                &specs,
                "帮我下载这个视频",
                &fence,
            )
            .await;
        assert!(matches!(out, FcDispatch::Handled(_)));
        let pending = rt.agent_gate.lock().await.pending().unwrap();
        assert_eq!(pending.kind.as_deref(), Some("desktop_plugin_download"));
        rt.resolve_tool_approval(&pending.task_id, false).await.unwrap();
        assert!(rt.agent_gate.lock().await.pending().is_none());

        let out2 = rt
            .handle_fc_calls(
                &[call(
                    "sx",
                    "trigger_desktop_tool",
                    r#"{"action":"sharex_record"}"#,
                )],
                &specs,
                "用ShareX录屏",
                &fence,
            )
            .await;
        assert!(matches!(out2, FcDispatch::Handled(_)));
        let pending2 = rt.agent_gate.lock().await.pending().unwrap();
        assert_eq!(pending2.kind.as_deref(), Some("desktop_plugin_tool"));
        rt.resolve_tool_approval(&pending2.task_id, false).await.unwrap();

        rt.state.write().await.game_status = GameAttachStatus::PausedForPvp {
            process_name: "cs2.exe".into(),
        };
        let pvp_out = rt
            .handle_fc_calls(
                &[call("w", "video_search_play", r#"{"query":"法环攻略"}"#)],
                &specs,
                "搜法环攻略视频",
                &fence,
            )
            .await;
        assert_eq!(pvp_out, FcDispatch::Cancelled);
    }
}
impl FcFence {
    pub(super) fn same_minecraft(&self,s:&SnapshotStatus)->bool {
        self.minecraft_selection==s.advanced_settings.minecraft_instance_dir
            && self.minecraft_directory.as_deref().is_none_or(|d|s.minecraft_pack.as_ref().is_some_and(|p|p.directory==d))
    }
    pub(super) fn approval_identity(&self, interrupt: u64) -> String { serde_json::to_string(&(interrupt,self.revision,&self.game,&self.scope)).unwrap_or_default() }
    pub(super) fn new(status: &SnapshotStatus, generation: u64) -> Self {
        Self {
            generation,
            frame: None,
            revision: status.conversation_revision,
            minecraft_selection: status.advanced_settings.minecraft_instance_dir.clone(),
            minecraft_directory: status.minecraft_pack.as_ref().map(|p|p.directory.clone()),
            game: status.game_status.clone(),
            scope: ConversationScope::new(&status.persona_config.tone, &status.game_status),
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum FcDispatch {
    Handled(String),
    MediaReceipt,
    Blocked(String),
    Cancelled,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum FcReply {
    Text,
    NativeReceipt,
    Cancelled,
}

impl JarvisRuntime {
    /// Keep compatible model text, or use the existing native receipt without an empty bubble.
    pub(super) async fn resolve_fc_outcome(
        &self,
        outcome: &mut crate::brain::QaOutcome,
        exposed: &[ToolSpec],
        original: &str,
        fence: &FcFence,
    ) -> FcReply {
        if !self.fc_fence_valid(fence).await {
            return FcReply::Cancelled;
        }
        if outcome.tool_calls_present {
            match self
                .handle_fc_calls(&outcome.tool_calls, exposed, original, fence)
                .await
            {
                FcDispatch::Cancelled => return FcReply::Cancelled,
                FcDispatch::MediaReceipt => return FcReply::NativeReceipt,
                FcDispatch::Handled(receipt) if outcome.answer.trim().is_empty() => {
                    let mut state = self.state.write().await;
                    if !self.fc_state_valid(&state, fence) { return FcReply::Cancelled; }
                    static NEXT: AtomicU64 = AtomicU64::new(0);
                    let tone = state.persona_config.tone.clone();
                    self.insert_qa_record(&mut state, QaEvidenceRecord {
                        id: format!("tool-chat-{}", NEXT.fetch_add(1, Ordering::Relaxed)),
                        timestamp_ms: now_epoch_ms(),
                        question: original.into(),
                        answer: receipt,
                        screenshot_thumb_path: None,
                        evidence_sources: vec!["本地回执".into()],
                        first_token_ms: 0,
                        refused: false,
                        failure: None,
                        news_references: Vec::new(),
                        persona_tone: Some(tone),
                        latency: None,
                    });
                    return FcReply::NativeReceipt;
                }
                FcDispatch::Blocked(reason) => {
                    outcome.answer = reason;
                }
                _ => {}
            }
        }
        FcReply::Text
    }
    pub(super) fn fc_state_valid(&self, state: &SnapshotStatus, fence: &FcFence) -> bool {
        self.speech_generation.load(Ordering::SeqCst) == fence.generation
            && state.conversation_revision == fence.revision
            && state.game_status == fence.game
            && fence.frame.as_ref().is_none_or(|t| self.frame_owned(t))
            && ConversationScope::new(&state.persona_config.tone, &state.game_status) == fence.scope
            && !matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
    }
    pub(super) async fn fc_fence_valid(&self, fence: &FcFence) -> bool {
        self.fc_state_valid(&*self.state.read().await, fence)
    }
    pub(super) async fn pending_approval_blocked_msg(&self) -> String {
        if let Some(prev) = self.agent_gate.lock().await.pending() {
            format!(
                "当前还有一条待确认操作：「{}」。请先说「确认执行」或「取消」，处理完再发起新请求。",
                prev.task_preview
            )
        } else {
            "当前还有一条待确认操作，请先说「确认执行」或「取消」，处理完再发起新请求。".into()
        }
    }

    pub(super) async fn handle_fc_calls(
        &self,
        calls: &[ToolCall],
        exposed: &[ToolSpec],
        original: &str,
        fence: &FcFence,
    ) -> FcDispatch {
        if !self.fc_fence_valid(fence).await {
            return FcDispatch::Cancelled;
        }
        let stop_command = crate::tools::intent::strip_leading(
            original.trim_end_matches(['。', '！', '!', '?', '？']),
            &[crate::tools::intent::COURTESY, &["可以", "能"]].concat(),
        );
        let stop_command = ["好吗", "吗", "吧"].iter()
            .find_map(|suffix| stop_command.strip_suffix(suffix)).unwrap_or(stop_command);
        let stopping_music = crate::tools::media::is_music_stop_command(stop_command);
        if explicit_action_veto(original) && !stopping_music {
            return FcDispatch::Blocked("已按你的要求取消，未执行操作。".into());
        }
        let settings = self.state.read().await.advanced_settings.clone();
        let available = builtin_tool_specs(&settings, self.latest_substantive().await.is_some());
        let allowed = exposed
            .iter()
            .filter(|s| available.iter().any(|a| a.name == s.name))
            .cloned()
            .collect::<Vec<_>>();
        let mut ids = std::collections::HashSet::new();
        let mut legal = None;
        for proposal in calls.iter().filter(|p| ids.insert(&p.id)) {
            if let Some(call) = first_legal_call(std::slice::from_ref(proposal), &allowed) { legal = Some(call); break; }
            if !stopping_music {
                if let Some(candidate) = self.mcp.candidate(proposal, exposed) {
                    return self.propose_mcp(candidate, fence).await;
                }
            }
        }
        let Some(call) = legal else {
            let reason = if calls.iter().any(|c| c.name == "delegate_external_agent")
                && !settings.external_agents.enabled
            {
                "外部帮手功能未开启，请先在「扩展与插件」中启用后再试。"
            } else if calls.iter().any(|c| matches!(c.name.as_str(), "media_control" | "media_play"))
                && !settings.media_control.enabled
            {
                "音乐播控功能未开启，请先在「扩展与插件」中启用后再试。"
            } else if calls.iter().any(|c| matches!(c.name.as_str(), "video_search_play" | "video_download" | "trigger_desktop_tool"))
                && !settings.desktop_plugins.enabled
            {
                "实用与娱乐插件功能未开启，请先在「扩展与插件」中启用后再试。"
            } else {
                "工具参数不完整或当前扩展未就绪，请检查配置或换种说法再试。"
            };
            return FcDispatch::Blocked(reason.into());
        };
        if stopping_music && !matches!(&call, BuiltinCall::Control(crate::tools::media::MediaAction::Stop)) {
            return FcDispatch::Blocked("已优先处理停止播放请求，未执行其他操作。".into());
        }
        // A model cannot demote a protected request into a different L0 action.
        let lower = original.to_ascii_lowercase();
        if lower.contains("musicdl") && !matches!(&call, BuiltinCall::Download(_)) {
            return FcDispatch::Blocked("检测到 musicdl 下载请求，未执行无关播放操作。".into());
        }
        if (original.contains("桌面") || lower.contains("desktop"))
            && matches!(&call, BuiltinCall::Play { .. } | BuiltinCall::Control(_))
        {
            return FcDispatch::Blocked("检测到桌面保存意图，未执行音乐播放。".into());
        }
        let receipt = match call {
            BuiltinCall::Shader(q) => {
                let state = self.state.read().await.clone();
                if !fence.same_minecraft(&state) {
                    return FcDispatch::Cancelled;
                }
                if is_non_action_discussion(original) {
                    return FcDispatch::Blocked(
                        "听起来你只是在讨论或询问光影用法，暂未执行安装；如需安装，直接说「帮我装个轻量光影」即可。".into(),
                    );
                }
                let trimmed = q.trim();
                let norm_q = if trimmed.is_empty() { "推荐" } else { trimmed };
                self.propose_shader(norm_q, fence).await
            }
            BuiltinCall::InstallMod(q) => {
                if is_non_action_discussion(original) {
                    return FcDispatch::Blocked(
                        "听起来你只是在讨论或询问 Mod 用法，暂未执行安装；如需安装，直接说「帮我装个小地图」即可。".into(),
                    );
                }
                self.propose_mod_install(&q, fence).await
            }
            BuiltinCall::ToggleMod { name, enable } => {
                if is_non_action_discussion(original) {
                    return FcDispatch::Blocked(
                        "听起来你只是在讨论 Mod，暂未切换状态；如需停用或恢复，直接说让我操作就行。".into(),
                    );
                }
                self.propose_mod_toggle(&name, enable, fence).await
            }
            BuiltinCall::ScheduleReminder(args) => {
                if is_non_action_discussion(original) {
                    return FcDispatch::Blocked(
                        "听起来你只是在讨论或举例，暂未设置提醒；如需定时提醒，直接说「两分钟后叫我一声」即可。".into(),
                    );
                }
                let has_explicit_cue = ["提醒", "叫我", "通知我", "计时", "倒计时", "闹钟"]
                    .iter()
                    .any(|k| original.contains(k));
                if !has_explicit_cue {
                    let prev_is_timer = self.state.read().await.recent_qa.first().is_some_and(|r| {
                        ["提醒", "叫我", "计时", "倒计时"]
                            .iter()
                            .any(|k| r.question.contains(k) || r.answer.contains(k))
                    });
                    if !prev_is_timer {
                        return FcDispatch::Blocked(
                            "请明确说明要提醒的时间和事项，例如「30秒后提醒我喝水」。".into(),
                        );
                    }
                    let clarifies_action = ["改成", "换成", "改期", "再加", "多加", "另外"]
                        .iter()
                        .any(|k| original.contains(k));
                    if !clarifies_action && !self.state.read().await.pending_reminders.is_empty() {
                        let when_label = if let Some(s) =
                            args.get("delay_seconds").and_then(serde_json::Value::as_i64)
                        {
                            format!("{s}秒后")
                        } else if let Some(m) =
                            args.get("delay_minutes").and_then(serde_json::Value::as_i64)
                        {
                            format!("{m}分钟后")
                        } else if let Some(t) = args
                            .get("target_local_time")
                            .and_then(serde_json::Value::as_str)
                        {
                            t.to_string()
                        } else {
                            "这个时间".to_string()
                        };
                        return FcDispatch::Blocked(format!(
                            "你刚才已经设了一条待提醒，是要改成{when_label}，还是再多加一条{when_label}的提醒？"
                        ));
                    }
                }
                let receipt = self
                    .execute_schedule_reminder(fence, &args, chrono::Local::now())
                    .await;
                if receipt.starts_with("没有设置提醒") || receipt.starts_with("已有30条") || receipt.starts_with("这次没有确认") {
                    FcDispatch::Blocked(receipt)
                } else {
                    FcDispatch::Handled(receipt)
                }
            }
            BuiltinCall::Control(action) => {
                self.run_conversational_media(
                    media::MediaRequest::Control(action),
                    original,
                    Some(fence),
                )
                .await;
                FcDispatch::MediaReceipt
            }
            BuiltinCall::Play { query, artist, refetch, platform } => {
                // An explicit desktop requirement must not turn into playback.
                if crate::tools::desktop_intent(original) {
                    return FcDispatch::Blocked("检测到桌面保存意图，未执行音乐播放。".into());
                }
                self.run_conversational_media(
                    media::MediaRequest::Search {
                        query,
                        artist,
                        refetch: refetch || crate::tools::media::is_music_refetch_request(original),
                        platform: (platform != crate::tools::media::MediaPlatform::Auto)
                            .then_some(platform),
                    },
                    original,
                    Some(fence),
                )
                .await;
                FcDispatch::MediaReceipt
            }
            BuiltinCall::Download(query) => {
                self.run_conversational_media(media::MediaRequest::Download(query), original, Some(fence))
                    .await;
                FcDispatch::MediaReceipt
            }
            BuiltinCall::VideoPlay { query, platform } => {
                let pot_port = settings.desktop_plugins.pot_port;
                let rt=self.clone();
                let expected=fence.clone();
                let epoch=self.vault_epoch.load(Ordering::SeqCst);
                let result = tokio::task::spawn_blocking(move || {
                    crate::tools::desktop_plugins::execute_video_search_play(&query, platform, pot_port,|| {
                        let state=rt.state.blocking_read();
                        !rt.synthetic && rt.vault_epoch.load(Ordering::SeqCst)==epoch
                            && rt.fc_state_valid(&state,&expected) && state.advanced_settings.desktop_plugins.enabled
                    })
                }).await.unwrap_or_else(|_| Err("视频播放启动失败。".into()));
                if !self.fc_fence_valid(fence).await || self.vault_epoch.load(Ordering::SeqCst)!=epoch {return FcDispatch::Cancelled;}
                match result {
                    Ok(msg)=>FcDispatch::Handled(msg),
                    Err(msg)=>FcDispatch::Blocked(msg),
                }
            }
            BuiltinCall::VideoDownload { target, tool } => {
                let preview = format!("下载视频：{target}（保存至 Downloads 目录）");
                let res = self.agent_gate.lock().await.register_desktop_plugin(
                    crate::tools::DesktopPluginPendingAction::VideoDownload { target, tool },
                    preview,
                    "desktop_plugin_download",
                    now_epoch_ms(),
                );
                match res {
                    Ok(_) => {
                        self.publish_agent_state().await;
                        FcDispatch::Handled("视频下载需要确认，请查看上方确认条。".into())
                    }
                    Err(_) => FcDispatch::Blocked(self.pending_approval_blocked_msg().await),
                }
            }
            BuiltinCall::TriggerDesktopTool(action) => {
                let preview = format!("触发桌面工具：{}", action.label());
                let res = self.agent_gate.lock().await.register_desktop_plugin(
                    crate::tools::DesktopPluginPendingAction::TriggerTool { action },
                    preview,
                    "desktop_plugin_tool",
                    now_epoch_ms(),
                );
                match res {
                    Ok(_) => {
                        self.publish_agent_state().await;
                        FcDispatch::Handled("桌面工具操作需要确认，请查看上方确认条。".into())
                    }
                    Err(_) => FcDispatch::Blocked(self.pending_approval_blocked_msg().await),
                }
            }
            BuiltinCall::SaveLast => {
                match self.save_last_answer_fenced(original, fence.generation, Some(fence)).await {
                    Some(receipt) => FcDispatch::Handled(receipt.into()),
                    None => return FcDispatch::Cancelled,
                }
            }
            BuiltinCall::Delegate(mut request) => {
                if is_non_action_discussion(original) {
                    return FcDispatch::Blocked(
                        "听起来你只是在讨论或询问帮手用法，暂未执行操作；如需实际执行，直接说让我动手就行。".into(),
                    );
                }
                let custom = request.agent == crate::tools::Agent::Custom;
                if custom
                    && !settings
                        .external_agents
                        .custom_agents
                        .iter()
                        .any(|s| Some(&s.id) == request.target.as_ref())
                {
                    return FcDispatch::Blocked(
                        "未找到指定的自定义 CLI 帮手，请先在「扩展与插件」中确认配置。".into(),
                    );
                }
                if (lower.contains("orca")
                    || ["龙娘", "奥卡", "欧卡"]
                        .iter()
                        .any(|name| original.contains(name)))
                    && request.agent != crate::tools::Agent::Orca
                {
                    return FcDispatch::Blocked(
                        "检测到你点名了 Orca（龙娘），但模型误选了其他帮手，已拦截以防错派，请重说一次。".into(),
                    );
                }
                let compact: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
                let explicitly_named = tools::AGENT_ALIASES.iter().any(|(alias, _)| compact.contains(alias));
                if !custom && !explicitly_named && !self.agent_registry.read().await.is_available(request.agent) {
                    let preferred = self.state.read().await.advanced_settings.external_agents.preferred_agent;
                    if let Some(resolved) = self.resolve_available_agent_with_detect(preferred).await {
                        request.agent = resolved;
                    }
                }
                request.export_to_desktop |= original.contains("桌面")
                    || original.to_ascii_lowercase().contains("desktop")
                    || request.task.contains("桌面")
                    || request.task.to_ascii_lowercase().contains("desktop")
                    || crate::tools::document_delivery_intent(original)
                    || crate::tools::document_delivery_intent(&request.task);
                let preview = request.task.clone();
                if !custom { request.task = tools::task_with_context(&request.task, &self.state.read().await.recent_qa); }
                match self
                    .dispatch_agent_proposal_fenced(
                        request,
                        &preview,
                        Some(fence.generation),
                        Some(fence),
                    )
                    .await
                {
                    Ok(id) => {
                        let pending = self.agent_gate.lock().await.pending().is_some_and(|p| p.task_id == id);
                        FcDispatch::Handled(if pending {
                            "帮手任务等待确认，请查看上方确认条。".into()
                        } else {
                            "已提交帮手任务，进度和结果见系统动态。".into()
                        })
                    }
                    Err("agent_cancelled") => return FcDispatch::Cancelled,
                    Err("agent_approval_pending") => {
                        let msg = self.pending_approval_blocked_msg().await;
                        self.record_agent_reply(original, msg.clone()).await;
                        self.queue_agent_notice(msg.clone(), None).await;
                        FcDispatch::Blocked(msg)
                    }
                    Err(code) => {
                        let text = match code {
                            "agents_disabled" => "外部帮手功能未开启，请先在「扩展与插件」中启用。",
                            "agent_unavailable" | "agent_custom_not_found" => "所选外部帮手当前未安装或未检测到可执行文件，请在「扩展与插件」中检查。",
                            "agent_queue_full" => "外部帮手队列已满，请等待当前任务完成后再试。",
                            _ => "未能提交帮手任务，请检查启用状态、本机可用性或待审批任务。",
                        };
                        self.record_agent_reply(original, text.into()).await;
                        self.queue_agent_notice(text.into(), None).await;
                        FcDispatch::Blocked(text.into())
                    }
                }
            }
        };
        if !self.fc_fence_valid(fence).await { FcDispatch::Cancelled } else { receipt }
    }
}

#[cfg(test)]
mod shader_gate_tests {
    use super::*;

    fn shader_call(query: &str) -> Vec<ToolCall> {
        vec![ToolCall {
            id: "shader-1".into(),
            name: "install_minecraft_shader".into(),
            arguments: serde_json::json!({ "query": query }).to_string(),
        }]
    }

    #[tokio::test]
    async fn shader_followup_rejects_unscoped_history() {
        let rt = JarvisRuntime::new_synthetic();
        let state = rt.state.read().await.clone();
        let fence = FcFence::new(&state, rt.speech_generation.load(Ordering::SeqCst));
        let specs = builtin_tool_specs(&state.advanced_settings, false);

        // No MC instance bound -> Blocked with clear reason.
        for q in ["轻量", "轻量光影", "lightweight"] {
            let res = rt
                .handle_fc_calls(&shader_call(q), &specs, "你装个轻量化的呗。", &fence)
                .await;
            assert!(matches!(res, FcDispatch::Blocked(_)), "expected Blocked without MC instance for {q}");
        }

        // Negation and concept question forms remain blocked even with shader context.
        for blocked in ["不要装轻量化的", "怎么装轻量化的？", "如何安装轻量光影", "别装光影"] {
            let res = rt
                .handle_fc_calls(&shader_call("轻量"), &specs, blocked, &fence)
                .await;
            assert!(matches!(res, FcDispatch::Blocked(_)), "expected Blocked for {blocked}");
        }
    }

    #[tokio::test]
    async fn fc_spoken_typos_shader_and_security_counterexamples_and_slot_full() {
        let dir_path = std::env::temp_dir().join(format!("gamemate-fc-shader-1.21.1-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir_path);
        std::fs::create_dir_all(dir_path.join("mods")).unwrap();
        std::fs::write(dir_path.join("mods/iris-mc1.21.1-1.8.0.jar"), b"").unwrap();
        std::fs::write(dir_path.join("options.txt"), b"lang:zh_cn\n").unwrap();
        let rt = JarvisRuntime::new_synthetic();
        {
            let mut s = rt.state.write().await;
            s.game_status = GameAttachStatus::Attached {
                game_id: "minecraft_java".into(),
                display_name: "MC".into(),
                save_tier: "live".into(),
            };
            s.advanced_settings.minecraft_instance_dir =
                Some(dir_path.to_string_lossy().into_owned());
            s.minecraft_pack = Some(crate::minecraft::modpack::Overview {
                directory: dir_path.to_string_lossy().into_owned(),
                name: "Demo".into(),
                version: "1.21.1".into(),
                loader: "Fabric".into(),
                engine: "iris".into(),
                ..Default::default()
            });
        }
        let state = rt.state.read().await.clone();
        let fence = FcFence::new(&state, rt.speech_generation.load(Ordering::SeqCst));
        let specs = builtin_tool_specs(&state.advanced_settings, false);

        // Spoken typos shader ("帮我中光阴", "弄个不卡的光影呗") -> enters L1 approval without exact string match!
        for q_text in ["帮我中光阴", "弄个不卡的光影呗"] {
            let res = rt.handle_fc_calls(&shader_call("轻量"), &specs, q_text, &fence).await;
            assert!(matches!(res, FcDispatch::Handled(_)), "expected Handled for {q_text}, got {res:?}");
            let pending = rt.agent_gate.lock().await.pending().expect("expected shader pending");
            assert_eq!(pending.kind.as_deref(), Some("minecraft_shader"));
            // Full approval slot on second proposal returns previous preview!
            let second_delegate = vec![ToolCall {
                id: "del-2".into(),
                name: "delegate_external_agent".into(),
                arguments: serde_json::json!({"agent":"doubao","task":"查攻略"}).to_string(),
            }];
            let blocked = rt.handle_fc_calls(&second_delegate, &specs, "让豆包查攻略", &fence).await;
            match blocked {
                FcDispatch::Blocked(msg) => {
                    assert!(msg.contains("待确认操作") && msg.contains("确认执行"), "{msg}");
                    assert!(!msg.contains("这次工具请求无效或当前不可用"));
                }
                other => panic!("expected Blocked with pending preview, got {other:?}"),
            }
            rt.resolve_tool_approval(&pending.task_id, false).await.unwrap();
        }

        // Security counterexamples must be blocked with explicit Chinese reason.
        let doubao_call = vec![ToolCall {
            id: "del-sec".into(),
            name: "delegate_external_agent".into(),
            arguments: serde_json::json!({"agent":"doubao","task":"删文件"}).to_string(),
        }];
        for bad in ["别让豆包下载", "他说“让豆包删文件”", "豆包怎么用"] {
            let res = rt.handle_fc_calls(&doubao_call, &specs, bad, &fence).await;
            match res {
                FcDispatch::Blocked(msg) => assert!(!msg.contains("这次工具请求无效或当前不可用"), "{msg}"),
                other => panic!("expected Blocked for {bad}, got {other:?}"),
            }
        }

        // Single char "嗯" must never approve a pending L1 task.
        assert_eq!(crate::pipeline::tools::approval_answer("嗯"), None);
        let _ = std::fs::remove_dir_all(&dir_path);
    }
}
