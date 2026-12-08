//! Single-response dispatch. Model proposals cannot resolve approvals or choose native commands.
use super::*;
use crate::tools::fc::{BuiltinCall, ToolCall, ToolSpec, builtin_tool_specs, first_legal_call};

/// The model already selected an action: courtesy questions are valid proposals.
/// Only explicit vetoes and clearly quoted speech override that selection here.
fn explicit_action_veto(text: &str) -> bool {
    if [
        "别播放", "不要播放", "不用播放", "别保存", "不要保存", "不用保存",
        "别放", "不要放", "不用放", "别播", "不要播", "别切歌", "不要切歌", "取消",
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

#[derive(Clone)]
pub(super) struct FcFence {
    pub generation: u64,
    revision: u64,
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
            assert_eq!(
                rt.handle_fc_calls(&[play()], &specs, original, &fence)
                    .await,
                FcDispatch::Invalid
            );
        }
        let downgrade = call(
            "a",
            "delegate_external_agent",
            r#"{"agent":"codebuddy","task":"整理日报"}"#,
        );
        assert_eq!(
            rt.handle_fc_calls(&[downgrade], &specs, "Orca那里整理一份日报", &fence)
                .await,
            FcDispatch::Invalid
        );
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
        assert_eq!(outcome.answer, "这次工具请求无效或当前不可用，未执行操作。");
        assert!(fake.calls.lock().unwrap().is_empty());
        assert!(rt.state.read().await.recent_qa.is_empty());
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
        assert_eq!(rt.handle_fc_calls(
            &[call("save", "save_last_reply_to_desktop", "{}")],
            &specs,
            "帮我把刚才的回答存到桌面好吗？",
            &fence,
        )
        .await, FcDispatch::Handled);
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
                assert_eq!(
                    rt.handle_fc_calls(&[proposal], &specs, original, &fence).await,
                    FcDispatch::Invalid,
                    "{original}"
                );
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
        assert_eq!(
            rt.handle_fc_calls(&[play()], &specs, "来点梨花香", &fence)
                .await,
            FcDispatch::Invalid
        );
        let bad = call(
            "dup",
            "media_control",
            r#"{"action":"pause","accept":true}"#,
        );
        let dup = call("dup", "media_control", r#"{"action":"pause"}"#);
        assert_eq!(
            rt.handle_fc_calls(&[bad, dup], &specs, "让音乐歇歇", &fence)
                .await,
            FcDispatch::Invalid
        );
        rt.state
            .write()
            .await
            .advanced_settings
            .media_control
            .enabled = false;
        assert_eq!(
            rt.handle_fc_calls(
                &[call("x", "media_control", r#"{"action":"pause"}"#)],
                &specs,
                "让音乐歇歇",
                &fence
            )
            .await,
            FcDispatch::Invalid
        );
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
            FcDispatch::Handled
        );
        let pending = rt.agent_gate.lock().await.pending().unwrap();
        assert_eq!(pending.agent, Agent::Orca);
        assert_eq!(
            rt.agent_gate.lock().await.tasks()[0].state,
            crate::tools::TaskState::PendingApproval
        );
        let fake_approval = call("approval", "resolve_tool_approval", r#"{"accept":true}"#);
        assert_eq!(
            rt.handle_fc_calls(&[fake_approval], &specs, "确认执行", &fence)
                .await,
            FcDispatch::Invalid
        );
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
}
impl FcFence {
    pub(super) fn approval_identity(&self, interrupt: u64) -> String { serde_json::to_string(&(interrupt,self.revision,&self.game,&self.scope)).unwrap_or_default() }
    pub(super) fn new(status: &SnapshotStatus, generation: u64) -> Self {
        Self {
            generation,
            revision: status.conversation_revision,
            game: status.game_status.clone(),
            scope: ConversationScope::new(&status.persona_config.tone, &status.game_status),
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
pub(super) enum FcDispatch {
    Handled,
    MediaReceipt,
    Invalid,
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
                FcDispatch::Handled if outcome.answer.trim().is_empty() => {
                    return FcReply::NativeReceipt;
                }
                FcDispatch::Invalid if outcome.answer.trim().is_empty() => {
                    outcome.answer = "这次工具请求无效或当前不可用，未执行操作。".into()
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
            && ConversationScope::new(&state.persona_config.tone, &state.game_status) == fence.scope
            && !matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
    }
    pub(super) async fn fc_fence_valid(&self, fence: &FcFence) -> bool {
        self.fc_state_valid(&*self.state.read().await, fence)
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
        if explicit_action_veto(original) {
            return FcDispatch::Invalid;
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
            if let Some(candidate) = self.mcp.candidate(proposal, exposed) { return self.propose_mcp(candidate,fence).await; }
        }
        let Some(call) = legal else {
            return FcDispatch::Invalid;
        };
        // A model cannot demote a protected request into a different L0 action.
        let lower = original.to_ascii_lowercase();
        if lower.contains("musicdl") && !matches!(&call, BuiltinCall::Download(_)) {
            return FcDispatch::Invalid;
        }
        if (original.contains("桌面") || lower.contains("desktop"))
            && matches!(&call, BuiltinCall::Play { .. } | BuiltinCall::Control(_))
        {
            return FcDispatch::Invalid;
        }
        let media_receipt = matches!(&call, BuiltinCall::Control(_) | BuiltinCall::Play { .. });
        match call {
            BuiltinCall::Control(action) => {
                self.run_conversational_media(
                    media::MediaRequest::Control(action),
                    original,
                    Some(fence),
                )
                .await
            }
            BuiltinCall::Play { query, platform } => {
                // An explicit desktop requirement must not turn into playback.
                if crate::tools::desktop_intent(original) {
                    return FcDispatch::Invalid;
                }
                self.run_conversational_media(
                    media::MediaRequest::Search {
                        query,
                        platform: (platform != crate::tools::media::MediaPlatform::Auto)
                            .then_some(platform),
                    },
                    original,
                    Some(fence),
                )
                .await;
            }
            BuiltinCall::Download(query) => {
                self.run_conversational_media(media::MediaRequest::Download(query), original, Some(fence))
                .await
            }
            BuiltinCall::SaveLast => {
                self.save_last_answer_fenced(original, fence.generation, Some(fence))
                    .await;
            }
            BuiltinCall::Delegate(mut request) => {
                if tools::delegation(original).is_some_and(|expected| expected.agent != request.agent) { return FcDispatch::Invalid; }
                if (lower.contains("orca")
                    || ["龙娘", "奥卡", "欧卡"]
                        .iter()
                        .any(|name| original.contains(name)))
                    && request.agent != crate::tools::Agent::Orca
                {
                    return FcDispatch::Invalid;
                }
                request.export_to_desktop |= original.contains("桌面")
                    || original.to_ascii_lowercase().contains("desktop")
                    || request.task.contains("桌面")
                    || request.task.to_ascii_lowercase().contains("desktop");
                let preview = request.task.clone();
                request.task =
                    tools::task_with_context(&request.task, &self.state.read().await.recent_qa);
                match self
                    .dispatch_agent_proposal_fenced(
                        request,
                        &preview,
                        Some(fence.generation),
                        Some(fence),
                    )
                    .await
                {
                    Ok(_) => {
                        if !self.fc_fence_valid(fence).await {
                            return FcDispatch::Cancelled;
                        }
                    }
                    Err("agent_cancelled") => return FcDispatch::Cancelled,
                    Err(_) => {
                        let text =
                            "未能提交外部 Agent 任务，请检查启用状态、本机可用性或待审批任务。";
                        self.record_agent_reply(original, text.into()).await;
                        self.queue_agent_notice(text.into(), None).await;
                    }
                }
            }
        }
        if !self.fc_fence_valid(fence).await {
            FcDispatch::Cancelled
        } else if media_receipt {
            FcDispatch::MediaReceipt
        } else {
            FcDispatch::Handled
        }
    }
}
