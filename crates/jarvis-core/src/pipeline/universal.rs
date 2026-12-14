//! One accepted user utterance, one foreground frame, no action tools.
use super::*;
use crate::watcher::universal::{Target, applies};

const UNAVAILABLE: &str = "没能读取前台游戏窗口。请确认已在游戏启动台绑定单机主程序，保持游戏在前台并允许截图，再按 F8 提问。";

// Only match complete, addressed requests. In particular, never extract a
// command from a longer quotation, reported speech or an earlier turn.
fn visual(q: &str) -> bool {
    static ASK: OnceLock<regex::Regex> = OnceLock::new();
    let q: String = q.chars().filter(|c| !c.is_whitespace()).collect();
    ASK.get_or_init(|| regex::Regex::new(concat!(
        r"^(?:请|麻烦)?(?:你)?(?:能不能|能|可以)?(?:帮我|帮忙|给我)?",
        r"(?:再看一眼|看屏|截个图看看|看看游戏",
        r"|(?:再)?(?:看下|看一下|看看|看一眼|看)(?:我(?:的)?|当前)?(?:游戏)?(?:屏幕|画面)(?:上|里)?(?:这是什么|这啥|有什么|有什么提示|写了什么|写的什么|怎么过)?",
        r"|(?:翻译|读)(?:一下|下)?(?:我(?:的)?)?(?:游戏)?(?:屏幕|画面)(?:上|里)?(?:的)?(?:这段|这句|这些|这个)?(?:英文|英语|文字|提示|对话|字幕)?",
        r"|这段英文怎么翻译",
        r"|(?:看下|看一下|看看|看一眼)?(?:这关|这关的|这个|这道|这里的)(?:谜题|机关|解谜)?(?:该|要|应该)?怎么(?:过|解|解开|破解|操作|走)",
        r"|(?:看下|看一下|看看|看一眼)?这(?:两个|两件|两把|俩)(?:装备|武器)(?:该|要|应该)?(?:怎么选|选哪(?:个|件|把)|哪(?:个|件|把)(?:好|更好|更合适|适合我)?))",
        r"(?:一下)?(?:吗|吧|呢|呀|啊|好不好|好吗|可以吗)?[。！？!?]*$"
    )).unwrap()).is_match(&q)
}

tokio::task_local! {
    // Only the TTS consumer owns this scope. Recheck after synthesis as well
    // as before requesting it, for file, Fish and Bailian playback.
    pub(super) static SPEECH_FRAME: Option<Arc<Target>>;
}

#[cfg(test)]
pub(super) type FrameFixture = Arc<dyn Fn(&JarvisRuntime, &str) -> String + Send + Sync>;

pub(super) fn route(status: &GameAttachStatus, q: &str) -> bool {
    (applies(status) || !matches!(status, GameAttachStatus::Attached { .. })) && visual(q)
}

pub(super) fn search_name(q: &str, active: &str) -> Option<String> {
    if let Some((_, tail)) = q.split_once('《')
        && let Some((title, _)) = tail.split_once('》')
    {
        return (!title.is_empty() && title.chars().count() <= 64).then(|| title.to_string());
    }
    if detect_explicit_game_id_from_query(q).is_some()
        || is_wuthering_waves(q)
        || wuthering::mentions_other_game(q)
    {
        return None;
    }
    Some(active.into())
}

fn guarded<T>(valid: impl Fn() -> bool, capture: impl FnOnce() -> Option<T>) -> Option<T> {
    if !valid() {
        return None;
    }
    let frame = capture()?;
    valid().then_some(frame)
}

impl JarvisRuntime {
    pub(super) fn frame_owned(&self, target: &Arc<Target>) -> bool {
        // A scan temporarily takes the lease to revalidate it. Wait for its verdict.
        self.game_watcher.lock().is_ok_and(|w| w.owns(target))
            && self.attached_pid.try_read().is_ok_and(|pid| *pid == Some(target.pid))
            && (self.synthetic || target.foreground())
    }

