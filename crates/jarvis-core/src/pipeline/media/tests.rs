use super::*;

struct InstallFixture { python: SyncMutex<Option<std::path::PathBuf>>, launches: std::sync::atomic::AtomicUsize, fail: bool }
impl crate::tools::media::MediaBackend for InstallFixture {
    fn snapshot(&self) -> Result<MediaStatus, &'static str> { Ok(MediaStatus::default()) }
    fn control(&self, _: MediaAction) -> Result<(), &'static str> { Ok(()) }
    fn detect_players(&self) -> Vec<crate::tools::media::MediaPlayerDetection> { vec![] }
    fn open_uri(&self, _: &str) -> Result<(), &'static str> { panic!("no native URI") }
    fn detect_python(&self) -> Option<std::path::PathBuf> { self.python.lock().unwrap().clone() }
    fn musicdl_module_present(&self, _: &std::path::Path) -> bool { !self.fail && self.launches.load(Ordering::Acquire) == 1 }
    fn install_musicdl(&self, python: &std::path::Path) -> Result<(), &'static str> {
        assert_eq!(crate::tools::media::musicdl_install_invocation(python).unwrap().args, ["-m", "pip", "install", "musicdl"]);
        self.launches.fetch_add(1, Ordering::SeqCst);
        if self.fail { Err("musicdl_install_failed") } else { Ok(()) }
    }
}
#[tokio::test]
async fn media_install_mock_approval_path_recheck_and_completion_refresh() {
    let dir = crate::tools::tests::fixture_dir(); let python = dir.join("python.exe"); std::fs::write(&python, []).unwrap();
    for scenario in ["missing", "reject", "expired", "path_changed", "game", "disabled", "accept", "install_failed"] {
        let backend = Arc::new(InstallFixture { python: SyncMutex::new((scenario != "missing").then_some(python.clone())), launches: std::sync::atomic::AtomicUsize::new(0), fail: scenario == "install_failed" });
        let rt = JarvisRuntime::with_synthetic_media(backend.clone());
        rt.handle_command(CoreCommand::InstallMusicdl).await.unwrap();
        assert_eq!(backend.launches.load(Ordering::SeqCst), 0);
        if scenario == "missing" {
            assert!(rt.agent_gate.lock().await.pending().is_none());
            assert!(rt.state.read().await.system_activities[0].summary.contains("Python 3"));
        } else {
            let pending = rt.agent_gate.lock().await.pending().unwrap();
            assert_eq!(pending.kind.as_deref(), Some("musicdl_install"));
            if scenario == "path_changed" { *backend.python.lock().unwrap() = Some(dir.join("other/python.exe")); }
            if scenario == "game" { rt.state.write().await.game_status = attached(); }
            if scenario == "disabled" { rt.state.write().await.advanced_settings.media_control.enabled = false; }
            if scenario == "expired" { rt.agent_gate.lock().await.expire(pending.expires_at_ms); }
            assert!(!rt.launch_musicdl_install(Some(python.to_string_lossy().as_ref()), now_epoch_ms().saturating_sub(1), 0).await.starts_with("已打开"));
            assert!(!rt.launch_musicdl_install(Some(python.to_string_lossy().as_ref()), now_epoch_ms() + 120_000, u64::MAX).await.starts_with("已打开"));
            assert_eq!(backend.launches.load(Ordering::SeqCst), 0);
            let _ = rt.resolve_tool_approval(&pending.task_id, scenario != "reject").await;
            assert_eq!(backend.launches.load(Ordering::SeqCst), usize::from(matches!(scenario, "accept" | "install_failed")), "{scenario}");
            let _ = rt.resolve_tool_approval(&pending.task_id, true).await;
            assert_eq!(backend.launches.load(Ordering::SeqCst), usize::from(matches!(scenario, "accept" | "install_failed")));
        }
        let state = rt.state.read().await;
        assert!(state.recent_qa.is_empty());
        assert_eq!(state.media_status.musicdl_auto_available, scenario == "accept");
        if scenario == "accept" { assert!(state.system_activities[0].summary.contains("已安装就绪")); }
        if scenario == "install_failed" { assert!(state.system_activities[0].summary.contains("安装失败")); }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
#[test]
fn media_spoken_slots_preserve_title_and_platform() {
    assert_eq!(media_intent("放一首首尔"), Some(MediaRequest::Search { query: "首尔".into(), artist: None, refetch: false, platform: None }));
    for text in ["你去QQ音乐给我放首梨花香。", "嗯，那个，帮我在QQ音乐再听一首梨花香。", "哎，算了，去QQ音乐搜梨花香。", "给我放一首梨花香到QQ音乐。", "在QQ音乐给我放帮我一首梨花香。"] {
        assert_eq!(media_intent(text), Some(MediaRequest::Search { query: "梨花香".into(), artist: None, refetch: false, platform: Some(MediaPlatform::QqMusic) }), "{text}");
    }
    for verb in ["放", "播", "播放", "点", "来", "听"] {
        assert_eq!(media_intent(&format!("呃，给我{verb}首梨花香。")), Some(MediaRequest::Search { query: "梨花香".into(), artist: None, refetch: false, platform: None }));
    }
    for text in ["你去QQ音乐给我放首梨花香吗", "梨花香是谁唱的", "QQ音乐梨花香哪年发的", "他说你去QQ音乐给我放首梨花香", "你去QQ音乐给我放首魔法攻击", "QQ音乐什么意思", "我今天听QQ音乐", "听首梨花香怎么操作", "你去QQ音乐给我放首梨花香呢"] {
        assert!(media_intent(text).is_none(), "{text}");
    }
}

#[test]
fn media_recommendations_defer_to_fc_and_named_artists_split() {
    for utterance in [
        "随便放首好听的日文歌",
        "推荐首韩文歌",
        "来首燃一点的动漫歌",
        "把梨花香换个版本",
        "放首晴天，重找",
    ] {
        assert!(media_intent(utterance).is_none(), "{utterance}");
        assert!(crate::tools::media::is_vague_music_query(utterance), "{utterance}");
    }

    for (utterance, title, artist) in [
        ("放一首李宇春的梨花香", "梨花香", "李宇春"),
        ("放首摩登兄弟的讲真的", "讲真的", "摩登兄弟"),
        ("放首我的歌声里", "我的歌声里", ""),
        ("放首你不知道的事", "你不知道的事", ""),
    ] {
        assert_eq!(media_intent(utterance), Some(MediaRequest::Search {
            query: title.into(),
            artist: (!artist.is_empty()).then(|| artist.to_owned()),
            refetch: false,
            platform: None,
        }), "{utterance}");
    }
}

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
            ..Default::default()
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

#[tokio::test]
async fn media_refresh_command_only_publishes_status_with_empty_or_existing_history() {
    for with_history in [false, true] {
        let (mut rt, fake) = fixture();
        let spoken = Arc::new(SyncMutex::new(Vec::new()));
        let capture = spoken.clone();
        rt.agent_speech = Some(Arc::new(move |text| capture.lock().unwrap().push(text)));
        {
            let mut state = rt.state.write().await;
            state.running = true;
            state.voice_phase = VoicePhase::Listening;
        }
        if with_history {
            rt.handle_command(CoreCommand::MediaControl { action: MediaAction::Pause })
                .await.unwrap();
            rt.tick_media_notices().await;
            assert_eq!(spoken.lock().unwrap().as_slice(), ["已发送暂停。"]);
            spoken.lock().unwrap().clear();
        }
        let history = serde_json::to_value(&rt.state.read().await.recent_qa).unwrap();
        let activities = serde_json::to_value(&rt.state.read().await.system_activities).unwrap();
        let mut events = rt.subscribe();
        for mode in ["available", "unavailable", "disabled"] {
            fake.fail.store(mode == "unavailable", Ordering::SeqCst);
            rt.state.write().await.advanced_settings.media_control.enabled = mode != "disabled";
            for _ in 0..3 {
                fake.calls.lock().unwrap().clear();
                let snapshot = rt.handle_command(CoreCommand::RefreshMediaStatus).await.unwrap();
                assert_eq!(serde_json::to_value(&snapshot.recent_qa).unwrap(), history);
                assert_eq!(serde_json::to_value(&snapshot.system_activities).unwrap(), activities);
                assert_eq!(snapshot.media_status.available, mode == "available");
                assert_eq!(snapshot.media_status.title, if mode == "available" { "合成歌曲" } else { "" });
                let CoreEvent::MediaStatusChanged(status) = events.try_recv().unwrap() else {
                    panic!("refresh must publish a media status event only");
                };
                assert_eq!(status, snapshot.media_status);
                assert!(matches!(events.try_recv(), Err(tokio::sync::broadcast::error::TryRecvError::Empty)));
                assert_eq!(fake.calls.lock().unwrap().as_slice(), if mode == "disabled" { &[][..] } else { &["snapshot", "detect"][..] });
                assert!(rt.media_notices.lock().unwrap().is_empty());
                rt.tick_media_notices().await;
                assert!(spoken.lock().unwrap().is_empty());
            }
        }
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
                "停一下歌",
                "音乐暂停",
            ],
            MediaAction::Pause,
        ),
        (
            vec!["停止播放", "停止音乐", "别放歌了", "关掉音乐", "关闭音乐", "取消放歌"],
            MediaAction::Stop,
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
        ("放一首周杰伦的晴天", "晴天", None),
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
                artist: if text == "放一首周杰伦的晴天" { Some("周杰伦".into()) } else { None },
                refetch: false,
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
            rt.state.read().await.system_activities[0]
                .summary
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
async fn proactive_song_waits_for_explicit_followup_and_runs_existing_media_once() {
    let (rt, fake) = fixture();
    {
        let mut state = rt.state.write().await;
        state.running = true;
        state.voice_phase = VoicePhase::Listening;
        state.advanced_settings.media_control.enabled = true;
        state.advanced_settings.media_control.musicdl_auto_play = false;
    }
    *rt.last_activity_at.lock().await = Instant::now() - Duration::from_secs(15);
    rt.tick_companion(|| chrono::NaiveDate::from_ymd_opt(2026, 12, 13).unwrap()
        .and_hms_opt(9, 0, 15).unwrap()).await;
    assert!(fake.calls.lock().unwrap().is_empty());
    let snapshot = rt.state.read().await.clone();
    assert!(snapshot.recent_qa[0].answer.contains("晴天"));
    let generation = rt.cancel_for_input();
    let q = "放吧";
    assert!(rt.handle_companion_input(q, rt.take_companion_offer(q), &snapshot, generation).await);
    assert!(rt.take_companion_offer(q).is_none());
    assert_eq!(fake.calls.lock().unwrap().iter().filter(|c| c.starts_with("spotify:search:")).count(), 1);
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
        state.system_activities[0].summary.contains("已打开")
            && !state.system_activities[0].summary.contains("正在播放")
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
    assert!(rt.state.read().await.system_activities[0].summary.contains("不支持"));
    rt.handle_media_utterance("这首歌叫什么").await;
    assert!(!rt.state.read().await.media_status.available);
    assert!(
        rt.state.read().await.system_activities[0]
            .summary
            .contains("暂无可用")
    );
    rt.handle_media_utterance("点一首稻香").await;
    assert!(
        rt.state.read().await.system_activities[0]
            .summary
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
        let state = rt.state.read().await;
        assert_eq!(state.system_activities.len(), i + 1, "{text}");
        assert_eq!(state.recent_qa.len(), i + 1, "{text}");
        assert_eq!(state.recent_qa[0].question, text);
        assert!(!state.recent_qa[0].answer.is_empty());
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
    // Active local playback owns transport. Once stopped, the same command uses SMTC.
    rt.execute_qa_pipeline("播放音乐".into(), false, None, None, Instant::now()).await;
    assert!(fake.calls.lock().unwrap().is_empty());
    rt.handle_media_utterance("停止播放").await;
    rt.execute_qa_pipeline("播放音乐".into(), false, None, None, Instant::now()).await;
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
        assert!(result.system_activities[0].summary.contains(if disable {
            "已关闭"
        } else {
            "游戏内暂不"
        }));
    }
}

struct BridgeMedia {
    calls: SyncMutex<Vec<String>>,
    id: SyncMutex<Option<String>>,
    delay: Duration,
    registered: bool,
    installed: AtomicBool,
    reject_direct: bool,
}
impl Default for BridgeMedia {
    fn default() -> Self {
        Self {
            calls: SyncMutex::new(vec![]),
            id: SyncMutex::new(Some("12345".into())),
            delay: Duration::ZERO,
            registered: true,
            installed: AtomicBool::new(true),
            reject_direct: false,
        }
    }
}
impl MediaBackend for BridgeMedia {
    fn snapshot(&self) -> Result<MediaStatus, &'static str> {
        Ok(MediaStatus::default())
    }
    fn control(&self, _: MediaAction) -> Result<(), &'static str> {
        Ok(())
    }
    fn detect_players(&self) -> Vec<MediaPlayerDetection> {
        vec![MediaPlayerDetection {
            platform: MediaPlatform::Netease,
            installed: self.registered,
        }]
    }
    fn open_uri(&self, uri: &str) -> Result<(), &'static str> {
        assert!(crate::tools::media::valid_media_uri(uri));
        self.calls.lock().unwrap().push(uri.into());
        if self.reject_direct && uri.starts_with("orpheus://song/") {
            Err("media_open_failed")
        } else {
            Ok(())
        }
    }
    fn resolve_netease_song_id(&self, _: &str) -> Option<String> {
        self.calls.lock().unwrap().push("resolve".into());
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        self.id.lock().unwrap().clone()
    }
    fn detect_musicdl(&self) -> Option<std::path::PathBuf> {
        self.installed
            .load(Ordering::SeqCst)
            .then(|| std::env::temp_dir().join("synthetic-never-run/musicdl.exe"))
    }
    fn launch_musicdl(
        &self,
        exe: &std::path::Path,
        query: &str,
        dir: &std::path::Path,
    ) -> Result<(), &'static str> {
        let invocation = crate::tools::media::musicdl_invocation(exe, query)?;
        assert_eq!(invocation.args, ["-k", query]);
        assert_eq!(dir.file_name().unwrap(), "musicdl_downloads");
        self.calls.lock().unwrap().push(format!("launch:{query}"));
        Ok(())
    }
}
async fn netease_search(rt: &JarvisRuntime) -> SnapshotStatus {
    rt.handle_command(CoreCommand::PlayExternalSong {
        query: "晴天".into(),
        platform: Some(MediaPlatform::Netease),
    })
    .await
    .unwrap()
}
#[tokio::test]
async fn media_netease_direct_invalid_id_failure_timeout_and_search_fallback() {
    for (id, registered, reject, delay, direct, resolved) in [
        (Some("12345"), true, false, 0, true, true),
        (Some("bad/id"), true, false, 0, false, true),
        (None, true, false, 0, false, true),
        (Some("12345"), true, true, 0, false, true),
        (Some("12345"), false, false, 0, false, false),
        (Some("12345"), true, false, 2700, false, true),
    ] {
        let backend = Arc::new(BridgeMedia {
            id: SyncMutex::new(id.map(str::to_owned)),
            registered,
            reject_direct: reject,
            delay: Duration::from_millis(delay),
            ..Default::default()
        });
        let rt = JarvisRuntime::with_synthetic_media(backend.clone());
        let start = Instant::now();
        let status = netease_search(&rt).await;
        if delay > 0 {
            assert!(start.elapsed() < Duration::from_millis(2650));
        }
        let calls = backend.calls.lock().unwrap();
        assert_eq!(calls.iter().any(|s| s == "resolve"), resolved);
        assert_eq!(status.system_activities[0].summary.contains("并请求播放"), direct);
        if !direct {
            assert!(calls.last().unwrap().contains("search"));
        }
        assert!(!status.media_status.playing); // Shell success is never evidence of sound.
    }
}
#[tokio::test]
async fn media_netease_rechecks_game_and_config_after_resolving() {
    for disable in [false, true] {
        let backend = Arc::new(BridgeMedia {
            delay: Duration::from_millis(120),
            ..Default::default()
        });
        let rt = JarvisRuntime::with_synthetic_media(backend.clone());
        let worker = rt.clone();
        let pending = tokio::spawn(async move { netease_search(&worker).await });
        tokio::time::timeout(Duration::from_secs(2), async {
            while !backend.calls.lock().unwrap().contains(&"resolve".into()) {
                tokio::task::yield_now().await;
            }
        })
        .await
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
        let status = pending.await.unwrap();
        assert!(backend.calls.lock().unwrap().iter().all(|s| s == "resolve"));
        assert!(status.system_activities[0].summary.contains(if disable {
            "已关闭"
        } else {
            "游戏内暂不"
        }));
    }
}
#[test]
fn media_musicdl_intent_is_explicit_and_does_not_capture_delegation_or_questions() {
    for (phrase, query) in [
        ("用扩展下载一首晴天", "晴天"),
        ("用 musicdl 下载孤勇者", "孤勇者"),
        ("下载一首晴天到本地歌单", "晴天"),
    ] {
        assert_eq!(
            media_intent(phrase),
            Some(MediaRequest::Download(query.into()))
        );
    }
    for phrase in [
        "怎么下载一首晴天到本地歌单",
        "用 musicdl 下载孤勇者可以吗",
        "他说用扩展下载一首晴天",
        "用扩展下载一首晴天是什么",
        "下载歌曲",
        "用扩展下载--help",
        "让 Orca 检查用 musicdl 下载孤勇者",
    ] {
        assert!(media_intent(phrase).is_none(), "{phrase}");
    }
    assert!(super::super::tools::delegation("让 Orca 检查用 musicdl 下载孤勇者").is_some());
}
#[tokio::test]
async fn media_musicdl_l1_gates_cancel_expiry_and_setting_changes() {
    let backend = Arc::new(BridgeMedia::default());
    let mut rt = JarvisRuntime::with_synthetic_media(backend.clone());
    let dir = crate::tools::tests::fixture_dir();
    rt.synthetic_song_dirs = vec![dir.clone()];
    let request = || CoreCommand::LaunchMusicdlDownload {
        query: "晴天 & calc.exe --help".into(),
    };
    let status = rt.handle_command(request()).await.unwrap();
    assert!(status.pending_tool_approval.is_none());
    assert!(status.system_activities[0].summary.contains("默认关闭"));
    rt.state
        .write()
        .await
        .advanced_settings
        .media_control
        .musicdl_bridge_enabled = true;
    for game in [
        attached(),
        GameAttachStatus::PausedForPvp {
            process_name: "synthetic.exe".into(),
        },
    ] {
        rt.state.write().await.game_status = game;
        assert!(
            rt.handle_command(request())
                .await
                .unwrap()
                .pending_tool_approval
                .is_none()
        );
    }
    rt.state.write().await.game_status = GameAttachStatus::NoGame;
    let pending = rt
        .handle_command(request())
        .await
        .unwrap()
        .pending_tool_approval
        .unwrap();
    assert_eq!(pending.kind.as_deref(), Some("musicdl"));
    assert!(backend.calls.lock().unwrap().is_empty());
    rt.handle_command(request()).await.unwrap();
    assert_eq!(
        rt.state
            .read()
            .await
            .pending_tool_approval
            .as_ref()
            .unwrap()
            .task_id,
        pending.task_id
    );
    rt.resolve_tool_approval(&pending.task_id, false)
        .await
        .unwrap();
    assert!(backend.calls.lock().unwrap().is_empty());
    let pending = rt
        .handle_command(request())
        .await
        .unwrap()
        .pending_tool_approval
        .unwrap();
    rt.agent_gate.lock().await.expire(u64::MAX);
    assert!(
        rt.resolve_tool_approval(&pending.task_id, true)
            .await
            .is_err()
    );
    for change in [0, 1, 2] {
        let pending = rt
            .handle_command(request())
            .await
            .unwrap()
            .pending_tool_approval
            .unwrap();
        {
            let mut state = rt.state.write().await;
            match change {
                0 => state.advanced_settings.media_control.musicdl_bridge_enabled = false,
                1 => state.game_status = attached(),
                _ => state.advanced_settings.media_control.enabled = false,
            }
        }
        rt.resolve_tool_approval(&pending.task_id, true)
            .await
            .unwrap();
        assert!(backend.calls.lock().unwrap().is_empty());
        let mut state = rt.state.write().await;
        state.advanced_settings.media_control.musicdl_bridge_enabled = true;
        state.advanced_settings.media_control.enabled = true;
        state.game_status = GameAttachStatus::NoGame;
    }
    let pending = rt
        .handle_command(request())
        .await
        .unwrap()
        .pending_tool_approval
        .unwrap();
    backend.installed.store(false, Ordering::SeqCst);
    rt.resolve_tool_approval(&pending.task_id, true)
        .await
        .unwrap();
    assert!(backend.calls.lock().unwrap().is_empty());
    backend.installed.store(true, Ordering::SeqCst);
    rt.state.write().await.game_status = attached();
    rt.state
        .write()
        .await
        .advanced_settings
        .media_control
        .allow_deeplink_in_game = true;
    assert!(rt.handle_music_utterance("用扩展下载一首晴天").await);
    assert!(rt.handle_agent_utterance("确认执行").await);
    assert_eq!(backend.calls.lock().unwrap().as_slice(), ["launch:晴天"]);
    assert!(rt.state.read().await.pending_tool_approval.is_none());
    std::fs::remove_dir_all(dir).unwrap();
}
#[tokio::test]
async fn media_musicdl_missing_invalid_query_shared_approval_and_closed_links() {
    let backend = Arc::new(BridgeMedia {
        installed: AtomicBool::new(false),
        ..Default::default()
    });
    let rt = JarvisRuntime::with_synthetic_media(backend.clone());
    rt.state
        .write()
        .await
        .advanced_settings
        .media_control
        .musicdl_bridge_enabled = true;
    let status = rt
        .handle_command(CoreCommand::LaunchMusicdlDownload {
            query: "晴天".into(),
        })
        .await
        .unwrap();
    assert!(status.system_activities[0].summary.contains("musicdl_not_installed"));
    assert!(status.pending_tool_approval.is_none());
    for query in ["--help".into(), "晴".repeat(121)] {
        assert!(
            rt.handle_command(CoreCommand::LaunchMusicdlDownload { query })
                .await
                .unwrap()
                .pending_tool_approval
                .is_none()
        );
    }
    for id in [
        "musicdl",
        "musicsquare",
        "musicsquare_demo",
        "https://evil.com",
    ] {
        rt.handle_command(CoreCommand::OpenRecommendedPluginUrl {
            plugin_id: id.into(),
        })
        .await
        .unwrap();
    }
    assert_eq!(backend.calls.lock().unwrap().len(), 3);
    rt.state.write().await.game_status = attached();
    rt.handle_command(CoreCommand::OpenRecommendedPluginUrl {
        plugin_id: "musicdl".into(),
    })
    .await
    .unwrap();
    assert_eq!(backend.calls.lock().unwrap().len(), 3);
    let mut gate = crate::tools::ActionGate::default();
    let cfg = crate::tools::ExternalAgentsConfig::default();
    let registry = crate::tools::tests::registry();
    let request = || crate::tools::AgentRequest {
        agent: crate::tools::Agent::Orca,
        task: "检查代码".into(),
        export_to_desktop: false,
        model: None,
        target: None,
    };
    let first = gate.register(request(), &cfg, &registry, 100).unwrap();
    assert_eq!(
        gate.register_musicdl("晴天".into(), 100).unwrap_err(),
        "agent_approval_pending"
    );
    gate.resolve(&first, false, 101).unwrap();
    let id = gate.register_musicdl("晴天".into(), 102).unwrap();
    assert_eq!(
        gate.register(request(), &cfg, &registry, 102).unwrap_err(),
        "agent_approval_pending"
    );
    assert!(gate.resolve_musicdl(&id, true, 120_102).is_err());
}

