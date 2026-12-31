use super::*;

#[test]
fn same_roll_needs_positive_transition() {
    let mut t = Tracker::default();
    let r = Scene::Ready("15".into(), Some(1400), Some(1550), None, Rules::Unknown);
    let mut calls = vec![];
    for frame in [
        r.clone(),
        r.clone(),
        r.clone(),
        Scene::Unclear,
        r.clone(),
        r.clone(),
        Scene::Selected,
        r.clone(),
        r.clone(),
        Scene::Rolling,
        Scene::Rolling,
        r.clone(),
        r,
    ] {
        if let Action::Speak(s) = t.step(frame) {
            calls.push(s)
        }
    }
    assert_eq!(calls, ["按基础分，选第一、二颗，能结算就停"; 2]);
}
#[test]
fn empty_or_malformed_frames_are_rejected() {
    assert_eq!(read(1920, 1080, &[]), Scene::Away);
    assert_eq!(read(960, 540, &vec![0; 960 * 540 * 4]), Scene::Away);
}
#[tokio::test]
async fn pause_invalidates_pending_generation() {
    let rt = JarvisRuntime::new_synthetic();
    let s = rt
        .handle_command(CoreCommand::DiceAuto(true))
        .await
        .unwrap();
    assert!(s.dice_auto.enabled);
    assert!(!rt.allowed_dice(&s, 0));
    let key = rt.dice_auto.generation.load(Ordering::SeqCst);
    let id = rt.tts.claim_playback(rt.tts.playback_generation()).unwrap();
    rt.dice_auto.playback.store(id, Ordering::SeqCst);
    assert!(
        !rt.handle_command(CoreCommand::DiceAuto(false))
            .await
            .unwrap()
            .dice_auto
            .enabled
    );
    assert_ne!(rt.dice_auto.generation.load(Ordering::SeqCst), key);
    assert_ne!(id, rt.tts.playback_generation());
}
#[cfg(windows)]
#[test]
#[ignore = "pipe public video RGBA via qa/d235/replay.py, local WAV only"]
fn public_dice_pixels() {
    use std::io::Read;
    let dir = std::path::PathBuf::from(std::env::var_os("DICE_WAV").unwrap());
    assert!(dir.is_absolute() && dir.is_dir());
    let w: usize = std::env::var("DICE_WIDTH").unwrap().parse().unwrap();
    let h = w * 9 / 16;
    let mut pixels = vec![0; w * h * 4];
    let mut t = Tracker::default();
    let mut frame = 0;
    let mut audio = None;
    let mut stdin = std::io::stdin().lock();
    let tts = TtsHandle::new();
    while stdin.read_exact(&mut pixels).is_ok() {
        frame += 1;
        let now = Instant::now();
        let scene = crate::vision::dice_hud::read_bgra(w as u32, h as u32, &pixels);
        let action = t.accept(scene.clone(), now.elapsed());
        match action {
            Action::Speak(s) => {
                let s = spoken(&s);
                let path = dir.join(format!("{frame}.wav"));
                let id = tts.claim_playback(tts.playback_generation()).unwrap();
                let start = tts
                    .dice_sapi(id, s.clone(), Some(path))
                    .recv_timeout(Duration::from_secs(3))
                    .unwrap();
                println!(
                    "CALL {frame} {scene:?} {s} {}us",
                    start.duration_since(now).as_micros()
                );
                audio = Some(id);
                // Offline rendering can outrun the file sink. Preserve at least
                // one sampling interval after speech starts before the next input.
                std::thread::sleep(Duration::from_millis(200));
            }
            Action::Cancel => {
                if let Some(id) = audio.take() {
                    tts.stop_generation(id)
                        .recv_timeout(Duration::from_secs(3))
                        .unwrap();
                    println!("STOP {frame} {}us", now.elapsed().as_micros());
                }
            }
            _ => {}
        }
    }
    assert!(frame > 0);
    println!("END {frame}");
}

