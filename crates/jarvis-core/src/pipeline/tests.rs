use super::*;

#[tokio::test]
async fn leaving_guide_talk_for_company_reaches_chat_without_search() {
    for question in [
        "先别说攻略了，我今天挺累的，就陪我说两句",
        "别说攻略了陪我聊两句",
        "先别查配装，陪我聊聊",
    ] {
        assert!(redirects_to_casual_chat(question), "{question}");
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime = route_runtime_with_canary(
            calls.clone(), "不应调用查证", true, lore_test_game(), Some("景燃"),
        ).await;
        execute_voice_question(&runtime, question).await;
        assert!(calls.lock().unwrap().is_empty(), "{question}");
        let status = runtime.state.read().await;
        let record = status.recent_qa.first().expect("chat route reaches the loopback model path");
        assert!(matches!(record.failure, Some(QaFailure::MissingKey | QaFailure::Connection)));
    }
    for question in ["陪我聊聊这个 Boss 怎么打", "别说攻略，联网查一下赛程，陪我聊聊"] {
        assert!(!redirects_to_casual_chat(question), "{question}");
    }
}

#[tokio::test]
async fn esports_followup_dispatches_with_the_current_event_and_team_question() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let runtime = route_runtime_with_canary(
        calls.clone(), "同赛事夹具", false, GameAttachStatus::NoGame, None,
    ).await;
    seed_lore_history(&runtime, &["你知道科隆 Major 吗", "我说的是 PGL 新加坡 Major"], now_epoch_ms()).await;
    execute_voice_question(&runtime, "那100T还有出现的可能性吗？你联网查一下").await;
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].event_terms, Some("PGL Singapore Major 2026 CS2"));
    assert!(calls[0].question.contains("100T"));
}

#[tokio::test]
async fn spoken_stage_result_and_retry_reach_search_with_the_same_event_and_stage() {
    let event = "我说新加坡 majorr。";
    let stage = "我说的第三阶段打的怎么样了？";
    for (prior, spoken, auto) in [
        (vec![event], stage, true),
        (vec![event, stage], "你怎么又没法查了？", false),
        (vec![event, stage], "联网查一下。", false),
    ] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime = route_runtime_with_canary(
            calls.clone(), "同赛事第三阶段查证夹具", auto, GameAttachStatus::NoGame, None,
        ).await;
        seed_lore_history(&runtime, &prior, now_epoch_ms()).await;
        execute_voice_question(&runtime, spoken).await;
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "{spoken}");
        assert_eq!(calls[0].event_terms, Some("PGL Singapore Major 2026 CS2"));
        assert!(calls[0].question.contains("第三阶段"), "{spoken}: {}", calls[0].question);
        assert!(matches!(calls[0].purpose, crate::brain::web_lookup::LookupPurpose::Required));
    }
    for (prior, spoken) in [
        (vec![], "你怎么又没法查了？"),
        (vec![event, stage], "别联网，再查一次"),
        (vec![event, stage, "我得去吃饭了"], "你怎么又没法查了？"),
    ] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime = route_runtime_with_canary(
            calls.clone(), "不应触发查证", true, GameAttachStatus::NoGame, None,
        ).await;
        seed_lore_history(&runtime, &prior, now_epoch_ms()).await;
        execute_voice_question(&runtime, spoken).await;
        assert!(calls.lock().unwrap().is_empty(), "{spoken}");
    }
}

#[tokio::test]
async fn direct_major_results_and_scoped_result_followups_dispatch_with_auto_lookup() {
    for (prior, spoken) in [
        (vec![], "哎，帮我看看新加坡 majorjor最新的战况。"),
        (vec![], "新加坡 Major 最新赛果"),
        (vec!["我说的是 PGL 新加坡 Major"], "那最新战况呢？"),
    ] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime = route_runtime_with_canary(
            calls.clone(), "离线赛事查证样例", true, GameAttachStatus::NoGame, None,
        ).await;
        seed_lore_history(&runtime, &prior, now_epoch_ms()).await;
        execute_voice_question(&runtime, spoken).await;
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "{spoken}");
        assert_eq!(calls[0].event_terms, Some("PGL Singapore Major 2026 CS2"));
        assert!(matches!(calls[0].purpose, crate::brain::web_lookup::LookupPurpose::Required));
    }
}

fn lookup_test_call(question: &str) -> SearchCall {
    SearchCall {
        question: question.to_owned(),
        context: Vec::new(),
        event_terms: None,
        image_subject: None,
        game_context: Some("鸣潮".to_owned()),
        purpose: crate::brain::web_lookup::LookupPurpose::WutheringWaves,
        base_url: "http://127.0.0.1:9".to_owned(),
    }
}

fn lookup_test_answer(text: &str) -> VerifiedAnswer {
    VerifiedAnswer {
        direct_confirmation: true,
        answer: text.to_owned(),
        sources: vec![NewsReference {
            title: "离线剧情夹具".to_owned(),
            source: "注入测试".to_owned(),
            url: "https://example.org/v142-lore-fixture".to_owned(),
            published_date: String::new(),
            official: false,
            cached: false,
            fetched_at: now_epoch_ms() / 1_000,
        }],
    }
}

#[tokio::test]
async fn general_web_cache_refresh_replaces_original_only_on_success_and_is_topic_scoped() {
    let mut runtime = JarvisRuntime::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let fail = Arc::new(AtomicBool::new(false));
    let count = calls.clone(); let failing = fail.clone();
    runtime.search_dispatch = Some(Arc::new(move |_| {
        let n = count.fetch_add(1, Ordering::SeqCst) + 1;
        let failed = failing.load(Ordering::SeqCst);
        Box::pin(async move {
            if failed { Err(LookupError::NoEvidence) }
            else { Ok(Some(lookup_test_answer(&format!("公开资料 {n}")))) }
        })
    }));
    let mut call = lookup_test_call("大学的学费是多少？");
    call.game_context = None;
    call.purpose = crate::brain::web_lookup::LookupPurpose::Required;
    let first = runtime.lookup_with_progress(call.clone(), None, false, true).await.unwrap().unwrap();
    for _ in 0..3 {
        runtime.set_tts_notice(Some("缓存不应覆盖提示".into())).await;
        let before = runtime.tts.playback_generation();
        let hit = runtime.lookup_with_progress(call.clone(), None, false, true).await.unwrap().unwrap();
        assert_eq!(hit.answer, first.answer);
        assert_eq!(hit.sources[0].url, first.sources[0].url);
        assert_eq!(hit.sources[0].fetched_at, first.sources[0].fetched_at);
        assert!(hit.sources[0].cached);
        assert_eq!(runtime.tts.playback_generation(), before);
        assert_eq!(runtime.state.read().await.last_tts_notice.as_deref(), Some("缓存不应覆盖提示"));
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let mut refresh = call.clone(); refresh.question = "重新搜一下大学的学费是多少".into();
    fail.store(true, Ordering::SeqCst);
    assert!(runtime.lookup_with_progress(refresh.clone(), None, true, false).await.is_err());
    assert_eq!(runtime.lookup_with_progress(call.clone(), None, false, false).await.unwrap().unwrap().answer, first.answer);
    fail.store(false, Ordering::SeqCst);
    let refreshed = runtime.lookup_with_progress(refresh, None, true, false).await.unwrap().unwrap();
    assert_eq!(refreshed.answer, "公开资料 3");
    assert!(!refreshed.sources[0].cached);
    assert_eq!(runtime.lookup_with_progress(call.clone(), None, false, false).await.unwrap().unwrap().answer, refreshed.answer);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    runtime.state.write().await.conversation_revision += 1;
    runtime.lookup_with_progress(call, None, false, false).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}

#[tokio::test]
async fn general_web_followup_routes_the_cited_subject_and_does_not_guess_a_new_topic() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::<SearchCall>::new()));
    let mut runtime = route_runtime_with_canary(calls.clone(), "unused", true, GameAttachStatus::NoGame, None).await;
    let recorded = calls.clone();
    runtime.search_dispatch = Some(Arc::new(move |call| {
        recorded.lock().unwrap().push(call);
        Box::pin(async { Ok(Some(lookup_test_answer("这所大学的公开资料"))) })
    }));
    execute_voice_question(&runtime, "联网查一下北京大学的排名").await;
    execute_voice_question(&runtime, "它的学费呢").await;
    {
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert!(calls[1].question.contains("北京大学"), "{}", calls[1].question);
        assert!(calls[1].question.contains("学费"));
    }
    execute_voice_question(&runtime, "再查一次").await;
    {
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 3);
        assert_eq!(calls[1].question, calls[2].question, "bare refresh must keep the specific follow-up focus");
    }
    execute_voice_question(&runtime, "联网查一下清华大学的排名").await;
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 4);
    assert!(!calls[3].question.contains("北京大学"), "{}", calls[3].question);
    assert!(calls[3].question.contains("清华大学"));
}

#[tokio::test]
async fn related_updates_and_query_specific_failures_stay_visible_and_are_never_confirmed_cache_hits() {
    for mode in ["related", "no_evidence", "service", "authentication"] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::<SearchCall>::new()));
        let mut runtime = route_runtime_with_canary(calls.clone(), "unused", true, GameAttachStatus::NoGame, None).await;
        let recorded = calls.clone();
        runtime.search_dispatch = Some(Arc::new(move |call| {
            recorded.lock().unwrap().push(call);
            Box::pin(async move {
                match mode {
                    "related" => {
                        let mut answer = lookup_test_answer("本次来源未找到对这个问题的直接确认；相关最新动态：发布了更新。");
                        answer.direct_confirmation = false;
                        Ok(Some(answer))
                    }
                    "no_evidence" => Err(LookupError::NoEvidenceForQuery("搜了『Google Antigravity quota reset』，暂时没找到能直接佐证这个问题的原文。".into())),
                    "service" => Err(LookupError::Service),
                    "authentication" => Err(LookupError::Authentication),
                    _ => unreachable!(),
                }
            })
        }));
        for _ in 0..2 {
            execute_voice_question(&runtime, "联网查 Google Antigravity 额度多久重置").await;
            let state = runtime.state.read().await;
            let displayed = &state.recent_qa[0];
            match mode {
                "related" => {
                    assert!(displayed.answer.contains("未找到对这个问题的直接确认"));
                    assert_eq!(displayed.news_references.len(), 1);
                    assert!(displayed.evidence_sources.iter().any(|label| label.contains("相关动态，未直接确认")));
                }
                "no_evidence" => {
                    assert!(displayed.answer.contains("搜了『Google Antigravity quota reset』"));
                    assert!(displayed.news_references.is_empty());
                }
                "service" => assert!(displayed.answer.contains(LookupError::Service.message())),
                "authentication" => assert!(displayed.answer.contains(LookupError::Authentication.message())),
                _ => unreachable!(),
            }
        }
        assert_eq!(calls.lock().unwrap().len(), 2, "{mode} must not be cached as a confirmed fact");
    }
}

#[tokio::test]
async fn colloquial_explicit_searches_dispatch_and_declines_never_go_online() {
    for q in [
        "搜一下今天上海天气",
        "帮我联网搜搜看今天上海天气",
        "你联网搜一搜看最新的消息呢",
        "联网搜索今天上海天气",
    ] {
        assert!(explicit_news_lookup(q), "{q}");
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime = route_runtime_with_canary(
            calls.clone(),
            "离线查证夹具",
            false,
            GameAttachStatus::NoGame,
            None,
        )
        .await;
        execute_voice_question(&runtime, q).await;
        assert_eq!(calls.lock().unwrap().len(), 1, "{q}");
        assert_ne!(
            runtime.state.read().await.last_tts_notice.as_deref(),
            Some(WEB_LOOKUP_NOTICE)
        );
    }
    for no in ["不用搜", "不要搜", "别搜", "别联网", "无需联网", "无需搜索"] {
        let q = format!("{no}，帮我联网搜搜看今天上海天气");
        assert!(!explicit_news_lookup(&q), "{q}");
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime = route_runtime_with_canary(
            calls.clone(),
            "不可调用",
            true,
            GameAttachStatus::NoGame,
            None,
        )
        .await;
        execute_voice_question(&runtime, &q).await;
        assert!(calls.lock().unwrap().is_empty(), "{q}");
    }
}

#[tokio::test]
async fn lookup_notice_covers_external_work_and_clears_success_and_errors() {
    for fail in [false, true] {
        let mut runtime = JarvisRuntime::new();
        let state = Arc::clone(&runtime.state);
        runtime.search_dispatch = Some(Arc::new(move |_| {
            let state = Arc::clone(&state);
            Box::pin(async move {
                assert_eq!(
                    state.read().await.last_tts_notice.as_deref(),
                    Some(WEB_LOOKUP_NOTICE)
                );
                if fail {
                    Err(LookupError::NoEvidence)
                } else {
                    Ok(Some(lookup_test_answer("剧情核对样例")))
                }
            })
        }));
        let result = runtime
            .lookup_with_progress(lookup_test_call("剧情"), None, false, false)
            .await;
        assert_eq!(result.is_err(), fail);
        assert!(runtime.state.read().await.last_tts_notice.is_none());
    }
}

#[tokio::test]
async fn lookup_notice_does_not_clear_later_tts_or_audition_notices() {
    for message in ["语音合成失败", "正在试听本地歌曲：测试"] {
        let mut runtime = JarvisRuntime::new();
        let state = Arc::clone(&runtime.state);
        runtime.search_dispatch = Some(Arc::new(move |_| {
            let state = Arc::clone(&state);
            Box::pin(async move {
                state.write().await.last_tts_notice = Some(message.to_owned());
                Ok(Some(lookup_test_answer("剧情核对样例")))
            })
        }));
        runtime
            .lookup_with_progress(lookup_test_call("剧情"), None, false, false)
            .await
            .unwrap();
        assert_eq!(
            runtime.state.read().await.last_tts_notice.as_deref(),
            Some(message)
        );
    }
}

#[tokio::test]
async fn lore_cache_reuses_citations_without_external_work_or_a_progress_notice() {
    let mut runtime = JarvisRuntime::new();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&calls);
    runtime.search_dispatch = Some(Arc::new(move |_| {
        count.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(Some(lookup_test_answer("景燃与主角在剧情中会面。"))) })
    }));
    let key = Some("鸣潮|景燃|背景故事".to_owned());
    let first = runtime
        .lookup_with_progress(lookup_test_call("背景故事"), key.clone(), false, false)
        .await
        .unwrap()
        .unwrap();
    assert!(!first.sources[0].cached);
    runtime
        .set_tts_notice(Some("保留系统提示".to_owned()))
        .await;
    let cached = runtime
        .lookup_with_progress(lookup_test_call("背景故事"), key.clone(), false, false)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cached.answer, first.answer);
    assert!(cached.sources[0].cached);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        runtime.state.read().await.last_tts_notice.as_deref(),
        Some("保留系统提示")
    );
    let refreshed = runtime
        .lookup_with_progress(lookup_test_call("重新搜背景故事"), key, true, false)
        .await
        .unwrap()
        .unwrap();
    assert!(!refreshed.sources[0].cached);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn repeated_lore_questions_use_the_route_cache_and_explicit_refresh_bypasses_it() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut runtime =
        route_runtime_with_canary(calls.clone(), "unused", true, lore_test_game(), None).await;
    let count = calls.clone();
    runtime.search_dispatch = Some(Arc::new(move |call| {
        count.lock().unwrap().push(call);
        Box::pin(async { Ok(Some(lookup_test_answer("景燃与主角在剧情中会面。"))) })
    }));
    for q in ["景燃的背景故事", "景燃的背景故事"] {
        execute_voice_question(&runtime, q).await;
    }
    assert_eq!(calls.lock().unwrap().len(), 1);
    assert!(
        runtime.state.read().await.recent_qa[0]
            .news_references
            .iter()
            .any(|source| source.url.ends_with("v142-lore-fixture") && source.cached)
    );
    execute_voice_question(&runtime, "重新搜一下景燃的背景故事").await;
    assert_eq!(calls.lock().unwrap().len(), 2);
    execute_voice_question(&runtime, "景燃的背景故事").await;
    assert_eq!(calls.lock().unwrap().len(), 2, "刷新后的结果也应复用");
}

#[tokio::test]
async fn interrupted_lookup_releases_quickly_and_cannot_overwrite_a_repeated_request() {
    for stop in ["F9", "voice"] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut runtime =
            route_runtime_with_canary(calls, "unused", false, lore_test_game(), None).await;
        let started = Arc::new(tokio::sync::Notify::new());
        let release_old = Arc::new(tokio::sync::Notify::new());
        let entered = started.clone();
        let release = release_old.clone();
        let attempts = Arc::new(AtomicUsize::new(0));
        let count = attempts.clone();
        runtime.search_dispatch = Some(Arc::new(move |_| {
            let attempt = count.fetch_add(1, Ordering::SeqCst);
            let entered = entered.clone();
            let release = release.clone();
            Box::pin(async move {
                if attempt == 0 {
                    entered.notify_one();
                    release.notified().await;
                    Ok(Some(lookup_test_answer("不应出现的旧查证结果。")))
                } else {
                    Ok(Some(lookup_test_answer(
                        "新查证结果：景燃与主角在剧情中会面。",
                    )))
                }
            })
        }));
        let worker = runtime.clone();
        let old = tokio::spawn(async move {
            execute_voice_question(&worker, "联网查一下景燃的背景故事").await;
        });
        tokio::time::timeout(Duration::from_secs(2), started.notified())
            .await
            .unwrap();
        assert_eq!(
            runtime.state.read().await.last_tts_notice.as_deref(),
            Some(WEB_LOOKUP_NOTICE)
        );
        if stop == "F9" {
            runtime
                .handle_command(CoreCommand::InterruptSpeech)
                .await
                .unwrap();
        } else {
            execute_voice_question(&runtime, "停").await;
        }
        tokio::time::timeout(Duration::from_millis(250), old)
            .await
            .unwrap()
            .unwrap();
        assert!(!runtime.qa_in_flight.load(Ordering::SeqCst));
        assert!(runtime.state.read().await.last_tts_notice.is_none());
        execute_voice_question(&runtime, "联网查一下景燃的背景故事").await;
        release_old.notify_one();
        tokio::task::yield_now().await;
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        let status = runtime.state.read().await;
        assert!(status.recent_qa[0].answer.contains("新查证结果"));
        assert!(
            status
                .recent_qa
                .iter()
                .all(|record| !record.answer.contains("不应出现的旧查证结果"))
        );
        assert_ne!(status.last_tts_notice.as_deref(), Some(WEB_LOOKUP_NOTICE));
    }
}

