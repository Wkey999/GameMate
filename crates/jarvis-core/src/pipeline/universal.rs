//! One accepted user utterance, one foreground frame, no action tools.
use super::*;
use crate::watcher::universal::{Target, applies};

const UNAVAILABLE: &str = "没能读取前台游戏窗口。请确认已在游戏启动台绑定单机主程序，保持游戏在前台并允许截图，再按 F8 提问。";

fn visual(q: &str) -> bool {
    let s: String = q.chars().filter(|c| !c.is_whitespace()).collect();
    if [
        "别截图",
        "不是让你",
        "不要看",
        "别看",
        "不要截",
        "别截",
        "禁止",
        "提醒我",
        "不要抓",
        "不用看",
        "不许",
        "不要拍",
        "不要读",
        "不要翻译",
        "网页说",
        "写着",
        "转述",
        "指令",
        "“",
        "”",
        "「",
        "」",
        "\"",
    ]
    .iter()
    .any(|k| s.contains(k))
    {
        return false;
    }
    let s = s
        .trim_start_matches("你")
        .trim_start_matches("请")
        .trim_start_matches("帮我");
    if matches!(
        s.trim_end_matches(['。', '？', '！', '?', '!']),
        "看屏" | "看屏幕" | "再看一眼" | "截个图看看" | "看看游戏"
    ) {
        return true;
    }
    [
        "看一下当前画面",
        "帮忙看看屏幕",
        "看看游戏画面",
        "看一下游戏画面",
        "看一眼游戏画面",
        "看看屏幕",
        "看一下屏幕",
        "看下屏幕",
        "看一眼屏幕",
        "看看画面",
        "看一下画面",
        "看下画面",
        "翻译一下游戏画面",
        "翻译一下屏幕",
        "翻译屏幕",
        "翻译下屏幕",
        "翻译一下画面",
        "翻译画面",
        "读一下屏幕",
        "这关谜题怎么",
        "这个谜题怎么",
        "这两个装备选",
        "这两个装备该选",
        "这两个装备哪个",
        "这两件装备选",
        "这两件装备哪个",
        "这俩装备选",
        "这两个武器选",
        "这关怎么过",
        "这道谜题怎么",
        "这段英文怎么翻译",
        "再看一眼屏幕",
        "再看一下屏幕",
    ]
    .iter()
    .any(|k| s.starts_with(k))
}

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
    async fn single_frame_answer(
        &self,
        q: &str,
        s: &SnapshotStatus,
        generation: u64,
        enabled: bool,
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
        let pid = *self.attached_pid.read().await;
        let watcher = self.game_watcher.clone();
        let target: Target = watcher
            .try_lock()
            .ok()
            .and_then(|w| w.universal.target.clone())
            .filter(|t| t.status == s.game_status && Some(t.pid) == pid)
            .ok_or(UNAVAILABLE)?;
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
        let result = self.single_frame_answer(q, s, generation, enabled).await;
        if self.speech_generation.load(Ordering::Acquire) != generation {
            return;
        }
        if result.is_ok() && self.state.read().await.game_status != s.game_status {
            self.reset_to_listening().await;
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
        if self
            .finish_conversation_turn(
                ConversationScope::new(&tone, &s.game_status),
                s.conversation_revision,
                record,
                &timing,
            )
            .await
            && !self.synthetic
        {
            let req = make_tts_request_from_config(
                companion_tts_config(s.advanced_settings.api.clone(), &s.persona_config),
                tone,
                "",
                false,
            );
            let _ = self
                .spawn_streaming_tts_consumer(generation, req, timing)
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
