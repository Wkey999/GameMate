use super::*;
use crate::tools::media::MediaPlayerDetection;
use std::sync::Mutex as SyncMutex;

#[derive(Default)]
struct FakeMedia {
    calls: SyncMutex<Vec<String>>,
    fail: AtomicBool,
}
impl MediaBackend for FakeMedia {
    fn snapshot(&self) -> Result<MediaStatus, &'static str> {
        self.calls.lock().unwrap().push("snapshot".into());
        if self.fail.load(Ordering::SeqCst) {
            return Err("media_unavailable");
        }
        Ok(MediaStatus {
            available: true,
            playing: true,
            title: "合成歌曲".into(),
            artist: "合成歌手".into(),
            source_app: "SyntheticMusic.exe".into(),
            detected_players: vec![],
        })
    }
    fn control(&self, action: MediaAction) -> Result<(), &'static str> {
        self.calls.lock().unwrap().push(format!("{action:?}"));
        if self.fail.load(Ordering::SeqCst) {
            Err("media_control_unsupported")
        } else {
            Ok(())
        }
    }
    fn detect_players(&self) -> Vec<MediaPlayerDetection> {
        self.calls.lock().unwrap().push("detect".into());
        vec![MediaPlayerDetection {
            platform: MediaPlatform::Spotify,
            installed: true,
        }]
    }
    fn open_uri(&self, uri: &str) -> Result<(), &'static str> {
        assert!(crate::tools::media::valid_search_uri(uri));
        self.calls.lock().unwrap().push(uri.into());
        if self.fail.load(Ordering::SeqCst) {
            Err("media_open_failed")
        } else {
            Ok(())
        }
    }
}
fn fixture() -> (JarvisRuntime, Arc<FakeMedia>) {
    let fake = Arc::new(FakeMedia::default());
    (JarvisRuntime::with_synthetic_media(fake.clone()), fake)
}
fn attached() -> GameAttachStatus {
    GameAttachStatus::Attached {
        game_id: "elden_ring".into(),
        display_name: "合成游戏".into(),
        save_tier: "fixture".into(),
    }
}

#[test]
fn media_imperatives_and_explicit_queries_only() {
    for (phrases, action) in [
        (
            vec!["下一首", "切歌", "换一首", "换首歌", "切下一首", "跳过这首"],
            MediaAction::Next,
        ),
        (
            vec!["上一首", "上首歌", "切回上一首", "放上一首"],
            MediaAction::Previous,
        ),
        (
            vec![
                "暂停音乐",
                "暂停播放",
                "暂停一下音乐",
                "别放歌了",
                "停一下歌",
                "音乐暂停",
            ],
            MediaAction::Pause,
        ),
        (
            vec!["继续播放", "恢复播放", "继续放歌", "音乐继续", "播放音乐"],
            MediaAction::Play,
        ),
        (
            vec![
                "现在放的什么歌",
                "这首歌叫什么",
                "当前在放什么歌",
                "现在听的是什么歌",
            ],
            MediaAction::NowPlaying,
        ),
    ] {
        for phrase in phrases {
            assert_eq!(
                media_intent(phrase),
                Some(MediaRequest::Control(action)),
                "{phrase}"
            );
        }
    }
    for (text, query, platform) in [
        ("放一首周杰伦的晴天", "周杰伦的晴天", None),
        ("帮我放首孤勇者", "孤勇者", None),
        ("点一首稻香", "稻香", None),
        ("用网易云放晴天", "晴天", Some(MediaPlatform::Netease)),
        (
            "用QQ音乐播一首七里香",
            "七里香",
            Some(MediaPlatform::QqMusic),
        ),
        ("用Spotify放Numb", "Numb", Some(MediaPlatform::Spotify)),
    ] {
        assert_eq!(
            media_intent(text),
            Some(MediaRequest::Search {
                query: query.into(),
                platform
            }),
            "{text}"
        );
    }
    for text in [
        "暂停游戏",
        "暂停一下",
        "暂停",
        "法环怎么暂停音乐",
        "暂停音乐是什么意思",
        "他说下一首",
        "她说放一首晴天",
        "「暂停音乐」",
        "我喜欢听晴天",
        "晴天是什么歌",
        "帮我放首歌可以吗",
        "放魔法",
        "播放攻击动画",
        "点一首",
        "用Spotify放",
        "下一首怎么说",
        "播放音乐是什么功能",
    ] {
        assert!(media_intent(text).is_none(), "{text}");
    }
}