#[test]
fn pickup_followup_requires_an_explicit_recent_reference() {
    assert!(question_touches_pickup("讲讲刚捡到的"));
    assert!(question_touches_pickup("刚拿到的护符有什么用？"));
    assert!(!question_touches_pickup("它好不好用"));
    assert!(!question_touches_pickup("这把武器怎么配战灰"));
}

#[test]
fn wuwa_lookup_query_carries_build_character_without_repeating_a_named_one() {
    let question = "你联网验证一下呢，它不是轴里面有两苍或者一仓一语吗？";
    let carried = wuwa_search_question_with_character(question, question, true, Some("秧秧·玄翎"));
    assert!(carried.contains("秧秧·玄翎"), "{carried}");
    assert!(carried.contains("两苍"), "{carried}");

    let named = "秧秧·玄翎的武器怎么选";
    assert_eq!(
        wuwa_search_question_with_character(named, named, true, Some("秧秧·玄翎")),
        named
    );
    // 非鸣潮上下文不该把看号角色带进无关检索。
    assert_eq!(
        wuwa_search_question_with_character(question, question, false, Some("秧秧·玄翎")),
        question
    );
    // 看号状态为空时也不拼占位名。
    assert_eq!(
        wuwa_search_question_with_character(question, question, true, None),
        question
    );
}

#[test]
fn wuwa_recent_explicit_lookup_continues_after_the_game_window_loses_focus() {
    let question = "你联网验证一下呢，它不是轴里面有两苍或者一仓一语吗？";
    assert_eq!(
        wuwa_recent_lookup_decision(question, true, false, true),
        WuwaRecentLookup::Continue
    );
    let query = wuwa_search_question_with_character(question, question, true, Some("秧秧·玄翎"));
    assert!(query.starts_with("鸣潮「秧秧·玄翎」，"), "{query}");
    assert!(query.contains("两苍"), "{query}");

    // 没有近期鸣潮语境时不带角色、不走鸣潮分支。
    assert_eq!(
        wuwa_recent_lookup_decision(question, true, false, false),
        WuwaRecentLookup::Defer
    );
    assert_eq!(
        wuwa_search_question_with_character(question, question, false, Some("秧秧·玄翎")),
        question
    );
}

#[test]
fn wuwa_recent_explicit_lookup_yields_to_declines_named_characters_other_games_and_daily_topics() {
    let rest = "联网验证一下两苍轴";
    for declined in [
        "不要联网",
        "不联网",
        "别联网",
        "不用联网",
        "别上网",
        "不用上网",
        "不要上网",
    ] {
        let question = format!("{declined}，{rest}");
        assert_eq!(
            wuwa_recent_lookup_decision(&question, explicit_news_lookup(&question), false, true),
            WuwaRecentLookup::Defer,
            "{question}"
        );
    }

    let named = "联网验证一下忌炎的招式轴";
    assert_eq!(
        wuwa_recent_lookup_decision(named, true, false, true),
        WuwaRecentLookup::Continue
    );
    assert_eq!(
        wuwa_search_question_with_character(named, named, true, Some("秧秧·玄翎")),
        named,
        "已点名角色不能重复前置"
    );

    for other in [
        "联网验证一下艾尔登法环的武器",
        "联网查一下黑神话的配装",
        "联网查一下原神的配队",
    ] {
        assert_eq!(
            wuwa_recent_lookup_decision(other, true, false, true),
            WuwaRecentLookup::Defer,
            "{other}"
        );
        assert_eq!(
            wuwa_search_question_with_character(other, other, false, Some("秧秧·玄翎")),
            other,
            "{other}"
        );
    }

    for daily in ["联网查一下今天天气", "联网查一下这段代码怎么写"] {
        assert_eq!(
            wuwa_recent_lookup_decision(daily, true, false, true),
            WuwaRecentLookup::DeflectDaily,
            "{daily}"
        );
    }
}

async fn route_runtime_with_canary(
    calls: Arc<std::sync::Mutex<Vec<SearchCall>>>,
    answer: &str,
    whitelist: bool,
    game_status: GameAttachStatus,
    character: Option<&str>,
) -> JarvisRuntime {
    let mut runtime = JarvisRuntime::new();
    {
        let mut status = runtime.state.write().await;
        status.audio_config.mode = ListeningMode::AutoJarvis;
        status.audio_config.earcon_enabled = false;
        status.advanced_settings.save.live_search_whitelist_enabled = whitelist;
        status.advanced_settings.api.tts_provider = "local-sapi".to_string();
        status.advanced_settings.api.base_url = "http://127.0.0.1:9".to_string();
        status.persona_config.tone = PersonaTone::PureTool;
        status.coop_voice_active = false;
        status.game_status = game_status;
    }
    if let Some(name) = character {
        let readout: wuthering::BuildReadout =
            serde_json::from_str(&format!(r#"{{"panel":{{"character":"{name}"}}}}"#)).unwrap();
        runtime
            .build_state
            .lock()
            .await
            .merge(&readout, now_epoch_ms());
    }
    let recorded = calls.clone();
    let answer = answer.to_owned();
    runtime.search_dispatch = Some(Arc::new(move |call| {
        let recorded = recorded.clone();
        let answer = answer.clone();
        Box::pin(async move {
            recorded.lock().unwrap().push(call.clone());
            Ok(Some(VerifiedAnswer {
                direct_confirmation: true,
                answer,
                sources: Vec::new(),
            }))
        })
    }));
    runtime
}

fn lore_test_game() -> GameAttachStatus {
    GameAttachStatus::Attached {
        game_id: "wuthering_waves".to_owned(),
        display_name: "鸣潮".to_owned(),
        save_tier: String::new(),
    }
}

async fn seed_lore_history(runtime: &JarvisRuntime, questions: &[&str], at_ms: u64) {
    let status = runtime.state.read().await;
    let scope = ConversationScope::new(&status.persona_config.tone, &status.game_status);
    drop(status);
    for (i, question) in questions.iter().enumerate() {
        runtime
            .conversation
            .lock()
            .await
            .record(
                scope.clone(),
                &QaEvidenceRecord {
                    id: format!("lore-fixture-{i}"),
                    timestamp_ms: at_ms,
                    question: (*question).to_owned(),
                    // Deliberately different: an assistant guess must never become the user's subject.
                    answer: "助手旧猜测：今汐。".to_owned(),
                    screenshot_thumb_path: None,
                    evidence_sources: Vec::new(),
                    first_token_ms: 0,
                    refused: false,
                    failure: None,
                    news_references: Vec::new(),
                    persona_tone: Some(PersonaTone::PureTool),
                    latency: None,
                },
                false,
            )
            .unwrap();
    }
}

#[tokio::test]
async fn lore_unresolved_subject_is_a_hard_stop_even_for_explicit_lookup() {
    for game in [GameAttachStatus::NoGame, lore_test_game()] {
        for auto in [false, true] {
            for q in [
                "鸣潮背景故事",
                "鸣潮联网查他的背景故事",
                "鸣潮景燃和今汐的背景故事",
                "联网查鸣潮景燃和今汐的背景故事",
            ] {
                let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
                let runtime = route_runtime_with_canary(
                    calls.clone(),
                    "不应被调用",
                    auto,
                    game.clone(),
                    None,
                )
                .await;
                execute_voice_question(&runtime, q).await;
                assert!(calls.lock().unwrap().is_empty(), "{q}, auto={auto}");
                let status = runtime.state.read().await;
                let record = status.recent_qa.first().unwrap();
                assert!(
                    record.answer.contains("哪位鸣潮角色"),
                    "{q}: {}",
                    record.answer
                );
                assert!(record.news_references.is_empty());
                assert!(!record.answer.contains("未确定角色"));
            }
        }
    }
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let runtime = route_runtime_with_canary(
        calls.clone(),
        "不应被调用",
        true,
        GameAttachStatus::NoGame,
        None,
    )
    .await;
    execute_voice_question(&runtime, "联网查他的背景故事").await;
    assert!(calls.lock().unwrap().is_empty());
    assert!(
        runtime.state.read().await.recent_qa[0]
            .answer
            .contains("哪位人物")
    );
}

#[tokio::test]
async fn lore_foreign_stories_and_gameplay_keep_their_original_dispatch() {
    for game in [GameAttachStatus::NoGame, lore_test_game()] {
        for q in [
            "联网查三国演义里关羽的背景故事",
            "联网查鸣潮主线任务怎么解锁",
            "联网查怎么看剧情回顾",
            "联网查今汐和心配队有关系吗",
        ] {
            let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
            let runtime = route_runtime_with_canary(
                calls.clone(),
                "原路由注入结果",
                true,
                game.clone(),
                None,
            )
            .await;
            execute_voice_question(&runtime, q).await;
            let calls = calls.lock().unwrap();
            assert_eq!(calls.len(), 1, "{q}");
            assert_eq!(calls[0].question, q, "不能改写成角色剧情问法");
            if q.contains("三国演义") {
                assert!(!matches!(
                    calls[0].purpose,
                    crate::brain::web_lookup::LookupPurpose::WutheringWaves
                ));
                assert_ne!(calls[0].game_context.as_deref(), Some("鸣潮"));
            }
            let status = runtime.state.read().await;
            assert!(status.recent_qa[0].answer.contains("原路由注入结果"));
            assert!(
                !status.recent_qa[0]
                    .evidence_sources
                    .iter()
                    .any(|s| s.contains("本地摘录"))
            );
        }
    }
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let runtime = route_runtime_with_canary(
        calls.clone(),
        "不应强行查鸣潮",
        false,
        GameAttachStatus::NoGame,
        None,
    )
    .await;
    execute_voice_question(&runtime, "三国演义里关羽的背景故事").await;
    assert!(calls.lock().unwrap().is_empty());
    assert!(
        !runtime.state.read().await.recent_qa[0]
            .answer
            .contains("哪位鸣潮角色")
    );
}

#[tokio::test]
async fn lore_local_actions_keep_official_and_community_provenance_separate() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let runtime = route_runtime_with_canary(
        calls.clone(),
        "不应被调用",
        false,
        GameAttachStatus::NoGame,
        None,
    )
    .await;
    for q in [
        "谁是景燃",
        "他在剧情里做了什么",
        "背景故事",
        "景燃交回了什么物件",
    ] {
        execute_voice_question(&runtime, q).await;
        let status = runtime.state.read().await;
        let record = &status.recent_qa[0];
        assert!(record.failure.is_none());
        assert!(
            record
                .news_references
                .iter()
                .filter(|source| source.official)
                .all(|source| source.url.contains("taptap.cn")
                    || source.url.contains("kurogames.com"))
        );
        if q.contains("做了什么") || q.contains("交回") {
            assert!(record.answer.contains("【剧透】【社区转述，任务原文待核】"));
            assert!(record.news_references.iter().any(|source| !source.official
                && source.cached
                && source.source.contains("社区转述")));
        } else {
            assert!(!record.answer.contains("【剧透】"));
            assert!(record.news_references.iter().all(|source| source.official));
        }
    }
    assert!(calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn lore_original_multiturn_sequence_keeps_subject_goal_and_visible_sources() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut runtime = route_runtime_with_canary(
        calls.clone(),
        "unused",
        false,
        lore_test_game(),
        Some("今汐"),
    )
    .await;
    let recorded = calls.clone();
    runtime.search_dispatch = Some(Arc::new(move |call| {
        recorded.lock().unwrap().push(call);
        Box::pin(async {
            Ok(Some(VerifiedAnswer {
                direct_confirmation: true,
                answer: "剧情事件核对样例（仅注入测试）：主角与伙伴会面。".to_owned(),
                sources: vec![NewsReference {
                    title: "剧情注入测试来源".to_owned(),
                    source: "离线测试夹具".to_owned(),
                    published_date: String::new(),
                    url: "https://example.org/wuwa-lore-fixture".to_owned(),
                    official: false,
                    cached: false,
                    fetched_at: now_epoch_ms() / 1_000,
                }],
            }))
        })
    }));
    for (i, q) in [
        "这个叫做景燃的人。",
        "他在剧情里担任了什么角色？",
        "对呀，你帮我联网搜搜看呢。",
        "那他的剧情里面他扮演了什么角色？",
        "背景故事。",
    ]
    .iter()
    .enumerate()
    {
        execute_voice_question(&runtime, q).await;
        let status = runtime.state.read().await;
        let record = status.recent_qa.first().expect(q);
        assert!(record.failure.is_none(), "{q}: {}", record.answer);
        assert!(
            !record.answer.contains("主C") && !record.answer.contains("背景还是版本"),
            "{}",
            record.answer
        );
        assert!(record.answer.contains("梦州"), "{q}: {}", record.answer);
        assert!(record.news_references.iter().any(|source| source.official
            && source.cached
            && source.url == "https://www.taptap.cn/moment/845355542976136988"));
        if i > 0 && i < 4 {
            assert!(record.answer.contains("幽客销残声"), "{}", record.answer);
            assert!(
                record.answer.contains("结盟") && record.answer.contains("重创木禺"),
                "{}",
                record.answer
            );
            assert!(
                record.answer.contains("【剧透】")
                    && record.answer.contains("社区转述，任务原文待核")
            );
            assert!(
                record
                    .news_references
                    .iter()
                    .any(|source| !source.official && source.url.contains("baike.baidu.com"))
            );
            assert!(record.answer.contains("完整任务正文"), "{}", record.answer);
            assert!(
                record
                    .news_references
                    .iter()
                    .any(|source| source.url.ends_with("839214754839921356"))
            );
        }
        if i == 2 {
            assert!(record.answer.contains("注入测试"));
            assert!(
                record
                    .news_references
                    .iter()
                    .any(|source| source.url == "https://example.org/wuwa-lore-fixture")
            );
        }
        if i == 3 {
            assert!(
                record.answer.contains("此前对话查证（非本轮联网）"),
                "{}",
                record.answer
            );
            assert!(record.news_references.iter().any(|source| source.url
                == "https://example.org/wuwa-lore-fixture"
                && source.cached));
        }
        if i == 4 {
            assert!(!record.answer.contains("【剧透】") && !record.answer.contains("重创木禺"));
            assert!(record.news_references.iter().all(|source| source.official));
        }
    }
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "自动搜索关闭，只应显式查证一次");
    let call = &calls[0];
    assert!(
        call.question.contains("景燃") && call.question.contains("剧情"),
        "{}",
        call.question
    );
    assert!(!call.question.contains("今汐"), "看号状态不能覆盖对话指代");
    assert_eq!(call.game_context.as_deref(), Some("鸣潮"));
    assert!(matches!(
        call.purpose,
        crate::brain::web_lookup::LookupPurpose::WutheringWaves
    ));
}

#[tokio::test]
async fn lore_auto_search_and_explicit_switch_work_for_characters_without_local_story() {
    for (q, expected, auto) in [
        ("背景故事。", "今汐", true),
        ("联网查一下忌炎的身世", "忌炎", false),
        ("秧秧玄翎的背景故事", "秧秧·玄翎", true),
        ("四星秧秧的背景故事", "秧秧", true),
    ] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime = route_runtime_with_canary(
            calls.clone(),
            "剧情事件核对样例（仅注入测试）",
            auto,
            lore_test_game(),
            Some("景燃"),
        )
        .await;
        seed_lore_history(&runtime, &["景燃是谁", "今汐是谁"], now_epoch_ms()).await;
        execute_voice_question(&runtime, q).await;
        let status = runtime.state.read().await;
        let record = status.recent_qa.first().unwrap();
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "{q}: {}", record.answer);
        assert!(
            calls[0].question.contains(expected),
            "{}",
            calls[0].question
        );
        assert!(!calls[0].question.contains("景燃"));
        if expected == "秧秧" {
            assert!(!calls[0].question.contains("玄翎"));
        }
        assert!(record.answer.contains("注入测试"));
        assert!(
            record
                .evidence_sources
                .iter()
                .any(|source| source.contains("剧情查证"))
        );
    }
}

#[tokio::test]
async fn lore_network_decline_and_disabled_auto_keep_only_sourced_local_facts() {
    for (q, auto, expected_official) in [
        ("景燃的背景故事", false, true),
        ("不要联网，景燃的背景故事", true, true),
        ("别上网，联网查一下今汐的身世", true, false),
        ("今汐的背景故事", false, false),
    ] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime =
            route_runtime_with_canary(calls.clone(), "不应被调用", auto, lore_test_game(), None)
                .await;
        execute_voice_question(&runtime, q).await;
        assert!(calls.lock().unwrap().is_empty(), "{q}");
        let status = runtime.state.read().await;
        let record = status.recent_qa.first().unwrap();
        assert!(record.failure.is_none(), "{q}: {}", record.answer);
        assert!(!record.news_references.is_empty(), "{q}");
        assert_eq!(
            record.news_references.iter().any(|s| s.official),
            expected_official,
            "{q}"
        );
        assert!(!record.answer.contains("不应被调用"));
        if declined_web_lookup(q) {
            assert!(record.answer.contains(DECLINED_LOOKUP_REPLY));
        } else {
            assert!(record.answer.contains("自动联网查询已关闭"));
        }
    }
}

#[tokio::test]
async fn lore_expired_ambiguous_and_exited_topics_clarify_without_search() {
    for (history, old) in [
        (vec!["景燃是谁"], true),
        (vec!["景燃和今汐是谁"], false),
        (vec!["景燃是谁", "换个话题"], false),
        (vec!["景燃是谁", "原神钟离背景故事"], false),
    ] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime = route_runtime_with_canary(
            calls.clone(),
            "不应被调用",
            true,
            lore_test_game(),
            Some("景燃"),
        )
        .await;
        let at = if old {
            now_epoch_ms() - wuthering::WUWA_LOOKUP_CONTEXT_TTL_MS - 1_000
        } else {
            now_epoch_ms()
        };
        seed_lore_history(&runtime, &history, at).await;
        execute_voice_question(&runtime, "他在剧情里扮演什么角色？").await;
        assert!(calls.lock().unwrap().is_empty(), "{history:?}");
        let status = runtime.state.read().await;
        let record = status.recent_qa.first().unwrap();
        assert!(record.answer.contains("哪位鸣潮角色"), "{}", record.answer);
        assert!(record.news_references.is_empty());
    }
}