#[test]
fn late_frames_and_popups_do_not_rearm() {
    let mut t = Tracker::default();
    let r = Scene::Ready("15".into(), None, None, None, Rules::Unknown);
    let frame = |t: &mut Tracker| t.accept(r.clone(), Duration::from_millis(25));
    assert!(matches!(frame(&mut t), Action::Cancel));
    assert!(matches!(
        t.accept(r.clone(), Duration::from_millis(501)),
        Action::Cancel
    ));
    assert!(matches!(frame(&mut t), Action::Cancel));
    assert!(matches!(frame(&mut t), Action::Speak(_)));
    for _ in 0..25 {
        t.step(Scene::Away);
    }
    for _ in 0..3 {
        assert!(matches!(frame(&mut t), Action::Wait));
    }
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "offline Mandarin SAPI to temporary WAV, no audio device"]
async fn dice_interrupt_real_sink() {
    let rt = JarvisRuntime::new_synthetic();
    for reason in ["roll", "pause", "exit", "focus"] {
        rt.toggle_auto_dice(true).await;
        let path =
            std::env::temp_dir().join(format!("gm-dice-{}-{reason}.wav", std::process::id()));
        let id = rt.tts.claim_playback(rt.tts.playback_generation()).unwrap();
        rt.dice_auto.playback.store(id, Ordering::SeqCst);
        let line = advice(&Board {
            faces: "15".into(),
            ..Default::default()
        });
        let rx = rt
            .tts
            .dice_sapi(id, spoken(&line).repeat(6), Some(path.clone()));
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        std::thread::sleep(Duration::from_millis(18));
        let start = Instant::now();
        if reason == "pause" {
            rt.toggle_auto_dice(false).await;
        } else {
            rt.cancel_auto_dice();
        }
        rt.tts
            .stop_generation(id)
            .recv_timeout(Duration::from_secs(1))
            .unwrap();
        let size = fs::metadata(&path).unwrap().len();
        println!(
            "cancel {reason} {}us {size} bytes",
            start.elapsed().as_micros()
        );
        assert!(size < 22050 * 2 * 9);
        fs::remove_file(&path).unwrap();
        assert!(
            rt.tts
                .dice_sapi(id, line, Some(path.clone()))
                .recv_timeout(Duration::from_secs(1))
                .is_err()
        );
        assert!(!path.exists());
    }
}