#[tokio::test]
async fn media_ui_and_voice_share_enable_and_game_protection() {
    for game in [
        attached(),
        GameAttachStatus::PausedForPvp {
            process_name: "synthetic-pvp.exe".into(),
        },
    ] {
        let (rt, fake) = fixture();
        rt.state.write().await.game_status = game;
        rt.handle_command(CoreCommand::PlayExternalSong {
            query: "晴天".into(),
            platform: None,
        })
        .await
        .unwrap();
        assert!(rt.handle_media_utterance("用网易云放晴天").await);
        assert!(fake.calls.lock().unwrap().is_empty());
        assert!(
            rt.state.read().await.recent_qa[0]
                .answer
                .contains("游戏内暂不")
        );
        rt.handle_command(CoreCommand::MediaControl {
            action: MediaAction::Next,
        })
        .await
        .unwrap();
        assert!(rt.handle_media_utterance("暂停音乐").await);
        assert!(fake.calls.lock().unwrap().iter().any(|c| c == "Next"));
        assert!(fake.calls.lock().unwrap().iter().any(|c| c == "Pause"));
        fake.calls.lock().unwrap().clear();
        rt.state
            .write()
            .await
            .advanced_settings
            .media_control
            .enabled = false;
        rt.handle_command(CoreCommand::MediaControl {
            action: MediaAction::Play,
        })
        .await
        .unwrap();
        rt.handle_media_utterance("帮我放首孤勇者").await;
        rt.handle_command(CoreCommand::RefreshMediaStatus)
            .await
            .unwrap();
        assert!(fake.calls.lock().unwrap().is_empty());
        assert!(!rt.state.read().await.media_status.available);
    }
}

#[tokio::test]
async fn media_search_receipt_is_honest_and_preference_can_be_overridden() {
    let (rt, fake) = fixture();
    let mut events = rt.subscribe();
    rt.handle_command(CoreCommand::PlayExternalSong {
        query: " 晴天 & Numb ".into(),
        platform: None,
    })
    .await
    .unwrap();
    assert!(
        fake.calls
            .lock()
            .unwrap()
            .contains(&"spotify:search:%E6%99%B4%E5%A4%A9%20%26%20Numb".into())
    );
    let state = rt.state.read().await;
    assert!(
        state.recent_qa[0].answer.contains("已打开")
            && !state.recent_qa[0].answer.contains("正在播放")
    );
    assert_eq!(state.media_status.title, "合成歌曲");
    drop(state);
    assert!(matches!(
        events.try_recv().unwrap(),
        CoreEvent::MediaStatusChanged(_)
    ));
    rt.state
        .write()
        .await
        .advanced_settings
        .media_control
        .preferred_player = MediaPlatform::Netease;
    rt.handle_media_utterance("帮我放首孤勇者").await;
    assert!(
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.starts_with("https://music.163.com/#/search/m/?s="))
    );
    rt.handle_media_utterance("用QQ音乐播一首七里香").await;
    assert!(
        fake.calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.starts_with("https://y.qq.com/n/ryqq/search?w="))
    );
    rt.state.write().await.game_status = attached();
    rt.state
        .write()
        .await
        .advanced_settings
        .media_control
        .allow_deeplink_in_game = true;
    rt.handle_command(CoreCommand::PlayExternalSong {
        query: "Numb".into(),
        platform: Some(MediaPlatform::Spotify),
    })
    .await
    .unwrap();
    assert!(
        fake.calls
            .lock()
            .unwrap()
            .contains(&"spotify:search:Numb".into())
    );
}

#[tokio::test]
async fn media_device_failure_and_empty_input_degrade_without_panics() {
    let (rt, fake) = fixture();
    rt.handle_command(CoreCommand::PlayExternalSong {
        query: " \n\0 ".into(),
        platform: None,
    })
    .await
    .unwrap();
    assert!(fake.calls.lock().unwrap().is_empty());
    fake.fail.store(true, Ordering::SeqCst);
    rt.handle_command(CoreCommand::MediaControl {
        action: MediaAction::Pause,
    })
    .await
    .unwrap();
    assert!(rt.state.read().await.recent_qa[0].answer.contains("不支持"));
    rt.handle_media_utterance("这首歌叫什么").await;
    assert!(!rt.state.read().await.media_status.available);
    assert!(
        rt.state.read().await.recent_qa[0]
            .answer
            .contains("暂无可用")
    );
    rt.handle_media_utterance("点一首稻香").await;
    assert!(
        rt.state.read().await.recent_qa[0]
            .answer
            .contains("没有打开")
    );
}

