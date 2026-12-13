use super::*;
fn frame(seq: u64, hp: u32, boss: u32) -> Frame {
    let player = Unit {
        label: None,
        id: 0,
        hp,
        max: 1000,
        shachi: Some([35, 120]),
        shield: None,
    };
    Frame {
        bridge: None,
        level: None,
        gear: None,
        session: "44-10000".into(),
        seq,
        epoch: 1,
        at: 10,
        xyz: [44, -526, 8],
        bosses: vec![Unit {
            id: 12,
            hp: boss,
            ..player.clone()
        }],
        player,
    }
}
fn tracker() -> Tracker {
    let mut t = Tracker::default();
    t.start(44, 10000);
    t
}
#[test]
fn fresh_data_answers_voice_without_imagining_a_kill() {
    let mut t = tracker();
    t.ingest(frame(1, 630, 801), 10100);
    assert!(
        t.answer(44, "我还有多少血？", 10200)
            .unwrap()
            .contains("630")
    );
    assert!(
        t.answer(44, "我还有多少杀气", 10200)
            .unwrap()
            .contains("35")
    );
    assert!(
        t.answer(44, "Boss 还有多少血？", 10200)
            .unwrap()
            .contains("801")
    );
    assert!(t.answer(44, "我的坐标", 10200).unwrap().contains("-526"));
    assert!(t.answer(45, "我还有多少血", 10200).is_none());
    assert!(t.answer(44, "我还有多少血", 12900).is_none());
    let mut f = frame(2, 620, 0);
    f.bosses.clear();
    assert_eq!(t.ingest(f, 10500), None);
    assert!(
        t.answer(44, "Boss死了吗？", 10600)
            .unwrap()
            .contains("不能凭")
    );
}
#[test]
fn low_death_and_cooldowns_are_edges() {
    let mut t = tracker();
    assert_eq!(t.ingest(frame(1, 600, 990), 10001), None);
    assert_eq!(t.ingest(frame(2, 241, 990), 10401), Some(Notice::Low));
    assert!(t.admit(Notice::Low, 10401, 45));
    assert!(!t.admit(Notice::Low, 11401, 45));
    assert_eq!(t.ingest(frame(2, 0, 990), 10501), None);
    assert_eq!(t.ingest(frame(3, 201, 990), 10801), None);
    assert_eq!(t.ingest(frame(4, 0, 990), 11001), Some(Notice::Dead));
    assert!(t.admit(Notice::Dead, 11001, 45));
    assert_eq!(t.ingest(frame(5, 0, 990), 11301), None);
    assert!(!t.admit(Notice::Dead, 12901, 45));
}
#[test]
fn boss_phase_reset_is_not_a_victory() {
    let mut t = tracker();
    t.ingest(frame(1, 900, 980), 10000);
    assert_eq!(t.ingest(frame(2, 900, 99), 10100), Some(Notice::LastBar));
    assert_eq!(t.ingest(frame(3, 900, 0), 10300), Some(Notice::Empty));
    assert!(
        t.answer(44, "boss死了吗", 10400)
            .unwrap()
            .contains("下一阶段")
    );
    assert_eq!(t.ingest(frame(4, 900, 1000), 10500), None);
    assert!(
        t.answer(44, "boss死了吗", 10600)
            .unwrap()
            .contains("不能判作")
    );
    let mut f = frame(5, 0, 0);
    f.epoch = 2;
    assert_eq!(t.ingest(f, 10700), None);
    t.start(1, 11100);
    assert!(t.current(44, 11101).is_none());
}
#[test]
fn double_boss_and_offline_guide_are_scoped() {
    let mut t = tracker();
    t.ingest(frame(1, 620, 920), 10100);
    let mut f = frame(2, 620, 761);
    f.bosses.push(Unit {
        id: 13,
        ..f.bosses[0].clone()
    });
    assert_eq!(t.ingest(f, 10400), Some(Notice::Double));
    let names = vec![("少主护卫：铁鬼".into(), 67), ("少主护卫：玉妖".into(), 32)];
    assert!(guide(&names, "这两个先打谁？").is_some());
    assert!(guide(&names, "联网查一下这个Boss怎么打").is_none());
    assert!(guide(&names[..1], "先打哪个").is_none());
    assert!(hud_answer(&names, "这两个是谁").contains("玉妖"));
}
#[test]
fn invalid_timestamps_and_bounds_are_refused() {
    let bad=br#"{"session":"12-10000","seq":1,"epoch":1,"at":10,"player":{"id":0,"hp":101,"max":100},"xyz":[1,2,3],"bosses":[]}"#;
    assert!(Frame::parse(bad, "12-10000", 10100).is_none());
    assert!(Frame::parse(&[0; 2049], "a", 12).is_none());
    assert!(!frame(1, 99, 30).fresh(9999));
    assert!(!frame(1, 99, 30).fresh(12701));
}
#[test]
fn pbz_live_fields_require_evidence() {
    let mut t = tracker();
    let mut f = frame(1, 700, 480);
    f.level = Some("PBZ_Ximeng_WP".into());
    f.bosses[0].label = Some("鬼差高手：斩骑".into());
    f.gear = Some(Gear {
        nonce: 45,
        main: Some("Weapon_Hun_PoJun".into()),
        shadow: Some("Weapon_ThunderSpear".into()),
    });
    let chat=f.context(45);
    assert!(chat.contains("破军") && chat.contains("雷霆枪") && chat.contains("菜单预览不能"));
    assert!(!f.context(46).contains("破军"));
    assert!(f.slot_answer(45, "main").unwrap().contains("破军"));
    assert!(f.slot_answer(45, "shadow").unwrap().contains("雷霆枪"));
    assert!(f.slot_answer(44, "main").is_none());
    assert!(names::weapon("shadow", "Weapon_JinGua").is_none());
    assert!(names::weapon("main", "Weapon_ThunderSpear").is_none());
    t.ingest(f.clone(), 10200);
    assert!(
        t.answer(44, "你知道我现在在哪里吗？", 10400)
            .unwrap()
            .contains("戏梦山庄")
    );
    assert!(
        t.answer(44, "这个boss是谁", 10400)
            .unwrap()
            .contains("斩骑")
    );
    assert!(t.answer(44, "这个boss是谁", 12701).is_none());
    assert!(t.answer(44, "这两个boss是谁", 10400).is_none());
    f.bosses[0].label = Some("<invalid>".into());
    assert!(f.rows().is_none());
    assert!(
        super::super::companion::Adapter::PhantomBlade.scene("我都睡醒多久嘞，你知道这什么枪吗？")
    );
}
#[test]
#[ignore = "requires a synthetic Lua bridge sample, never a real save"]
fn lua_interop() {
    let raw = std::fs::read(std::env::var_os("GM_PBZ_REPLAY").unwrap()).unwrap();
    let f = Frame::parse(&raw, "44-1710000000000", 1710000000800).unwrap();
    assert!(Frame::parse(&raw, "55-1710000000000", 1710000000800).is_none());
    assert_eq!(f.player.hp, 220);
    assert_eq!(f.bosses.len(), 2);
    assert_eq!(f.bridge, Some(2));
    assert_eq!(names::area(f.level.as_deref().unwrap()), Some("戏梦山庄"));
    assert!(
        f.bosses
            .iter()
            .any(|b| b.label.as_deref() == Some("鬼差高手：斩骑"))
    );
    let slot = slot_query("我都睡醒多久嘞，你知道这什么枪吗？").unwrap();
    assert!(
        f.slot_answer(1710000000001, slot)
            .unwrap()
            .contains("雷霆枪")
    );
    assert!(
        f.slot_answer(1710000000001, "main")
            .unwrap()
            .contains("破军")
    );
    assert_eq!(f.xyz, [121, -42, 980]);
}
#[tokio::test]
#[ignore = "requires labelled PBZ frames and local model pack"]
async fn pbz_ocr_interop() {
    let dir = std::path::PathBuf::from(std::env::var_os("GM_PBZ_FRAMES").unwrap());
    for (id, names) in [
        (3, vec!["鬼差高手：斩骑"]),
        (7, vec!["少主护卫：铁鬼", "少主护卫：玉妖"]),
        (0, vec![]),
    ] {
        let image = dir.join(format!("full-{id}.png"));
        let start = Instant::now();
        let ans = crate::local_models::pbz_hud(image.to_str().unwrap())
            .await
            .unwrap_or_default();
        eprintln!("{id}: {ans:?} {:?}", start.elapsed());
        assert_eq!(ans.iter().map(|a| a.0.as_str()).collect::<Vec<_>>(), names);
    }
}