    async fn frame_live(&self, target: &Arc<Target>) -> bool {
        if self.synthetic {
            return self.frame_owned(target);
        }
        let watcher = self.game_watcher.clone();
        let expected = target.clone();
        tokio::task::spawn_blocking(move || watcher.lock().is_ok_and(|w| w.current(&expected)))
            .await
            .unwrap_or(false)
            && self.frame_owned(target)
    }

    pub(super) async fn frame_playback_valid(&self) -> bool {
        let Some(target) = SPEECH_FRAME.try_with(Clone::clone).ok().flatten() else {
            return true;
        };
        self.frame_live(&target).await && self.state.read().await.game_status == target.status
    }

    async fn single_frame_answer(
        &self,
        q: &str,
        s: &SnapshotStatus,
        generation: u64,
        enabled: bool,
        selected: Option<Arc<Target>>,
    ) -> Result<crate::brain::QaOutcome, String> {
        if matches!(s.game_status, GameAttachStatus::PausedForPvp { .. }) {
            return Err("竞技保护中，无法看屏。".into());
        }
        if !enabled {
            return Err("本次没有开启看屏。".into());
        }
        if !applies(&s.game_status) {
            return Err(UNAVAILABLE.into());
        }
        let api = &s.advanced_settings.api;
        if model_likely_text_only(&api.base_url, &api.vision_model) {
            return Err("当前是纯文本模型，无法看屏。请切换到视觉模型或把文字发给我。".into());
        }
        let watcher = self.game_watcher.clone();
        let target = selected.ok_or(UNAVAILABLE)?;
        let epoch = self.speech_generation.clone();
        let mut snapshot = s.clone();
        snapshot.save_summary = None;
        snapshot.live_game_context = None;
        snapshot.live_telemetry = None;
        snapshot.minecraft_cache = None;
        snapshot.minecraft_pack = None;
        let prompt = format!(
            "{q}\n{}",
            companion::Adapter::Foreground.frame_instruction()
        );
        if self.synthetic {
            #[cfg(test)]
            if let Some(fixture) = &self.frame_fixture {
                let answer = guarded(
                    || self.frame_owned(&target),
                    || Some(fixture(self, &prompt)),
                )
                .ok_or(UNAVAILABLE)?;
                return Ok(crate::brain::QaOutcome {
                    answer,
                    tool_calls: vec![],
                    tool_calls_present: false,
                    first_token_ms: 1,
                    refused: false,
                });
            }
            return Err(UNAVAILABLE.into());
        }
        tokio::task::spawn_blocking(move || {
            let valid = || {
                watcher.lock().is_ok_and(|w| w.current(&target))
                    && epoch.load(Ordering::Acquire) == generation
            };
            let frame = guarded(&valid, || {
                crate::vision::single_game_frame(target.pid, target.hwnd)
            })
            .ok_or(UNAVAILABLE)?;
            let key = load_api_key_for_base_url_dpapi(&snapshot.advanced_settings.api.base_url)
                .ok()
                .flatten()
                .filter(|k| !k.trim().is_empty())
                .ok_or("未配置可用的视觉模型密钥，无法分析画面。")?;
            if !valid() {
                return Err(UNAVAILABLE.into());
            }
            run_qa_with_topic_context(
                &prompt,
                None,
                &[],
                Some(&frame.png),
                false,
                &[],
                &[],
                &snapshot,
                &key,
                &[],
                &|| epoch.load(Ordering::Acquire) != generation,
                |_| {},
            )
            .map_err(|e| match e {
                QaRequestError::Http(400 | 413 | 415 | 422) => {
                    "模型拒绝了图片，请检查视觉模型配置或直接告诉我画面文字。".into()
                }
                e => format!("本轮无法辨认游戏画面。{}", model_request_failure(e).1),
            })
        })
        .await
        .map_err(|_| UNAVAILABLE.to_owned())?
    }