#[tokio::test]
async fn media_receipt_speech_obeys_combat_pvp_recording_and_audio_ownership() {
    let (mut rt, _) = fixture();
    let spoken = Arc::new(SyncMutex::new(Vec::new()));
    let capture = spoken.clone();
    rt.agent_speech = Some(Arc::new(move |text| capture.lock().unwrap().push(text)));
    rt.state.write().await.running = true;
    rt.handle_media_utterance("下一首").await;
    for phase in [
        VoicePhase::Speaking,
        VoicePhase::Retrieving,
        VoicePhase::PreparingSpeech,
    ] {
        rt.state.write().await.voice_phase = phase;
        rt.tick_media_notices().await;
    }
    rt.state.write().await.voice_phase = VoicePhase::Listening;
    rt.state.write().await.game_status = GameAttachStatus::PausedForPvp {
        process_name: "fixture.exe".into(),
    };
    rt.tick_media_notices().await;
    rt.state.write().await.game_status = attached();
    rt.state.write().await.live_telemetry = Some(serde_json::from_value(serde_json::json!({
        "game_id":"elden_ring", "source":"fixture", "timestamp_ms":0, "in_combat":true, "summary_line":"fixture"
    })).unwrap());
    rt.tick_media_notices().await;
    rt.state
        .write()
        .await
        .live_telemetry
        .as_mut()
        .unwrap()
        .in_combat = false;
    rt.mic_flags.recording.store(true, Ordering::SeqCst);
    rt.tick_media_notices().await;
    rt.mic_flags.recording.store(false, Ordering::SeqCst);
    rt.qa_in_flight.store(true, Ordering::SeqCst);
    rt.tick_media_notices().await;
    rt.qa_in_flight.store(false, Ordering::SeqCst);
    assert!(spoken.lock().unwrap().is_empty());
    rt.tick_media_notices().await;
    rt.tick_media_notices().await;
    assert_eq!(spoken.lock().unwrap().as_slice(), ["已发送下一首。"]);
}

#[tokio::test]
async fn media_full_qa_route_controls_work_before_memory_or_model_and_preserve_wake_gate() {
    let (rt, fake) = fixture();
    rt.state.write().await.game_status = attached();
    for (i, text) in ["暂停一下音乐", "停一下歌", "下一首", "用Spotify放Numb"]
        .into_iter()
        .enumerate()
    {
        rt.execute_qa_pipeline(
            text.into(),
            false,
            None,
            Some(("synthetic-asr".into(), 0, 0)),
            Instant::now(),
        )
        .await;
        assert_eq!(rt.state.read().await.recent_qa.len(), i + 1, "{text}");
    }
    assert!(!rt.memory_loaded.load(Ordering::SeqCst));
    assert!(fake.calls.lock().unwrap().iter().any(|c| c == "Pause"));
    assert!(
        !fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.starts_with("spotify:"))
    );
    rt.state.write().await.audio_config.mode = ListeningMode::WakeNameOnly;
    // Test the directed gate separately: an unaddressed command must stay rejected.
    assert!(matches!(
        evaluate_utterance("暂停音乐", &rt.state.read().await.audio_config, false),
        UtteranceDecision::IgnoreNotAddressed
    ));
}