pub(super) struct Feed {
    pub(super) dir: std::path::PathBuf,
    pub(super) focus: AtomicBool,
    current: AtomicUsize,
    count: AtomicUsize,
    slow: AtomicBool,
}
impl Feed {
    pub(super) fn capture(&self) -> Scene {
        let n = self.current.load(Ordering::SeqCst);
        let pixels = fs::read(self.dir.join(format!("{n}.bgra"))).unwrap();
        self.count.fetch_add(1, Ordering::SeqCst);
        if self.slow.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(530))
        }
        crate::vision::dice_hud::read_bgra(960, 540, &pixels)
    }
}
#[cfg(windows)]
#[tokio::test]
#[ignore = "public BGRA fixtures, real scheduler and local SAPI file sink"]
async fn dice_live_loop() {
    let dir = std::path::PathBuf::from(std::env::var_os("DICE_WAV").unwrap());
    let rt = JarvisRuntime::new_synthetic();
    rt.dice_auto
        .feed
        .set(Feed {
            dir: dir.clone(),
            focus: AtomicBool::new(true),
            current: AtomicUsize::new(1083),
            count: AtomicUsize::new(0),
            slow: AtomicBool::new(false),
        })
        .ok()
        .unwrap();
    let feed = rt.dice_auto.feed.get().unwrap();
    *rt.attached_pid.write().await = Some(1);
    let game = GameAttachStatus::Attached {
        game_id: "wuthering_waves".into(),
        display_name: "鸣潮".into(),
        save_tier: String::new(),
    };
    rt.state.write().await.running = true;
    rt.state.write().await.game_status = game.clone();
    let sleep = |ms| tokio::time::sleep(Duration::from_millis(ms));
    let start = Instant::now();
    let s = rt
        .handle_command(CoreCommand::DiceAuto(true))
        .await
        .unwrap();
    assert!(s.dice_auto.enabled && !s.dice_auto.voice_error);
    rt.spawn_auto_dice();
    for n in [1083, 1135, 1175] {
        feed.current.store(n, Ordering::SeqCst);
        let t = Instant::now();
        while rt.dice_auto.playback.load(Ordering::SeqCst) == 0 {
            sleep(5).await;
            assert!(
                t.elapsed() < Duration::from_secs(2),
                "{:?}",
                rt.state.read().await.dice_auto
            );
        }
        let id = rt.dice_auto.playback.load(Ordering::SeqCst);
        let path = dir.join(format!("live-{id}.wav"));
        println!(
            "live {n} {}ms {:?}",
            t.elapsed().as_millis(),
            rt.state.read().await.dice_auto
        );
        sleep(350).await;
        assert!(fs::metadata(path).unwrap().len() > 4000);
        let stop = Instant::now();
        match n {
            1083 => feed.focus.store(false, Ordering::SeqCst),
            1135 => {
                rt.state.write().await.game_status = GameAttachStatus::PausedForPvp {
                    process_name: "offline-test".into(),
                }
            }
            _ => {
                rt.handle_command(CoreCommand::DiceAuto(false))
                    .await
                    .unwrap();
            }
        }
        while rt.dice_auto.playback.load(Ordering::SeqCst) != 0 {
            sleep(2).await;
            assert!(stop.elapsed() < Duration::from_millis(250))
        }
        rt.tts
            .stop_generation(id)
            .recv_timeout(Duration::from_secs(1))
            .unwrap();
        println!("live cancel {n} {}us", stop.elapsed().as_micros());
        let count = feed.count.load(Ordering::SeqCst);
        sleep(320).await;
        assert_eq!(count, feed.count.load(Ordering::SeqCst));
        feed.focus.store(true, Ordering::SeqCst);
        rt.state.write().await.game_status = game.clone();
    }
    feed.slow.store(true, Ordering::SeqCst);
    rt.handle_command(CoreCommand::DiceAuto(true))
        .await
        .unwrap();
    sleep(1500).await;
    assert_eq!(rt.dice_auto.playback.load(Ordering::SeqCst), 0);
    rt.handle_command(CoreCommand::DiceAuto(false))
        .await
        .unwrap();
    sleep(600).await;
    assert_eq!(rt.dice_auto.playback.load(Ordering::SeqCst), 0);
    println!("live done {}ms", start.elapsed().as_millis());
}

#[test]
fn compact_special_tables_change_the_pick_without_inventing_damage() {
    let mut b = Board {
        faces: "333455".into(),
        bank: Some(955),
        enemy: Some(1800),
        mode: "pairs".into(),
        ..Default::default()
    };
    assert_eq!(advice(&b), "按对子表，选第一、二、五、六颗，能停就收");
    b.faces = "112346".into();
    b.bank = Some(0);
    b.mode = "ladder".into();
    assert_eq!(advice(&b), "按顺子表，选前5颗，能停就收");
    b.faces = "4".into();
    b.mode = "unknown".into();
    b.bank = Some(1300);
    assert!(advice(&b).contains("若可计分"));
    b.faces = "15".into();
    b.bank = None;
    assert_eq!(advice(&b), "按基础分，选第一、二颗");
}