#[tokio::test]
async fn lore_lookup_errors_keep_known_subject_and_local_provenance() {
    for error in [
        LookupError::Clarify,
        LookupError::ClarifyGameGuide,
        LookupError::NoEvidence,
    ] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut runtime =
            route_runtime_with_canary(calls.clone(), "unused", false, lore_test_game(), None).await;
        let error = Arc::new(std::sync::Mutex::new(Some(error)));
        runtime.search_dispatch = Some(Arc::new(move |call| {
            calls.lock().unwrap().push(call);
            let result = Err(error.lock().unwrap().take().unwrap());
            Box::pin(async move { result })
        }));
        seed_lore_history(
            &runtime,
            &["景燃是谁", "他在剧情里担任了什么角色"],
            now_epoch_ms(),
        )
        .await;
        execute_voice_question(&runtime, "对呀，你帮我联网搜搜看呢。").await;
        let status = runtime.state.read().await;
        let record = status.recent_qa.first().unwrap();
        assert!(
            record.answer.contains("景燃") && record.answer.contains("幽客销残声"),
            "{}",
            record.answer
        );
        assert!(!record.answer.contains("补一个名字") && !record.answer.contains("告诉我任务"));
        assert_eq!(record.news_references.len(), 7);
        assert!(
            record
                .evidence_sources
                .iter()
                .any(|source| source.contains("未取得可核实结论"))
        );
    }
}

#[tokio::test]
async fn lore_low_information_search_does_not_replace_more_specific_local_evidence() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let runtime = route_runtime_with_canary(
        calls.clone(),
        "景燃来自梦州，是寻幽客，3.6实装。",
        true,
        lore_test_game(),
        None,
    )
    .await;
    execute_voice_question(&runtime, "景燃在剧情里做了什么").await;
    assert_eq!(calls.lock().unwrap().len(), 1);
    let status = runtime.state.read().await;
    let record = status.recent_qa.first().unwrap();
    assert!(record.answer.contains("幽客销残声"));
    assert!(record.answer.contains("仍不足以回答所问剧情"));
    assert!(!record.answer.contains("3.6实装"));
    assert_eq!(record.news_references.len(), 7);
}

#[tokio::test]
async fn lore_does_not_change_other_game_build_and_pvp_dispatch_boundaries() {
    for (q, game, wuwa, expected_calls) in [
        ("联网查一下原神钟离的背景故事", lore_test_game(), false, 1),
        ("联网查一下今汐的武器怎么选", lore_test_game(), true, 1),
        (
            "联网查一下景燃的背景故事",
            GameAttachStatus::PausedForPvp {
                process_name: "cs2.exe".to_owned(),
            },
            false,
            0,
        ),
    ] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime =
            route_runtime_with_canary(calls.clone(), "普通路由注入测试", true, game, Some("景燃"))
                .await;
        seed_lore_history(&runtime, &["景燃的背景故事"], now_epoch_ms()).await;
        execute_voice_question(&runtime, q).await;
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), expected_calls, "{q}");
        if let Some(call) = calls.first() {
            assert_eq!(call.game_context.as_deref() == Some("鸣潮"), wuwa);
            assert_eq!(
                matches!(
                    call.purpose,
                    crate::brain::web_lookup::LookupPurpose::WutheringWaves
                ),
                wuwa
            );
            assert_eq!(call.question, q, "非剧情路径不应改写为剧情目标");
        }
    }
}

#[tokio::test]
async fn route_explicit_lookup_after_losing_focus_dispatches_with_current_character() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let runtime = route_runtime_with_canary(
        calls.clone(),
        "联网查证：一苍一羽混合短轴。",
        false,
        GameAttachStatus::NoGame,
        Some("秧秧·玄翎"),
    )
    .await;
    runtime
        .execute_qa_pipeline(
            "联网验证一下呢，它不是轴里面有两苍或者一仓一语吗？".to_string(),
            true,
            None,
            None,
            Instant::now(),
        )
        .await;
    let status = runtime.state.read().await;
    let record = status.recent_qa.first().expect("must produce a record");
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "必须真的发起一次检索：{}", record.answer);
    let call = &calls[0];
    assert!(call.question.contains("秧秧·玄翎"), "{}", call.question);
    assert!(matches!(
        call.purpose,
        crate::brain::web_lookup::LookupPurpose::WutheringWaves
    ));
    assert_eq!(call.game_context.as_deref(), Some("鸣潮"));
    assert!(
        record.answer.contains("一苍一羽混合短轴"),
        "{}",
        record.answer
    );
    assert!(
        record
            .evidence_sources
            .iter()
            .any(|s| s.contains("Search & Fetch")),
        "{:?}",
        record.evidence_sources
    );
}

#[tokio::test]
async fn pbz_wiki_voice_roundtrip_no_external_search_or_screen() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let runtime = route_runtime_with_canary(calls.clone(), "external", true, GameAttachStatus::Attached {
        game_id:"phantom_blade_zero".into(),display_name:"影之刃零".into(),save_tier:String::new()
    }, None).await;
    for (q, expected) in [
        ("破军怎么获得？","斩骑"), ("那它有什么效果？","冲锋"),
        ("召唤流怎么配？","操偶铃铛"), ("那饰品呢？","人偶木心"),
        ("那秘药呢？","药葫芦"),
        ("献祭之蛇是哪个Boss？","白赤练"), ("斩骑打完了吗？","结算"),
        ("沐小葵隐藏阶段怎么触发？","不能确定"),
        ("火流星怎么样？","还是"), ("我说的是武器","流星锤"), ("火流星怎么打？","格挡"),
        ("你看我这一把枪啊，雷霆枪。","长鸿"), ("那它怎么获得？","庞镇"),
        ("我已经在戏梦山庄了。","破局"), ("你连西木村庄是哪都不知道吗？","演武场"),
        ("上面人偶是哪个boss？","悲泣溪谷"), ("三面人偶。","魔偶"), ("叫三面人我的怪啊。","魔偶")
    ] {
        execute_voice_question(&runtime,q).await;
        let state=runtime.state.read().await;
        let r=&state.recent_qa[0];
        assert!(r.answer.contains(expected),"{q} => {} {:?}",r.answer,r.evidence_sources);
        assert!(r.evidence_sources.iter().any(|s|s==pbz_wiki::SOURCE));
        assert!(r.screenshot_thumb_path.is_none());
        if expected=="斩骑" {assert!(!r.news_references.is_empty());}
    }
    assert!(calls.lock().unwrap().is_empty());
}

async fn execute_voice_question(runtime: &JarvisRuntime, question: &str) {
    let generation = runtime.speech_generation.load(Ordering::SeqCst);
    runtime
        .execute_qa_pipeline(
            question.to_owned(),
            false,
            None,
            Some(("ASR 回归注入".to_owned(), 20, generation)),
            Instant::now(),
        )
        .await;
}

#[tokio::test]
async fn voice_recent_rotation_followup_normalizes_final_search_call_after_losing_focus() {
    for question in [
        "联网验证一下呢，它不是轴里面有两仓或者一仓一语吗？",
        "联网验证一下一仓域和两仓轴怎么打？",
    ] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime = route_runtime_with_canary(
            calls.clone(),
            "查证注入结果",
            false,
            GameAttachStatus::NoGame,
            Some("秧秧·玄翎"),
        )
        .await;
        execute_voice_question(&runtime, question).await;
        let status = runtime.state.read().await;
        let record = status.recent_qa.first().expect("语音入口应有可见回答");
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "{}", record.answer);
        let call = &calls[0];
        for term in ["两苍", "一苍一羽", "秧秧·玄翎"] {
            assert!(
                call.question.contains(term),
                "missing {term}: {}",
                call.question
            );
        }
        for typo in ["一仓一语", "一仓域", "两仓"] {
            assert!(!call.question.contains(typo), "{}", call.question);
        }
        assert_eq!(call.game_context.as_deref(), Some("鸣潮"));
        assert!(matches!(
            call.purpose,
            crate::brain::web_lookup::LookupPurpose::WutheringWaves
        ));
        assert!(record.answer.contains("查证注入结果"));
        assert!(
            record
                .evidence_sources
                .iter()
                .any(|s| s.contains("Search & Fetch"))
        );
    }
}

#[tokio::test]
async fn voice_daily_other_game_missing_and_expired_context_do_not_inherit_wuwa_corrections() {
    for (question, character, expired) in [
        ("联网查一下今天上海天气", Some("秧秧·玄翎"), false),
        ("联网验证一下原神一仓一语和两仓轴", Some("秧秧·玄翎"), false),
        ("联网验证一下一仓一语和两仓轴", None, false),
        ("联网验证一下一仓一语和两仓轴", Some("秧秧·玄翎"), true),
    ] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime = route_runtime_with_canary(
            calls.clone(),
            "通用查证注入结果",
            false,
            GameAttachStatus::NoGame,
            character,
        )
        .await;
        if expired {
            runtime
                .build_state
                .lock()
                .await
                .touch_wuwa_context(now_epoch_ms() - wuthering::WUWA_LOOKUP_CONTEXT_TTL_MS - 1_000);
        }
        execute_voice_question(&runtime, question).await;
        let calls = calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "{question}");
        let call = &calls[0];
        assert_eq!(call.question, question, "非鸣潮追问不能纠音或注入旧角色");
        assert_ne!(call.game_context.as_deref(), Some("鸣潮"));
        assert!(!matches!(
            call.purpose,
            crate::brain::web_lookup::LookupPurpose::WutheringWaves
        ));
        if expired {
            assert!(
                !runtime
                    .build_state
                    .lock()
                    .await
                    .recent_wuwa_context(now_epoch_ms()),
                "语音纠音或闲聊不能续期看号上下文"
            );
        }
    }
}

#[tokio::test]
async fn voice_local_answers_and_declines_never_dispatch_search() {
    for (question, whitelist, game) in [
        ("上海天气怎么样", false, GameAttachStatus::NoGame),
        (
            "忌炎暴击多少",
            false,
            GameAttachStatus::Attached {
                game_id: "wuthering_waves".to_owned(),
                display_name: "鸣潮".to_owned(),
                save_tier: String::new(),
            },
        ),
        (
            "别上网，联网验证一下鸣潮一仓一语和两仓轴怎么打",
            true,
            GameAttachStatus::NoGame,
        ),
        (
            "鸣潮一苍一羽什么意思，联网查一下",
            true,
            GameAttachStatus::PausedForPvp {
                process_name: "cs2.exe".to_owned(),
            },
        ),
    ] {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let runtime = route_runtime_with_canary(
            calls.clone(),
            "不应被调用",
            whitelist,
            game,
            Some("秧秧·玄翎"),
        )
        .await;
        execute_voice_question(&runtime, question).await;
        assert!(calls.lock().unwrap().is_empty(), "{question}");
        let status = runtime.state.read().await;
        let record = status.recent_qa.first().expect("本地路径应有可见回答");
        assert!(!record.answer.contains("不应被调用"));
        assert!(
            !record
                .evidence_sources
                .iter()
                .any(|source| source.contains("原文查证"))
        );
        if declined_web_lookup(question) {
            assert!(
                record.answer.contains(DECLINED_LOOKUP_REPLY),
                "{}",
                record.answer
            );
        }
    }
}

#[tokio::test]
async fn route_explicit_daily_weather_uses_generic_lookup_without_character() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let runtime = route_runtime_with_canary(
        calls.clone(),
        "联网查证：上海今天多云。",
        false,
        GameAttachStatus::NoGame,
        Some("秧秧·玄翎"),
    )
    .await;
    runtime
        .execute_qa_pipeline(
            "联网查一下今天上海天气".to_string(),
            true,
            None,
            None,
            Instant::now(),
        )
        .await;
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "普通显式联网也必须真的发起检索");
    let call = &calls[0];
    assert!(
        !call.question.contains("秧秧"),
        "日常问题不能带鸣潮角色：{}",
        call.question
    );
    assert!(!matches!(
        call.purpose,
        crate::brain::web_lookup::LookupPurpose::WutheringWaves
    ));
    assert_ne!(call.game_context.as_deref(), Some("鸣潮"));
}

#[tokio::test]
async fn route_local_threshold_answer_and_explicit_lookup_are_both_kept() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let game = GameAttachStatus::Attached {
        game_id: "wuthering_waves".to_string(),
        display_name: "鸣潮".to_string(),
        save_tier: String::new(),
    };
    let runtime = route_runtime_with_canary(
        calls.clone(),
        "联网查证：官方阈值已核对。",
        false,
        game,
        Some("忌炎"),
    )
    .await;
    runtime
        .execute_qa_pipeline(
            "联网查证一下忌炎暴击多少".to_string(),
            true,
            None,
            None,
            Instant::now(),
        )
        .await;
    let status = runtime.state.read().await;
    let record = status.recent_qa.first().expect("must produce a record");
    let calls = calls.lock().unwrap();
    assert_eq!(
        calls.len(),
        1,
        "本地卡命中也不能吞掉显式查证：{}",
        record.answer
    );
    assert!(
        record.answer.contains("忌炎") && record.answer.contains("不编具体数字"),
        "{}",
        record.answer
    );
    assert!(
        record.answer.contains("官方阈值已核对"),
        "{}",
        record.answer
    );
    assert_eq!(
        record
            .evidence_sources
            .iter()
            .filter(|s| s.contains("鸣潮阈值查证"))
            .count(),
        1,
        "{:?}",
        record.evidence_sources
    );
}

#[tokio::test]
async fn route_whitelisted_declined_lookup_makes_no_outbound_call() {
    let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
    let runtime = route_runtime_with_canary(
        calls.clone(),
        "不应被调用",
        true,
        GameAttachStatus::NoGame,
        None,
    )
    .await;
    runtime
        .execute_qa_pipeline(
            "别上网，今天上海天气怎么样".to_string(),
            true,
            None,
            None,
            Instant::now(),
        )
        .await;
    assert!(
        calls.lock().unwrap().is_empty(),
        "明确拒绝联网时不得发起外呼"
    );
    let status = runtime.state.read().await;
    let record = status.recent_qa.first().expect("must still answer locally");
    assert!(
        record.answer.contains(DECLINED_LOOKUP_REPLY),
        "{}",
        record.answer
    );
}

#[test]
fn deflect_daily_only_leaves_wuwa_context_and_explicit_lookup_still_works() {
    let wuwa_question = "联网验证一下呢，它不是轴里面有两苍或者一仓一语吗？";
    assert_eq!(
        wuwa_recent_lookup_decision(wuwa_question, true, false, true),
        WuwaRecentLookup::Continue
    );
    let daily = "联网查一下今天上海天气";
    assert_eq!(
        wuwa_recent_lookup_decision(daily, true, false, true),
        WuwaRecentLookup::DeflectDaily
    );
    // DeflectDaily 只退出鸣潮语境；显式联网本身仍要放行通用检索。
    assert!(explicit_news_lookup(daily), "{daily}");
    // 非显式请求时日常闲聊仍不自动联网。
    assert!(!explicit_news_lookup("今天天气怎么样"));
    assert!(!explicit_news_lookup("这段代码怎么写"));
}

#[test]
fn explicit_lookup_bypasses_glossary_and_empty_review_lookup_gates() {
    // 词典命中 + 显式查证：放行。
    assert!(general_lookup_entry_allowed(true, true, true, true, false));
    // 读图结果 lookup 为空 + 显式查证：放行。
    assert!(general_lookup_entry_allowed(true, true, true, false, false));
    // 非显式请求维持原有门禁强度。
    assert!(!general_lookup_entry_allowed(
        false, true, true, true, false
    ));
    assert!(!general_lookup_entry_allowed(
        false, true, true, false, false
    ));
    assert!(general_lookup_entry_allowed(false, true, true, false, true));
}

#[test]
fn local_direct_answers_keep_verified_results_and_dedupe_sources() {
    let mut answer = "在鸣潮玩家用语里，「一苍一羽」通常指两种剑式各一次。".to_owned();
    let mut sources = vec!["鸣潮 · 玩家用语词典".to_owned()];
    let mut references = Vec::new();
    append_verified_answer(
        &mut answer,
        &mut sources,
        &mut references,
        VerifiedAnswer {
            direct_confirmation: true,
            answer: "联网查证：V2正式服以一苍一羽混合短轴为主推。".to_owned(),
            sources: vec![community_score_reference("社区攻略", "https://example.com")],
        },
        "DeepSeek Search & Fetch · 鸣潮词典查证",
    );
    assert!(
        answer.contains("通常指") && answer.contains("联网查证"),
        "{answer}"
    );
    assert_eq!(
        sources
            .iter()
            .filter(|s| s.contains("鸣潮词典查证"))
            .count(),
        1
    );
    assert_eq!(references.len(), 1);

    // 阈值直答同样追加，且重复来源标签不会再产生第二份。
    append_verified_answer(
        &mut answer,
        &mut sources,
        &mut references,
        VerifiedAnswer {
            direct_confirmation: true,
            answer: "联网查证：暴击门槛 63.5%。".to_owned(),
            sources: vec![community_score_reference("阈值卡", "https://example.org")],
        },
        "DeepSeek Search & Fetch · 鸣潮阈值查证",
    );
    assert!(answer.contains("暴击门槛 63.5%"), "{answer}");
    assert_eq!(
        sources
            .iter()
            .filter(|s| s.contains("DeepSeek Search & Fetch"))
            .count(),
        2
    );
    assert_eq!(references.len(), 2);
}

#[test]
fn stale_or_cached_snippets_do_not_count_as_fresh_evidence() {
    let now_seconds = 1_796_198_400_u64;
    let now = now_seconds * 1_000 + 123;
    let snippet = |fetched_at: u64, cached: bool| WebEvidenceSnippet {
        title: "标题".to_owned(),
        snippet: "摘要".to_owned(),
        domain: "example.com".to_owned(),
        news_reference: Some(NewsReference {
            cached,
            fetched_at,
            ..community_score_reference("标题", "https://example.com")
        }),
    };
    assert!(fresh_web_snippets(&[snippet(now_seconds - 1, false)], now));
    assert!(fresh_web_snippets(
        &[snippet(now_seconds - 600, false)],
        now_seconds * 1_000
    ));
    assert!(!fresh_web_snippets(
        &[snippet(now_seconds - 600, false)],
        now
    ));
    assert!(!fresh_web_snippets(
        &[snippet(now_seconds - 601, false)],
        now
    ));
    assert!(
        !fresh_web_snippets(&[snippet(now_seconds, true)], now),
        "本地缓存不能冒充实时查证"
    );
    for invalid in [0, now_seconds + 1, now, u64::MAX] {
        assert!(
            !fresh_web_snippets(&[snippet(invalid, false)], now),
            "invalid fetched_at={invalid}"
        );
    }
    let mut no_time = snippet(now_seconds, false);
    no_time.news_reference = None;
    assert!(!fresh_web_snippets(&[no_time], now));
    assert!(!fresh_web_snippets(&[], now));
}

