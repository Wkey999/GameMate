use super::*;

impl JarvisRuntime {
    pub async fn spawn_background_tasks(&self) {
        self.spawn_background_tasks_with_announcer(true).await;
    }

    /// 启动核心后台任务；当宿主处于受管精简模式（如小黑盒 `--heybox-bridge`）时传入
    /// `enable_announcer = false`，跳过播报官命名管道、回环 Webhook 与仲裁消费循环，
    /// 其余游戏附着、语音、字幕、记忆与搭档主功能保持 100% 不变。
    pub async fn spawn_background_tasks_with_announcer(&self, enable_announcer: bool) {
        let mut started = self.watcher_started.lock().await;
        if *started {
            return;
        }
        *started = true;
        drop(started);
        self.spawn_modpack_refresh();
        self.spawn_pbz_companion();
        self.spawn_proactive();
        self.spawn_auto_dice();
        if enable_announcer {
            self.spawn_announcer();
        }

        {
            let mut hk_guard = self.hotkey_handle.lock().await;
            if hk_guard.is_none() {
                let flags = Arc::clone(&self.mic_flags);
                let rt = self.clone();
                let tokio_handle = tokio::runtime::Handle::current();
                match HotkeyMonitorHandle::start(
                    Arc::clone(&self.hotkey_state),
                    move |pressed| {
                        flags.ptt_held.store(pressed, Ordering::Relaxed);
                    },
                    move || {
                        let rt = rt.clone();
                        tokio_handle.spawn(async move {
                            rt.interrupt_from_hotkey().await;
                        });
                    },
                ) {
                    Ok(handle) => *hk_guard = Some(handle),
                    Err(err) => warn!("start global hotkey monitor failed: {err}"),
                }
            }
        }

        let runtime = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(250));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut last_sample_at_ms = 0u64;
            loop {
                tick.tick().await;
                runtime.tick_frame_sampler(&mut last_sample_at_ms).await;
                runtime.tick_music_lyrics().await;
                if !runtime.autonext_in_flight.swap(true, Ordering::AcqRel) {
                    let rt = runtime.clone();
                    tokio::spawn(async move {
                        rt.tick_music_autonext().await;
                        rt.autonext_in_flight.store(false, Ordering::Release);
                    });
                }
            }
        });

        let runtime = self.clone();
        tokio::spawn(async move {
            let watcher = runtime.game_watcher.clone();
            let mut pending_launch: Option<(u32, String, Instant)> = None;
            let mut attempts = reminders::BossAttempts::default();
            let mut resume_cooldown:HashMap<String,Instant>=HashMap::new();
            let mut mc_health=crate::minecraft::HealthEdge::default();
            loop {
                let (pvp_enabled, save_cfg, current_game_id) = {
                    let guard = runtime.state.read().await;
                    let gid = match &guard.game_status {
                        GameAttachStatus::Attached { game_id, .. } => Some(game_id.clone()),
                        _ => None,
                    };
                    (
                        guard.advanced_settings.save.pvp_auto_sleep_enabled,
                        guard.advanced_settings.save.clone(),
                        gid,
                    )
                };

                let scan = Arc::clone(&watcher);
                let snap = tokio::task::spawn_blocking(move || scan.lock().ok()?.scan(pvp_enabled))
                    .await
                    .ok()
                    .flatten();
                let hdr_now = tokio::task::spawn_blocking(detect_display_hdr)
                    .await
                    .unwrap_or(false);

                let mut active_gid_for_save = current_game_id;
                let mut allow_save_probe = true;
                if let Some(proc_snap) = snap {
                    let pid_changed;
                    {
                        let mut pid = runtime.attached_pid.write().await;
                        pid_changed=*pid!=proc_snap.attached_pid;
                        if *pid != proc_snap.attached_pid { attempts = reminders::BossAttempts::default(); }
                        *pid = proc_snap.attached_pid;
                    }
                    active_gid_for_save = match &proc_snap.game_status {
                        GameAttachStatus::Attached { game_id, .. } => Some(game_id.clone()),
                        _ => None,
                    };
                    allow_save_probe =
                        !matches!(proc_snap.game_status, GameAttachStatus::PausedForPvp { .. });
                    if let (Some(pid), Some(name)) =
                        (proc_snap.attached_pid, proc_snap.confirmed_launch)
                    {
                        pending_launch = Some((pid, name, Instant::now()));
                    }

                    let mut guard = runtime.state.write().await;
                    let mc_session_changed = (pid_changed || guard.game_status != proc_snap.game_status)
                        && (active_gid_for_save.as_deref()==Some("minecraft_java") || matches!(&guard.game_status,GameAttachStatus::Attached{game_id,..} if game_id=="minecraft_java"));
                    if mc_session_changed {
                        guard.minecraft_cache=None;
                        guard.minecraft_pack=None;
                        runtime.clear_shader_topic();
                        runtime.mcp_interrupt_epoch.fetch_add(1,Ordering::SeqCst);
                        let _=runtime.events_tx.send(CoreEvent::MinecraftPackChanged(Default::default()));
                    }
                    let game_changed = guard.game_status != proc_snap.game_status || mc_session_changed;
                    let diag_changed = guard.hdr_tonemap_active != hdr_now
                        || guard.coop_voice_active != proc_snap.coop_voice_active;

                    let mut pvp_interrupt = None;
                    if game_changed || pid_changed {
                        guard.continuity = None;
                        runtime.stop_dice_voice();
                        runtime.reset_auto_dice(&mut guard);
                        if let Some(old) = guard.dice.take() {
                            let _ = runtime.events_tx.send(CoreEvent::DiceDismissed(old.at));
                        }
                        runtime.vault_epoch.fetch_add(1, Ordering::SeqCst);
                    }
                    if game_changed {
                        runtime.clear_companion_context();
                        guard.game_status = proc_snap.game_status.clone();
                        if !allow_save_probe {
                            pvp_interrupt = Some(runtime.enter_pvp_audio_protection());
                        }
                        if active_gid_for_save.as_deref() != Some("elden_ring") {
                            guard.live_telemetry = None;
                        }
                        runtime.clear_memory_suggestion(&mut guard);
                        let mut memory = runtime.conversation.lock().await;
                        memory.invalidate_live_context();
                        runtime.update_conversation_count(&mut guard, &memory);
                        if matches!(proc_snap.game_status, GameAttachStatus::Attached { .. }) {
                            guard.last_launcher_notice = None;
                        }
                        let _ = runtime
                            .events_tx
                            .send(CoreEvent::GameStateChanged(proc_snap.game_status));
                    }
                    if diag_changed {
                        guard.hdr_tonemap_active = hdr_now;
                        guard.coop_voice_active = proc_snap.coop_voice_active;
                        runtime.emit_diagnostics(&guard);
                    }
                    drop(guard);
                    if game_changed || pid_changed {
                        if let Some(id) = active_gid_for_save.clone() {
                            if let Ok(snapshot)=runtime.continuity_command(id.clone(),"load",None,None,None,None).await
                                && let Some(note)=snapshot.continuity
                                && !note.completed && !note.goal.is_empty()
                                && (0..=7*86_400_000).contains(&(chrono::Local::now().timestamp_millis()-note.updated_ms))
                                && resume_cooldown.get(&id).is_none_or(|t|t.elapsed()>=Duration::from_secs(1800)) {
                                let current=runtime.state.read().await;
                                if current.running && current.continuity.as_ref()==Some(&note)
                                    && runtime.game_event_allowed(&current,chrono::Local::now().naive_local()) {
                                    resume_cooldown.insert(id.clone(),Instant::now());
                                    let _=runtime.events_tx.send(CoreEvent::ContinuityNotice{game_id:id,text:format!("上回目标 · {}（记忆设置可更正或完成）",note.goal)});
                                }
                            }
                        }
                    }
                    if !allow_save_probe && let Some((_, cancel)) = runtime.mic_check.lock().await.as_ref() {
                        cancel.store(true, Ordering::Release);
                    }
                    if let Some(generation) = pvp_interrupt {
                        runtime.finish_speech_interrupt(generation).await;
                    }
                    if game_changed {
                        runtime.clear_frame_buffer();
                        *runtime.pbz.lock().await=pbz::Tracker::default();
                        runtime.clear_game_events();
                        {
                            let mut watch = runtime.wuwa_watch.lock().await;
                            watch.off();
                            watch.clear_attempt();
                        }
                        runtime.yield_proactive_speech_to_player().await;
                        *runtime.build_state.lock().await = wuthering::BuildState::default();
                        *runtime.last_save_mtime.lock().await = None;
                        *runtime.prev_telemetry_hp.lock().await = None;
                        *runtime.prev_telemetry_runes.lock().await = None;
                        runtime.prev_discovered_graces.lock().await.clear();
                        *runtime.last_activity_at.lock().await = Instant::now();
                        *runtime.pending_pickup.lock().await = None;
                        *runtime.last_pickup_event_ms.lock().await = now_epoch_ms();
                    }
                    if pending_launch.as_ref().is_some_and(|(pid, _, at)| {
                        Some(*pid) != proc_snap.attached_pid
                            || at.elapsed() > Duration::from_secs(25)
                    }) {
                        pending_launch = None;
                    }
                    if let Some((_, name, _)) = &pending_launch {
                        let status = runtime.state.read().await;
                        let can_speak = !runtime.qa_in_flight.load(Ordering::SeqCst)
                            && matches!(
                                status.voice_phase,
                                VoicePhase::Idle | VoicePhase::Listening
                            )
                            && !(status.coop_voice_active
                                && status.audio_config.auto_protect_coop_voice);
                        if can_speak {
                            let tone = status.persona_config.tone.clone();
                            let line = format!("{name}，启动！");
                            drop(status);
                            pending_launch = None;
                            runtime
                                .speak_telemetry_event_line(
                                    "game-launch",
                                    "[游戏启动]".to_string(),
                                    "游戏主窗口已就绪",
                                    line,
                                    tone,
                                )
                                .await;
                        }
                    }
                }

                // Check save mtime if attached (or auto-detect on idle startup once)
                let attached_to_elden_ring = active_gid_for_save.as_deref() == Some("elden_ring");
                if active_gid_for_save.as_deref()==Some("minecraft_java") {
                    let pid=*runtime.attached_pid.read().await;
                    let frame=tokio::task::spawn_blocking(move||pid.and_then(crate::minecraft::read)).await.ok().flatten();
                    if mc_health.update(frame.as_ref()) {
                        let guard=runtime.state.read().await;
                        let ready=guard.persona_config.proactive_radar_enabled && proactive_voice_ready(
                            &guard,&runtime.mic_flags,runtime.qa_in_flight.load(Ordering::Acquire));
                        let tone=guard.persona_config.tone.clone();
                        drop(guard);
                        if ready && allow_debounced(&runtime.last_low_hp_alert_at,45).await {
                            runtime.speak_telemetry_event_line("lowhp","（单人世界生命值偏低）".into(),
                                "我的世界 · 单人实况","生命值只剩四分之一或更低了，注意恢复。".into(),tone).await;
                        }
                    }
                } else {mc_health.update(None);}
                let probe_gid = active_gid_for_save.unwrap_or_else(|| "auto".to_string());
                let cfg_clone = save_cfg.clone();
                let mtime_res = tokio::task::spawn_blocking(move || {
                    if !allow_save_probe {
                        return None;
                    }
                    let check_gid = if probe_gid == "auto" {
                        if active_save_mtime("elden_ring", &cfg_clone).is_some() {
                            "elden_ring"
                        } else {
                            return None;
                        }
                    } else {
                        probe_gid.as_str()
                    };
                    active_save_mtime(check_gid, &cfg_clone)
                        .map(|(p, m)| (check_gid.to_string(), p, m))
                })
                .await
                .ok()
                .flatten();

                if let Some((gid, _, mtime)) = mtime_res {
                    let should_sync = {
                        let mut last = runtime.last_save_mtime.lock().await;
                        if last.as_ref() != Some(&mtime) {
                            *last = Some(mtime);
                            true
                        } else {
                            false
                        }
                    };
                    if should_sync {
                        runtime.sync_save_snapshot(&gid).await;
                    }
                }

                // 离线只读 Mod 遥测帧轮询（超过 6 秒未刷新则自动下线回退零注入方案）。
                let now_ms = now_epoch_ms();
                let fresh_tel = if attached_to_elden_ring {
                    tokio::task::spawn_blocking(move || read_fresh_telemetry("elden_ring", now_ms))
                        .await
                        .ok()
                        .flatten()
                } else {
                    None
                };
                // Cancellation and the optional voice notice share one confirmed flag transition.
                let defeated_boss = attempts.tick(&runtime, fresh_tel.as_ref(), chrono::Local::now()).await;
                let (radar_ctx, region_changed) = {
                    let mut guard = runtime.state.write().await;
                    let region_changed =
                        telemetry_region_changed(&guard.live_telemetry, &fresh_tel);
                    if guard.live_telemetry != fresh_tel {
                        guard.live_telemetry = fresh_tel.clone();
                        let _ = runtime
                            .events_tx
                            .send(CoreEvent::TelemetryUpdated(fresh_tel.clone()));
                    }
                    let attached = matches!(guard.game_status, GameAttachStatus::Attached { .. });
                    let ctx = if guard.running
                        && attached
                        && guard.persona_config.proactive_radar_enabled
                        && guard.voice_phase == VoicePhase::Listening
                        && !runtime.qa_in_flight.load(Ordering::SeqCst)
                    {
                        Some((
                            guard.persona_config.tone.clone(),
                            guard.persona_config.proactive_radar_range_m.clamp(40, 160) as f32,
                        ))
                    } else {
                        None
                    };
                    (ctx, region_changed)
                };
                if region_changed {
                    runtime.prune_spatial_history_on_region_change().await;
                }

                if let (Some((tone, radar_range_m)), Some(tel)) = (radar_ctx, fresh_tel.as_ref()) {
                    if !tel.in_combat && proactive_voice_ready(&*runtime.state.read().await,
                        &runtime.mic_flags, runtime.qa_in_flight.load(Ordering::Acquire)) {
                        if let Some(threat) = tel.nearby_threats.iter().find(|th| {
                            th.hp > 0 && th.distance_m <= radar_range_m && (th.is_boss || th.max_hp >= 11000)
                        }) {
                            let now_inst = Instant::now();
                            let global_ok = {
                                let last = runtime.last_proactive_alert_at.lock().await;
                                last.map(|t| now_inst.duration_since(t) >= Duration::from_secs(30))
                                    .unwrap_or(true)
                            };
                            let entity_ok = {
                                let hist = runtime.proactive_alert_history.lock().await;
                                hist.get(&threat.entity_key)
                                    .map(|t| {
                                        now_inst.duration_since(*t) >= Duration::from_secs(300)
                                    })
                                    .unwrap_or(true)
                            };
                            if global_ok && entity_ok {
                                {
                                    let mut last = runtime.last_proactive_alert_at.lock().await;
                                    *last = Some(now_inst);
                                }
                                {
                                    let mut hist = runtime.proactive_alert_history.lock().await;
                                    hist.insert(threat.entity_key.clone(), now_inst);
                                }
                                let alert = format_proactive_threat_alert(&tone, threat);
                                runtime
                                    .push_qa_record(QaEvidenceRecord {
                                        id: format!("radar-{}", now_epoch_ms()),
                                        timestamp_ms: now_epoch_ms(),
                                        question: "[主动雷达感知]".to_string(),
                                        answer: alert.clone(),
                                        screenshot_thumb_path: None,
                                        evidence_sources: vec![
                                            "T0+ 主动雷达报点".to_string(),
                                            "Mod 内存实体雷达".to_string(),
                                        ],
                                        first_token_ms: 1,
                                        refused: false,
                                        failure: None,
                                        news_references: Vec::new(),
                                        persona_tone: Some(tone.clone()),
                                        latency: None,
                                    })
                                    .await;
                                if runtime.game_event_allowed(&*runtime.state.read().await,chrono::Local::now().naive_local()){
                                    runtime.speak_with_ducking(&alert, false).await;
                                }
                            }
                        }
                    }
                }

                // Level 1 + T0+ death screen / hp==0 matcher & bloodstain rune recovery detector
                let (running_attached, should_check_death, tone, cooldown_secs) = {
                    let guard = runtime.state.read().await;
                    let attached = matches!(guard.game_status, GameAttachStatus::Attached { .. });
                    (
                        guard.running && attached,
                        guard.running && attached_to_elden_ring && guard.persona_config.death_tease_enabled
                            && runtime.game_event_allowed(&guard,chrono::Local::now().naive_local()),
                        guard.persona_config.tone.clone(),
                        guard.persona_config.death_tease_cooldown_secs,
                    )
                };

                if let Some(tel) = fresh_tel.as_ref() {
                    let allow_event_voice =
                        running_attached && !runtime.qa_in_flight.load(Ordering::SeqCst);

                    if let (Some(r), Some(m)) = (tel.runes, tel.rune_memory) {
                        let recovered = {
                            let mut prev_runes = runtime.prev_telemetry_runes.lock().await;
                            let res = detect_rune_recovery(*prev_runes, Some((r, m)));
                            *prev_runes = Some((r, m));
                            res
                        };
                        if allow_event_voice {
                            if let Some(amount) = recovered {
                                if allow_debounced(&runtime.last_rune_recovery_at, 10).await {
                                    let line = {
                                        let mut eng = runtime.tease_engine.lock().await;
                                        eng.pick_rune_recovery_line(&tone)
                                    };
                                    runtime
                                        .speak_telemetry_event_line(
                                            "runes",
                                            format!("（拾回 {amount} 掉落卢恩）"),
                                            "T0+ 卢恩拾回感知",
                                            line,
                                            tone.clone(),
                                        )
                                        .await;
                                }
                            }
                        }
                    }

                    // 1) Boss 击败标记已确认。即使语音被拦截，提醒也已撤销。
                    if allow_event_voice && tel.hp.is_some_and(|hp| hp > 0) {
                        if let Some(boss_name) = defeated_boss {
                            if allow_debounced(&runtime.last_boss_victory_at, 30).await {
                                let line = format_boss_victory_line(&tone, boss_name);
                                runtime
                                    .speak_telemetry_event_line(
                                        "victory",
                                        format!("（击败强敌：{boss_name}）"),
                                        "T0+ Boss 击杀欢呼",
                                        line,
                                        tone.clone(),
                                    )
                                    .await;
                            }
                        }
                    }

                    // 2) 新赐福点亮祝贺（附近赐福 discovered 从 false -> true）
                    let new_grace = {
                        let mut prev_graces = runtime.prev_discovered_graces.lock().await;
                        let hit = detect_newly_discovered_grace(&prev_graces, &tel.nearby_graces);
                        for g in &tel.nearby_graces {
                            prev_graces.insert(g.text_id, g.discovered);
                        }
                        if prev_graces.len() > 64 {
                            prev_graces.clear();
                            for g in &tel.nearby_graces {
                                prev_graces.insert(g.text_id, g.discovered);
                            }
                        }
                        hit
                    };
                    if allow_event_voice {
                        if let Some(grace_name) = new_grace {
                            if allow_debounced(&runtime.last_grace_alert_at, 15).await {
                                let line = format_grace_discovered_line(&tone, &grace_name);
                                runtime
                                    .speak_telemetry_event_line(
                                        "grace",
                                        format!("（点亮新赐福：{grace_name}）"),
                                        "T0+ 新赐福点亮",
                                        line,
                                        tone.clone(),
                                    )
                                    .await;
                            }
                        }
                    }

                    // 3) 残血即时提醒（血量跨过 28% 红线且未阵亡）
                    if allow_event_voice {
                        let prev_hp_snapshot = *runtime.prev_telemetry_hp.lock().await;
                        if detect_low_hp_edge(prev_hp_snapshot, tel.hp, tel.max_hp)
                            && allow_debounced(&runtime.last_low_hp_alert_at, 45).await
                        {
                            let line = {
                                let mut eng = runtime.tease_engine.lock().await;
                                eng.pick_low_hp_line(&tone)
                            };
                            runtime
                                .speak_telemetry_event_line(
                                    "lowhp",
                                    "（残血高危提醒）".to_string(),
                                    "T0+ 残血提醒",
                                    line,
                                    tone.clone(),
                                )
                                .await;
                        }
                    }
                }

                let telemetry_has_hp = fresh_tel.as_ref().and_then(|t| t.hp).is_some();
                if telemetry_has_hp && runtime.game_event_allowed(&*runtime.state.read().await,chrono::Local::now().naive_local()) {
                    let tel = fresh_tel.as_ref().unwrap();
                    let died = {
                        let mut prev_hp = runtime.prev_telemetry_hp.lock().await;
                        let hit = detect_telemetry_death(*prev_hp, tel.hp, tel.max_hp);
                        *prev_hp = tel.hp;
                        hit
                    };
                    if should_check_death && died {
                        *runtime.death_streak_frames.lock().await = 0;
                        runtime
                            .trigger_death_tease(tone.clone(), cooldown_secs, false)
                            .await;
                    }
                } else if should_check_death && !telemetry_has_hp {
                    *runtime.prev_telemetry_hp.lock().await = None;
                    let owner=runtime.clone();
                    let epoch=runtime.vault_epoch.load(Ordering::SeqCst);
                    let matched = tokio::task::spawn_blocking(move || {
                        let s=owner.state.blocking_read();
                        if owner.vault_epoch.load(Ordering::SeqCst)!=epoch || !owner.game_event_allowed(&s,chrono::Local::now().naive_local()) || !s.persona_config.death_tease_enabled {return false}
                        drop(s);
                        capture_downsampled_320x180_rgba()
                            .ok()
                            .map(|buf| detect_death_banner_rgba(&buf, LOW_RES_W, LOW_RES_H).matched)
                            .unwrap_or(false)
                    })
                    .await
                    .unwrap_or(false);

                    let valid=matched && runtime.vault_epoch.load(Ordering::SeqCst)==epoch
                        && runtime.game_event_allowed(&*runtime.state.read().await,chrono::Local::now().naive_local());
                    let mut streak = runtime.death_streak_frames.lock().await;
                    if valid {
                        *streak = streak.saturating_add(1);
                        if *streak == 2 {
                            drop(streak);
                            runtime
                                .trigger_death_tease(tone.clone(), cooldown_secs, false)
                                .await;
                        }
                    } else {
                        *streak = 0;
                    }
                } else {
                    *runtime.prev_telemetry_hp.lock().await = None;
                    *runtime.death_streak_frames.lock().await = 0;
                }

                if running_attached
                    && let Some(tel) = fresh_tel.as_ref()
                    && !tel.in_combat
                    && tel.hp.is_some_and(|hp| hp > 0)
                {
                    runtime.maybe_speak_elden_ring_proactive(tel).await;
                }

                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });
    }

    pub(super) async fn trigger_death_tease(
        &self,
        tone: crate::protocol::PersonaTone,
        cooldown_secs: u32,
        ignore_cooldown: bool,
    ) {
        let mut engine = self.tease_engine.lock().await;
        if !ignore_cooldown && !engine.can_trigger(cooldown_secs) {
            return;
        }
        let (next_death_count, active_game_id) = {
            let mut guard = self.state.write().await;
            if !ignore_cooldown && (!guard.persona_config.death_tease_enabled || !self.game_event_allowed(&guard,chrono::Local::now().naive_local())
                || !matches!(&guard.game_status,GameAttachStatus::Attached{game_id,..} if game_id=="elden_ring")) {return;}
            guard.death_count += 1;
            let game_id = match &guard.game_status {
                GameAttachStatus::Attached { game_id, .. } => Some(game_id.clone()),
                _ => None,
            };
            (guard.death_count, game_id)
        };
        let line = engine.pick_line(&tone, next_death_count);
        engine.mark_triggered();
        drop(engine);

        if !ignore_cooldown {
            let tone_for_song = tone.clone();
            let game_for_song = active_game_id;
            if let Some(song) = tokio::task::spawn_blocking(move || {
                match_passive_death_song(next_death_count, &tone_for_song, game_for_song.as_deref())
            })
            .await
            .ok()
            .flatten()
            {
                let title = song.title.clone();
                let intro = if song.intro_line.trim().is_empty() {
                    "又回赐福了……来，跑图配乐安排上！（随时喊停或按 F9 打断）".to_string()
                } else {
                    song.intro_line.clone()
                };
                let started = self.play_local_song_if_current(song, |_| {
                    self.active_music_search.load(Ordering::Acquire) == 0
                        && self.tts.music_state().is_none()
                }).await == Some(true);
                if started {
                    self.push_qa_record(QaEvidenceRecord {
                        id: format!("song-death-{}", now_epoch_ms()),
                        timestamp_ms: now_epoch_ms(),
                        question: format!("（第 {next_death_count} 次阵亡触发跑图彩蛋曲）"),
                        answer: intro,
                        screenshot_thumb_path: None,
                        evidence_sources: vec![
                            "Level 1 本地阵亡检测".to_string(),
                            format!("彩蛋曲:{title}"),
                        ],
                        first_token_ms: 0,
                        refused: false,
                        failure: None,
                        news_references: Vec::new(),
                        persona_tone: Some(tone),
                        latency: None,
                    })
                    .await;
                    return;
                }
            }
        }

        let tag = if ignore_cooldown {
            "轻吐槽实验台试听"
        } else {
            "Level 1 本地阵亡检测"
        };
        let tts_tag = {
            let api = self.state.read().await.advanced_settings.api.clone();
            let request = make_tts_request_from_config(api, tone.clone(), "", true);
            describe_tts_engine(&request.provider, &request.voice, &request.model, &tone)
        };

        self.push_qa_record(QaEvidenceRecord {
            id: format!("tease-{}", now_epoch_ms()),
            timestamp_ms: now_epoch_ms(),
            question: format!("（第 {next_death_count} 次阵亡触发轻吐槽）"),
            answer: line.clone(),
            screenshot_thumb_path: None,
            evidence_sources: vec![tag.to_string(), tts_tag, format!("CD {}s", cooldown_secs)],
            first_token_ms: 1,
            refused: false,
            failure: None,
            news_references: Vec::new(),
            persona_tone: Some(tone.clone()),
            latency: None,
        })
        .await;

        if ignore_cooldown || self.game_event_allowed(&*self.state.read().await,chrono::Local::now().naive_local()){
            self.speak_with_ducking(&line, true).await;
        }
    }

    pub(super) async fn speak_telemetry_event_line(
        &self,
        id_prefix: &str,
        question_label: String,
        evidence_tag: &str,
        line: String,
        tone: crate::protocol::PersonaTone,
    ) {
        let epoch=self.vault_epoch.load(Ordering::SeqCst);
        if !self.game_event_allowed(&*self.state.read().await,chrono::Local::now().naive_local()){return;}
        let tts_tag = {
            let api = self.state.read().await.advanced_settings.api.clone();
            let request = make_tts_request_from_config(api, tone.clone(), "", true);
            describe_tts_engine(&request.provider, &request.voice, &request.model, &tone)
        };

        self.push_qa_record(QaEvidenceRecord {
            id: format!("{id_prefix}-{}", now_epoch_ms()),
            timestamp_ms: now_epoch_ms(),
            question: question_label,
            answer: line.clone(),
            screenshot_thumb_path: None,
            evidence_sources: vec![evidence_tag.to_string(), tts_tag],
            first_token_ms: 1,
            refused: false,
            failure: None,
            news_references: Vec::new(),
            persona_tone: Some(tone),
            latency: None,
        })
        .await;

        if self.vault_epoch.load(Ordering::SeqCst)==epoch && self.game_event_allowed(&*self.state.read().await,chrono::Local::now().naive_local()){
            self.speak_with_ducking(&line, true).await;
        }
    }

    pub(super) async fn maybe_speak_elden_ring_proactive(
        &self,
        tel: &crate::telemetry::LiveTelemetrySnapshot,
    ) {
        let mut status = self.state.write().await;
        if !self.game_event_allowed(&status,chrono::Local::now().naive_local()) || !proactive_voice_ready(
            &status,
            &self.mic_flags,
            self.qa_in_flight.load(Ordering::Acquire),
        ) {
            return;
        }
        let mut activity = self.last_activity_at.lock().await;
        if activity.elapsed() < Duration::from_secs(2) {
            return;
        }
        let persona = &status.persona_config;
        let pickup = if persona.pickup_intro_enabled {
            let mut last_event = self.last_pickup_event_ms.lock().await;
            let latest = tel
                .new_equipment
                .iter()
                .max_by_key(|pickup| pickup.observed_at_ms)
                .filter(|pickup| pickup.observed_at_ms > *last_event);
            if let Some(pickup) = latest {
                *last_event = pickup.observed_at_ms;
                if allow_debounced(&self.last_pickup_announce_at, 12).await {
                    Some(pickup)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        let tone = persona.tone.clone();
        let (prefix, label, line) = if let Some(pickup) = pickup {
            let item = pickup_item(pickup);
            let label = format!("（拾取新{}）", pickup.category);
            let line = match item {
                Some(item) => format!(
                    "刚拿到「{}」。想听它有什么用，就说「讲讲刚捡到的」。",
                    item.name
                ),
                None => format!(
                    "刚拿到新的{}。想知道具体用途，可以把背包里的详情发给我。",
                    pickup.category
                ),
            };
            *self.pending_pickup.lock().await = Some((pickup.clone(), Instant::now()));
            ("pickup", label, line)
        } else {
            return;
        };
        // Recheck input after the small amount of preparation. A real question may have arrived.
        if !proactive_voice_ready(
            &status,
            &self.mic_flags,
            self.qa_in_flight.load(Ordering::Acquire),
        ) {
            return;
        }
        *activity = Instant::now();
        let initial_generation = self.speech_generation.load(Ordering::SeqCst);
        let api =
            companion_tts_config(status.advanced_settings.api.clone(), &status.persona_config);
        status.voice_phase = VoicePhase::PreparingSpeech;
        self.proactive_speech_generation
            .store(initial_generation.wrapping_add(1), Ordering::Release);
        let timing = Arc::new(ReplyTiming::new(Instant::now(), None));
        self.insert_qa_record(
            &mut status,
            QaEvidenceRecord {
                id: format!("{prefix}-{}", now_epoch_ms()),
                timestamp_ms: now_epoch_ms(),
                question: label,
                answer: line.clone(),
                screenshot_thumb_path: None,
                evidence_sources: vec!["法环 · 主动搭话".to_string()],
                first_token_ms: 0,
                refused: false,
                failure: None,
                news_references: Vec::new(),
                persona_tone: Some(tone.clone()),
                latency: None,
            },
        );
        let request = make_tts_request_from_config(api, tone, "", true);
        let tx = self.spawn_streaming_tts_consumer(initial_generation, request, timing);
        let _ = tx.send(line);
    }

    pub(super) async fn wuwa_target(&self, status: &SnapshotStatus) -> Option<(u32, bool)> {
        match &status.game_status {
            GameAttachStatus::Attached {
                game_id,
                display_name,
                ..
            } if is_wuthering_waves(game_id) || is_wuthering_waves(display_name) => {
                self.attached_pid.read().await.map(|pid| (pid, false))
            }
            GameAttachStatus::NoGame => foreground_wuthering_cloud_pid().map(|pid| (pid, true)),
            _ => None,
        }
    }

    pub(super) async fn active_game_capture_target(
        &self,
        status: &SnapshotStatus,
    ) -> Option<(u32, bool, bool)> {
        match &status.game_status {
            GameAttachStatus::Attached {
                game_id,
                display_name,
                ..
            } => {
                let is_wuwa = is_wuthering_waves(game_id) || is_wuthering_waves(display_name);
                self.attached_pid
                    .read()
                    .await
                    .map(|pid| (pid, false, is_wuwa))
            }
            GameAttachStatus::NoGame => {
                foreground_wuthering_cloud_pid().map(|pid| (pid, true, true))
            }
            GameAttachStatus::PausedForPvp { .. } => None,
        }
    }

    pub(super) async fn tick_frame_sampler(&self, last_sample_at_ms: &mut u64) {
        let status = self.state.read().await.clone();
        let active_target = if !status.running || (status.dice_auto.enabled && dice::wuwa(&status))
            || matches!(status.game_status, GameAttachStatus::PausedForPvp { .. })
        {
            None
        } else {
            self.active_game_capture_target(&status).await
        };
        let target =
            active_target.and_then(|(pid, cloud, is_wuwa)| is_wuwa.then_some((pid, cloud)));
        let now = now_epoch_ms();
        let (watch_active, epoch) = {
            let mut watch = self.wuwa_watch.lock().await;
            let was_active = watch.mode == wuthering::watch::Mode::Active;
            watch.expire(now);
            // An unfocused fullscreen cloud tab is still the same target until its 30s timeout.
            let cloud_unfocused = status.game_status == GameAttachStatus::NoGame
                && watch.target.is_some_and(|(_, cloud)| cloud)
                && target.is_none();
            let same_game = status.running && (target.is_some() || cloud_unfocused);
            if watch.target.is_some() && target.is_some() && watch.target != target {
                watch.off();
            }
            if target.is_none() || !same_game {
                watch.tick(same_game, false, now);
            }
            let active_now = watch.mode == wuthering::watch::Mode::Active;
            let epoch = watch.epoch;
            drop(watch);
            if was_active && !active_now {
                self.yield_proactive_speech_to_player().await;
            }
            (active_now, epoch)
        };
        let Some((pid, cloud_tab, is_wuwa)) = active_target else {
            self.clear_frame_buffer();
            return;
        };
        if !self.game_event_allowed(&status,chrono::Local::now().naive_local()){
            self.clear_frame_buffer();
            return;
        }
        let policy = companion::Adapter::for_capture(&status.game_status, is_wuwa);
        let fast_wuwa = watch_active && is_wuwa;
        let Some(interval) = policy.sample_interval_ms(fast_wuwa) else { return };
        if now.saturating_sub(*last_sample_at_ms) < interval
            || self.qa_in_flight.load(Ordering::Acquire)
            || self.mic_flags.recording.load(Ordering::Acquire) {
            return;
        }
        *last_sample_at_ms = now;
        let buffer = Arc::clone(&self.frame_buffer);
        let thumb = tokio::task::spawn_blocking(move || {
            sample_foreground_to_ring_buffer(pid, cloud_tab, &buffer, now)
        })
        .await
        .ok()
        .flatten();
        let current_status = self.state.read().await.clone();
        if !current_status.running || (current_status.dice_auto.enabled && dice::wuwa(&current_status))
            || matches!(
                current_status.game_status,
                GameAttachStatus::PausedForPvp { .. }
            )
            || !self.game_event_allowed(&current_status,chrono::Local::now().naive_local())
            || current_status.game_status != status.game_status
        {
            self.clear_frame_buffer();
            return;
        }
        if !fast_wuwa {
            return;
        }
        let target = (pid, cloud_tab);
        let ready = {
            let mut watch = self.wuwa_watch.lock().await;
            if watch.epoch != epoch || watch.mode != wuthering::watch::Mode::Active {
                return;
            }
            watch.target = Some(target);
            let observe_now = now_epoch_ms();
            watch.tick(true, thumb.is_some(), observe_now);
            if watch.mode != wuthering::watch::Mode::Active {
                drop(watch);
                self.yield_proactive_speech_to_player().await;
                return;
            }
            watch.observe(thumb, observe_now);
            watch.ready(observe_now)
        };
        let Some(candidate) = ready else {
            return;
        };
        if !proactive_voice_ready(
            &current_status,
            &self.mic_flags,
            self.qa_in_flight.load(Ordering::Acquire),
        ) || self
            .wuwa_auto_in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let runtime = self.clone();
        tokio::spawn(async move {
            let _auto_guard = FlagResetGuard(Arc::clone(&runtime.wuwa_auto_in_flight));
            runtime
                .read_wuwa_candidate(target, epoch, candidate, current_status)
                .await;
        });
    }

    pub(super) async fn read_wuwa_candidate(
        &self,
        target: (u32, bool),
        epoch: u64,
        candidate: GrayThumb,
        snapshot: SnapshotStatus,
    ) {
        {
            let current=self.state.read().await;
            if current.game_status!=snapshot.game_status || !self.game_event_allowed(&current,chrono::Local::now().naive_local()){return;}
        }
        let input_generation = self.wuwa_input_generation.load(Ordering::Acquire);
        let generation = self.speech_generation.load(Ordering::SeqCst);
        let mut interrupts = self.qa_interrupts.subscribe();
        let cached = self
            .frame_buffer
            .lock()
            .ok()
            .and_then(|guard| guard.reusable_keyframe(target, now_epoch_ms(), 1_200, 600))
            .filter(|kf| detail_changed(&candidate, &kf.thumb) == Some(false));
        let (image, capture_thumb): (Arc<[u8]>, GrayThumb) = if let Some(kf) = cached {
            (kf.png, kf.thumb)
        } else {
            let capture = tokio::task::spawn_blocking(move || {
                capture_foreground_keyframe(target.0, target.1, now_epoch_ms())
            })
            .await;
            let Ok(Ok(keyframe)) = capture else {
                return;
            };
            if detail_changed(&candidate, &keyframe.thumb) != Some(false) {
                return;
            }
            let png = Arc::clone(&keyframe.png);
            let thumb = keyframe.thumb.clone();
            if let Ok(mut guard) = self.frame_buffer.lock() {
                guard.ingest_keyframe(keyframe);
            }
            (png, thumb)
        };
        let config = snapshot.advanced_settings.api.clone();
        let key = match load_api_key_for_base_url_dpapi(&config.base_url)
            .ok()
            .flatten()
            .filter(|key| !key.trim().is_empty())
        {
            Some(key) => key,
            None => return,
        };
        {
            let status = self.state.read().await;
            let mut watch = self.wuwa_watch.lock().await;
            if watch.mode != wuthering::watch::Mode::Active
                || watch.epoch != epoch
                || watch.target != Some(target)
                || !self.game_event_allowed(&status,chrono::Local::now().naive_local())
                || !proactive_voice_ready(
                    &status,
                    &self.mic_flags,
                    self.qa_in_flight.load(Ordering::Acquire),
                )
                || self.speech_generation.load(Ordering::SeqCst) != generation
                || self.wuwa_input_generation.load(Ordering::Acquire) != input_generation
            {
                return;
            }
            watch.last_auto = Some(now_epoch_ms());
        }
        let task =
            tokio::task::spawn_blocking(move || wuthering::read_build(&image, &config, &key));
        let readout = tokio::select! {
            biased;
            _ = interrupts.changed() => { return; },
            result = tokio::time::timeout(Duration::from_secs(18), task) => result,
        };
        let fresh =
            tokio::task::spawn_blocking(move || capture_foreground_thumb(target.0, target.1).ok())
                .await
                .ok()
                .flatten();
        if !fresh
            .as_ref()
            .is_some_and(|thumb| detail_changed(thumb, &capture_thumb) == Some(false))
        {
            return;
        }
        let mut status = self.state.write().await;
        let mut watch = self.wuwa_watch.lock().await;
        if watch.mode != wuthering::watch::Mode::Active
            || watch.epoch != epoch
            || watch.target != Some(target)
            || !self.game_event_allowed(&status,chrono::Local::now().naive_local())
            || status.game_status != snapshot.game_status
            || status.conversation_revision != snapshot.conversation_revision
            || self.speech_generation.load(Ordering::SeqCst) != generation
            || self.wuwa_input_generation.load(Ordering::Acquire) != input_generation
            || !proactive_voice_ready(
                &status,
                &self.mic_flags,
                self.qa_in_flight.load(Ordering::Acquire),
            )
        {
            return;
        }
        let readout = match readout {
            Ok(Ok(Ok(readout))) => readout,
            _ => {
                // Do not periodically retry a failed cloud read on an unchanged page.
                watch.baseline(Some(capture_thumb), now_epoch_ms());
                return;
            }
        };
        let now = now_epoch_ms();
        let score = readout.compact_score();
        let fingerprint = readout.echo_fingerprint();
        let mut build = self.build_state.lock().await;
        if self.wuwa_input_generation.load(Ordering::Acquire) != input_generation {
            return;
        }
        build.merge(&readout, now);
        drop(build);
        let new_echo = watch.accept(capture_thumb, fingerprint, now);
        if !new_echo {
            return;
        }
        let Some(line) = score else {
            return;
        }; // incomplete Echo / non-Echo pages remain silent
        let tone = status.persona_config.tone.clone();
        let api =
            companion_tts_config(status.advanced_settings.api.clone(), &status.persona_config);
        status.voice_phase = VoicePhase::PreparingSpeech;
        self.proactive_speech_generation
            .store(generation.wrapping_add(1), Ordering::Release);
        self.insert_qa_record(
            &mut status,
            QaEvidenceRecord {
                id: format!("wuwa-auto-{now}"),
                timestamp_ms: now,
                question: "（连续看号）".into(),
                answer: line.clone(),
                screenshot_thumb_path: None,
                evidence_sources: vec!["鸣潮 · 稳定变化识图与本地算分".into()],
                first_token_ms: 0,
                refused: false,
                failure: None,
                news_references: Vec::new(),
                persona_tone: Some(tone.clone()),
                latency: None,
            },
        );
        let timing = Arc::new(ReplyTiming::new(Instant::now(), None));
        let request = make_tts_request_from_config(api, tone, "", true);
        let tx = self.spawn_streaming_tts_consumer(generation, request, timing);
        let _ = tx.send(line);
    }
}