#[tokio::test]
async fn session_gate_default_off() {
    let rt = JarvisRuntime::new_synthetic();
    rt.dice_auto
        .feed
        .set(Feed {
            dir: Default::default(),
            focus: AtomicBool::new(true),
            current: AtomicUsize::new(0),
            count: AtomicUsize::new(0),
            slow: AtomicBool::new(false),
        })
        .ok()
        .unwrap();
    *rt.attached_pid.write().await = Some(1);
    let mut s = rt.state.read().await.clone();
    s.dice_auto.enabled = true;
    s.game_status = GameAttachStatus::Attached {
        game_id: "wuthering_waves".into(),
        display_name: "鸣潮".into(),
        save_tier: String::new(),
    };
    assert!(!rt.allowed_dice(&s, 1));
    s.running = true;
    assert!(rt.allowed_dice(&s, 1));
}
#[tokio::test]
async fn session_gate_stop_keeps_preference() {
    let rt = JarvisRuntime::new_synthetic();
    rt.state.write().await.dice_auto.enabled = true;
    let s = rt.handle_command(CoreCommand::StopSession).await.unwrap();
    assert!(s.persona_config.auto_wuwa_dice_enabled && s.dice_auto.enabled);
    let _ = rt.toggle_auto_dice(false).await;
    let s = rt.handle_command(CoreCommand::StopSession).await.unwrap();
    assert!(!s.persona_config.auto_wuwa_dice_enabled && !s.dice_auto.enabled);
    let data = serde_json::to_vec(&s.persona_config).unwrap();
    let restored: PersonaConfig = serde_json::from_slice(&data).unwrap();
    assert!(!AutoStatus::from_preference(restored.auto_wuwa_dice_enabled).enabled);
}
#[tokio::test]
async fn session_gate_new_match_discards_cue_and_generation() {
    let rt = JarvisRuntime::new_synthetic();
    let mut events = rt.events_tx.subscribe();
    let mut s = rt.state.write().await;
    s.dice_auto.enabled = true;
    s.dice_auto.active = true;
    s.dice_auto.cue = "old".into();
    let old = s.clone();
    drop(s);
    let g = rt.dice_auto.generation.load(Ordering::SeqCst);
    let id = rt.tts.claim_playback(rt.tts.playback_generation()).unwrap();
    rt.dice_auto.playback.store(id, Ordering::SeqCst);
    assert!(
        rt.dice_input(
            "新开一局",
            &old,
            false,
            rt.speech_generation.load(Ordering::SeqCst)
        )
        .await
    );
    assert!(rt.state.read().await.dice_auto.cue.is_empty());
    assert_ne!(g, rt.dice_auto.generation.load(Ordering::SeqCst));
    assert_ne!(id, rt.tts.playback_generation());
    assert!(
        std::iter::from_fn(|| events.try_recv().ok())
            .any(|ev| matches!(ev,CoreEvent::DiceAutoChanged(a) if a.cue.is_empty()))
    );
}

#[test]
fn tentative_needs_matching_unobstructed_confirmation() {
    let mut tracker = Tracker::default();
    let weak = Scene::Tentative("12".into(), None, None, None, Rules::Unknown);
    let good = Scene::Ready("12".into(), None, None, None, Rules::Unknown);
    assert!(!matches!(tracker.step(weak.clone()), Action::Speak(_)));
    assert!(!matches!(tracker.step(weak.clone()), Action::Speak(_)));
    assert!(matches!(tracker.step(good.clone()), Action::Speak(_)));
    assert!(matches!(tracker.step(good), Action::Wait));
    let mut tracker = Tracker::default();
    tracker.step(weak);
    assert!(!matches!(
        tracker.step(Scene::Ready("15".into(), None, None, None, Rules::Unknown)),
        Action::Speak(_)
    ));
}