// 纯结果组合回归：直接覆盖 UI direct_answer 接线，不调用真实读图或查证服务。
#[test]
fn review_success_without_lookup_keeps_explicit_search_failures_visible() {
    for has_lookup in [false, true] {
        for error in [
            LookupError::MissingKey,
            LookupError::TimedOut,
            LookupError::RateLimit,
            LookupError::NoEvidence,
        ] {
            let (_, mut result) = manual_echo_result("这个声骸评分");
            result.answer = "本地画面分析，尚未实时查证。".to_owned();
            result.scored = false;
            result.character_score = false;
            result.card_source = None;
            result.lookup = has_lookup.then(|| "配装查证".to_owned());
            let mut sources = Vec::new();
            let mut references = Vec::new();
            let expected = error.message().to_owned();
            let answer = review_direct_answer(
                Ok(result),
                Some(Err(error)),
                true,
                &mut sources,
                &mut references,
            );
            assert!(
                answer.contains("本地画面分析") && answer.contains(&expected),
                "{answer}"
            );
            assert!(
                !answer.contains("本轮没查到能核对的角色配装资料"),
                "不能用笼统提示覆盖真实错误"
            );
            assert_eq!(sources, ["DeepSeek Search & Fetch · 未取得可核实结论"]);
            assert!(references.is_empty(), "失败不能伪造实时来源");
        }
    }
}

#[test]
fn failed_review_preserves_simultaneous_verified_answer_and_its_sources() {
    let reference = community_score_reference("真实查证来源注入", "https://example.com/verified");
    let mut sources = Vec::new();
    let mut references = Vec::new();
    let answer = review_direct_answer(
        Err("这次识图失败。"),
        Some(Ok(VerifiedAnswer {
            direct_confirmation: true,
            answer: "同期查证结果。".to_owned(),
            sources: vec![reference.clone()],
        })),
        true,
        &mut sources,
        &mut references,
    );
    assert!(
        answer.contains("这次识图失败") && answer.contains("同期查证结果"),
        "{answer}"
    );
    assert_eq!(references, [reference]);
    assert_eq!(sources, ["DeepSeek Search & Fetch · 鸣潮配装查证"]);
}

#[test]
fn failed_review_and_search_keep_both_errors_without_fabricating_sources() {
    let mut sources = Vec::new();
    let mut references = Vec::new();
    let answer = review_direct_answer(
        Err("这次没抓到鸣潮画面。"),
        Some(Err(LookupError::TimedOut)),
        true,
        &mut sources,
        &mut references,
    );
    assert!(
        answer.contains("没抓到鸣潮画面") && answer.contains(LookupError::TimedOut.message()),
        "{answer}"
    );
    assert_eq!(sources, ["DeepSeek Search & Fetch · 未取得可核实结论"]);
    assert!(references.is_empty());
}

#[test]
fn review_without_search_preserves_local_scoring_and_old_lookup_hints() {
    for generic_allowed in [true, false] {
        let (_, mut result) = manual_echo_result("这个声骸评分");
        let original = result.answer.clone();
        result.lookup = None;
        let mut sources = Vec::new();
        let mut references = Vec::new();
        let answer = review_direct_answer(
            Ok(result),
            None,
            generic_allowed,
            &mut sources,
            &mut references,
        );
        assert_eq!(answer, original);
        assert!(sources.iter().any(|s| s == "鸣潮 · 本地声骸算分"));
        assert!(references.iter().any(|r| r.url == wuthering::SCORE_SOURCE));
        assert!(!sources.iter().any(|s| s.contains("Search & Fetch")));

        let (_, mut result) = manual_echo_result("这个声骸评分");
        result.lookup = Some("配装查证".to_owned());
        let answer = review_direct_answer(
            Ok(result),
            None,
            generic_allowed,
            &mut sources,
            &mut references,
        );
        assert!(answer.contains(if generic_allowed {
            "本轮没查到能核对的角色配装资料"
        } else {
            "本轮按画面分析"
        }));
    }
    let mut sources = Vec::new();
    let mut references = Vec::new();
    assert_eq!(
        review_direct_answer(
            Err("原识图错误"),
            None,
            false,
            &mut sources,
            &mut references
        ),
        "原识图错误"
    );
    assert!(sources.is_empty() && references.is_empty());
}

#[test]
fn lookup_failure_is_reported_as_a_real_reason_without_duplicate_sources() {
    let mut answer = "本地回答".to_owned();
    let mut sources = Vec::new();
    append_lookup_failure(&mut answer, &mut sources, &LookupError::MissingKey);
    assert!(answer.contains("「模型与语音 → 联网查证」保存 DeepSeek 官方 API Key"), "{answer}");
    assert!(
        sources
            .iter()
            .any(|source| source.contains("未取得可核实结论"))
    );
    let count = sources.len();
    append_lookup_failure(&mut answer, &mut sources, &LookupError::MissingKey);
    assert_eq!(sources.len(), count, "来源标签不应重复");
}

#[test]
fn declined_lookup_reply_keeps_one_consistent_local_only_wording() {
    for cue in ["别上网", "不用上网", "不要上网"] {
        assert!(declined_web_lookup(cue), "{cue}");
        assert!(!explicit_news_lookup(cue), "{cue}");
    }
    let reply = declined_lookup_reply("手头没有可核对的攻略。");
    assert!(reply.starts_with(DECLINED_LOOKUP_REPLY), "{reply}");
    assert!(reply.contains("手头没有可核对的攻略。"), "{reply}");
}

fn manual_echo_result(question: &str) -> (Option<String>, wuthering::ReviewResult) {
    let readout: wuthering::BuildReadout = serde_json::from_str(r#"{"echo":{"name":"无铭探索者","equipped_by":"西格莉卡","set_name":"听唤语义之愿","cost":4,"main_stat":"暴击","main_stat_value":"22.0%","substats":[{"stat":"crit_rate","value":10.5},{"stat":"crit_damage","value":12.6},{"stat":"attack_flat","value":50},{"stat":"skill_damage","value":8.6},{"stat":"hp_flat","value":470}]}}"#).unwrap();
    (
        readout.compact_score(),
        wuthering::review_image(Review::Echo, readout, question),
    )
}

#[test]
fn manual_echo_short_scores_and_switches_stay_compact() {
    for question in [
        "这个声骸多少分",
        "评分",
        "给这个打分",
        "算分",
        "帮我评分一下",
        "这个呢",
        "没有啊，我换了一个。",
        "看看下一个",
    ] {
        let (compact, mut result) = manual_echo_result(question);
        assert!(result.lookup.is_none(), "{question}");
        compact_manual_echo_review(Review::Echo, question, compact, &mut result);
        assert_eq!(result.answer, "64.3分，B级。", "{question}");
        assert!(result.lookup.is_none());
    }
}

#[test]
fn manual_echo_details_and_verification_keep_original_answer_and_lookup() {
    for question in [
        "多少分，为什么B级",
        "多少分适合谁",
        "多少分合适吗",
        "多少分给谁",
        "分析评分",
        "词条评分",
        "评分差在哪",
        "评分哪里差",
        "评分配装",
        "评分套装",
        "评分合鸣",
        "再查一下分",
        "查分",
        "搜一下分数",
        "联网评分",
        "这件如何",
        "这个怎么样",
        "评分标准是什么",
        "这个评分高代表更强吗",
        "这个声骸多少分，能留吗",
    ] {
        let (compact, mut result) = manual_echo_result(question);
        let original_answer = result.answer.clone();
        let original_lookup = result.lookup.clone();
        compact_manual_echo_review(Review::Echo, question, compact, &mut result);
        assert_eq!(result.answer, original_answer, "{question}");
        assert_eq!(result.lookup, original_lookup, "{question}");
        assert!(result.answer.contains("主词条"), "{question}");
        if question.contains("查") {
            assert!(result.lookup.is_some(), "{question}");
        }
    }
    let (compact, mut result) = manual_echo_result("多少分");
    result.lookup = Some("保留既有查证任务".into());
    let original = result.answer.clone();
    compact_manual_echo_review(Review::Echo, "多少分", compact, &mut result);
    assert_eq!(result.answer, original);
    assert_eq!(result.lookup.as_deref(), Some("保留既有查证任务"));
    let (compact, mut result) = manual_echo_result("多少分");
    let original = result.answer.clone();
    compact_manual_echo_review(Review::Panel, "多少分", compact, &mut result);
    assert_eq!(result.answer, original);
    compact_manual_echo_review(Review::Echo, "多少分", None, &mut result);
    assert_eq!(result.answer, original);
}

#[test]
fn only_effective_inputs_fence_automatic_reads() {
    let generation = AtomicU64::new(10);
    for ignored in [
        UtteranceDecision::IgnoreSelfTalk,
        UtteranceDecision::IgnoreNotAddressed,
    ] {
        assert!(!fence_wuwa_input(&generation, &ignored, None));
        assert_eq!(generation.load(Ordering::Acquire), 10);
    }
    assert!(fence_wuwa_input(
        &generation,
        &UtteranceDecision::IgnoreSelfTalk,
        Some("已开启")
    ));
    assert_eq!(generation.load(Ordering::Acquire), 11);
    assert!(fence_wuwa_input(
        &generation,
        &UtteranceDecision::Ask("评分".into()),
        None
    ));
    assert_eq!(generation.load(Ordering::Acquire), 12);
    assert!(fence_wuwa_input(
        &generation,
        &UtteranceDecision::BargeInStop,
        None
    ));
    assert_eq!(generation.load(Ordering::Acquire), 13);
}

#[tokio::test]
async fn ignored_voice_noise_preserves_watch_epoch_candidate_and_idle_timer() {
    for mode in [ListeningMode::AutoJarvis, ListeningMode::WakeNameOnly] {
        let runtime = JarvisRuntime::new();
        {
            let mut status = runtime.state.write().await;
            status.running = true;
            status.voice_phase = VoicePhase::Listening;
            status.audio_config.mode = mode;
            status.game_status = GameAttachStatus::Attached {
                game_id: "wuthering_waves".into(),
                display_name: "鸣潮".into(),
                save_tier: String::new(),
            };
        }
        *runtime.attached_pid.write().await = Some(123);
        let epoch = {
            let mut watch = runtime.wuwa_watch.lock().await;
            watch.command("开启看号", true, 0);
            watch.baseline(Some(GrayThumb(vec![20; 160 * 90])), 0);
            watch.observe(Some(GrayThumb(vec![80; 160 * 90])), 1);
            assert!(watch.ready(751).is_some());
            watch.epoch
        };
        runtime
            .execute_qa_pipeline(
                "卧槽".into(),
                true,
                None,
                Some(("测试 ASR".into(), 0, 0)),
                Instant::now(),
            )
            .await;
        assert_eq!(runtime.wuwa_input_generation.load(Ordering::Acquire), 0);
        let mut watch = runtime.wuwa_watch.lock().await;
        assert_eq!(watch.epoch, epoch);
        assert!(watch.ready(1000).is_some());
        watch.tick(true, true, 180_002);
        assert_eq!(watch.mode, wuthering::watch::Mode::Off);
    }
}

#[test]
fn wuwa_colloquial_visual_routes_stay_in_game_context() {
    for q in [
        "这个行不行",
        "这件顶级吗",
        "这个如何",
        "看看这个",
        "看一下这个",
        "看下这个",
        "你看这个",
        "C4",
        "4C",
        "C3",
        "3C",
        "C1",
        "1C",
        "这几个声骸",
        "换了一个",
        "换件了",
        "换了",
        "下一个",
        "另一个",
        "再看",
        "这个呢",
        "新的",
    ] {
        assert_eq!(
            wuthering_waves_question(q, Some("wuthering_waves"), "鸣潮", false),
            (true, true),
            "{q}"
        );
        if !q.contains("声骸") {
            assert_eq!(
                wuthering_waves_question(q, None, "", false),
                (false, false),
                "{q}"
            );
        }
    }
    for q in [
        "看看",
        "顶级",
        "如何",
        "行不行",
        "换了手机",
        "下一个周末去上海",
        "这家餐厅如何",
        "今天怎么样",
    ] {
        assert_eq!(
            wuthering_waves_question(q, Some("wuthering_waves"), "鸣潮", false),
            (false, false),
            "{q}"
        );
    }
    assert_eq!(
        wuthering_waves_question("原神这个行不行", Some("wuthering_waves"), "鸣潮", false),
        (false, false)
    );
    assert_eq!(
        wuthering_waves_question("面板如何", Some("wuthering_waves"), "鸣潮", false),
        (true, true)
    );
}

#[test]
fn wuwa_proactive_uses_existing_mic_busy_and_pvp_protection() {
    let runtime = JarvisRuntime::new();
    let mut status = runtime.state.try_read().unwrap().clone();
    status.running = true;
    status.voice_phase = VoicePhase::Listening;
    status.game_status = GameAttachStatus::Attached {
        game_id: "wuthering_waves".into(),
        display_name: "鸣潮".into(),
        save_tier: String::new(),
    };
    assert!(proactive_voice_ready(&status, &runtime.mic_flags, false));
    assert!(!proactive_voice_ready(&status, &runtime.mic_flags, true));
    runtime.mic_flags.ptt_held.store(true, Ordering::Relaxed);
    assert!(!proactive_voice_ready(&status, &runtime.mic_flags, false));
    runtime.mic_flags.ptt_held.store(false, Ordering::Relaxed);
    status.game_status = GameAttachStatus::PausedForPvp {
        process_name: "test".into(),
    };
    assert!(!proactive_voice_ready(&status, &runtime.mic_flags, false));
}

#[test]
fn proactive_voice_yields_to_user_input_and_requires_a_supported_game() {
    let runtime = JarvisRuntime::new();
    let mut status = runtime.state.try_read().unwrap().clone();
    status.running = true;
    status.voice_phase = VoicePhase::Listening;
    assert!(!proactive_voice_ready(&status, &runtime.mic_flags, false));
    status.game_status = GameAttachStatus::Attached {
        game_id: "elden_ring".into(),
        display_name: "艾尔登法环".into(),
        save_tier: String::new(),
    };
    assert!(proactive_voice_ready(&status, &runtime.mic_flags, false));
    assert!(!proactive_voice_ready(&status, &runtime.mic_flags, true));
    runtime.mic_flags.recording.store(true, Ordering::Release);
    assert!(!proactive_voice_ready(&status, &runtime.mic_flags, false));
    runtime.mic_flags.recording.store(false, Ordering::Release);
    status.voice_phase = VoicePhase::Transcribing;
    assert!(!proactive_voice_ready(&status, &runtime.mic_flags, false));
    status.voice_phase = VoicePhase::Listening;
    status.coop_voice_active = true;
    status.audio_config.auto_protect_coop_voice = true;
    assert!(!proactive_voice_ready(&status, &runtime.mic_flags, false));
}

#[test]
fn custom_companion_voice_is_used_only_when_the_custom_slot_is_active() {
    let api = ApiProviderConfig {
        tts_provider: "openai-tts".to_string(),
        tts_base_url: "https://speech.example.test".to_string(),
        tts_model: "tts-1".to_string(),
        ..ApiProviderConfig::default()
    };
    let voice_id = "f1234567890abcdef1234567890abcde";
    let mut persona = crate::protocol::PersonaConfig {
        tone: PersonaTone::Custom,
        custom_companion: Some(crate::protocol::CustomCompanion {
            name: "自定义搭档".to_string(),
            fish_voice_id: voice_id.to_string(),
            artwork_id: "0123456789abcdef0123456789abcdef".to_string(),
        }),
        ..crate::protocol::PersonaConfig::default()
    };
    let custom = companion_tts_config(api.clone(), &persona);
    assert_eq!(custom.tts_provider, "fish-tts");
    assert!(custom.tts_base_url.is_empty());
    assert_eq!(
        resolve_effective_voice_override(&custom, &persona.tone),
        voice_id
    );

    persona.tone = PersonaTone::ThanosBro;
    let built_in = companion_tts_config(api.clone(), &persona);
    assert_eq!(built_in.tts_provider, api.tts_provider);
    assert_eq!(built_in.tts_base_url, api.tts_base_url);
    assert!(!built_in.character_voice_overrides.contains_key("custom"));
}

#[test]
fn built_in_voice_selection_routes_only_the_selected_companion() {
    use crate::protocol::CompanionVoiceProvider;

    let gpt = PersonaTone::GentleBuddy;
    let deepseek = PersonaTone::TsundereTease;
    let fish_voice = "f1234567890abcdef1234567890abcde";
    let bailian_voice = "cosyvoice-v3.5-plus-test-gpt";
    let mut api = ApiProviderConfig {
        tts_provider: "openai-tts".to_owned(),
        tts_base_url: "https://speech.example.test".to_owned(),
        tts_model: "tts-1".to_owned(),
        bailian_workspace_id: "ws-test".to_owned(),
        bailian_voice_ids: HashMap::from([("gpt".to_owned(), bailian_voice.to_owned())]),
        character_voice_overrides: HashMap::from([(gpt.as_id().to_owned(), fish_voice.to_owned())]),
        character_voice_providers: HashMap::from([
            (gpt.as_id().to_owned(), CompanionVoiceProvider::Bailian),
            (deepseek.as_id().to_owned(), CompanionVoiceProvider::Fish),
        ]),
        ..ApiProviderConfig::default()
    };

    let request = make_tts_request_from_config(api.clone(), gpt.clone(), "你好", false);
    assert_eq!(request.provider, "bailian-tts");
    assert_eq!(request.model, "cosyvoice-v3.5-plus");
    assert_eq!(request.voice, bailian_voice);
    assert_eq!(
        request.base_url,
        "wss://ws-test.cn-beijing.maas.aliyuncs.com/api-ws/v1/inference"
    );

    let request = make_tts_request_from_config(api.clone(), deepseek, "你好", false);
    assert_eq!(request.provider, "fish-tts");
    assert!(request.base_url.is_empty());
    assert_eq!(request.model, "s2.1-pro-free");

    let request = make_tts_request_from_config(api.clone(), PersonaTone::KimiMoon, "你好", true);
    assert_eq!(request.provider, api.tts_provider);
    assert_eq!(request.base_url, api.tts_base_url);
    assert!(request.persistent_cache);

    api.character_voice_providers
        .insert(gpt.as_id().to_owned(), CompanionVoiceProvider::Fish);
    let request = make_tts_request_from_config(api, gpt, "你好", false);
    assert_eq!(request.provider, "fish-tts");
    assert_eq!(request.voice, fish_voice);
}

#[tokio::test]
async fn audition_uses_the_requested_voice_without_switching_the_active_companion() {
    let runtime = JarvisRuntime::new();
    {
        let mut state = runtime.state.write().await;
        state.persona_config.tone = PersonaTone::Custom;
        state.persona_config.custom_companion = Some(crate::protocol::CustomCompanion {
            name: "自定义搭档".to_string(),
            fish_voice_id: "f1234567890abcdef1234567890abcde".to_string(),
            artwork_id: "0123456789abcdef0123456789abcdef".to_string(),
        });
        state.advanced_settings.api.tts_provider = "openai-tts".to_string();
        state.advanced_settings.api.tts_base_url = "https://api.openai.com/v1".into();
        state.advanced_settings.api.tts_model = "tts-1".into();
        state.advanced_settings.api.character_voice_providers
            .remove(PersonaTone::ClaudeGentle.as_id());
        state.advanced_settings.api.character_voice_overrides.insert(
            PersonaTone::ClaudeGentle.as_id().to_string(),
            "alloy".to_string(),
        );
    }

    let preview = runtime
        .build_tts_request_for_persona("试音", true, Some(PersonaTone::ClaudeGentle))
        .await;
    assert_eq!(preview.tone, PersonaTone::ClaudeGentle);
    assert_eq!(preview.voice, "alloy");
    assert_eq!(preview.provider, "openai-tts");
    assert!(preview.persistent_cache);

    let active = runtime.build_tts_request("试音", true).await;
    assert_eq!(active.tone, PersonaTone::Custom);
    assert_eq!(active.provider, "fish-tts");
    assert_eq!(active.voice, "f1234567890abcdef1234567890abcde");
    assert_eq!(runtime.state.read().await.persona_config.tone, PersonaTone::Custom);
}

#[tokio::test]
async fn obsolete_speech_preset_cannot_send_chat_credentials_during_audition() {
    let runtime = JarvisRuntime::new();
    {
        let mut state = runtime.state.write().await;
        let api = &mut state.advanced_settings.api;
        api.tts_provider = "openai-tts".into();
        api.tts_base_url = "https://api.siliconflow.cn/v1".into();
        api.tts_model = "FunAudioLLM/CosyVoice2-0.5B".into();
        api.character_voice_providers.remove(PersonaTone::ClaudeGentle.as_id());
    }
    let preview = runtime.build_tts_request_for_persona("试音", true, Some(PersonaTone::ClaudeGentle)).await;
    assert_eq!(preview.provider, "local-sapi");
    assert!(preview.model.is_empty() && preview.api_key.is_none() && preview.base_url.is_empty());
}

#[tokio::test]
async fn interrupt_releases_an_unfinished_answer_and_accepts_the_next_question() {
    let runtime = JarvisRuntime::new();
    let old = runtime.clone();
    let (began, active) = tokio::sync::oneshot::channel();
    let work = tokio::spawn(async move {
        old.run_interruptible_qa(old.qa_interrupts.subscribe(), async {
            let _ = began.send(());
            std::future::pending::<()>().await;
        })
        .await;
    });
    active.await.unwrap();
    assert!(runtime.qa_in_flight.load(Ordering::SeqCst));

    runtime
        .handle_command(CoreCommand::InterruptSpeech)
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_millis(250), work)
        .await
        .unwrap()
        .unwrap();
    assert!(!runtime.qa_in_flight.load(Ordering::SeqCst));
    let ran = AtomicBool::new(false);
    runtime
        .run_interruptible_qa(runtime.qa_interrupts.subscribe(), async {
            ran.store(true, Ordering::SeqCst);
        })
        .await;
    assert!(ran.load(Ordering::SeqCst));
}