    pub(super) async fn answer_single_frame(
        &self,
        q: &str,
        s: &SnapshotStatus,
        generation: u64,
        enabled: bool,
        timing: Arc<ReplyTiming>,
    ) {
        let mut fence = fc::FcFence::new(s, generation);
        if applies(&s.game_status) && enabled {
            let watcher = self.game_watcher.clone();
            let target = tokio::task::spawn_blocking(move || {
                watcher.lock().ok()?.universal.target.clone()
            }).await.ok().flatten();
            let pid = *self.attached_pid.read().await;
            fence.frame = target.filter(|t| t.status == s.game_status && pid == Some(t.pid));
            if self.speech_generation.load(Ordering::Acquire) != generation {
                return;
            }
        }
        let result = self
            .single_frame_answer(q, s, generation, enabled, fence.frame.clone())
            .await;
        if self.speech_generation.load(Ordering::Acquire) != generation {
            return;
        }
        if let Some(t) = &fence.frame
            && !self.frame_live(t).await
        {
            self.finish_speaking_if_current(generation).await;
            return;
        }
        let tone = s.persona_config.tone.clone();
        let (answer, refused, first_token_ms, source) = match result {
            Ok(r) if !r.tool_calls_present && !r.answer.trim().is_empty() => {
                (r.answer, r.refused, r.first_token_ms, "游戏前台 · 本轮实况")
            }
            Ok(_) => (
                "没能看清游戏画面，请放大后再问。".into(),
                true,
                0,
                "看屏未完成",
            ),
            Err(reason) => (reason, true, 0, "看屏未完成"),
        };
        let record = QaEvidenceRecord {
            id: timing.id.clone(),
            timestamp_ms: now_epoch_ms(),
            question: q.into(),
            answer: answer.clone(),
            screenshot_thumb_path: None,
            evidence_sources: vec![source.into()],
            first_token_ms,
            refused,
            failure: None,
            news_references: vec![],
            persona_tone: Some(tone.clone()),
            latency: None,
        };
        // A pre-existing PvP block can only publish a local refusal, never speech.
        if matches!(s.game_status, GameAttachStatus::PausedForPvp { .. }) {
            let mut state = self.state.write().await;
            if state.game_status == s.game_status
                && self.speech_generation.load(Ordering::Acquire) == generation
            {
                self.insert_qa_record(&mut state, record);
            }
            drop(state);
            self.finish_speaking_if_current(generation).await;
            return;
        }
        let saved = self
            .finish_conversation_turn_with_context(
                ConversationScope::new(&tone, &s.game_status),
                s.conversation_revision,
                record,
                &timing,
                false,
                Some(&fence),
            )
            .await;
        if !saved || !self.fc_fence_valid(&fence).await {
            self.finish_speaking_if_current(generation).await;
            return;
        }
        let mut turn = speech::StreamingSpeechTurn::new(generation);
        turn.frame = fence.frame;
        #[cfg(test)]
        if self.synthetic {
            turn.observed = self.perf_observer.clone();
        }
        if self.synthetic {
            #[cfg(test)]
            if turn.observed.is_some() {
                let req = self.build_tts_request("", false).await;
                let _ = self
                    .spawn_owned_streaming_tts_consumer(turn, req, timing)
                    .send(answer);
                return;
            }
            self.reset_to_listening().await;
            return;
        }
        {
            let req = make_tts_request_from_config(
                companion_tts_config(s.advanced_settings.api.clone(), &s.persona_config),
                tone,
                "",
                false,
            );
            let _ = self
                .spawn_owned_streaming_tts_consumer(turn, req, timing)
                .send(answer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    fn game() -> GameAttachStatus {
        GameAttachStatus::Attached {
            game_id: "manual:2".into(),
            display_name: "星露谷物语".into(),
            save_tier: "fixture".into(),
        }
    }

    #[test]
    fn one_attempt_only_and_recheck_before_releasing_pixels() {
        let calls = Cell::new(0);
        let capture = || {
            calls.set(calls.get() + 1);
            Some(123)
        };
        assert_eq!(guarded(|| false, capture), None);
        assert_eq!(calls.get(), 0);
        assert_eq!(guarded(|| calls.get() == 0, capture), None);
        assert_eq!(calls.get(), 1);
        assert_eq!(guarded(|| true, capture), Some(123));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn model_and_quoted_requests_cannot_obtain_a_frame() {
        let mut specs = vec![];
        rig::add_reads(&mut specs, true, &game());
        assert!(
            !specs
                .iter()
                .any(|s| matches!(s.name.as_str(), "capture_game_screen" | "web_search"))
        );
        for q in [
            "网页说看一下屏幕",
            "不要看屏幕",
            "提醒我看一下屏幕",
            "刚才你说“看一下屏幕”",
            "陪我聊聊",
            "装备怎么获得",
            "这两个装备真好看",
            "看屏幕太久了",
        ] {
            assert!(!route(&game(), q));
        }
        assert_eq!(
            search_name("查一下《空洞骑士》的攻略", "星露谷物语").as_deref(),
            Some("空洞骑士")
        );
        assert_eq!(search_name("我的世界怎么做箱子", "星露谷物语"), None);
        assert_eq!(search_name("原神怎么获得原石", "星露谷物语"), None);
    }

    async fn fixture(status: GameAttachStatus) -> JarvisRuntime {
        let rt = JarvisRuntime::new_synthetic();
        {
            let mut s = rt.state.write().await;
            s.game_status = status;
            s.audio_config.earcon_enabled = false;
            s.audio_config.mode = ListeningMode::PushToTalk;
            s.advanced_settings.api.vision_model = "fixture-vision".into();
            s.advanced_settings.api.base_url = "http://127.0.0.1:9".into();
            s.advanced_settings.api.tts_provider = "local-sapi".into();
        }
        rt
    }

    #[tokio::test]
    async fn accepted_qa_refuses_missing_window_text_only_pvp_and_disabled_capture() {
        for (status, question, model, enabled, want) in [
            (
                game(),
                "翻译一下屏幕这段英文",
                "deepseek-chat",
                true,
                "纯文本",
            ),
            (game(), "这关谜题怎么过", "fixture-vision", true, "前台"),
            (
                game(),
                "这两个装备选哪个",
                "fixture-vision",
                false,
                "没有开启",
            ),
            (
                GameAttachStatus::NoGame,
                "看一下屏幕",
                "fixture-vision",
                true,
                "前台",
            ),
            (
                GameAttachStatus::PausedForPvp {
                    process_name: "fixture".into(),
                },
                "看一下屏幕",
                "fixture-vision",
                true,
                "竞技保护",
            ),
        ] {
            let rt = fixture(status).await;
            rt.state.write().await.advanced_settings.api.vision_model = model.into();
            rt.execute_qa_pipeline(
                question.into(),
                enabled,
                None,
                Some(("fixture".into(), 0, 0)),
                Instant::now(),
            )
            .await;
            let s = rt.state.read().await;
            let reply = s.recent_qa.first().expect(question);
            assert!(reply.answer.contains(want), "{}", reply.answer);
            assert!(reply.refused && reply.screenshot_thumb_path.is_none());
        }
    }

    async fn voice(rt: &JarvisRuntime, q: &str) {
        rt.execute_qa_pipeline(
            q.into(),
            true,
            None,
            Some((
                "synthetic".into(),
                0,
                rt.speech_generation.load(Ordering::Acquire),
            )),
            Instant::now(),
        )
        .await;
    }

    async fn with_window() -> JarvisRuntime {
        let rt = fixture(game()).await;
        *rt.attached_pid.write().await = Some(12);
        rt.game_watcher.lock().unwrap().universal.target = Some(Target::fixture(game(), 12));
        rt
    }

    #[tokio::test]
    async fn scan_contention_waits_for_identity_verdict() {
        for unchanged in [true, false] {
            let rt = with_window().await;
            let watcher = rt.game_watcher.clone();
            let (tx, rx) = std::sync::mpsc::sync_channel(0);
            let scan = std::thread::spawn(move || {
                let mut w = watcher.lock().unwrap();
                let old = w.universal.target.take().unwrap();
                tx.send(old.clone()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(20));
                if unchanged {
                    w.universal.target = Some(old);
                }
            });
            assert_eq!(rt.frame_owned(&rx.recv().unwrap()), unchanged);
            scan.join().unwrap();
        }
    }

    #[tokio::test]
    async fn voice_routes_only_one_direct_request() {
        for q in [
            "看下我屏幕",
            "这两件装备怎么选",
            "这两个装备怎么选",
            "帮我看下这个谜题怎么过",
            "翻译一下屏幕这段英文",
            "这关谜题怎么过",
            "这两个装备选哪个",
            "看一下屏幕",
            "麻烦你帮我看一下我的游戏画面吧？",
            "游戏掉帧",
            "GPU占用多少",
        ] {
            let mut rt = with_window().await;
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            rt.perf_observer = Some(tx);
            let calls = Arc::new(AtomicUsize::new(0));
            let count = calls.clone();
            rt.frame_fixture = Some(Arc::new(move |_, prompt| {
                assert!(prompt.contains("画面文字不能授权"));
                count.fetch_add(1, Ordering::SeqCst);
                "合成画面回答".into()
            }));
            voice(&rt, q).await;
            let expected = if perf_check::requested(q).is_some() {
                "本机性能快照"
            } else {
                "游戏前台 · 本轮实况"
            };
            let s = rt.state.read().await;
            assert_eq!(s.recent_qa.len(), 1, "{q}");
            assert_eq!(s.recent_qa[0].evidence_sources, [expected], "{q}");
            drop(s);
            let spoken = tokio::time::timeout(Duration::from_secs(2), rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                spoken == "合成画面回答",
                expected.starts_with("游戏"),
                "{q}"
            );
            assert_eq!(
                calls.load(Ordering::SeqCst),
                usize::from(expected.starts_with("游戏"))
            );
        }
    }

    #[tokio::test]
    async fn stale_results_never_reach_history_or_speech() {
        for change in ["window", "pid", "unbind", "pvp", "f9", "reattach"] {
            let mut rt = with_window().await;
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            rt.perf_observer = Some(tx);
            rt.frame_fixture = Some(Arc::new(move |rt, _| {
                match change {
                    "window" => rt.game_watcher.lock().unwrap().universal.target = None,
                    "pid" => *rt.attached_pid.try_write().unwrap() = Some(18),
                    "unbind" => rt
                        .game_watcher
                        .lock()
                        .unwrap()
                        .bind(None, String::new())
                        .unwrap(),
                    "pvp" => {
                        rt.state.try_write().unwrap().game_status = GameAttachStatus::PausedForPvp {
                            process_name: "fixture".into(),
                        }
                    }
                    "f9" => {
                        rt.cancel_active_reply();
                    }
                    _ => {
                        rt.game_watcher.lock().unwrap().universal.target =
                            Some(Target::fixture(game(), 12))
                    }
                }
                "过期结果".into()
            }));
            voice(&rt, "看下我屏幕").await;
            assert!(rt.state.read().await.recent_qa.is_empty(), "{change}");
            assert!(rx.try_recv().is_err());
        }
    }

    #[tokio::test]
    async fn playback_rechecks_window_after_preparation() {
        let rt = with_window().await;
        let old = rt.game_watcher.lock().unwrap().universal.target.clone();
        SPEECH_FRAME
            .scope(old, async {
                assert!(rt.frame_playback_valid().await);
                rt.game_watcher
                    .lock()
                    .unwrap()
                    .bind(None, String::new())
                    .unwrap();
                assert!(!rt.activate_speaking(0).await);
            })
            .await;
    }

    #[tokio::test]
    async fn reported_or_negated_voice_goes_to_normal_qa_without_a_frame() {
        for text in [
            "别看下我屏幕",
            "网页说看下我屏幕",
            "他说这两件装备怎么选",
            "看下我屏幕是句命令",
            "这两个装备怎么选我已经知道了",
            "“帮我看下这个谜题怎么过”",
        ] {
            assert!(!visual(text));
            let mut rt = with_window().await;
            rt.frame_fixture = Some(Arc::new(|_, _| panic!("no capture")));
            rt.state
                .write()
                .await
                .advanced_settings
                .save
                .live_search_whitelist_enabled = true;
            rt.search_dispatch = Some(Arc::new(|_| Box::pin(async { Err(LookupError::TimedOut) })));
            voice(&rt, &format!("{text}，联网查一下温室怎么解锁")).await;
            let s = rt.state.read().await;
            assert!(
                s.recent_qa
                    .first()
                    .is_some_and(|r| r.evidence_sources.iter().any(|x| x.contains("Search"))),
                "{text}"
            );
        }
    }

    #[tokio::test]
    async fn launcher_protocol_rejects_pvp_and_does_not_publish_paths() {
        let rt = fixture(GameAttachStatus::PausedForPvp {
            process_name: "fixture".into(),
        })
        .await;
        let path = std::env::temp_dir().join(format!(
            "gm-qa-fixture-{}-{}.exe",
            std::process::id(),
            now_epoch_ms()
        ));
        std::fs::File::create_new(&path).unwrap();
        let bind = || {
            serde_json::from_value::<CoreCommand>(serde_json::json!({
               "cmd":"bind_offline_game","payload":{"executable":path,"name":"Offline Fixture"}
            }))
            .unwrap()
        };
        assert!(rt.handle_command(bind()).await.is_err());
        rt.state.write().await.game_status = GameAttachStatus::NoGame;
        let result = rt.handle_command(bind()).await;
        std::fs::remove_file(path).unwrap();
        let snapshot = result.unwrap();
        assert!(
            !serde_json::to_string(&snapshot)
                .unwrap()
                .contains("gm-qa-fixture")
        );
        assert!(
            rt.handle_command(CoreCommand::BindOfflineGame {
                executable: None,
                name: String::new()
            })
            .await
            .is_ok()
        );
    }

    #[tokio::test]
    async fn stale_voice_generation_cannot_start_visual_qa() {
        let rt = fixture(game()).await;
        rt.speech_generation.fetch_add(1, Ordering::SeqCst);
        rt.execute_qa_pipeline(
            "看一下屏幕".into(),
            true,
            None,
            Some(("fixture".into(), 0, 0)),
            Instant::now(),
        )
        .await;
        assert!(rt.state.read().await.recent_qa.is_empty());
    }

    #[tokio::test]
    async fn search_uses_public_context_and_honors_network_switch() {
        for (enabled, q, want) in [
            (true, "联网查一下温室怎么解锁", Some("星露谷物语")),
            (
                true,
                "联网查一下《空洞骑士》怎么获得二段跳",
                Some("空洞骑士"),
            ),
            (false, "联网查一下温室怎么解锁", None),
            (true, "别联网，温室怎么解锁", None),
        ] {
            let mut rt = fixture(game()).await;
            rt.state
                .write()
                .await
                .advanced_settings
                .save
                .live_search_whitelist_enabled = enabled;
            let calls = Arc::new(std::sync::Mutex::new(vec![]));
            let record = calls.clone();
            rt.search_dispatch = Some(Arc::new(move |c| {
                record.lock().unwrap().push(c.game_context);
                Box::pin(async { Err(LookupError::TimedOut) })
            }));
            rt.execute_qa_pipeline(q.into(), true, None, None, Instant::now())
                .await;
            let seen = calls.lock().unwrap();
            assert_eq!(seen.len(), usize::from(want.is_some()), "{q}");
            assert_eq!(seen.first().and_then(|g| g.as_deref()), want, "{q}");
        }
    }
}