#[tokio::test]
#[ignore = "public BGRA and real local SAPI file sink only"]
async fn session_gate_lifecycle() {
    let dir = std::path::PathBuf::from(std::env::var_os("DICE_WAV").unwrap());
    let rt = JarvisRuntime::new_synthetic();
    let mut events = rt.events_tx.subscribe();
    rt.dice_auto
        .feed
        .set(Feed {
            dir: dir.clone(),
            focus: AtomicBool::new(true),
            current: AtomicUsize::new(1083),
            count: AtomicUsize::new(0),
            slow: AtomicBool::new(false),
        })
        .ok()
        .unwrap();
    let feed = rt.dice_auto.feed.get().unwrap();
    *rt.attached_pid.write().await = Some(1);
    let mut s = rt.state.write().await;
    s.game_status = GameAttachStatus::Attached {
        game_id: "wuthering_waves".into(),
        display_name: "鸣潮".into(),
        save_tier: String::new(),
    };
    s.dice_auto = AutoStatus::from_preference(s.persona_config.auto_wuwa_dice_enabled);
    drop(s);
    let sleep = |ms| tokio::time::sleep(Duration::from_millis(ms));
    rt.spawn_auto_dice();
    sleep(380).await;
    assert_eq!(feed.count.load(Ordering::SeqCst), 0);
    for phase in ["start", "new_match", "identity", "focus", "resume"] {
        rt.state.write().await.running = true;
        let start = Instant::now();
        while rt.dice_auto.playback.load(Ordering::SeqCst) == 0 {
            sleep(10).await;
            assert!(start.elapsed() < Duration::from_secs(3), "{phase}");
        }
        let id = rt.dice_auto.playback.load(Ordering::SeqCst);
        let key = (
            rt.dice_auto.generation.load(Ordering::SeqCst),
            rt.vault_epoch.load(Ordering::SeqCst),
            1,
        );
        assert!(rt.dice_reply_current(key, id).await);
        println!(
            "{phase} {}ms {id} {:?}",
            start.elapsed().as_millis(),
            rt.state.read().await.dice_auto
        );
        sleep(380).await;
        assert!(
            fs::metadata(dir.join(format!("live-{id}.wav")))
                .unwrap()
                .len()
                > 4000
        );
        let mut cues = Vec::new();
        while let Ok(ev) = events.try_recv() {
            if let CoreEvent::DiceAutoChanged(a) = ev
                && !a.cue.is_empty()
            {
                cues.push(a.cue)
            }
        }
        assert_eq!(cues.len(), 1);
        let stop = Instant::now();
        match phase {
            "start" => {
                let s = rt.state.read().await.clone();
                rt.dice_input(
                    "全选后不能结算",
                    &s,
                    false,
                    rt.speech_generation.load(Ordering::SeqCst),
                )
                .await;
                let ov = rt.dice_auto.snapshot_voice_override().unwrap();
                let mut t = Tracker::default();
                let a = Scene::Ready("15".into(), Some(5000), Some(5150), None, Rules::Unknown);
                t.step_with_override(a.clone(), Some(&ov));
                assert!(
                    matches!(t.step_with_override(a,Some(&ov)),Action::Speak(x) if x=="按基础分，选第一颗，能停就收")
                );
                rt.dice_input(
                    "新开一局",
                    &s,
                    false,
                    rt.speech_generation.load(Ordering::SeqCst),
                )
                .await;
                assert!(rt.dice_auto.snapshot_voice_override().is_none());
            }
            "new_match" => {
                rt.vault_epoch.fetch_add(1, Ordering::SeqCst);
            }
            "identity" => feed.focus.store(false, Ordering::SeqCst),
            "focus" => {
                rt.handle_command(CoreCommand::StopSession).await.unwrap();
            }
            _ => {
                rt.toggle_auto_dice(false).await;
            }
        }
        while rt.dice_auto.playback.load(Ordering::SeqCst) != 0 {
            sleep(3).await;
            assert!(stop.elapsed() < Duration::from_millis(250));
        }
        assert!(!rt.dice_reply_current(key, id).await);
        assert!(rt.state.read().await.dice_auto.cue.is_empty());
        println!("cancel {phase} {}us", stop.elapsed().as_micros());
        if phase == "identity" || phase == "focus" {
            let count = feed.count.load(Ordering::SeqCst);
            sleep(350).await;
            assert_eq!(count, feed.count.load(Ordering::SeqCst));
            feed.focus.store(true, Ordering::SeqCst);
        }
    }
    rt.handle_command(CoreCommand::StopSession).await.unwrap();
    rt.state.write().await.running = true;
    let count = feed.count.load(Ordering::SeqCst);
    sleep(500).await;
    assert_eq!(count, feed.count.load(Ordering::SeqCst));
    assert!(!rt.state.read().await.persona_config.auto_wuwa_dice_enabled);
}