#[tokio::test]
async fn ordinary_chat_has_selected_slots_without_menu_previews() {
    let rt = JarvisRuntime::new_synthetic();
    let mut s = rt.state.read().await.clone();
    s.game_status = GameAttachStatus::Attached {
        game_id: "phantom_blade_zero".into(),
        display_name: "影之刃零".into(),
        save_tier: String::new(),
    };
    let mut f = frame(1, 700, 480);
    f.player.shield = Some([30, 40]);
    f.gear = Some(Gear {
        nonce: 42,
        main: Some("Weapon_Hun_PoJun".into()),
        shadow: Some("Weapon_ThunderSpear".into()),
    });
    s.live_game_context = Some(f.context(42));
    let prompt = crate::brain::prompt::build_system_prompt(&s, &[], &[], false, "陪我聊聊吧");
    for fact in ["700/1000", "35/120", "30/40", "48%", "破军", "雷霆枪", "菜单预览不能"] {
        assert!(prompt.contains(fact), "{fact}");
    }
    s.live_game_context = Some(f.context(43));
    let stale = crate::brain::prompt::build_system_prompt(&s, &[], &[], false, "陪我聊聊吧");
    assert!(!stale.contains("雷霆枪"));
}

#[tokio::test(start_paused = true)]
async fn passive_context_uses_fresh_slots_without_polling_and_active_refresh_is_bounded() {
    let rt = JarvisRuntime::new_synthetic();
    let now = now_epoch_ms();
    let mut f = frame(1, 700, 480);
    f.at = now / 1000;
    f.bridge = Some(2);
    f.gear = Some(Gear {
        nonce: now - 100,
        main: Some("Weapon_Hun_PoJun".into()),
        shadow: Some("Weapon_ThunderSpear".into()),
    });
    let mut t = tracker();
    t.ingest(f, now);
    *rt.pbz.lock().await = t;
    let start = tokio::time::Instant::now();
    let chat = rt.pbz_context(44, false).await.unwrap();
    assert!(chat.contains("破军") && chat.contains("雷霆枪"));
    {
        let mut t = rt.pbz.lock().await;
        assert!(t.gear_request.is_none());
        t.frame.as_mut().unwrap().gear.as_mut().unwrap().nonce = now - AGE - 1;
    }
    assert!(!rt.pbz_context(44, false).await.unwrap().contains("破军"));
    assert_eq!(start.elapsed(), Duration::ZERO);
    let explicit = rt.pbz_context_with(44, true, |_| true).await.unwrap();
    assert!(rt.pbz.lock().await.gear_request.is_some());
    assert_eq!(start.elapsed(), Duration::from_millis(1200));
    assert!(!explicit.contains("雷霆枪"));
    let response = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut t = rt.pbz.lock().await;
        let nonce = t.gear_request.take().unwrap();
        t.frame.as_mut().unwrap().gear.as_mut().unwrap().nonce = nonce;
    };
    let (fresh, ()) = tokio::join!(rt.pbz_context_with(44, true, |_| true), response);
    assert!(fresh.unwrap().contains("雷霆枪"));
    assert_eq!(start.elapsed(), Duration::from_millis(1300));
}