#[tokio::test]
async fn media_local_catalog_wins_over_external_search_without_sound_or_user_files() {
    let (mut rt, fake) = fixture();
    let dir = crate::tools::tests::fixture_dir();
    std::fs::write(dir.join("song.wav"), [0u8; 1024]).unwrap();
    std::fs::write(
        dir.join("songs.json"),
        r#"{"songs":[{"id":"fixture_song","title":"晴天","default_file":"song.wav"}]}"#,
    )
    .unwrap();
    rt.synthetic_song_dirs = vec![dir.clone()];
    for text in [
        "他说放一首晴天",
        "“放一首晴天”",
        "放一首晴天是什么意思",
        "我想知道晴天是谁唱的",
    ] {
        assert!(!rt.handle_music_utterance(text).await, "{text}");
    }
    assert!(rt.state.read().await.recent_qa.is_empty());
    assert!(fake.calls.lock().unwrap().is_empty());
    rt.execute_qa_pipeline("放一首晴天".into(), false, None, None, Instant::now())
        .await;
    assert!(fake.calls.lock().unwrap().is_empty());
    assert!(rt.state.read().await.recent_qa[0].id.starts_with("song-"));
    assert!(!rt.memory_loaded.load(Ordering::SeqCst));
    // Transport resume must remain SMTC even when the generic local playlist exists.
    rt.execute_qa_pipeline("播放音乐".into(), false, None, None, Instant::now())
        .await;
    assert!(fake.calls.lock().unwrap().iter().any(|c| c == "Play"));
    // Agent delegation must win even when its task mentions a real local catalog title.
    *rt.agent_registry.write().await = crate::tools::tests::registry();
    fake.calls.lock().unwrap().clear();
    rt.execute_qa_pipeline(
        "派 Orca 检查放一首晴天的请求".into(),
        false,
        None,
        None,
        Instant::now(),
    )
    .await;
    assert!(fake.calls.lock().unwrap().is_empty());
    assert!(rt.state.read().await.pending_tool_approval.is_some());
    std::fs::remove_file(dir.join("song.wav")).unwrap();
    std::fs::remove_file(dir.join("songs.json")).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

#[tokio::test]
async fn media_legacy_snapshot_and_event_roundtrip() {
    let (rt, fake) = fixture();
    let snapshot = rt
        .handle_command(CoreCommand::GetSnapshotStatus)
        .await
        .unwrap();
    let mut old = serde_json::to_value(snapshot).unwrap();
    old.as_object_mut().unwrap().remove("media_status");
    old["advanced_settings"]
        .as_object_mut()
        .unwrap()
        .remove("media_control");
    let restored: SnapshotStatus = serde_json::from_value(old).unwrap();
    assert_eq!(restored.media_status, MediaStatus::default());
    assert_eq!(
        restored.advanced_settings.media_control,
        crate::tools::media::MediaControlConfig::default()
    );
    let event = CoreEvent::MediaStatusChanged(MediaStatus::default());
    let json = serde_json::to_string(&event).unwrap();
    assert!(matches!(
        serde_json::from_str::<CoreEvent>(&json).unwrap(),
        CoreEvent::MediaStatusChanged(_)
    ));
    assert!(fake.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn media_search_rechecks_game_and_enable_after_slow_detection() {
    struct SlowDetection {
        started: SyncMutex<Option<tokio::sync::oneshot::Sender<()>>>,
        release: SyncMutex<std::sync::mpsc::Receiver<()>>,
        opened: AtomicBool,
    }
    impl MediaBackend for SlowDetection {
        fn snapshot(&self) -> Result<MediaStatus, &'static str> {
            Ok(MediaStatus::default())
        }
        fn control(&self, _: MediaAction) -> Result<(), &'static str> {
            Ok(())
        }
        fn detect_players(&self) -> Vec<MediaPlayerDetection> {
            if let Some(started) = self.started.lock().unwrap().take() {
                let _ = started.send(());
            }
            self.release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            Vec::new()
        }
        fn open_uri(&self, _: &str) -> Result<(), &'static str> {
            self.opened.store(true, Ordering::SeqCst);
            Ok(())
        }
    }
    for disable in [false, true] {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let backend = Arc::new(SlowDetection {
            started: SyncMutex::new(Some(tx)),
            release: SyncMutex::new(wait),
            opened: AtomicBool::new(false),
        });
        let rt = JarvisRuntime::with_synthetic_media(backend.clone());
        let task_runtime = rt.clone();
        let pending = tokio::spawn(async move {
            task_runtime
                .handle_command(CoreCommand::PlayExternalSong {
                    query: "晴天".into(),
                    platform: None,
                })
                .await
                .unwrap()
        });
        tokio::time::timeout(Duration::from_secs(5), rx)
            .await
            .unwrap()
            .unwrap();
        if disable {
            rt.state
                .write()
                .await
                .advanced_settings
                .media_control
                .enabled = false;
        } else {
            rt.state.write().await.game_status = attached();
        }
        release.send(()).unwrap();
        let result = tokio::time::timeout(Duration::from_secs(5), pending)
            .await
            .unwrap()
            .unwrap();
        assert!(!backend.opened.load(Ordering::SeqCst));
        assert!(result.recent_qa[0].answer.contains(if disable {
            "已关闭"
        } else {
            "游戏内暂不"
        }));
    }
}