#[tokio::test]
async fn media_musicdl_rechecks_switches_after_path_detection_before_approval_and_launch() {
    struct SlowBridge {
        inner: BridgeMedia,
        seen: std::sync::atomic::AtomicUsize,
        pause_on: usize,
        started: SyncMutex<Option<tokio::sync::oneshot::Sender<()>>>,
        release: SyncMutex<std::sync::mpsc::Receiver<()>>,
    }
    impl MediaBackend for SlowBridge {
        fn snapshot(&self) -> Result<MediaStatus, &'static str> {
            self.inner.snapshot()
        }
        fn control(&self, action: MediaAction) -> Result<(), &'static str> {
            self.inner.control(action)
        }
        fn detect_players(&self) -> Vec<MediaPlayerDetection> {
            self.inner.detect_players()
        }
        fn open_uri(&self, uri: &str) -> Result<(), &'static str> {
            self.inner.open_uri(uri)
        }
        fn detect_musicdl(&self) -> Option<std::path::PathBuf> {
            if self.seen.fetch_add(1, Ordering::SeqCst) == self.pause_on {
                if let Some(tx) = self.started.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                self.release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
            }
            self.inner.detect_musicdl()
        }
        fn launch_musicdl(
            &self,
            exe: &std::path::Path,
            query: &str,
            dir: &std::path::Path,
        ) -> Result<(), &'static str> {
            self.inner.launch_musicdl(exe, query, dir)
        }
    }
    for pause_on in [0, 1] {
        for change in [0, 1, 2] {
            let (started, rx) = tokio::sync::oneshot::channel();
            let (release, wait) = std::sync::mpsc::channel();
            let backend = Arc::new(SlowBridge {
                inner: BridgeMedia::default(),
                pause_on,
                seen: std::sync::atomic::AtomicUsize::new(0),
                started: SyncMutex::new(Some(started)),
                release: SyncMutex::new(wait),
            });
            let mut rt = JarvisRuntime::with_synthetic_media(backend.clone());
            let dir = crate::tools::tests::fixture_dir();
            rt.synthetic_song_dirs = vec![dir.clone()];
            rt.state
                .write()
                .await
                .advanced_settings
                .media_control
                .musicdl_bridge_enabled = true;
            let request = CoreCommand::LaunchMusicdlDownload {
                query: "晴天".into(),
            };
            let command = if pause_on == 0 {
                request
            } else {
                let pending = rt
                    .handle_command(request)
                    .await
                    .unwrap()
                    .pending_tool_approval
                    .unwrap();
                CoreCommand::ResolveToolApproval {
                    task_id: pending.task_id,
                    accept: true,
                }
            };
            let worker = rt.clone();
            let task = tokio::spawn(async move { worker.handle_command(command).await.unwrap() });
            tokio::time::timeout(Duration::from_secs(3), rx)
                .await
                .unwrap()
                .unwrap();
            {
                let mut state = rt.state.write().await;
                match change {
                    0 => state.advanced_settings.media_control.enabled = false,
                    1 => state.advanced_settings.media_control.musicdl_bridge_enabled = false,
                    _ => state.game_status = attached(),
                }
            }
            release.send(()).unwrap();
            let status = task.await.unwrap();
            assert!(status.pending_tool_approval.is_none());
            assert!(backend.inner.calls.lock().unwrap().is_empty());
            assert!(!dir.join("musicdl_downloads").exists());
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[tokio::test]
async fn media_musicdl_sync_receipt_and_cancelled_prompt_are_visible_without_real_io() {
    let backend = Arc::new(BridgeMedia::default());
    let mut rt = JarvisRuntime::with_synthetic_media(backend.clone());
    let dir = crate::tools::tests::fixture_dir();
    rt.synthetic_song_dirs = vec![dir.clone()];
    let result = rt
        .handle_command(CoreCommand::SyncDownloadedSongs)
        .await
        .unwrap();
    assert!(result.system_activities[0].summary.contains("没有新歌"));
    std::fs::create_dir_all(dir.join("musicdl_downloads")).unwrap();
    std::fs::write(dir.join("musicdl_downloads/晴天.mp3"), [1; 512]).unwrap();
    let result = rt
        .handle_command(CoreCommand::SyncDownloadedSongs)
        .await
        .unwrap();
    assert!(result.system_activities[0].summary.contains("新增 1 首"));
    rt.state
        .write()
        .await
        .advanced_settings
        .media_control
        .musicdl_bridge_enabled = true;
    let pending = rt
        .handle_command(CoreCommand::LaunchMusicdlDownload {
            query: "晴天".into(),
        })
        .await
        .unwrap()
        .pending_tool_approval
        .unwrap();
    rt.resolve_tool_approval(&pending.task_id, false)
        .await
        .unwrap();
    rt.state.write().await.running = true;
    rt.state.write().await.voice_phase = VoicePhase::Listening;
    let spoken = Arc::new(SyncMutex::new(vec![]));
    let copy = spoken.clone();
    rt.agent_speech = Some(Arc::new(move |s| copy.lock().unwrap().push(s)));
    for _ in 0..5 {
        rt.tick_media_notices().await;
    }
    assert!(
        spoken
            .lock()
            .unwrap()
            .iter()
            .all(|s| !s.contains("确认执行"))
    );
    assert!(spoken.lock().unwrap().iter().any(|s| s.contains("已取消")));
    assert!(backend.calls.lock().unwrap().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[derive(Default)]
struct AutoplayFixture {
    fetches: std::sync::atomic::AtomicUsize,
    artists: SyncMutex<Vec<Option<String>>>,
    calls: SyncMutex<Vec<String>>,
    mode: &'static str,
    observed_cancel: AtomicBool,
    release: AtomicBool,
}

impl MediaBackend for AutoplayFixture {
    fn snapshot(&self) -> Result<MediaStatus, &'static str> { Ok(MediaStatus::default()) }
    fn control(&self, _: MediaAction) -> Result<(), &'static str> { Ok(()) }
    fn detect_players(&self) -> Vec<MediaPlayerDetection> { Vec::new() }
    fn open_uri(&self, uri: &str) -> Result<(), &'static str> {
        self.calls.lock().unwrap().push(uri.into());
        Ok(())
    }
    fn detect_python(&self) -> Option<std::path::PathBuf> { Some("fixture-python.exe".into()) }
    fn auto_fetch_musicdl(
        &self, _: &std::path::Path, query: &str, artist: Option<&str>, staging: &std::path::Path, timeout: Duration,
        cancelled: &AtomicBool,
    ) -> Result<crate::tools::media::FetchedMusicdlTrack, &'static str> {
        assert_eq!(timeout, Duration::from_secs(25));
        assert_eq!(query, "梨花香");
        self.fetches.fetch_add(1, Ordering::SeqCst);
        self.artists.lock().unwrap().push(artist.map(str::to_owned));
        if self.mode == "timeout" { return Err("musicdl_fetch_timeout"); }
        if self.mode == "hold" {
            let start = Instant::now();
            while !self.release.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(self.release.load(Ordering::Acquire));
        }
        if self.mode == "wait" {
            let start = Instant::now();
            while !cancelled.load(Ordering::Acquire) && start.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.observed_cancel.store(cancelled.load(Ordering::Acquire), Ordering::Release);
            return Err("media_cancelled");
        }
        let path = staging.join(if self.mode == "format" { "test.aac" } else { "test.wav" });
        if self.mode == "escape" {
            return Ok(crate::tools::media::FetchedMusicdlTrack {
                path: staging.join("..").join("escape.wav"), title: "拒绝路径".into(), artist: "".into(), lyric: None,
            });
        }
        let mut bytes = vec![0u8; 512];
        bytes[..12].copy_from_slice(b"RIFF\0\0\0\0WAVE");
        std::fs::write(&path, bytes).unwrap();
        Ok(crate::tools::media::FetchedMusicdlTrack { path, title: "合成的歌曲".into(), artist: "歌手".into(), lyric: None })
    }
}

async fn fixture_autoplay(mode: &'static str) -> (JarvisRuntime, Arc<AutoplayFixture>, std::path::PathBuf) {
    let backend = Arc::new(AutoplayFixture { mode, ..Default::default() });
    let mut runtime = JarvisRuntime::with_synthetic_media(backend.clone());
    let dir = crate::tools::tests::fixture_dir();
    runtime.synthetic_song_dirs = vec![dir.clone()];
    {
        let mut state = runtime.state.write().await;
        let config = &mut state.advanced_settings.media_control;
        config.musicdl_bridge_enabled = true;
        config.musicdl_auto_play = true;
    }
    (runtime, backend, dir)
}

async fn request_autoplay(runtime: &JarvisRuntime) {
    runtime.handle_command(CoreCommand::PlayExternalSong {
        query: "梨花香".into(), platform: Some(MediaPlatform::QqMusic),
    }).await.unwrap();
}

#[tokio::test]
async fn media_autoplay_imports_alias_and_second_request_hits_local_during_game() {
    let (rt, backend, dir) = fixture_autoplay("").await;
    rt.state.write().await.game_status = attached();
    request_autoplay(&rt).await;
    let catalog = std::fs::read_to_string(dir.join("songs.json")).unwrap();
    let catalog: crate::audio::songs::SongCatalog = serde_json::from_str(&catalog).unwrap();
    let song = &catalog.songs[0];
    assert_eq!(song.title, "合成的歌曲");
    assert_eq!(song.aliases, ["合成的歌曲", "合成的歌曲 - 歌手", "梨花香"]);
    assert_eq!(song.easter_egg_triggers, song.aliases);
    assert!(rt.state.read().await.system_activities[0].summary.contains("已加入本地歌单"));
    request_autoplay(&rt).await;
    assert_eq!(backend.fetches.load(Ordering::Acquire), 1);
    assert!(backend.calls.lock().unwrap().is_empty());
    assert!(rt.state.read().await.system_activities[0].summary.contains("本地歌单"));
    assert!(rt.state.read().await.recent_qa.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}


#[tokio::test]
async fn media_autoplay_checks_actual_cached_artist_and_refetch_bypasses_cache() {
    let (rt, backend, dir) = fixture_autoplay("").await;
    std::fs::write(dir.join("cover.wav"), [0u8; 512]).unwrap();
    std::fs::write(
        dir.join("songs.json"),
        r#"{"songs":[{"id":"musicdl_cover","title":"梨花香","default_file":"cover.wav","aliases":["梨花香 - 翻唱者","李宇春的梨花香"]}]}"#,
    ).unwrap();

    assert!(rt.handle_music_utterance("放一首李宇春的梨花香").await);
    assert_eq!(backend.artists.lock().unwrap().as_slice(), &[Some("李宇春".into())]);
    assert!(rt.state.read().await.recent_qa[0].answer.contains("合成的歌曲 - 歌手"));

    assert!(rt.handle_music_utterance("放一首歌手的梨花香").await);
    assert_eq!(backend.fetches.load(Ordering::Acquire), 1);

    rt.run_conversational_media(MediaRequest::Search {
        query: "梨花香".into(),
        artist: Some("歌手".into()),
        refetch: true,
        platform: None,
    }, "给梨花香换个版本", None).await;
    assert_eq!(backend.fetches.load(Ordering::Acquire), 2);
    assert_eq!(backend.artists.lock().unwrap().last().unwrap().as_deref(), Some("歌手"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn media_autoplay_failure_falls_back_only_outside_protected_game() {
    for (mode, expected) in [("format", "音频检查"), ("escape", "音频检查"), ("timeout", "超时")] {
        let (rt, backend, dir) = fixture_autoplay(mode).await;
        request_autoplay(&rt).await;
        assert_eq!(&*backend.calls.lock().unwrap(), &["https://y.qq.com/n/ryqq/search?w=%E6%A2%A8%E8%8A%B1%E9%A6%99"]);
        assert!(rt.state.read().await.system_activities.iter().any(|entry| entry.summary.contains(expected)));
        assert!(!dir.join("songs.json").exists());
        rt.state.write().await.game_status = attached();
        request_autoplay(&rt).await;
        assert_eq!(backend.calls.lock().unwrap().len(), 1);
        assert!(rt.state.read().await.system_activities[0].summary.contains("游戏内暂不打开"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[tokio::test]
async fn media_autoplay_explicit_stop_and_pvp_prevent_fetch_completion_or_fallback() {
    let (rt, backend, dir) = fixture_autoplay("wait").await;
    let running = rt.clone();
    let search = tokio::spawn(async move { request_autoplay(&running).await; });
    tokio::time::timeout(Duration::from_secs(2), async {
        while backend.fetches.load(Ordering::Acquire) == 0 { tokio::time::sleep(Duration::from_millis(5)).await; }
    }).await.unwrap();
    rt.run_media_request(MediaRequest::Control(MediaAction::Stop), "停止播放").await;
    search.await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !backend.observed_cancel.load(Ordering::Acquire) { tokio::time::sleep(Duration::from_millis(5)).await; }
    }).await.unwrap();
    rt.state.write().await.game_status = GameAttachStatus::PausedForPvp { process_name: "test.exe".into() };
    request_autoplay(&rt).await;
    assert_eq!(backend.fetches.load(Ordering::Acquire), 1);
    assert!(backend.calls.lock().unwrap().is_empty());
    assert!(!dir.join("songs.json").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn media_chat_autoplay_updates_the_progress_bubble_without_speaking_over_music() {
    let (rt, backend, dir) = fixture_autoplay("hold").await;
    let mut events = rt.subscribe();
    let running = rt.clone();
    let search = tokio::spawn(async move {
        running.execute_qa_pipeline("放一首梨花香".into(), false, None, None, Instant::now()).await;
    });
    let pending = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let CoreEvent::MediaChatUpdated(record) = events.recv().await.unwrap() { break record; }
        }
    }).await.unwrap();
    assert_eq!(pending.question, "放一首梨花香");
    assert!(pending.answer.contains("正在帮你找"));
    assert_eq!(rt.state.read().await.recent_qa.len(), 1);
    rt.interrupt_active_speech().await;
    backend.release.store(true, Ordering::Release);
    search.await.unwrap();
    assert!(rt.tts.music_state().is_some());

    let completed = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let CoreEvent::MediaChatUpdated(record) = events.recv().await.unwrap() { break record; }
        }
    }).await.unwrap();
    assert_eq!(completed.id, pending.id);
    assert_eq!(completed.timestamp_ms, pending.timestamp_ms);
    assert!(completed.answer.contains("已找到并开始播放《合成的歌曲 - 歌手》"));
    let state = rt.state.read().await;
    assert_eq!(state.recent_qa.len(), 1);
    assert_eq!(state.recent_qa[0].answer, completed.answer);
    assert!(rt.media_notices.lock().unwrap().is_empty());
    assert!(backend.calls.lock().unwrap().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn media_chat_autoplay_reports_fallback_and_cancel_without_duplicates() {
    for mode in ["timeout", "wait"] {
        let (rt, backend, dir) = fixture_autoplay(mode).await;
        let mut events = rt.subscribe();
        let running = rt.clone();
        let search = tokio::spawn(async move {
            running.execute_qa_pipeline("放一首梨花香".into(), false, None, None, Instant::now()).await;
        });
        let pending = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let CoreEvent::MediaChatUpdated(record) = events.recv().await.unwrap() { break record; }
            }
        }).await.unwrap();
        if mode == "wait" {
            rt.run_media_request(MediaRequest::Control(MediaAction::Stop), "停止播放").await;
        }
        search.await.unwrap();
        let state = rt.state.read().await;
        assert_eq!(state.recent_qa.len(), 1);
        assert_eq!(state.recent_qa[0].id, pending.id);
        let answer = &state.recent_qa[0].answer;
        if mode == "timeout" {
            assert!(answer.contains("超时") && answer.contains("已打开"));
        } else {
            assert_eq!(answer, "已取消点歌。");
            assert!(backend.calls.lock().unwrap().is_empty());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[tokio::test]
async fn media_local_music_is_independent_and_f9_prefers_dialogue() {
    let (rt, backend, dir) = fixture_autoplay("").await;
    rt.state.write().await.running = true;
    rt.reset_to_listening().await;
    let initial = rt.speech_generation.load(Ordering::SeqCst);
    request_autoplay(&rt).await;
    let music = rt.tts.music_state().unwrap();
    assert_eq!(music.artist, "歌手");
    assert_eq!(rt.speech_generation.load(Ordering::SeqCst), initial);
    assert_eq!(rt.state.read().await.voice_phase, VoicePhase::Listening);
    assert!(!rt.mic_flags.suppress_auto_vad.load(Ordering::Relaxed));

    let speech = rt.begin_speaking_with_ducking().await;
    assert_eq!(rt.tts.music_volume(), 0.20);
    assert!(rt.mic_flags.suppress_auto_vad.load(Ordering::Relaxed));
    rt.finish_speaking_if_current(speech).await;
    assert_eq!(rt.tts.music_volume(), 1.0);
    assert_eq!(rt.tts.music_state().unwrap(), music);

    rt.begin_speaking_with_ducking().await;
    let owner = rt.clone();
    let previous = tokio::spawn(async move {
        owner.run_interruptible_qa(owner.qa_interrupts.subscribe(), std::future::pending()).await;
    });
    tokio::time::timeout(Duration::from_secs(1), async {
        while !rt.qa_in_flight.load(Ordering::Acquire) { tokio::task::yield_now().await; }
    }).await.unwrap();
    rt.handle_command(CoreCommand::AskTextQuestion {
        question: "现在放的什么歌".into(), include_screenshot: false, image_base64: None,
    }).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), previous).await.unwrap().unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while rt.state.read().await.recent_qa.is_empty() { tokio::task::yield_now().await; }
    }).await.unwrap();
    assert_eq!(rt.state.read().await.recent_qa[0].question, "现在放的什么歌");
    assert_eq!(rt.tts.music_state().unwrap(), music);
    assert_eq!(rt.tts.music_volume(), 1.0);

    rt.begin_speaking_with_ducking().await;
    rt.handle_command(CoreCommand::InterruptSpeech).await.unwrap();
    assert_eq!(rt.tts.music_state().unwrap(), music);
    assert_eq!(rt.tts.music_volume(), 1.0);
    rt.qa_in_flight.store(true, Ordering::Release);
    rt.handle_command(CoreCommand::InterruptSpeech).await.unwrap();
    rt.qa_in_flight.store(false, Ordering::Release);
    assert_eq!(rt.tts.music_state().unwrap(), music);

    assert!(rt.tts.pause_music());
    rt.handle_command(CoreCommand::InterruptSpeech).await.unwrap();
    assert!(rt.tts.music_state().is_none());
    assert!(backend.calls.lock().unwrap().is_empty());
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn media_controls_local_track_before_smtc_and_cycles_in_both_directions() {
    let (rt, fake) = fixture();
    let dir = crate::tools::tests::fixture_dir();
    let mut rt = rt;
    rt.synthetic_song_dirs = vec![dir.clone()];
    std::fs::write(dir.join("one.wav"), [0u8; 512]).unwrap();
    std::fs::write(dir.join("two.wav"), [0u8; 512]).unwrap();
    std::fs::write(dir.join("songs.json"), r#"{"songs":[
        {"id":"one","title":"第一首","aliases":["第一首 - 歌手"],"default_file":"one.wav"},
        {"id":"two","title":"第二首","default_file":"two.wav"}
    ]}"#).unwrap();
    let song = crate::audio::songs::resolve_local_song_by_id_in_dirs(
        &[dir.clone()], "one", &PersonaTone::PureTool,
    ).unwrap();
    assert!(rt.play_local_song_with_ducking(song).await);

    rt.execute_qa_pipeline("现在放的什么歌？".into(), false, None, None, Instant::now()).await;
    assert!(rt.state.read().await.recent_qa[0].answer.contains("第一首 - 歌手"));
    let owner = rt.tts.music_generation();
    assert!(rt.handle_media_utterance("暂停播放").await);
    assert!(rt.tts.music_state().unwrap().paused);
    assert!(rt.handle_media_utterance("继续播放").await);
    assert!(!rt.tts.music_state().unwrap().paused);
    assert_eq!(rt.tts.music_generation(), owner);

    for (command, id) in [("上一首", "two"), ("下一首", "one"), ("下一首", "two"), ("上一首", "one")] {
        assert!(rt.handle_media_utterance(command).await);
        assert_eq!(rt.tts.music_state().unwrap().id, id);
    }
    rt.execute_qa_pipeline("停止播放".into(), false, None, None, Instant::now()).await;
    assert!(rt.tts.music_state().is_none());
    assert!(fake.calls.lock().unwrap().is_empty());

    rt.handle_media_utterance("暂停播放").await;
    assert_eq!(fake.calls.lock().unwrap()[0], "Pause");

    let song = crate::audio::songs::resolve_local_song_by_id_in_dirs(
        &[dir.clone()], "one", &PersonaTone::PureTool,
    ).unwrap();
    assert!(rt.play_local_song_with_ducking(song.clone()).await);
    {
        let mut state = rt.state.write().await;
        state.game_status = GameAttachStatus::PausedForPvp { process_name: "fixture.exe".into() };
        rt.enter_pvp_audio_protection();
    }
    assert!(rt.tts.music_state().is_none());
    assert!(!rt.play_local_song_with_ducking(song).await);
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn media_local_autonext_cycles_multi_track_and_stops_for_single_pause_stop_or_pvp() {
    let (mut rt, _) = fixture();
    rt.state.write().await.running = true;
    rt.reset_to_listening().await;
    let dir = crate::tools::tests::fixture_dir();
    rt.synthetic_song_dirs = vec![dir.clone()];
    std::fs::write(dir.join("one.wav"), [0u8; 512]).unwrap();
    std::fs::write(dir.join("two.wav"), [0u8; 512]).unwrap();
    std::fs::write(dir.join("songs.json"), r#"{"songs":[
        {"id":"one","title":"第一首","default_file":"one.wav"},
        {"id":"two","title":"第二首","default_file":"two.wav"}
    ]}"#).unwrap();

    // Multi-track: natural end auto-continues to next track without locking mic or Speaking.
    let one = crate::audio::songs::resolve_local_song_by_id_in_dirs(
        &[dir.clone()], "one", &PersonaTone::PureTool,
    ).unwrap();
    assert!(rt.play_local_song_with_ducking(one).await);
    rt.tts.finish_music_for_test();
    rt.tick_music_autonext().await;
    assert_eq!(rt.tts.music_state().unwrap().id, "two");
    assert_eq!(rt.state.read().await.voice_phase, VoicePhase::Listening);
    assert!(!rt.mic_flags.suppress_auto_vad.load(Ordering::Relaxed));
    assert!(rt.state.read().await.system_activities.iter().any(|a| a.summary.contains("已自动连播下一首")));

    // Wraps around from last track back to first.
    rt.tts.finish_music_for_test();
    rt.tick_music_autonext().await;
    assert_eq!(rt.tts.music_state().unwrap().id, "one");

    // Paused track: never auto-switches.
    assert!(rt.tts.pause_music());
    rt.tts.finish_music_for_test();
    rt.tick_music_autonext().await;
    let paused = rt.tts.music_state().unwrap();
    assert_eq!(paused.id, "one");
    assert!(paused.paused);

    // Explicit stop: cancels pending auto-continue.
    rt.stop_local_music();
    rt.tick_music_autonext().await;
    assert!(rt.tts.music_state().is_none());

    // PvP: blocks auto-continue even after natural end.
    let one = crate::audio::songs::resolve_local_song_by_id_in_dirs(
        &[dir.clone()], "one", &PersonaTone::PureTool,
    ).unwrap();
    assert!(rt.play_local_song_with_ducking(one).await);
    rt.tts.finish_music_for_test();
    rt.state.write().await.game_status = GameAttachStatus::PausedForPvp { process_name: "pvp.exe".into() };
    rt.tick_music_autonext().await;
    assert!(rt.tts.music_state().is_none());
    rt.state.write().await.game_status = GameAttachStatus::NoGame;

    // Single-track library: never loops endlessly.
    std::fs::remove_file(dir.join("two.wav")).unwrap();
    let one = crate::audio::songs::resolve_local_song_by_id_in_dirs(
        &[dir.clone()], "one", &PersonaTone::PureTool,
    ).unwrap();
    assert!(rt.play_local_song_with_ducking(one).await);
    rt.tts.finish_music_for_test();
    rt.tick_music_autonext().await;
    assert!(rt.tts.music_state().is_none());

    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn media_colloquial_next_prev_bare_stop_and_idle_third_party_local_playlist() {
    let (mut rt, fake) = fixture();
    let dir = crate::tools::tests::fixture_dir();
    rt.synthetic_song_dirs = vec![dir.clone()];
    std::fs::write(dir.join("one.wav"), [0u8; 512]).unwrap();
    std::fs::write(dir.join("two.wav"), [0u8; 512]).unwrap();
    std::fs::write(dir.join("songs.json"), r#"{"songs":[
        {"id":"one","title":"第一首","default_file":"one.wav"},
        {"id":"two","title":"第二首","default_file":"two.wav"}
    ]}"#).unwrap();

    let one = crate::audio::songs::resolve_local_song_by_id_in_dirs(
        &[dir.clone()], "one", &PersonaTone::PureTool,
    ).unwrap();
    assert!(rt.play_local_song_with_ducking(one).await);

    // Colloquial "下一首歌" / "上一首歌"
    assert!(rt.handle_media_utterance("下一首歌").await);
    assert_eq!(rt.tts.music_state().unwrap().id, "two");
    assert!(rt.handle_media_utterance("上一首歌").await);
    assert_eq!(rt.tts.music_state().unwrap().id, "one");

    // While speaking, bare "停止" prioritizes speech interruption over music.
    rt.state.write().await.voice_phase = VoicePhase::Speaking;
    assert!(!rt.stop_local_music_if_bare_stop("停止").await);
    assert_eq!(rt.tts.music_state().unwrap().id, "one");
    rt.state.write().await.voice_phase = VoicePhase::Listening;

    // While playing built-in music (not speaking), bare "停止" / "别放了" stops built-in music.
    rt.execute_qa_pipeline("停止".into(), false, None, None, Instant::now()).await;
    assert!(rt.tts.music_state().is_none());
    assert!(fake.calls.lock().unwrap().is_empty());

    let two = crate::audio::songs::resolve_local_song_by_id_in_dirs(
        &[dir.clone()], "two", &PersonaTone::PureTool,
    ).unwrap();
    assert!(rt.play_local_song_with_ducking(two).await);
    rt.execute_qa_pipeline("别放了".into(), false, None, None, Instant::now()).await;
    assert!(rt.tts.music_state().is_none());
    assert!(fake.calls.lock().unwrap().is_empty());

    // Third-party mode with idle player: "下一首" and "继续播放" start local playlist first.
    {
        let mut state = rt.state.write().await;
        state.advanced_settings.media_control.enabled = true;
        state.advanced_settings.media_control.musicdl_bridge_enabled = true;
        state.advanced_settings.media_control.musicdl_auto_play = true;
    }
    assert!(rt.handle_media_utterance("下一首").await);
    assert_eq!(rt.tts.music_state().unwrap().id, "one");
    assert!(fake.calls.lock().unwrap().is_empty());

    rt.stop_local_music();
    assert!(rt.handle_media_utterance("继续播放").await);
    assert_eq!(rt.tts.music_state().unwrap().id, "one");
    assert!(fake.calls.lock().unwrap().is_empty());

    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn media_radio_autonext_recommends_fetches_avoids_recent_and_falls_back_safely() {
    let (mut rt, backend, dir) = fixture_autoplay("").await;
    std::fs::write(dir.join("egg.wav"), [0u8; 512]).unwrap();
    std::fs::write(dir.join("c1.wav"), [0u8; 512]).unwrap();
    std::fs::write(dir.join("c2.wav"), [0u8; 512]).unwrap();
    std::fs::write(
        dir.join("songs.json"),
        r#"{"songs":[
            {"id":"365_miles","title":"三百六十五里路","default_file":"egg.wav","game_filter":["elden_ring"]},
            {"id":"musicdl_c1","title":"缓存一","default_file":"c1.wav"},
            {"id":"musicdl_c2","title":"缓存二","default_file":"c2.wav"}
        ]}"#,
    )
    .unwrap();

    // 1. Natural end in third-party mode: recommends new song, fetches via musicdl, skips recent list, and logs activity.
    let seen_recent = Arc::new(std::sync::Mutex::new(Vec::<(String, String)>::new()));
    let seen_clone = seen_recent.clone();
    rt.music_recommender = Some(Arc::new(move |_title, _artist, recent| {
        *seen_clone.lock().unwrap() = recent.to_vec();
        Some(("梨花香".into(), "李宇春".into()))
    }));
    let c1 = crate::audio::songs::resolve_local_song_by_id_in_dirs(&[dir.clone()], "musicdl_c1", &PersonaTone::PureTool).unwrap();
    assert!(rt.play_local_song_with_ducking(c1).await);
    rt.tts.finish_music_for_test();
    rt.tick_music_autonext().await;
    assert_eq!(backend.fetches.load(Ordering::SeqCst), 1);
    assert_eq!(seen_recent.lock().unwrap().as_slice(), &[("缓存一".into(), "".into())]);
    assert_eq!(rt.tts.music_state().unwrap().title, "合成的歌曲");
    assert!(rt.state.read().await.system_activities.iter().any(|a| a.summary.contains("已按《缓存一》风格自动连播新歌《合成的歌曲 - 歌手》")));

    // 2. If recommender repeats an already-played song or fails, smoothly fall back to non-easter-egg cached playlist.
    rt.music_recommender = Some(Arc::new(|_, _, _| Some(("合成的歌曲".into(), "歌手".into()))));
    let c1 = crate::audio::songs::resolve_local_song_by_id_in_dirs(&[dir.clone()], "musicdl_c1", &PersonaTone::PureTool).unwrap();
    assert!(rt.play_local_song_with_ducking(c1).await);
    rt.tts.finish_music_for_test();
    rt.tick_music_autonext().await;
    assert_eq!(backend.fetches.load(Ordering::SeqCst), 1);
    assert_eq!(rt.tts.music_state().unwrap().id, "musicdl_c2");

    rt.music_recommender = Some(Arc::new(|_, _, _| None));
    rt.tts.finish_music_for_test();
    rt.tick_music_autonext().await;
    // Advances to the imported non-easter-egg track, then wraps to musicdl_c1 (never 365_miles!).
    let next_id = rt.tts.music_state().unwrap().id;
    assert!(next_id.starts_with("musicdl_") && next_id != "365_miles");
    rt.tts.finish_music_for_test();
    rt.tick_music_autonext().await;
    assert_eq!(rt.tts.music_state().unwrap().id, "musicdl_c1");

    // 3. Stop or PvP blocks radio auto-next.
    rt.stop_local_music();
    rt.tick_music_autonext().await;
    assert!(rt.tts.music_state().is_none());

    let c1 = crate::audio::songs::resolve_local_song_by_id_in_dirs(&[dir.clone()], "musicdl_c1", &PersonaTone::PureTool).unwrap();
    assert!(rt.play_local_song_with_ducking(c1).await);
    rt.tts.finish_music_for_test();
    rt.state.write().await.game_status = GameAttachStatus::PausedForPvp { process_name: "pvp.exe".into() };
    rt.tick_music_autonext().await;
    assert!(rt.tts.music_state().is_none());

    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn media_lyric_ticks_dedup_line_changes_and_clear_on_stop() {
    let (mut rt, _) = fixture();
    let dir = crate::tools::tests::fixture_dir();
    rt.synthetic_song_dirs = vec![dir.clone()];
    std::fs::write(dir.join("s1.wav"), [0u8; 512]).unwrap();
    std::fs::write(dir.join("s1.lrc"), "[00:01.00]第一句\n[00:03.00]第二句\n").unwrap();
    std::fs::write(
        dir.join("songs.json"),
        r#"{"songs":[{"id":"musicdl_s1","title":"晴天","default_file":"s1.wav"}]}"#,
    )
    .unwrap();
    let song = crate::audio::songs::resolve_local_song_by_id_in_dirs(&[dir.clone()], "musicdl_s1", &PersonaTone::PureTool).unwrap();
    assert!(rt.play_local_song_with_ducking(song).await);

    let mut rx = rt.subscribe();
    rt.tts.set_music_position_for_test(1_200);
    rt.tick_music_lyrics().await;
    let ev1 = rx.try_recv().unwrap();
    match ev1 {
        CoreEvent::MusicLyricChanged(snap) => {
            assert!(snap.active);
            assert_eq!(snap.current_line, "第一句");
            assert_eq!(snap.next_line.as_deref(), Some("第二句"));
        }
        other => panic!("unexpected event: {other:?}"),
    }

    // Same line at 1500ms -> deduplicated, no event emitted.
    rt.tts.set_music_position_for_test(1_500);
    rt.tick_music_lyrics().await;
    assert!(rx.try_recv().is_err());

    // Line advances at 3200ms -> emits new line.
    rt.tts.set_music_position_for_test(3_200);
    rt.tick_music_lyrics().await;
    match rx.try_recv().unwrap() {
        CoreEvent::MusicLyricChanged(snap) => {
            assert_eq!(snap.current_line, "第二句");
            assert_eq!(snap.next_line, None);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    // Stopping music emits active=false.
    rt.stop_local_music();
    rt.tick_music_lyrics().await;
    match rx.try_recv().unwrap() {
        CoreEvent::MusicLyricChanged(snap) => assert!(!snap.active),
        other => panic!("unexpected event: {other:?}"),
    }

    std::fs::remove_dir_all(dir).unwrap();
}