#[test]
fn observed_misheard_hoarfrost_names_route_to_the_same_pickup_answer() {
    let index = LocalKnowledgeIndex::load_default();
    for sample in [
        "我说的是寒霜塔地，你知道在哪里吗？",
        "我待会儿想去拿一下前期的那个老憨腿，他在哪里呀，我已经到了。",
    ] {
        let question = crate::audio::asr::clean_asr_transcript(sample);
        let RagSearchResult::Matched(hits) = index.search(Some("elden_ring"), &question, 3) else {
            panic!("no evidence for {question}");
        };
        let answer = hoarfrost_pickup_answer(&question, &hits).unwrap();
        assert!(answer.contains("冻霜踏地") && answer.contains("隐形粪金龟"));
        assert!(hoarfrost_pickup_answer("老寒腿和猎犬步法在哪里？", &hits).is_none());
    }
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "requires Windows loopback networking and a default playback device"]
async fn fish_pcm_starts_before_eof_and_interrupt_closes_the_request() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let (closed_tx, closed_rx) = tokio::sync::oneshot::channel();
    let server = std::thread::spawn(move || {
        let accept_until = Instant::now() + Duration::from_secs(5);
        let mut socket = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(err)
                    if err.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < accept_until =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(err) => panic!("fixture failed to accept a connection: {err}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut request = Vec::new();
        let mut buffer = [0u8; 2048];
        let body_start = loop {
            let read = socket.read(&mut buffer).unwrap();
            assert!(read > 0);
            request.extend_from_slice(&buffer[..read]);
            if let Some(end) = request.windows(4).position(|bytes| bytes == b"\r\n\r\n") {
                break end + 4;
            }
        };
        let headers = String::from_utf8_lossy(&request[..body_start]).to_ascii_lowercase();
        let len: usize = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        while request.len() < body_start + len {
            let read = socket.read(&mut buffer).unwrap();
            assert!(read > 0);
            request.extend_from_slice(&buffer[..read]);
        }
        let json: serde_json::Value =
            serde_json::from_slice(&request[body_start..body_start + len]).unwrap();
        assert_eq!(json["reference_id"], "isolated-test-character");
        assert_eq!(json["text"], "冻霜踏地，俗称老寒腿。");
        assert_eq!(json["format"], "pcm");
        assert_eq!(json["sample_rate"], 24_000);
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: audio/pcm\r\nContent-Length: 96000\r\nConnection: close\r\n\r\n").unwrap();
        // 160 ms of digital silence. Leave the response open until the client cancels.
        socket.write_all(&[0; 7680]).unwrap();
        let _ = closed_tx.send(socket.read(&mut buffer));
    });

    let runtime = JarvisRuntime::new_synthetic();
    let mut timing = ReplyTiming::new(Instant::now(), None);
    let (trace, trace_path) = crate::voice_timing::VoiceTrace::capture(timing.input_ended_at);
    timing.trace = trace;
    let timing = Arc::new(timing);
    let req = TtsSpeakRequest {
        text: String::new(),
        provider: "fish-tts".to_string(),
        voice: "isolated-test-character".to_string(),
        base_url: format!("http://127.0.0.1:{port}/v1/tts"),
        model: "s2.1-pro-free".to_string(),
        api_key: Some("loopback-only".to_string()),
        tone: PersonaTone::PureTool,
        persistent_cache: false,
    };
    let sentences = runtime.spawn_streaming_tts_consumer(
        runtime.speech_generation.load(Ordering::SeqCst),
        req,
        Arc::clone(&timing),
    );
    sentences
        .send("冻霜踏地，俗称老寒腿。".to_string())
        .unwrap();
    drop(sentences);
    let started = tokio::time::timeout(Duration::from_secs(3), async {
        while timing.playback_start.get().is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    runtime
        .handle_command(CoreCommand::InterruptSpeech)
        .await
        .unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(2), closed_rx).await;
    server.join().unwrap();
    assert!(
        started.is_ok(),
        "PCM must begin output before the HTTP response closes"
    );
    assert!(
        timing
            .playback_start
            .get()
            .is_some_and(|(_, streaming)| *streaming)
    );
    let entries: Vec<serde_json::Value> = fs::read_to_string(&trace_path).unwrap().lines()
        .map(|line| serde_json::from_str(line).unwrap()).collect();
    for stage in ["TtsSegmentReady", "NetworkQueued", "NetworkAcquired", "TtsRequest",
        "FirstAudioBytes", "FirstPcmFrame", "PlaybackSubmitted"] {
        assert!(entries.iter().any(|v| v["stage"] == stage), "missing {stage}");
    }
    assert!(entries.iter().any(|v| v["stage"] == "TtsRequest" && v["provider"] == "fish"));
    drop(timing);
    fs::remove_file(trace_path).unwrap();
    let disconnected = match &closed {
        Ok(Ok(Ok(0))) => true,
        Ok(Ok(Err(err))) => matches!(
            err.kind(),
            std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
        ),
        _ => false,
    };
    assert!(
        disconnected,
        "interrupt must close a stalled HTTP response: {closed:?}"
    );
}

#[tokio::test]
#[ignore = "requires the public Rockstar source and fresh LVG evidence"]
async fn spoken_news_questions_take_the_real_lookup_path() {
    let runtime = JarvisRuntime::new();
    {
        let mut status = runtime.state.write().await;
        status.audio_config.mode = ListeningMode::AutoJarvis;
        status.audio_config.earcon_enabled = false;
        status.advanced_settings.save.live_search_whitelist_enabled = false;
        status.advanced_settings.api.tts_provider = "local-sapi".to_string();
    }
    for (question, source) in [
        ("那GTA6发布了吗?", Some("Rockstar")),
        ("那你帮我查查看呢。", Some("Rockstar")),
        ("你现在去搜搜看LVG最近战绩怎么样呗。", None),
    ] {
        let generation = runtime.speech_generation.load(Ordering::SeqCst);
        runtime
            .execute_qa_pipeline(
                question.to_string(),
                true,
                None,
                Some(("test-asr".to_string(), 58, generation)),
                Instant::now(),
            )
            .await;
        runtime
            .handle_command(CoreCommand::InterruptSpeech)
            .await
            .unwrap();
        let status = runtime.state.read().await;
        let record = status
            .recent_qa
            .first()
            .expect("voice question must produce a reply");
        assert_eq!(record.question, question);
        assert_eq!(
            record.latency.as_ref().and_then(|latency| latency.asr_ms),
            Some(58)
        );
        let reference = record
            .news_references
            .first()
            .unwrap_or_else(|| panic!("missing reference for {question}: {}", record.answer));
        if let Some(source) = source {
            assert!(reference.source.contains(source));
        } else {
            assert!(
                !reference.cached && reference.fetched_at != 0,
                "the explicit LVG query must fetch live results"
            );
            assert!(
                reference.source.contains("GLHF")
                    || record.evidence_sources.iter().any(|source| {
                        source == "DeepSeek Search & Fetch · 原文查证"
                    }),
                "the fallback must return evidence validated against the LVG scope"
            );
        }
        println!("{} | {} | {}", question, reference.source, record.answer);
    }
}

#[tokio::test]
#[ignore = "requires access to GLHF's public results"]
async fn spoken_lvg_followup_looks_up_the_correct_team_with_automatic_lookup_off() {
    let runtime = JarvisRuntime::new();
    {
        let mut status = runtime.state.write().await;
        status.audio_config.mode = ListeningMode::AutoJarvis;
        status.audio_config.earcon_enabled = false;
        status.advanced_settings.save.live_search_whitelist_enabled = false;
        status.advanced_settings.api.tts_provider = "local-sapi".to_string();
    }
    for (transcript, expected, source) in [
        ("LVVG战果怎么样?", "LVG战果怎么样?", Some("GLHF")),
        ("你知道新加坡major吗?", "你知道新加坡major吗?", Some("PGL")),
        (
            "我想看看国内的LVG战队打的怎么样。",
            "我想看看国内的LVG战队打的怎么样。",
            Some("GLHF"),
        ),
        (
            "联网查一下最近LVD怎样。",
            "联网查一下最近LVG怎样。",
            Some("GLHF"),
        ),
        (
            "哎，你帮我看看LVG新加坡media战过怎么样，有没有。",
            "哎，你帮我看看LVG新加坡media战过怎么样，有没有。",
            Some("GLHF"),
        ),
        (
            "不要联网查，LVG战果怎么样？",
            "不要联网查，LVG战果怎么样？",
            None,
        ),
    ] {
        let generation = runtime.speech_generation.load(Ordering::SeqCst);
        runtime
            .execute_qa_pipeline(
                transcript.to_string(),
                true,
                None,
                Some(("test-asr".to_string(), 89, generation)),
                Instant::now(),
            )
            .await;
        runtime
            .handle_command(CoreCommand::InterruptSpeech)
            .await
            .unwrap();
        let status = runtime.state.read().await;
        assert!(!status.advanced_settings.save.live_search_whitelist_enabled);
        let record = status.recent_qa.first().unwrap();
        assert_eq!(record.question, expected);
        assert!(record.screenshot_thumb_path.is_none());
        assert_eq!(
            record.latency.as_ref().and_then(|latency| latency.asr_ms),
            Some(89)
        );
        if let Some(source) = source {
            let reference = record
                .news_references
                .first()
                .unwrap_or_else(|| panic!("{}", record.answer));
            assert!(reference.source.contains(source));
            if source == "GLHF" {
                assert!(!reference.cached);
                assert!(record.answer.contains("比"));
                if transcript.contains("国内") || transcript.contains("media") {
                    assert!(reference.title.contains("新加坡 Major"));
                    assert!(record.answer.contains("在新加坡 Major"));
                }
            } else {
                assert!(reference.official);
                assert_eq!(reference.fetched_at, 0);
                assert!(record.answer.contains("32 支队伍"));
            }
        } else {
            assert!(record.news_references.is_empty());
            let expected_answer = "这次只看本地缓存";
            assert!(record.answer.contains(expected_answer), "{}", record.answer);
        }
        println!("{transcript} => {} | {}", record.question, record.answer);
    }
}

#[tokio::test]
#[ignore = "replays relative-year voice transcripts from 2026"]
async fn spoken_cologne_major_followups_receive_official_results() {
    let runtime = JarvisRuntime::new();
    {
        let mut status = runtime.state.write().await;
        status.audio_config.mode = ListeningMode::AutoJarvis;
        status.audio_config.earcon_enabled = false;
        status.advanced_settings.save.live_search_whitelist_enabled = false;
        status.advanced_settings.api.tts_provider = "local-sapi".to_string();
    }
    for (transcript, source) in [
        ("你知道新加坡major吗？", "PGL"),
        ("那克隆 major呢。", "ESL"),
        ("今年的克隆妹劲你都不知道啊。", "ESL"),
        ("那冠军是谁？", "ESL"),
    ] {
        let generation = runtime.speech_generation.load(Ordering::SeqCst);
        runtime
            .execute_qa_pipeline(
                transcript.to_string(),
                true,
                None,
                Some(("test-asr".to_string(), 77, generation)),
                Instant::now(),
            )
            .await;
        runtime
            .handle_command(CoreCommand::InterruptSpeech)
            .await
            .unwrap();
        let status = runtime.state.read().await;
        let record = status
            .recent_qa
            .first()
            .expect("voice question must produce a reply");
        assert_eq!(record.question, transcript);
        assert!(record.screenshot_thumb_path.is_none());
        let reference = record
            .news_references
            .first()
            .unwrap_or_else(|| panic!("{}", record.answer));
        assert!(reference.official && reference.source.contains(source));
        if source == "ESL" {
            assert!(record.answer.contains("Team Falcons 以 3 比 0 击败 FURIA"));
        }
        println!("{transcript} => {} | {}", reference.source, record.answer);
    }
}

#[tokio::test]
#[ignore = "requires network and replays the 2026 Singapore Major correction"]
async fn factual_esports_questions_follow_the_selected_evidence() {
    let runtime = JarvisRuntime::new();
    {
        let mut status = runtime.state.write().await;
        status.audio_config.mode = ListeningMode::AutoJarvis;
        status.audio_config.earcon_enabled = false;
        status.advanced_settings.save.live_search_whitelist_enabled = false;
        status.advanced_settings.api.tts_provider = "local-sapi".to_string();
    }
    for (question, answer, source_count) in [
        ("那克隆 major 呢？", "Team Falcons", 1),
        ("LVG现在淘汰了吗？", "已在该阶段被淘汰", 2),
        (
            "我说的是现在在打的新加坡 major，你自己去查查不行吗？",
            "已在该阶段被淘汰",
            2,
        ),
        ("现在新加坡 Major 打到哪个阶段？", "第二阶段", 1),
        ("那这届冠军是谁？", "冠军还未产生", 1),
        ("CS2现在世界第一是哪个战队？", "排名第一", 1),
        ("HLTV 全球排名呢？", "缺少能核实", 0),
        ("其他游戏现在最新补丁是几号？", "自动联网查询已关闭", 0),
    ] {
        let generation = runtime.speech_generation.load(Ordering::SeqCst);
        runtime
            .execute_qa_pipeline(
                question.to_string(),
                true,
                None,
                Some(("test-asr".to_string(), 67, generation)),
                Instant::now(),
            )
            .await;
        runtime
            .handle_command(CoreCommand::InterruptSpeech)
            .await
            .unwrap();
        let status = runtime.state.read().await;
        let record = status.recent_qa.first().unwrap();
        assert_eq!(record.question, question);
        assert_eq!(record.first_token_ms, 0);
        assert_eq!(
            record.news_references.len(),
            source_count,
            "{}",
            record.answer
        );
        assert!(
            record.answer.contains(answer),
            "{} => {}",
            question,
            record.answer
        );
        println!("{question} => {}", record.answer);
    }
}

#[tokio::test]
#[ignore = "uses the configured official DeepSeek account and billable public lookups"]
async fn deepseek_search_fetch_replays_unlisted_factual_questions() {
    let runtime = JarvisRuntime::new();
    {
        let mut status = runtime.state.write().await;
        status.audio_config.mode = ListeningMode::AutoJarvis;
        status.audio_config.earcon_enabled = false;
        status.advanced_settings.save.live_search_whitelist_enabled = true;
        status.advanced_settings.api.tts_provider = "local-sapi".to_string();
    }
    for (question, generic) in [
        ("新加坡 Major 是什么赛事？", false),
        ("为什么猎鹰还不打比赛", true),
        ("FURIA 在今年新加坡 Major 从什么阶段开始打比赛？", true),
        ("Astralis 在 PGL 新加坡 Major 从哪个阶段开始打比赛？", true),
        ("《赛博朋克2077》最近的正式补丁是哪个版本？", true),
        ("《博德之门3》第八号补丁增加了什么？", true),
    ] {
        let generation = runtime.speech_generation.load(Ordering::SeqCst);
        runtime
            .execute_qa_pipeline(
                question.to_string(),
                true,
                None,
                Some(("test-asr".to_string(), 68, generation)),
                Instant::now(),
            )
            .await;
        runtime
            .handle_command(CoreCommand::InterruptSpeech)
            .await
            .unwrap();
        let status = runtime.state.read().await;
        let record = status.recent_qa.first().unwrap();
        assert_eq!(record.question, question);
        println!("{question} => {}", record.answer);
        assert!(!record.news_references.is_empty(), "{}", record.answer);
        if generic {
            assert!(
                record
                    .evidence_sources
                    .iter()
                    .any(|source| source.contains("Search & Fetch")),
                "{}",
                record.answer
            );
            assert!(
                record
                    .news_references
                    .iter()
                    .all(|reference| !reference.published_date.is_empty())
            );
            if question.contains("猎鹰") || question.contains("FURIA") {
                assert!(
                    ["第三阶段", "Stage 3", "第3阶段"]
                        .iter()
                        .any(|cue| record.answer.contains(cue)),
                    "{}",
                    record.answer
                );
                assert!(!record.answer.contains("Dota"), "{}", record.answer);
            }
            if question.contains("Astralis") {
                assert!(
                    ["第二阶段", "Stage 2", "第2阶段"]
                        .iter()
                        .any(|cue| record.answer.contains(cue)),
                    "{}",
                    record.answer
                );
            }
            if question.contains("赛博朋克") {
                assert!(record.answer.contains("2.5"), "{}", record.answer);
            }
            if question.contains("博德之门") {
                let answer = &record.answer;
                assert!(
                    (answer.contains("12") || answer.contains("十二"))
                        && ["子职业", "副职业", "副职", "子职"]
                            .iter()
                            .any(|term| answer.contains(term)),
                    "{answer}"
                );
            }
            for reference in &record.news_references {
                println!(
                    "  {} | {} | {}",
                    reference.title, reference.published_date, reference.url
                );
            }
        } else {
            let scope = ConversationScope::new(&status.persona_config.tone, &status.game_status);
            let mut previous_turn = record.clone();
            previous_turn.id.push_str("-prior-search");
            previous_turn.question = "为什么猎鹰还不打比赛".to_string();
            previous_turn.answer = "我手头没有这个赛程。".to_string();
            previous_turn.news_references.clear();
            drop(status);
            runtime
                .conversation
                .lock()
                .await
                .record(scope, &previous_turn, false)
                .unwrap();
        }
    }
}

#[tokio::test]
async fn rejects_invalid_chat_image_before_requesting_a_reply() {
    let runtime = JarvisRuntime::new();
    runtime
        .state
        .write()
        .await
        .advanced_settings
        .api
        .vision_model = "deepseek-flash".to_string();
    let result = runtime
        .handle_command(CoreCommand::AskTextQuestion {
            question: "这张图是什么？".to_string(),
            include_screenshot: false,
            image_base64: Some(BASE64.encode(b"not an image")),
        })
        .await;
    assert_eq!(result.unwrap_err(), "chat_image_invalid");
    assert!(runtime.state.read().await.recent_qa.is_empty());
}

#[tokio::test]
async fn preparation_question_without_a_model_key_answers_outside_main_chat() {
    let runtime = JarvisRuntime::new();
    let before = {
        let mut status = runtime.state.write().await;
        status.advanced_settings.api.base_url = "https://preparation-test.example/v1".into();
        status.recent_qa.len()
    };
    let mut events = runtime.subscribe();
    let status = runtime
        .handle_command(CoreCommand::AskPreparationQuestion {
            request_id: "preparation-test".into(),
            question: "启动游戏前要做什么？".into(),
            history: Vec::new(),
            report: Vec::new(),
            speak: false,
            local_fallback: None,
        })
        .await
        .unwrap();
    assert_eq!(status.recent_qa.len(), before);
    let CoreEvent::PreparationAnswered { request_id, reply } = events.try_recv().unwrap() else {
        panic!("expected an independent preparation answer");
    };
    assert_eq!(request_id, "preparation-test");
    assert!(reply.unwrap_err().contains("模型"));
    assert!(events.try_recv().is_err());
}

#[test]
fn routes_partial_wuthering_waves_screenshots_and_text_to_public_lookup() {
    for question in [
        "这套有什么用",
        "这件声骸怎么样",
        "这个角色是好人吗？",
        "她是不是好人？",
    ] {
        assert_eq!(
            wuthering_waves_question(question, Some("wuthering_waves"), "《鸣潮》", false),
            (true, true)
        );
        assert_eq!(
            wuthering_waves_question(question, Some("steam:3513350"), "Wuthering Waves", false),
            (true, true)
        );
    }
    assert_eq!(
        wuthering_waves_question("鸣潮听唤语义之愿五件套怎么触发？", None, "", false),
        (false, true)
    );
    assert_eq!(
        wuthering_waves_question("这件声骸好不好？", None, "", true),
        (true, true)
    );
    assert!(image_context_needs_lookup("这套五件有什么用？"));
    assert!(image_context_needs_lookup("她是不是好人？"));
    assert!(!image_context_needs_lookup("只读图，这套有什么用？"));
    assert_eq!(
        wuthering_waves_question(
            "法环这件装备在哪里拿？",
            Some("wuthering_waves"),
            "《鸣潮》",
            false
        ),
        (false, false)
    );
    assert_eq!(
        wuthering_waves_question("今天怎么样？", Some("wuthering_waves"), "《鸣潮》", false),
        (false, false)
    );
    assert_eq!(
        wuthering_waves_question("这件骸给耙耙柑几分？", None, "", true),
        (true, true)
    );
    assert_eq!(
        wuthering_waves_question(
            "龙凤蝶配队怎么样？",
            Some("wuthering_waves"),
            "《鸣潮》",
            false
        ),
        (false, true)
    );
    assert_eq!(
        wuthering_waves_question(
            "法环哪把武器像羊咩手？",
            Some("wuthering_waves"),
            "《鸣潮》",
            false
        ),
        (false, false)
    );
}

#[test]
fn routes_named_resonance_chain_questions_in_idle_without_requesting_a_screenshot() {
    for transcript in [
        "六恋的锁名强不强？",
        "我说六恋的星月湖啊。",
        "今汐六链提升在哪里？",
        "小土豆六命值不值得抽？",
    ] {
        let normalized = wuthering::normalize_speech(transcript, false);
        assert_eq!(
            wuthering_waves_question(&normalized, None, "", false),
            (false, true),
            "{normalized}"
        );
    }
    assert_eq!(
        wuthering_waves_question("原神夜兰六命强不强？", None, "", false),
        (false, false)
    );
    assert_eq!(
        wuthering::chain_followup_subject("那六链呢？", "我在问锁暝的共鸣链"),
        Some("锁暝")
    );
    assert_eq!(
        wuthering::chain_followup_subject("那六链呢？", "我说的是心月狐"),
        Some("心")
    );
    assert_eq!(
        wuthering::chain_followup_subject("那六链呢？", "锁暝和今汐哪个好"),
        None
    );
    assert_eq!(
        wuthering::chain_followup_subject("那今汐六链呢？", "我在问锁暝的共鸣链"),
        None
    );
    assert_eq!(
        wuthering::chain_followup_subject("那只狐狸六链呢？", "我在问锁暝的共鸣链"),
        None
    );
}

#[tokio::test]
#[ignore = "uses the configured DeepSeek Search & Fetch key"]
async fn idle_wuthering_chain_questions_complete_the_desktop_reply_path() {
    let runtime = JarvisRuntime::new();
    {
        let mut status = runtime.state.write().await;
        status.audio_config.mode = ListeningMode::AutoJarvis;
        status.audio_config.earcon_enabled = false;
        status.advanced_settings.save.live_search_whitelist_enabled = true;
        status.advanced_settings.api.tts_provider = "local-sapi".to_owned();
    }
    for (question, spoken, expected, effect) in [
        (
            "联网查一下，鸣潮锁暝六链提升在哪里？",
            false,
            "锁暝六链",
            "同奏",
        ),
        ("我说六恋的星月湖啊。", true, "六链的心月狐", "电磁"),
        ("那六链呢？", true, "那六链呢", "电磁"),
    ] {
        let generation = runtime.speech_generation.load(Ordering::SeqCst);
        runtime
            .execute_qa_pipeline(
                question.to_owned(),
                true,
                None,
                spoken.then_some(("回放转写".to_owned(), 70, generation)),
                Instant::now(),
            )
            .await;
        runtime
            .handle_command(CoreCommand::InterruptSpeech)
            .await
            .unwrap();
        let status = runtime.state.read().await;
        assert_eq!(status.game_status, GameAttachStatus::NoGame);
        let record = status
            .recent_qa
            .first()
            .expect("question must produce a desktop reply");
        assert!(record.question.contains(expected), "{}", record.question);
        assert!(record.screenshot_thumb_path.is_none());
        assert!(
            !record.news_references.is_empty() && record.answer.contains(effect),
            "{}",
            record.answer
        );
        println!("{} | {}", record.question, record.answer);
    }
}

#[test]
fn conversational_turns_do_not_request_game_evidence() {
    for question in [
        "最近有点累，怎么办？",
        "蛋炒饭怎么做？",
        "你怎么看这种说法？",
        "这个梗我没懂，陪我聊聊",
    ] {
        assert!(!asks_about_game_context(question), "{question}");
    }
    for question in [
        "我现在在哪？",
        "这个BOSS怎么打？",
        "那条支线怎么开启？",
        "帮我看一下画面",
        "我打死了，接下来呢？",
    ] {
        assert!(asks_about_game_context(question), "{question}");
    }
}

#[tokio::test]
#[ignore = "sends a synthetic attachment to the configured model and performs live search"]
async fn chat_image_can_be_described_and_drive_search() {
    let runtime = JarvisRuntime::new();
    let fixture = std::env::var_os("GAMEMATE_TEST_IMAGE")
        .expect("set GAMEMATE_TEST_IMAGE to the synthetic Patch 8 fixture");
    let image_base64 = BASE64.encode(std::fs::read(fixture).unwrap());
    {
        let mut status = runtime.state.write().await;
        status.advanced_settings.save.live_search_whitelist_enabled = true;
        status.advanced_settings.api.tts_provider = "local-sapi".to_string();
    }
    let mut events = runtime.subscribe();
    for (question, should_search) in [("", false), ("这个补丁增加了什么？", true)] {
        runtime
            .handle_command(CoreCommand::AskTextQuestion {
                question: question.to_string(),
                include_screenshot: false,
                image_base64: Some(image_base64.clone()),
            })
            .await
            .unwrap();
        let record = tokio::time::timeout(Duration::from_secs(52), async {
            loop {
                if let CoreEvent::QaCompleted(record) = events.recv().await.unwrap() {
                    break record;
                }
            }
        })
        .await
        .expect("attachment did not get a reply");
        println!("{} => {}", record.question, record.answer);
        assert!(record.failure.is_none(), "{}", record.answer);
        assert!(
            record
                .evidence_sources
                .iter()
                .any(|source| source == "聊天图片")
        );
        if should_search {
            assert!(
                record
                    .evidence_sources
                    .iter()
                    .any(|source| source == "DeepSeek Search & Fetch · 原文查证")
            );
            assert!(
                record
                    .news_references
                    .iter()
                    .any(|reference| !reference.published_date.is_empty())
            );
            assert!(
                ["拍照", "跨平台", "子职业", "副职"]
                    .iter()
                    .any(|term| record.answer.contains(term)),
                "{}",
                record.answer
            );
        } else {
            assert_eq!(record.question, "这张图里有什么？");
            assert!(record.news_references.is_empty());
            assert!(
                ["BALDUR", "Baldur", "博德"]
                    .iter()
                    .any(|term| record.answer.contains(term)),
                "{}",
                record.answer
            );
        }
        runtime
            .handle_command(CoreCommand::InterruptSpeech)
            .await
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "uses the configured model and live official patch pages with public screenshots"]
async fn verifies_recent_patches_for_two_unlabeled_chat_attachments() {
    let runtime = JarvisRuntime::new();
    {
        let mut status = runtime.state.write().await;
        status.advanced_settings.save.live_search_whitelist_enabled = true;
        status.advanced_settings.api.tts_provider = "local-sapi".to_string();
    }
    let mut events = runtime.subscribe();
    for (fixture_name, name) in [
        ("GAMEMATE_TEST_FROST", "Hoarfrost Stomp"),
        ("GAMEMATE_TEST_STORM", "Storm Wall"),
    ] {
        let path = std::env::var_os(fixture_name).expect("provide the test fixture path");
        let encoded = BASE64.encode(std::fs::read(path).unwrap());
        runtime
            .handle_command(CoreCommand::AskTextQuestion {
                question: "图里这个战灰是什么？最近有没有改过？".to_string(),
                include_screenshot: false,
                image_base64: Some(encoded),
            })
            .await
            .unwrap();
        let record = tokio::time::timeout(Duration::from_secs(55), async {
            loop {
                if let CoreEvent::QaCompleted(record) = events.recv().await.unwrap() {
                    break record;
                }
            }
        })
        .await
        .expect("patch check did not return an answer");
        println!("{name} => {}", record.answer);
        for source in &record.news_references {
            println!("{} {} {}", source.title, source.published_date, source.url);
        }
        assert!(record.answer.contains(name), "{}", record.answer);
        let checked_versions: Vec<_> = record
            .news_references
            .iter()
            .take(3)
            .map(|source| source.title.trim_start_matches("《艾尔登法环》官方补丁 "))
            .collect();
        assert_eq!(checked_versions, ["1.17.2", "1.17.1", "1.17"]);
        assert!(record.news_references.iter().all(|source| source.official));
        if name == "Hoarfrost Stomp" {
            assert!(
                record.answer.contains("没查到")
                    && record.answer.contains("历史改动（2022-03-17，1.03）"),
                "{}",
                record.answer
            );
            assert!(
                (record.answer.contains("伤害") || record.answer.contains("威力"))
                    && (record.answer.contains("时间") || record.answer.contains("动作"))
            );
        } else {
            assert!(
                record.answer.contains("1.17 版本中") && record.answer.contains("FP"),
                "{}",
                record.answer
            );
            assert!(
                ["格挡", "弹反", "招架"]
                    .iter()
                    .any(|term| record.answer.contains(term)),
                "{}",
                record.answer
            );
            assert!(!record.answer.contains("没查到"));
        }
        runtime
            .handle_command(CoreCommand::InterruptSpeech)
            .await
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "uses the configured live search account for a Steam game guide"]
async fn guide_follows_current_game_after_switching() {
    let runtime = JarvisRuntime::new();
    {
        let mut status = runtime.state.write().await;
        status.advanced_settings.save.live_search_whitelist_enabled = true;
        status.advanced_settings.api.tts_provider = "local-sapi".to_string();
    }
    let mut events = runtime.subscribe();
    for (game_id, display_name, question) in [
        ("elden_ring", "《艾尔登法环》", "老寒腿在哪拿？"),
        ("steam:105600", "Terraria", "工作台怎么做？"),
    ] {
        runtime.state.write().await.game_status = GameAttachStatus::Attached {
            game_id: game_id.to_string(),
            display_name: display_name.to_string(),
            save_tier: String::new(),
        };
        runtime
            .handle_command(CoreCommand::AskTextQuestion {
                question: question.to_string(),
                include_screenshot: false,
                image_base64: None,
            })
            .await
            .unwrap();
        let record = tokio::time::timeout(Duration::from_secs(50), async {
            loop {
                if let CoreEvent::QaCompleted(record) = events.recv().await.unwrap()
                    && record.question == question
                {
                    break record;
                }
            }
        })
        .await
        .expect("game guide did not return an answer");
        println!("{display_name} | {question} | {}", record.answer);
        assert!(record.failure.is_none(), "{}", record.answer);
        if game_id == "elden_ring" {
            assert!(record.answer.contains("卡利亚城寨"), "{}", record.answer);
        } else {
            assert!(
                record.answer.contains('木')
                    && (record.answer.contains("10") || record.answer.contains('十')),
                "{}",
                record.answer
            );
            assert!(record.news_references.iter().any(|source| {
                println!("{} | {}", source.title, source.url);
                let evidence = format!("{} {}", source.title, source.url).to_ascii_lowercase();
                evidence.contains("terraria") || evidence.contains("泰拉瑞亚")
            }));
        }
        runtime
            .handle_command(CoreCommand::InterruptSpeech)
            .await
            .unwrap();
    }
}

#[tokio::test]
#[ignore = "uses configured DeepSeek Search & Fetch and replays NPC voice transcriptions"]
async fn npc_replays_use_verified_pages_for_named_npcs() {
    let runtime = JarvisRuntime::new();
    {
        let mut status = runtime.state.write().await;
        status.game_status = GameAttachStatus::Attached {
            game_id: "elden_ring".to_string(),
            display_name: "艾尔登法环".to_string(),
            save_tier: String::new(),
        };
        status.audio_config.mode = ListeningMode::AutoJarvis;
        status.advanced_settings.save.live_search_whitelist_enabled = true;
        status.advanced_settings.api.tts_provider = "local-sapi".to_string();
    }
    let mut events = runtime.subscribe();
    for (question, expected) in [
        ("这不是下波丽莉吗？", "夏玻利利"),
        ("这个指头老太婆可以杀了吗？", "解指老妪"),
    ] {
        let generation = runtime.speech_generation.load(Ordering::SeqCst);
        runtime
            .execute_qa_pipeline(
                question.to_string(),
                true,
                None,
                Some(("转写回放".to_string(), 0, generation)),
                Instant::now(),
            )
            .await;
        let record = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let CoreEvent::QaCompleted(record) = events.recv().await.unwrap()
                    && record.question == question
                {
                    break record;
                }
            }
        })
        .await
        .expect("NPC lookup produced no response");
        runtime
            .handle_command(CoreCommand::InterruptSpeech)
            .await
            .unwrap();
        println!("{question} => {}", record.answer);
        for reference in &record.news_references {
            println!("{} | {}", reference.source, reference.url);
        }
        assert!(record.answer.contains(expected), "{}", record.answer);
        assert!(!record.news_references.is_empty(), "{}", record.answer);
        assert!(
            record
                .evidence_sources
                .iter()
                .any(|source| source.contains("DeepSeek Search & Fetch · 原文查证"))
        );
    }
}

#[tokio::test]
#[ignore = "supply the recorded game telemetry and conversation for offline replay"]
async fn replays_recorded_leyndell_questions_through_the_voice_pipeline() {
    let frame_path = std::env::var_os("GAMEMATE_LEYNDELL_FRAME").unwrap();
    let turns_path = std::env::var_os("GAMEMATE_LEYNDELL_TURNS").unwrap();
    let raw = fs::read_to_string(frame_path).unwrap();
    let frame_time = serde_json::from_str::<serde_json::Value>(&raw).unwrap()["timestamp_ms"]
        .as_u64()
        .unwrap();
    let frame = crate::telemetry::parse_telemetry_json(&raw, frame_time).unwrap();
    assert_eq!(
        frame.leyndell_phase(),
        Some(crate::telemetry::LeyndellPhase::RoyalCapital)
    );
    assert!(frame.world_milestones.as_ref().unwrap().morgott_defeated);
    let turns: Vec<serde_json::Value> =
        serde_json::from_str(&fs::read_to_string(turns_path).unwrap()).unwrap();
    let runtime = JarvisRuntime::new();
    {
        let mut status = runtime.state.write().await;
        status.game_status = GameAttachStatus::Attached {
            game_id: "elden_ring".to_string(),
            display_name: "《艾尔登法环》".to_string(),
            save_tier: String::new(),
        };
        status.audio_config.mode = ListeningMode::AutoJarvis;
        status.advanced_settings.api.tts_provider = "local-sapi".to_string();
    }
    for (prefix, expected) in [
        ("这里是哪里", &["王城罗德尔", "还没有变成灰烬王城"][..]),
        ("我没烧", &["王城罗德尔", "还没有变成灰烬王城"]),
        ("这是谁的尸体", &["艾尔登宝座", "蒙葛特"]),
        ("这里说拒绝", &["梅琳娜", "完整的洛德符节"]),
        (
            "那我怎么去雪原烧树",
            &["背包里有洛德符节了吗", "洛德大升降机", "巨人山顶"],
        ),
        ("那那个升降机", &["王城东侧", "禁域", "洛德大升降机"]),
    ] {
        let question = turns
            .iter()
            .filter_map(|turn| turn["question"].as_str())
            .find(|question| question.starts_with(prefix))
            .unwrap();
        let mut live = frame.clone();
        live.timestamp_ms = now_epoch_ms();
        runtime.state.write().await.live_telemetry = Some(live);
        let generation = runtime.speech_generation.load(Ordering::SeqCst);
        runtime
            .execute_qa_pipeline(
                question.to_string(),
                true,
                None,
                Some(("实机转写回放".to_string(), 0, generation)),
                Instant::now(),
            )
            .await;
        let state = runtime.state.read().await;
        let record = state
            .recent_qa
            .first()
            .expect("voice replay produced no answer");
        assert_eq!(&record.question, question);
        assert!(
            record.failure.is_none() && expected.iter().all(|word| record.answer.contains(word)),
            "{}",
            record.answer
        );
        assert!(
            record
                .evidence_sources
                .iter()
                .any(|source| source == "法环 · 实况判断")
        );
        println!("{question} => {}", record.answer);
        drop(state);
        runtime
            .handle_command(CoreCommand::InterruptSpeech)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn runtime_handles_session_and_interrupt() {
    let runtime = JarvisRuntime::new();
    assert!(runtime.rag_index.read().await.entry_count() >= 13);

    let started = match runtime.handle_command(CoreCommand::StartSession).await {
        Ok(status) => {
            assert!(status.running);
            assert_eq!(status.voice_phase, VoicePhase::Listening);
            true
        }
        Err(code) => {
            assert_eq!(code, "mic_unavailable");
            let status = runtime.state.read().await;
            assert!(!status.running);
            assert_eq!(status.voice_phase, VoicePhase::Idle);
            false
        }
    };

    let s2 = runtime
        .handle_command(CoreCommand::InterruptSpeech)
        .await
        .unwrap();
    assert_eq!(s2.running, started);

    let s3 = runtime
        .handle_command(CoreCommand::StopSession)
        .await
        .unwrap();
    assert!(!s3.running);
    assert_eq!(s3.voice_phase, VoicePhase::Idle);
}

#[tokio::test]
async fn rejects_failed_key_write_without_committing_settings() {
    let runtime = JarvisRuntime::new();
    let mut settings = runtime.state.read().await.advanced_settings.clone();
    let previous_model = settings.api.vision_model.clone();
    settings.api.vision_model = "uncommitted-model".to_string();

    let result = runtime
        .handle_command(CoreCommand::UpdateAdvancedSettings {
            settings,
            new_api_key: Some("***".to_string()),
            new_deepseek_api_key: None,
            new_tts_api_key: None,
            new_asr_api_key: None,
            bailian_voice_map_json: None,
        })
        .await;
    assert_eq!(result.unwrap_err(), "model_key_write_failed");
    assert_eq!(
        runtime
            .state
            .read()
            .await
            .advanced_settings
            .api
            .vision_model,
        previous_model
    );
}

#[tokio::test]
async fn playback_timing_survives_either_order_of_audio_and_text() {
    let runtime = JarvisRuntime::new();
    let start = Instant::now();
    let record_for = |timing: &ReplyTiming| QaEvidenceRecord {
        id: timing.id.clone(),
        timestamp_ms: 0,
        question: "试麦".to_string(),
        answer: "听得到。".to_string(),
        screenshot_thumb_path: None,
        evidence_sources: Vec::new(),
        first_token_ms: 0,
        refused: false,
        failure: None,
        news_references: Vec::new(),
        persona_tone: None,
        latency: None,
    };
    let mut events = runtime.subscribe();

    let early_audio = ReplyTiming::new(start, Some(220));
    runtime
        .record_qa_playback(&early_audio, start + Duration::from_millis(780), false)
        .await;
    runtime
        .push_timed_qa_record(record_for(&early_audio), &early_audio)
        .await;
    let CoreEvent::QaCompleted(record) = events.try_recv().unwrap() else {
        panic!("audio before text should be reported with the completed answer");
    };
    let latency = record.latency.unwrap();
    assert_eq!(latency.asr_ms, Some(220));
    assert_eq!(latency.playback_start_ms, Some(780));

    let late_audio = ReplyTiming::new(start, Some(350));
    runtime
        .push_timed_qa_record(record_for(&late_audio), &late_audio)
        .await;
    assert!(matches!(
        events.try_recv().unwrap(),
        CoreEvent::QaCompleted(_)
    ));
    runtime
        .record_qa_playback(&late_audio, start + Duration::from_millis(980), true)
        .await;
    runtime
        .record_qa_playback(&late_audio, start + Duration::from_millis(1800), false)
        .await;
    assert!(
        matches!(events.try_recv().unwrap(), CoreEvent::QaPlaybackStarted {
        id, playback_start_ms: 980, fish_streaming: true,
    } if id == late_audio.id)
    );
    assert!(events.try_recv().is_err());
    assert_eq!(
        runtime.state.read().await.recent_qa[0]
            .latency
            .as_ref()
            .unwrap()
            .playback_start_ms,
        Some(980)
    );
}

#[tokio::test]
async fn switches_the_whole_conversation_and_rejects_in_flight_turns() {
    let runtime = JarvisRuntime::new();
    let thanos = ConversationScope::new(&PersonaTone::ThanosBro, &GameAttachStatus::NoGame);
    let deepseek = ConversationScope::new(&PersonaTone::TsundereTease, &GameAttachStatus::NoGame);
    let timing = ReplyTiming::new(Instant::now(), None);
    let record = |id: &str, tone: PersonaTone| QaEvidenceRecord {
        id: id.to_string(),
        timestamp_ms: 0,
        question: "给我讲个笑话".to_string(),
        answer: "有只羊去剪头发了。".to_string(),
        screenshot_thumb_path: None,
        evidence_sources: Vec::new(),
        first_token_ms: 0,
        refused: false,
        failure: None,
        news_references: Vec::new(),
        persona_tone: Some(tone),
        latency: None,
    };

    runtime.state.write().await.persona_config.tone = PersonaTone::ThanosBro;
    assert!(
        runtime
            .finish_conversation_turn(
                thanos.clone(),
                0,
                record("thanos", PersonaTone::ThanosBro),
                &timing,
            )
            .await
    );
    assert!(
        runtime
            .finish_conversation_turn(
                deepseek.clone(),
                0,
                record("deepseek", PersonaTone::TsundereTease),
                &timing,
            )
            .await
    );
    assert_eq!(runtime.state.read().await.conversation_turns, 1);
    runtime
        .push_qa_record(record("transient", PersonaTone::ThanosBro))
        .await;

    let mut events = runtime.subscribe();
    let cleared = runtime
        .handle_command(CoreCommand::ClearConversation)
        .await
        .unwrap();
    assert_eq!(cleared.conversation_turns, 0);
    assert!(cleared.recent_qa.is_empty());
    assert_eq!(cleared.conversation_archives.len(), 1);
    assert!(
        matches!(events.try_recv().unwrap(), CoreEvent::ConversationChanged {
        conversation_revision: 1, conversation_turns: 0, recent_qa, ..
    } if recent_qa.is_empty())
    );
    assert!(
        !runtime
            .finish_conversation_turn(
                thanos.clone(),
                0,
                record("late", PersonaTone::ThanosBro),
                &timing,
            )
            .await
    );
    {
        let memory = runtime.conversation.lock().await;
        assert!(memory.history(&thanos).is_empty());
        assert!(memory.history(&deepseek).is_empty());
    }
    let reopened = runtime
        .handle_command(CoreCommand::OpenConversationArchive(
            cleared.conversation_archives[0].id,
        ))
        .await
        .unwrap();
    assert_eq!(reopened.conversation_revision, 2);
    assert_eq!(reopened.conversation_turns, 1);
    assert_eq!(reopened.recent_qa.len(), 2);
    assert!(reopened.conversation_archives.is_empty());
    assert_eq!(
        runtime.conversation.lock().await.history(&deepseek).len(),
        1
    );
}

#[test]
fn detects_location_questions() {
    assert!(is_location_question("那我现在这里是哪里呢？"));
    assert!(is_location_question("我这是哪"));
    assert!(is_location_question("我现在在哪个地图"));
    assert!(is_location_question("这是哪个区域"));
    assert!(is_location_question("这地方叫什么名字"));
    assert!(!is_location_question("这招红光怎么破"));
    assert!(!is_location_question("这瓶药水能给涅斐丽喝吗"));
    assert!(!is_location_question("这地方的怪好恶心"));
    assert!(!is_location_question("这地儿能跳下去吗"));
    // 玩家已经亲口说出地名时走百科别名命中，不依赖位置线索。
    assert!(!is_location_question("这里是古一遗迹断崖吗"));
}

#[test]
fn followup_rag_query_gating_avoids_stale_topic_bleed() {
    assert!(is_followup_rag_query("展开说说"));
    assert!(is_followup_rag_query("再来两个"));
    assert!(is_followup_rag_query("怎么拿"));
    assert!(!is_followup_rag_query("我靠，这怎么跳龙啊？"));
    assert!(!is_followup_rag_query("这条龙怎么打他？"));
    assert!(!is_followup_rag_query("他已经跑掉了。"));
    assert!(!is_followup_rag_query("我这是哪"));
}

#[test]
fn detects_exploration_questions() {
    assert!(is_exploration_question("大飞鱼前面有什么吗？"));
    assert!(is_exploration_question("附近有隐藏boss吗"));
    assert!(is_exploration_question("周围有赐福吗"));
    assert!(!is_exploration_question("这招红光怎么破"));
}

#[test]
fn explicit_game_detection_and_screenshot_gating_work() {
    assert_eq!(
        detect_explicit_game_id_from_query("黑神话第四回盘丝岭怎么走"),
        None
    );
    assert_eq!(
        detect_explicit_game_id_from_query("老头环这瓶药水能喝吗"),
        Some("elden_ring")
    );
    assert_eq!(detect_explicit_game_id_from_query("多用会变快吗？"), None);

    let attached = GameAttachStatus::Attached {
        game_id: "elden_ring".to_string(),
        display_name: "艾尔登法环".to_string(),
        save_tier: "T0".to_string(),
    };
    let pvp = GameAttachStatus::PausedForPvp {
        process_name: "cs2.exe".to_string(),
    };

    assert!(!should_attach_screenshot(
        "多用会变快吗？",
        &GameAttachStatus::NoGame,
        true
    ));
    assert!(!should_attach_screenshot(
        "帮我看看这句话写得怎么样",
        &GameAttachStatus::NoGame,
        true
    ));
    assert!(should_attach_screenshot(
        "帮我看看屏幕上这啥",
        &GameAttachStatus::NoGame,
        true
    ));
    assert!(!should_attach_screenshot("听得到我说话吗", &attached, true));
    for question in ["前面这个箱子是干嘛的？", "我怎么出去啊？", "这是什么boss啊？"] {
        assert!(elden_context::live_question(question, &[]) || asks_about_game_context(question));
        assert!(should_attach_screenshot(question, &attached, true));
        assert!(!should_attach_screenshot(question, &attached, false));
        assert!(!should_attach_screenshot(question, &pvp, true));
        assert!(!should_attach_screenshot(question, &GameAttachStatus::NoGame, true));
    }
    assert!(should_attach_screenshot(
        "这只怪红光怎么躲",
        &attached,
        true
    ));
    assert!(!should_attach_screenshot("看一下画面", &pvp, true));

    assert!(!should_inject_save_context(
        "你猜我现在在干嘛",
        &GameAttachStatus::NoGame
    ));
    assert!(should_inject_save_context(
        "我老头环存档现在几级了？",
        &GameAttachStatus::NoGame
    ));
    assert!(should_inject_save_context("随便问句啥", &attached));
}

#[test]
fn service_errors_keep_actionable_reasons() {
    for (status, expected) in [
        (401, QaFailure::Authentication),
        (402, QaFailure::Balance),
        (403, QaFailure::ServiceAccess),
        (429, QaFailure::RateLimited),
        (503, QaFailure::ServiceUnavailable),
    ] {
        let (failure, message) = model_request_failure(QaRequestError::Http(status));
        assert_eq!(failure, expected);
        assert!(message.contains(&format!("HTTP {status}")));
    }
    assert_eq!(
        model_request_failure(QaRequestError::EmptyReply).0,
        QaFailure::EmptyReply
    );
    assert_eq!(
        model_request_failure(QaRequestError::Transport).0,
        QaFailure::Connection
    );
}

#[test]
fn idle_chat_looks_up_only_explicit_guide_requests() {
    for question in [
        "我今天有点累",
        "我喜欢法环",
        "我昨晚看了法环攻略",
        "知道了",
        "你喜欢法环吗？",
    ] {
        assert!(!is_idle_guide_request(question), "{question}");
    }
    assert!(is_idle_guide_request("法环老寒腿怎么拿？"));
    assert!(is_idle_guide_request("狗步在哪里？"));
    assert!(!should_inject_save_context(
        "影视剧里的角色好可爱",
        &GameAttachStatus::NoGame
    ));
}

#[tokio::test]
async fn stale_suggestion_cannot_write_and_current_dismissal_preserves_preferences() {
    let runtime = JarvisRuntime::new();
    runtime.state.write().await.memory_suggestion = Some(MemorySuggestion {
        id: "new".into(), text: "以后叫我大肥鱼".into(),
    });
    assert_eq!(runtime.resolve_memory_suggestion("old", true).await, Err("memory_suggestion_unavailable"));
    runtime.resolve_memory_suggestion("new", false).await.unwrap();
    assert!(runtime.state.read().await.memory_suggestion.is_none());
}

#[test]
fn resolve_and_validate_mod_launcher_path() {
    assert_eq!(
        resolve_mod_launcher_path(""),
        std::path::PathBuf::from(DEFAULT_ELDEN_RING_MOD_LAUNCHER)
    );
    assert_eq!(
        resolve_mod_launcher_path("   "),
        std::path::PathBuf::from(DEFAULT_ELDEN_RING_MOD_LAUNCHER)
    );
    assert_eq!(
        resolve_mod_launcher_path(r"  E:\Games\ModEngine\launchmod_eldenring.bat  "),
        std::path::PathBuf::from(r"E:\Games\ModEngine\launchmod_eldenring.bat")
    );

    let err = spawn_mod_launcher(std::path::Path::new(
        r"D:\__nonexistent_modengine__\launchmod_eldenring.bat",
    ))
    .expect_err("nonexistent launcher should return clean error");
    assert!(err.contains("未找到启动脚本"));
}

#[test]
fn refuses_offline_launch_when_only_the_mod_engine_is_installed() {
    let folder = std::env::temp_dir().join(format!(
        "gamemate-mod-check-{}-{}",
        std::process::id(),
        now_epoch_ms()
    ));
    fs::create_dir(&folder).unwrap();
    let script = folder.join("launchmod_eldenring.bat");
    let engine = folder.join("modengine2_launcher.exe");
    let config = folder.join("config_eldenring.toml");
    for file in [&script, &engine, &config] {
        fs::write(file, []).unwrap();
    }
    assert!(mod_engine_files_present(&script));
    assert!(
        spawn_mod_launcher(&script)
            .unwrap_err()
            .contains("缺少法环离线伴随 Mod")
    );
    for file in [&script, &engine, &config] {
        fs::remove_file(file).unwrap();
    }
    fs::remove_dir(folder).unwrap();
}

#[test]
fn telemetry_region_change_clears_only_across_distinct_regions() {
    let make_tel = |region: Option<&str>| crate::telemetry::LiveTelemetrySnapshot {
        game_id: "elden_ring".to_string(),
        source: "test".to_string(),
        timestamp_ms: 1,
        map_id_str: None,
        region_name: region.map(str::to_string),
        block_pos: None,
        world_pos: None,
        yaw: None,
        hp: None,
        max_hp: None,
        fp: None,
        max_fp: None,
        runes: None,
        rune_memory: None,
        in_combat: false,
        last_grace_name: None,
        active_boss_name: None,
        active_boss_hp_ratio: None,
        nearby_threats: Vec::new(),
        nearby_graces: Vec::new(),
        nearby_landmarks: Vec::new(),
        world_milestones: None,
        new_equipment: Vec::new(),
        summary_line: String::new(),
    };

    let a = Some(make_tel(Some("亚坛高原 · 王城外围正门台阶（双大树守卫）")));
    let a2 = Some(make_tel(Some("亚坛高原 · 王城外围正门台阶（双大树守卫）")));
    let b = Some(make_tel(Some(
        "王城外围深处 · 王城城墙前方（龙装大树守卫方向）",
    )));
    let none_region = Some(make_tel(None));

    assert!(telemetry_region_changed(&a, &b));
    assert!(!telemetry_region_changed(&a, &a2));
    assert!(!telemetry_region_changed(&None, &a));
    assert!(!telemetry_region_changed(&a, &None));
    assert!(!telemetry_region_changed(&a, &none_region));
}

#[test]
fn detects_spatial_turns_before_persisting() {
    assert!(is_spatial_or_local_turn(
        "附近有没有赐福？",
        "冲过双大树守卫正门。"
    ));
    assert!(is_spatial_or_local_turn(
        "这门怎么进去啊？",
        "往北侧台阶走。"
    ));
    assert!(!is_spatial_or_local_turn(
        "我双持太刀带什么护符好？",
        "可以搭配腐败翼剑徽章。"
    ));
}

#[tokio::test]
async fn reports_environment_health_with_embedded_dbs() {
    let runtime = JarvisRuntime::new();
    let snap = runtime
        .handle_command(CoreCommand::GetSnapshotStatus)
        .await
        .unwrap();
    assert!(snap.env_health.boss_db_count >= 130);
    assert_eq!(snap.env_health.quest_db_count, 31);
}

#[tokio::test]
async fn cloud_only_snapshot_reports_local_recognition_disabled() {
    let runtime = JarvisRuntime::new();
    {
        let mut state = runtime.state.write().await;
        state.advanced_settings.api.asr_mode = AsrRuntimeMode::CloudOnly;
        state.local_asr = LocalAsrStatus::default();
    }
    let snapshot = runtime
        .handle_command(CoreCommand::GetSnapshotStatus)
        .await
        .unwrap();
    assert!(matches!(snapshot.local_asr.state, LocalAsrState::Disabled));
    assert!(snapshot.local_asr.worker_path.is_none());
    assert!(snapshot.local_asr.model_path.is_none());
}

#[test]
fn detects_telemetry_death_and_bloodstain_rune_recovery() {
    assert!(detect_telemetry_death(Some(1200), Some(0), Some(1581)));
    assert!(!detect_telemetry_death(Some(0), Some(0), Some(1581)));
    assert!(!detect_telemetry_death(None, Some(0), Some(1581)));
    assert!(!detect_telemetry_death(Some(500), Some(0), Some(0)));

    // Normal mob kill increases rune_count and rune_memory equally -> no recovery
    assert_eq!(
        detect_rune_recovery(Some((1000, 50000)), Some((1500, 50500))),
        None
    );
    // Bloodstain recovery increases rune_count with unchanged rune_memory
    assert_eq!(
        detect_rune_recovery(Some((0, 50500)), Some((12000, 50500))),
        Some(12000)
    );
    // Recovery + simultaneous kill yields recovered portion
    assert_eq!(
        detect_rune_recovery(Some((100, 50500)), Some((12400, 50800))),
        Some(12000)
    );
    // Buying/leveling decreases rune_count -> None
    assert_eq!(
        detect_rune_recovery(Some((12000, 50500)), Some((2000, 50500))),
        None
    );
}

#[test]
fn detects_grace_discovery_and_low_hp_edges() {
    let mut prev_graces = HashMap::new();
    prev_graces.insert(630014, false);
    prev_graces.insert(630011, true);
    let now_graces = vec![
        crate::telemetry::NearbyGraceInfo {
            text_id: 630014,
            name: "王城城墙前方".to_string(),
            distance_m: 3.0,
            bearing: "正前方".to_string(),
            vertical_hint: None,
            discovered: true,
        },
        crate::telemetry::NearbyGraceInfo {
            text_id: 630011,
            name: "城外幻影树".to_string(),
            distance_m: 50.0,
            bearing: "左后方".to_string(),
            vertical_hint: None,
            discovered: true,
        },
    ];
    assert_eq!(
        detect_newly_discovered_grace(&prev_graces, &now_graces),
        Some("王城城墙前方".to_string())
    );

    assert!(detect_low_hp_edge(Some(800), Some(300), Some(1500)));
    assert!(!detect_low_hp_edge(Some(300), Some(200), Some(1500)));
    assert!(!detect_low_hp_edge(Some(300), Some(0), Some(1500)));
}

#[test]
fn retry_and_short_reference_routing_forbid_stale_skip_and_upgrade_on_frame_change() {
    let mut watch = wuthering::watch::WatchState::default();
    let prev_thumb = GrayThumb(vec![20; 160 * 90]);
    watch.last_capture_thumb = Some(prev_thumb.clone());
    watch.record_attempt(Review::Panel, false, 10_000);

    let base = |q: &str| {
        let (vis, lookup) = wuthering_waves_question(q, Some("wuthering_waves"), "鸣潮", false);
        let review = if vis {
            wuthering::review_intent(q, true)
        } else {
            None
        };
        WuwaRouteDecision {
            wuthering_visual: vis,
            wuthering_lookup: lookup,
            build_review: review,
            verified_unchanged: false,
            forced_retry: false,
            frame_changed_upgrade: false,
        }
    };

    // 1) 失败 60s 内短追问与显式重读口令：禁止 verified_unchanged，且保留 Review::Panel
    for q in [
        "你再看一眼。",
        "再你再读一遍呢。",
        "现在呢。",
        "这个",
        "这页",
        "整体数值",
        "数值",
    ] {
        let out = refine_wuwa_review_route(
            q,
            true,
            true,
            false,
            false,
            &watch,
            20_000,
            Some(&prev_thumb),
            Some(&prev_thumb),
            base(q),
        );
        assert!(out.forced_retry, "{q}");
        assert!(!out.verified_unchanged, "{q}");
        assert!(out.wuthering_visual, "{q}");
        assert_eq!(out.build_review, Some(Review::Panel), "{q}");
    }

    // 2) 超过 60s 失败窗口后，「现在呢 / 这个 / 这页 / 看看」在画面明显变化时升级为按需识图
    let changed_thumb = GrayThumb(vec![180; 160 * 90]);
    for q in ["现在呢", "这个", "这页", "看看"] {
        let out = refine_wuwa_review_route(
            q,
            true,
            true,
            false,
            false,
            &watch,
            75_000,
            None,
            Some(&changed_thumb),
            base(q),
        );
        assert!(!out.forced_retry, "{q}");
        assert!(out.frame_changed_upgrade, "{q}");
        assert!(out.wuthering_visual, "{q}");

        let unchanged = refine_wuwa_review_route(
            q,
            true,
            true,
            false,
            false,
            &watch,
            75_000,
            None,
            Some(&prev_thumb),
            base(q),
        );
        assert!(!unchanged.frame_changed_upgrade, "{q}");
    }

    // 3) has_build=true 时弱复读「看看」仅在 detail_changed & frame_changed 均未变时才判 unchanged
    watch.record_attempt(Review::Echo, true, 76_000);
    let mut center_modal = prev_thumb.clone();
    for y in 15..75 {
        for x in 30..85 {
            center_modal.0[y * 160 + x] = 200;
        }
    }
    let modal_open = refine_wuwa_review_route(
        "看看",
        true,
        true,
        false,
        true,
        &watch,
        77_000,
        Some(&center_modal),
        Some(&center_modal),
        base("看看"),
    );
    assert!(!modal_open.verified_unchanged);
    assert!(modal_open.wuthering_visual);

    let same_screen = refine_wuwa_review_route(
        "看看",
        true,
        true,
        false,
        true,
        &watch,
        77_000,
        Some(&prev_thumb),
        Some(&prev_thumb),
        base("看看"),
    );
    assert!(same_screen.verified_unchanged);
}

#[tokio::test]
async fn frame_buffer_and_retry_memory_clear_on_stop_clear_and_pvp() {
    let runtime = JarvisRuntime::new();
    let target = (42, false);
    {
        let mut guard = runtime.frame_buffer.lock().unwrap();
        guard.ingest_keyframe(BufferedKeyframe {
            captured_at_ms: now_epoch_ms(),
            target,
            thumb: GrayThumb(vec![50; 160 * 90]),
            png: Arc::from([1u8, 2, 3]),
            width: 1280,
            height: 720,
            hdr: false,
        });
        assert!(
            guard
                .fresh_keyframe(target, now_epoch_ms(), 15_000)
                .is_some()
        );
    }
    runtime
        .wuwa_watch
        .lock()
        .await
        .record_attempt(Review::Panel, false, now_epoch_ms());

    let kf = runtime
        .frame_buffer
        .lock()
        .unwrap()
        .fresh_keyframe(target, now_epoch_ms(), 15_000)
        .unwrap();
    let qcap = capture_from_keyframe(kf);
    assert!(qcap.path_str.is_none());
    assert_eq!(qcap.backend, "内存关键帧缓存");

    // PausedForPvp 不返回采帧目标
    {
        let mut status = runtime.state.write().await;
        status.game_status = GameAttachStatus::PausedForPvp {
            process_name: "cs2.exe".into(),
        };
    }
    let status_pvp = runtime.state.read().await.clone();
    assert!(
        runtime
            .active_game_capture_target(&status_pvp)
            .await
            .is_none()
    );

    // StopSession 立即清空环形缓存和重读失败记忆
    runtime
        .handle_command(CoreCommand::StopSession)
        .await
        .unwrap();
    assert!(
        runtime
            .frame_buffer
            .lock()
            .unwrap()
            .fresh_keyframe(target, now_epoch_ms(), 15_000)
            .is_none()
    );
    assert!(runtime.wuwa_watch.lock().await.last_attempt.is_none());

    // ClearConversation 立即清空环形缓存和重读失败记忆
    {
        let mut guard = runtime.frame_buffer.lock().unwrap();
        guard.ingest_keyframe(BufferedKeyframe {
            captured_at_ms: now_epoch_ms(),
            target,
            thumb: GrayThumb(vec![60; 160 * 90]),
            png: Arc::from([4u8, 5, 6]),
            width: 1280,
            height: 720,
            hdr: false,
        });
    }
    runtime
        .wuwa_watch
        .lock()
        .await
        .record_attempt(Review::Overview, false, now_epoch_ms());
    runtime
        .handle_command(CoreCommand::ClearConversation)
        .await
        .unwrap();
    assert!(
        runtime
            .frame_buffer
            .lock()
            .unwrap()
            .fresh_keyframe(target, now_epoch_ms(), 15_000)
            .is_none()
    );
    assert!(runtime.wuwa_watch.lock().await.last_attempt.is_none());
}

#[test]
fn fish_pcm_dialogue_keeps_first_packet_stop() {
    let policy = pcm_playback_policy(" FiSh-TtS ", false, true, false);
    assert!(policy.uses_pcm);
    assert!(!policy.skip_stop_all_for_bgm);
}

#[test]
fn bailian_streams_dynamic_audio_but_keeps_existing_file_cache_path() {
    let live = pcm_playback_policy("bailian-tts", false, true, false);
    assert!(live.uses_pcm);
    assert!(!live.skip_stop_all_for_bgm);
    let narration = pcm_playback_policy("bailian-tts", false, true, true);
    assert!(narration.uses_pcm && narration.skip_stop_all_for_bgm);
    assert!(!pcm_playback_policy("bailian-tts", true, true, false).uses_pcm);
    assert!(!pcm_playback_policy("bailian-tts", false, false, false).uses_pcm);
}

#[test]
fn bailian_fault_replays_the_whole_reply_only_before_any_output_and_never_on_cancel() {
    assert!(super::speech::bailian_needs_whole_reply_fallback(false, false));
    assert!(!super::speech::bailian_needs_whole_reply_fallback(true, false));
    assert!(!super::speech::bailian_needs_whole_reply_fallback(false, true));
    assert!(!super::speech::bailian_needs_whole_reply_fallback(true, true));
}

#[cfg(windows)]
#[tokio::test]
async fn bailian_text_queue_is_bounded_and_retains_all_text_for_preplay_fallback() {
    let (source, sentences) = tokio::sync::mpsc::unbounded_channel();
    source.send("第二句保留原来的句读。".into()).unwrap();
    source.send("第三句也不会丢失。".into()).unwrap();
    drop(source);
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let forwarding = tokio::spawn(super::speech::forward_bailian_text(
        "第一句。".into(), sentences, tx, Arc::new(|| false)));
    tokio::task::yield_now().await;
    assert_eq!(rx.len(), 1);
    assert!(!forwarding.is_finished(), "backpressure must stop forwarding into a full queue");
    // A failed connection closes the transport input; the forwarder must still
    // gather the complete reply once for the existing offline fallback.
    assert_eq!(rx.recv().await.unwrap(), "第一句。");
    drop(rx);
    assert_eq!(forwarding.await.unwrap().unwrap(),
        "第一句。第二句保留原来的句读。第三句也不会丢失。");
}

#[cfg(windows)]
#[tokio::test]
async fn bailian_cancel_releases_full_text_backpressure_without_waiting_for_llm_eof() {
    let (source, sentences) = tokio::sync::mpsc::unbounded_channel();
    source.send("第二句。".into()).unwrap();
    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = Arc::clone(&stop);
    let forwarding = tokio::spawn(super::speech::forward_bailian_text(
        "第一句。".into(), sentences, tx, Arc::new(move || cancel.load(Ordering::SeqCst))));
    tokio::task::yield_now().await;
    stop.store(true, Ordering::SeqCst);
    assert!(tokio::time::timeout(Duration::from_millis(200), forwarding).await.unwrap().unwrap().is_none());
    assert!(source.send("取消后内容。".into()).is_err());
}

#[test]
fn fish_pcm_story_preserves_the_bgm_lane() {
    let policy = pcm_playback_policy("fish-tts", false, true, true);
    assert!(policy.uses_pcm);
    assert!(policy.skip_stop_all_for_bgm);
}

#[test]
fn other_providers_keep_file_playback_with_bgm() {
    for provider in ["edge-tts", "minimax-tts", "sapi"] {
        assert!(!pcm_playback_policy(provider, false, true, true).uses_pcm);
    }
}

#[test]
fn persistent_cache_and_non_windows_keep_file_playback() {
    for has_bgm in [false, true] {
        assert!(!pcm_playback_policy("fish-tts", true, true, has_bgm).uses_pcm);
        assert!(!pcm_playback_policy("fish-tts", false, false, has_bgm).uses_pcm);
    }
}

#[tokio::test]
async fn city_patch_preserves_voice_state_and_skips_unchanged_writes() {
    let rt = JarvisRuntime::new_synthetic();
    rt.state.write().await.prewarm_total_count = 1234;
    let updated = rt.handle_command(CoreCommand::UpdateWeatherCity(" 上海 ".into())).await.unwrap();
    assert_eq!(updated.advanced_settings.desktop_plugins.weather_city, "上海");
    assert_eq!(updated.prewarm_total_count, 1234);
    let dir = crate::secrets::app_config_dir().unwrap();
    std::fs::remove_file(dir.join("config.json")).unwrap();
    rt.handle_command(CoreCommand::UpdateWeatherCity("上海".into())).await.unwrap();
    assert!(!dir.join("config.json").exists());
    assert!(rt.handle_command(CoreCommand::UpdateWeatherCity("bad/city".into())).await.is_err());
}

#[tokio::test]
async fn voice_summary_uses_the_persona_override_for_playback() {
    let rt = JarvisRuntime::new_synthetic();
    let mut status = rt.state.read().await.clone();
    let tone = status.persona_config.tone.as_id().to_owned();
    status.advanced_settings.api.tts_provider = "local-sapi".into();
    refresh_voice_label(&mut status);
    assert!(status.effective_voice.as_ref().unwrap().contains("SAPI"));
    status.advanced_settings.api.character_voice_providers.insert(tone.clone(), crate::protocol::CompanionVoiceProvider::Fish);
    status.advanced_settings.api.character_voice_overrides.insert(tone.clone(), "fixture-voice".into());
    refresh_voice_label(&mut status);
    assert_eq!(status.effective_voice.as_deref(), Some("Fish Audio(fixture-voice)"));
    // Opaque Bailian cloned IDs and 32-hex Fish IDs must never leak onto UI companion cards.
    status.advanced_settings.api.character_voice_overrides.insert(
        tone.clone(),
        "7f92f8afb8ec43bf81429cc1c9199cb1".into(),
    );
    refresh_voice_label(&mut status);
    assert_eq!(status.effective_voice.as_deref(), Some("Fish Audio · 专属声线"));
    status.advanced_settings.api.character_voice_providers.insert(
        tone.clone(),
        crate::protocol::CompanionVoiceProvider::Bailian,
    );
    status.advanced_settings.api.bailian_voice_ids.insert(
        tone,
        "cosyvoice-v3.5-plus-gm75e02acf-39dbe8af8ea1485eb2c3468abc4c2fae".into(),
    );
    refresh_voice_label(&mut status);
    assert_eq!(status.effective_voice.as_deref(), Some("百炼 · CosyVoice Plus"));
}

#[test]
fn weapon_evaluation_scene_allows_public_lookup_and_prompt_guides_community_verdict() {
    assert!(qa::asks_equipment_evaluation("这把武器问你他后期强不强？"));
    assert!(qa::asks_equipment_evaluation("这件装备值不值得练？"));
    assert!(!qa::asks_equipment_evaluation("我还剩多少血？"));

    // Looking at a weapon and asking late-game strength must NOT be treated as a private scene.
    assert!(!qa::is_private_scene_request(
        true,
        false,
        false,
        "这把武器问你他后期强不强？",
    ));
    assert!(!qa::is_private_scene_request(
        true,
        false,
        false,
        "我这把刀值不值得用？",
    ));
    // Private HUD/status questions remain blocked from public search.
    assert!(qa::is_private_scene_request(true, false, false, "我还剩多少血？"));

    // Local PBZ wiki stub must not short-circuit late-game weapon strength evaluation.
    assert!(pbz_wiki::answer("别离残钩后期强不强？", None).is_none());

    // Frame and FC prompts explicitly forbid leading with un-upgraded raw panel stats.
    let pbz_frame = companion::Adapter::PhantomBlade.frame_instruction();
    assert!(pbz_frame.contains("未强化面板数值"));
    assert!(pbz_frame.contains("web_search"));
    let hint = crate::brain::prompt::function_calling_hint(&[crate::tools::fc::ToolSpec {
        name: "web_search".into(),
        description: "search".into(),
        parameters: serde_json::json!({}),
        source: crate::tools::fc::ToolSource::Builtin,
        default_approval: crate::tools::ApprovalLevel::L0,
    }]);
    assert!(hint.contains("玩家社区评价"));
    assert!(hint.contains("未强化面板数值"));
}

#[test]
fn rig_web_search_stays_enabled_with_screenshot_unless_disabled_or_pvp() {
    let pbz = GameAttachStatus::Attached {
        game_id: "phantom_blade_zero".into(),
        display_name: "影之刃零".into(),
        save_tier: "T1".into(),
    };
    assert!(qa::rig_web_search_allowed(false, false, &pbz, false, true));

    let mut specs = Vec::new();
    rig::add_reads(
        &mut specs,
        qa::rig_web_search_allowed(false, false, &pbz, false, true),
        &pbz,
    );
    assert!(specs.iter().any(|s| s.name == "web_search"));

    // Respect disabled whitelist, explicit decline, private scene, and PvP safety
    assert!(!qa::rig_web_search_allowed(false, false, &pbz, false, false));
    assert!(!qa::rig_web_search_allowed(true, false, &pbz, true, true));
    assert!(!qa::rig_web_search_allowed(false, true, &pbz, true, true));
    let pvp = GameAttachStatus::PausedForPvp {
        process_name: "cs2.exe".into(),
    };
    assert!(!qa::rig_web_search_allowed(false, false, &pvp, true, true));
}
