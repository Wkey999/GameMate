use super::*;
use crate::audio::bailian;
use crate::protocol::CompanionVoiceProvider;

/// 播报官发声结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AnnouncerSpeakOutcome {
    Played,
    Busy,
    Cancelled,
    Failed,
}

/// The first sentence and the model's cancellation probe share one owner.
#[derive(Clone)]
pub(super) struct StreamingSpeechTurn {
    pub(super) frame: Option<Arc<crate::watcher::universal::Target>>,
    generation: Arc<std::sync::Mutex<u64>>,
    initial: u64,
    #[cfg(test)]
    pub observed: Option<tokio::sync::mpsc::UnboundedSender<String>>,
}

impl StreamingSpeechTurn {
    pub(super) fn new(initial: u64) -> Self {
        Self {
            frame: None,
            generation: Arc::new(std::sync::Mutex::new(initial)),
            initial,
            #[cfg(test)]
            observed: None,
        }
    }

    pub(super) fn current(&self, global: &AtomicU64) -> Option<u64> {
        let generation = self.generation.lock().unwrap();
        (global.load(Ordering::SeqCst) == *generation).then_some(*generation)
    }

    pub(super) fn claim(&self, global: &AtomicU64) -> Option<u64> {
        let mut generation = self.generation.lock().unwrap();
        if *generation == self.initial {
            let next = self.initial.wrapping_add(1);
            global.compare_exchange(self.initial, next, Ordering::SeqCst, Ordering::SeqCst).ok()?;
            *generation = next;
        }
        (global.load(Ordering::SeqCst) == *generation).then_some(*generation)
    }
}

/// Pure routing policy: file caches and unsupported platforms keep file playback.
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PcmPlaybackPolicy {
    pub(super) uses_pcm: bool,
    pub(super) skip_stop_all_for_bgm: bool,
}

#[cfg(any(windows, test))]
pub(super) fn pcm_playback_policy(
    provider: &str,
    persistent_cache: bool,
    windows: bool,
    has_bgm: bool,
) -> PcmPlaybackPolicy {
    let provider = provider.trim();
    let uses_pcm = windows
        && !persistent_cache
        && (provider.eq_ignore_ascii_case("fish-tts")
            || provider.eq_ignore_ascii_case(bailian::PROVIDER));
    PcmPlaybackPolicy {
        uses_pcm,
        skip_stop_all_for_bgm: uses_pcm && has_bgm,
    }
}

pub(super) fn companion_tts_config(
    mut api: ApiProviderConfig,
    persona: &crate::protocol::PersonaConfig,
) -> ApiProviderConfig {
    if persona.tone == PersonaTone::Custom {
        if let Some(companion) = &persona.custom_companion {
            if !api.tts_provider.trim().eq_ignore_ascii_case("fish-tts") {
                api.tts_provider = "fish-tts".to_string();
                api.tts_base_url.clear();
                api.tts_model = "s2.1-pro-free".to_string();
            }
            api.character_voice_overrides
                .insert("custom".to_string(), companion.fish_voice_id.clone());
        }
    }
    api
}

pub(super) fn make_tts_request_from_config(
    mut api_cfg: ApiProviderConfig,
    tone: PersonaTone,
    text: &str,
    persistent_cache: bool,
) -> TtsSpeakRequest {
    api_cfg.migrate_deprecated_cosyvoice2_tts();
    if tone != PersonaTone::Custom {
        match api_cfg.character_voice_providers.get(tone.as_id()) {
            Some(CompanionVoiceProvider::Bailian) => {
                api_cfg.tts_provider = bailian::PROVIDER.to_string();
            }
            Some(CompanionVoiceProvider::Fish)
                if !api_cfg.tts_provider.trim().eq_ignore_ascii_case("fish-tts") =>
            {
                api_cfg.tts_provider = "fish-tts".to_string();
                api_cfg.tts_base_url.clear();
                api_cfg.tts_model = "s2.1-pro-free".to_string();
                api_cfg.tts_voice = "auto".to_string();
            }
            _ => {}
        }
    }
    if api_cfg
        .tts_provider
        .trim()
        .eq_ignore_ascii_case(bailian::PROVIDER)
    {
        let workspace = &api_cfg.bailian_workspace_id;
        let base_url = bailian::endpoint(workspace).unwrap_or_default();
        let voice = bailian::voice_for_persona(&api_cfg, &tone).unwrap_or_default();
        let api_key = load_tts_api_key_for_provider_dpapi(bailian::PROVIDER).ok().flatten();
        return TtsSpeakRequest {
            text: text.to_string(),
            provider: bailian::PROVIDER.to_string(),
            voice,
            base_url,
            model: bailian::MODEL.to_string(),
            api_key,
            tone,
            persistent_cache,
        };
    }
    let is_minimax = api_cfg
        .tts_provider
        .trim()
        .eq_ignore_ascii_case("minimax-tts");
    let is_mimo = api_cfg.tts_provider.trim().eq_ignore_ascii_case("mimo-tts");
    let is_fish = api_cfg.tts_provider.trim().eq_ignore_ascii_case("fish-tts");
    let keyless = matches!(api_cfg.tts_provider.trim(), "local-sapi" | "local-sherpa" | "edge-tts");
    let effective_tts_base_url = if keyless {
        String::new()
    } else if is_minimax || is_mimo || is_fish {
        api_cfg.tts_base_url.clone()
    } else if api_cfg.tts_base_url.trim().is_empty() {
        api_cfg.base_url.clone()
    } else {
        api_cfg.tts_base_url.clone()
    };

    let dedicated_key = if keyless {
        Ok(None)
    } else if api_cfg.tts_provider.trim().eq_ignore_ascii_case("openai-tts") {
        Ok(load_openai_tts_key(&effective_tts_base_url, &api_cfg.base_url))
    } else {
        load_tts_api_key_for_provider_dpapi(&api_cfg.tts_provider)
    };
    let api_key = match dedicated_key {
        Ok(Some(k)) if !k.trim().is_empty() => Some(k),
        _ if is_minimax => {
            if api_cfg.base_url.to_ascii_lowercase().contains("minimax") {
                load_api_key_for_base_url_dpapi(&api_cfg.base_url)
                    .ok()
                    .flatten()
            } else {
                None
            }
        }
        _ if is_mimo => {
            if api_cfg.base_url.to_ascii_lowercase().contains("xiaomimimo") {
                load_api_key_for_base_url_dpapi(&api_cfg.base_url)
                    .ok()
                    .flatten()
            } else {
                None
            }
        }
        _ if is_fish || keyless => None,
        _ if api_cfg.tts_base_url.trim().is_empty() => {
            load_api_key_for_base_url_dpapi(&api_cfg.base_url)
                .ok()
                .flatten()
        }
        _ => None,
    };

    let voice_override = resolve_effective_voice_override(&api_cfg, &tone);
    TtsSpeakRequest {
        text: text.to_string(),
        provider: api_cfg.tts_provider,
        voice: voice_override,
        base_url: effective_tts_base_url,
        model: api_cfg.tts_model,
        api_key,
        tone,
        persistent_cache,
    }
}

pub(super) fn compute_prewarm_progress(
    api_cfg: &ApiProviderConfig,
    tone: &PersonaTone,
) -> (usize, usize) {
    let lines = collect_prewarm_lines(tone);
    let total = lines.len();
    let cached = lines
        .iter()
        .filter(|line| {
            let req = make_tts_request_from_config(api_cfg.clone(), tone.clone(), line, true);
            has_persistent_cache_hit(&req)
        })
        .count();
    (cached, total)
}

pub(super) async fn sleep_unless_cancelled(
    gen_ref: &AtomicU64,
    expected: u64,
    total_ms: u64,
) -> bool {
    let mut remaining = total_ms;
    while remaining > 0 {
        if gen_ref.load(Ordering::SeqCst) != expected {
            return false;
        }
        let step = remaining.min(60);
        tokio::time::sleep(Duration::from_millis(step)).await;
        remaining = remaining.saturating_sub(step);
    }
    gen_ref.load(Ordering::SeqCst) == expected
}

#[cfg(any(windows, test))]
pub(super) fn bailian_needs_whole_reply_fallback(output_started: bool, cancelled: bool) -> bool {
    !output_started && !cancelled
}

#[cfg(windows)]
pub(super) async fn forward_bailian_text(
    first: String,
    mut sentences: tokio::sync::mpsc::UnboundedReceiver<String>,
    text_tx: tokio::sync::mpsc::Sender<String>,
    cancelled: crate::audio::fish_stream::CancelCheck,
) -> Option<String> {
    let mut full_text = String::new();
    let mut count = 0usize;
    let mut next = Some(first);
    let mut live = true;
    loop {
        if cancelled() { return None; }
        if let Some(text) = next.take() {
            count = count.saturating_add(text.chars().count());
            if count <= 200_000 { full_text.push_str(&text); }
            if live {
                let send = text_tx.send(text);
                tokio::pin!(send);
                loop {
                    tokio::select! {
                        result = &mut send => { live = result.is_ok(); break; }
                        _ = tokio::time::sleep(Duration::from_millis(10)) => {
                            if cancelled() { return None; }
                        }
                    }
                }
            }
            // The transport receives the overflow and rejects it explicitly;
            // never silently finish a truncated spoken answer or local fallback.
            if count > 200_000 { return None; }
        }
        loop {
            tokio::select! {
                text = sentences.recv() => { next = text; break; }
                _ = tokio::time::sleep(Duration::from_millis(10)) => {
                    if cancelled() { return None; }
                }
            }
        }
        if next.is_none() { return Some(full_text); }
    }
}

impl JarvisRuntime {
    pub(super) async fn record_qa_playback(
        &self,
        timing: &ReplyTiming,
        started_at: Instant,
        fish_streaming: bool,
    ) {
        let mut guard = self.state.write().await;
        let playback_start_ms = timing.ms_at(started_at);
        if timing
            .playback_start
            .set((playback_start_ms, fish_streaming))
            .is_err()
        {
            return;
        }
        timing.trace.record_at(crate::voice_timing::Stage::PlaybackSubmitted, started_at);
        if let Some(latency) = guard
            .recent_qa
            .iter_mut()
            .find(|record| record.id == timing.id)
            .and_then(|record| record.latency.as_mut())
        {
            latency.playback_start_ms = Some(playback_start_ms);
            latency.fish_streaming = fish_streaming;
            let _ = self.events_tx.send(CoreEvent::QaPlaybackStarted {
                id: timing.id.clone(),
                playback_start_ms,
                fish_streaming,
            });
        }
    }

    pub(super) async fn set_tts_notice(&self, notice: Option<String>) {
        let mut guard = self.state.write().await;
        if guard.last_tts_notice == notice {
            return;
        }
        guard.last_tts_notice = notice;
        self.emit_diagnostics(&guard);
    }

    pub(super) async fn build_tts_request(
        &self,
        text: &str,
        persistent_cache: bool,
    ) -> TtsSpeakRequest {
        self.build_tts_request_for_persona(text, persistent_cache, None)
            .await
    }

    pub(super) async fn build_tts_request_for_persona(
        &self,
        text: &str,
        persistent_cache: bool,
        tone_override: Option<PersonaTone>,
    ) -> TtsSpeakRequest {
        let (api, mut persona) = {
            let guard = self.state.read().await;
            (
                guard.advanced_settings.api.clone(),
                guard.persona_config.clone(),
            )
        };
        if let Some(tone) = tone_override {
            persona.tone = tone;
        }
        let api_cfg = companion_tts_config(api, &persona);
        make_tts_request_from_config(api_cfg, persona.tone, text, persistent_cache)
    }

    pub(super) async fn begin_speaking_with_ducking(&self) -> u64 {
        let speech_gen = self.speech_generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.activate_speaking(speech_gen).await;
        speech_gen
    }

    pub(super) async fn activate_speaking(&self, speech_gen: u64) -> bool {
        if !self.frame_playback_valid().await { return false; }
        if !self.activate_reminder(speech_gen, || chrono::Local::now().naive_local()).await {
            return false;
        }
        let (duck_enabled, duck_pct) = {
            let mut guard = self.state.write().await;
            if self.speech_generation.load(Ordering::SeqCst) != speech_gen {
                return false;
            }
            if !self.allow_companion_playback(&guard, speech_gen) {
                return false;
            }
            self.tts.set_music_volume(0.20);
            self.mic_flags
                .suppress_auto_vad
                .store(true, Ordering::Relaxed);
            guard.voice_phase = VoicePhase::Speaking;
            let _ = self.events_tx.send(CoreEvent::VoicePhaseChanged {
                phase: VoicePhase::Speaking,
                mic_level: guard.mic_level,
            });
            (
                guard.audio_config.audio_ducking_enabled,
                guard.audio_config.ducking_percent,
            )
        };

        if duck_enabled {
            if let Some(pid) = *self.attached_pid.read().await {
                let _ = self.ducker.lock().await.duck_pid(pid, duck_pct);
            }
        }
        self.speech_generation.load(Ordering::SeqCst) == speech_gen
    }

    pub(super) async fn finish_speaking_if_current(&self, speech_gen: u64) {
        if self.speech_generation.load(Ordering::SeqCst) != speech_gen {
            return;
        }
        let _ = self.dice_speech_generation.compare_exchange(
            speech_gen, 0, Ordering::AcqRel, Ordering::Acquire,
        );
        let _ = self.proactive_speech_generation.compare_exchange(
            speech_gen,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        let _ = self.announcer_speech_generation.compare_exchange(
            speech_gen,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        *self.last_activity_at.lock().await = Instant::now();
        {
            let _state = self.state.write().await;
            if self.speech_generation.load(Ordering::SeqCst) != speech_gen { return; }
            self.tts.set_music_volume(1.0);
            self.mic_flags.suppress_auto_vad.store(false, Ordering::Relaxed);
        }
        self.ducker.lock().await.restore();
        if self.speech_generation.load(Ordering::SeqCst) == speech_gen {
            self.reset_to_listening().await;
        }
    }

    pub(super) async fn play_prepared_audio_and_wait_bounds(
        &self,
        prep: crate::audio::PreparedTtsAudio,
        speech_gen: u64,
        pad_ms: u64,
        min_wait_ms: u64,
        max_wait_ms: u64,
        clear_notice_on_ok: bool,
        log_tag: &str,
        timing: Option<&ReplyTiming>,
    ) -> bool {
        let Some(outcome) = self.start_prepared_audio(prep, speech_gen).await else {
            return false;
        };

        if let (Some(timing), Some(started_at)) = (timing, outcome.playback_started_at) {
            if timing.playback_start.get().is_none() {
                self.record_qa_playback(timing, started_at, false).await;
            }
        }

        if let Some(ref reason) = outcome.fallback_reason {
            warn!("{log_tag} note ({}): {reason}", outcome.engine_label);
            self.set_tts_notice(Some(reason.clone())).await;
        } else {
            info!(
                "{log_tag} via {} [{}] ({}ms)",
                outcome.engine_label, outcome.voice_used, outcome.duration_ms
            );
            if clear_notice_on_ok {
                self.set_tts_notice(None).await;
            }
        }

        let wait_ms = (outcome.duration_ms + pad_ms).clamp(min_wait_ms, max_wait_ms);
        sleep_unless_cancelled(&self.speech_generation, speech_gen, wait_ms).await
    }

    async fn start_prepared_audio(
        &self,
        prep: crate::audio::PreparedTtsAudio,
        speech_gen: u64,
    ) -> Option<crate::audio::TtsPlayOutcome> {
        let tts = Arc::clone(&self.tts);
        let play_gen = tts.playback_generation();
        if self.speech_generation.load(Ordering::SeqCst) != speech_gen {
            if let Some(path) = prep.path.filter(|_| !prep.persistent) {
                let _ = fs::remove_file(path);
            }
            return None;
        }
        let outcome =
            tokio::task::spawn_blocking(move || tts.play_prepared_audio(prep, Some(play_gen)))
                .await
                .unwrap_or_else(|e| crate::audio::TtsPlayOutcome {
                    engine_label: "error".to_string(),
                    voice_used: String::new(),
                    duration_ms: 1200,
                    playback_started_at: None,
                    fallback_reason: Some(e.to_string()),
                });
        (self.speech_generation.load(Ordering::SeqCst) == speech_gen).then_some(outcome)
    }

    pub(super) async fn play_prepared_audio_and_wait(
        &self,
        prep: crate::audio::PreparedTtsAudio,
        speech_gen: u64,
        pad_ms: u64,
        clear_notice_on_ok: bool,
        log_tag: &str,
    ) -> bool {
        self.play_prepared_audio_and_wait_bounds(
            prep,
            speech_gen,
            pad_ms,
            450,
            30_000,
            clear_notice_on_ok,
            log_tag,
            None,
        )
        .await
    }

    pub(super) async fn play_local_song_with_ducking(&self, song: ResolvedLocalSong) -> bool {
        matches!(self.play_local_song_if_current(song, |_| {
            self.music_search_revision.fetch_add(1, Ordering::SeqCst);
            self.active_music_search.store(0, Ordering::SeqCst);
            true
        }).await, Some(true))
    }

    pub(super) async fn play_local_song_if_current(
        &self, song: ResolvedLocalSong, allowed: impl FnOnce(&SnapshotStatus) -> bool,
    ) -> Option<bool> {
        let generation = {
            let state = self.state.write().await;
            if matches!(state.game_status, GameAttachStatus::PausedForPvp { .. }) || !allowed(&state) {
                return None;
            }
            self.tts.reserve_music()
        };
        let tts = self.tts.clone();
        let played_title = song.title.clone();
        let played_artist = song.artist.clone();
        let state = crate::audio::tts::MusicState {
            id: song.id, title: song.title, artist: song.artist, path: song.path.clone(), paused: false,
        };
        let result = tokio::task::spawn_blocking(move || tts.play_music(song.path, generation, state)).await;
        if self.tts.music_generation() != generation { return None; }
        let started = matches!(&result, Ok(Ok(())));
        if started {
            self.record_recent_music(&played_title, &played_artist);
        }
        if let Ok(Err(error)) = result {
            self.set_tts_notice(Some(error)).await;
        }
        Some(started)
    }

    pub(super) async fn play_search_notice_text(&self, text: &str, generation: u64, done: &AtomicBool) {
        let request = self.build_tts_request_for_persona(text, false, None).await;
        let Ok(prep) = tokio::task::spawn_blocking(move || prepare_tts_audio(&request, generation)).await else { return };
        let can_start = {
            let state = self.state.read().await;
            state.running && matches!(state.voice_phase, VoicePhase::Idle | VoicePhase::Listening)
                && !matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
                && !(state.coop_voice_active && state.audio_config.auto_protect_coop_voice)
                && state.live_telemetry.as_ref().is_none_or(|t| !t.in_combat && t.active_boss_name.is_none())
                && !self.qa_in_flight.load(Ordering::Acquire) && !self.mic_flags.recording.load(Ordering::Acquire)
        };
        if done.load(Ordering::Acquire) || !can_start || !self.activate_speaking(generation).await {
            if let Some(path) = prep.path.filter(|_| !prep.persistent) { let _ = fs::remove_file(path); }
            return;
        }
        self.play_prepared_audio_and_wait_bounds(prep, generation, 100, 450, 5_000,
            false, "Music search notice", None).await;
        self.finish_speaking_if_current(generation).await;
    }

    pub(super) fn spawn_streaming_tts_consumer(
        &self,
        expected_initial_gen: u64,
        base_req: TtsSpeakRequest,
        timing: Arc<ReplyTiming>,
    ) -> tokio::sync::mpsc::UnboundedSender<String> {
        self.spawn_owned_streaming_tts_consumer(StreamingSpeechTurn::new(expected_initial_gen), base_req, timing)
    }

    pub(super) fn spawn_owned_streaming_tts_consumer(
        &self,
        turn: StreamingSpeechTurn,
        base_req: TtsSpeakRequest,
        timing: Arc<ReplyTiming>,
    ) -> tokio::sync::mpsc::UnboundedSender<String> {
        let (sentence_tx, mut sentence_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let runtime = self.clone();

        tokio::spawn(universal::SPEECH_FRAME.scope(turn.frame.clone(), async move {
            let Some(first_sentence) = sentence_rx.recv().await else {
                return;
            };
            timing.trace.provider(&base_req.provider)
                .record(crate::voice_timing::Stage::TtsSegmentReady);
            if !runtime.frame_playback_valid().await {
                runtime.finish_speaking_if_current(turn.initial).await;
                return;
            }
            let Some(speech_gen) = turn.claim(&runtime.speech_generation) else { return };
            {
                let mut guard = runtime.state.write().await;
                if runtime.speech_generation.load(Ordering::SeqCst) != speech_gen {
                    return;
                }
                guard.voice_phase = VoicePhase::PreparingSpeech;
                let _ = runtime.events_tx.send(CoreEvent::VoicePhaseChanged {
                    phase: VoicePhase::PreparingSpeech,
                    mic_level: guard.mic_level,
                });
            }

            #[cfg(test)]
            if let Some(observer) = &turn.observed {
                let mut next = Some(first_sentence);
                while let Some(sentence) = next {
                    if turn.current(&runtime.speech_generation).is_none() { break; }
                    let _ = observer.send(sentence);
                    next = sentence_rx.recv().await;
                }
                runtime.finish_speaking_if_current(speech_gen).await;
                return;
            }

            #[cfg(windows)]
            if pcm_playback_policy(
                &base_req.provider,
                base_req.persistent_cache,
                cfg!(windows),
                false,
            )
            .uses_pcm
            {
                runtime
                    .play_pcm_reply(base_req, first_sentence, sentence_rx, speech_gen, &timing)
                    .await;
                runtime.finish_speaking_if_current(speech_gen).await;
                return;
            }
            let (prep_tx, mut prep_rx) = tokio::sync::mpsc::channel::<
                tokio::task::JoinHandle<crate::audio::PreparedTtsAudio>,
            >(1);

            let gen_ref = Arc::clone(&runtime.speech_generation);
            let producer_req = base_req.clone();
            tokio::spawn(async move {
                let spawn_prep = |idx: u64, text: String| {
                    let req = TtsSpeakRequest {
                        text,
                        ..producer_req.clone()
                    };
                    let file_id = speech_gen.saturating_mul(100).saturating_add(idx);
                    tokio::task::spawn_blocking(move || prepare_tts_audio(&req, file_id))
                };

                if gen_ref.load(Ordering::SeqCst) != speech_gen {
                    return;
                }
                if prep_tx.send(spawn_prep(0, first_sentence)).await.is_err() {
                    return;
                }

                let mut idx = 1u64;
                while let Some(next_sentence) = sentence_rx.recv().await {
                    if gen_ref.load(Ordering::SeqCst) != speech_gen {
                        break;
                    }
                    if prep_tx.send(spawn_prep(idx, next_sentence)).await.is_err() {
                        break;
                    }
                    idx += 1;
                }
            });

            let mut chunk_idx = 0usize;
            let mut output_active = false;
            while let Some(handle) = prep_rx.recv().await {
                let Ok(prep) = handle.await else {
                    chunk_idx += 1;
                    continue;
                };
                let can_play = if output_active {
                    runtime.speech_generation.load(Ordering::SeqCst) == speech_gen
                } else {
                    runtime.activate_speaking(speech_gen).await
                };
                if !can_play {
                    if !prep.persistent {
                        if let Some(ref path) = prep.path {
                            let _ = fs::remove_file(path);
                        }
                    }
                    break;
                }

                output_active = true;

                let is_last_known = prep_rx.is_empty();
                let pad_ms = if is_last_known { 180 } else { 70 };
                let tag = format!("TTS stream #{}", chunk_idx + 1);
                if !runtime
                    .play_prepared_audio_and_wait_bounds(
                        prep,
                        speech_gen,
                        pad_ms,
                        450,
                        30_000,
                        chunk_idx == 0,
                        &tag,
                        Some(&timing),
                    )
                    .await
                {
                    break;
                }
                chunk_idx += 1;
            }

            runtime.finish_speaking_if_current(speech_gen).await;
        }));

        sentence_tx
    }

    #[cfg(windows)]
    pub(super) async fn play_pcm_reply(
        &self,
        base_req: TtsSpeakRequest,
        first: String,
        sentences: tokio::sync::mpsc::UnboundedReceiver<String>,
        speech_gen: u64,
        timing: &ReplyTiming,
    ) {
        self.play_pcm_sentences(base_req, first, sentences, speech_gen, Some(timing), false)
            .await;
    }

    #[cfg(windows)]
    async fn play_pcm_sentences(
        &self,
        base_req: TtsSpeakRequest,
        first: String,
        sentences: tokio::sync::mpsc::UnboundedReceiver<String>,
        speech_gen: u64,
        timing: Option<&ReplyTiming>,
        has_bgm: bool,
    ) {
        if base_req.provider.eq_ignore_ascii_case(bailian::PROVIDER) {
            self.play_bailian_turn(base_req, first, sentences, speech_gen, timing, has_bgm).await;
            return;
        }
        use crate::audio::fish_stream::{self, CancelCheck, TurnPlayer};
        use crate::audio::tts::FISH_FIRST_AUDIO_TIMEOUT;

        let policy = pcm_playback_policy(
            &base_req.provider,
            base_req.persistent_cache,
            cfg!(windows),
            has_bgm,
        );
        let engine = "Fish Audio";
        let streaming = Arc::new(AtomicBool::new(true));
        let generation = Arc::clone(&self.speech_generation);
        let playback_cancelled: CancelCheck =
            Arc::new(move || generation.load(Ordering::SeqCst) != speech_gen);
        let trace = timing.map(|timing| timing.trace.provider(&base_req.provider));
        let mut pending = fish_stream::prefetch(base_req, first, sentences,
            Arc::clone(&playback_cancelled), Arc::clone(&streaming), trace);
        let mut player: Option<TurnPlayer> = None;

        let mut chunk = 0u64;
        let mut offline_reason: Option<String> = None;
        // Narration already activated ducking before starting the BGM lane.
        let mut activated = has_bgm;
        while let Some(Some(segment)) = fish_stream::unless_cancelled(pending.recv(), &playback_cancelled).await {
            let fish_stream::FishSegment { request: req, packets, trace } = segment;
            if let Some(trace) = &trace { trace.record(crate::voice_timing::Stage::SegmentDequeued); }
            if playback_cancelled() {
                return;
            }
            let mut backup = true;
            if let Some(mut packets) = packets.filter(|_| streaming.load(Ordering::Acquire)) {
                let Some(first_packet) = fish_stream::unless_cancelled(
                    tokio::time::timeout(FISH_FIRST_AUDIO_TIMEOUT, packets.recv()), &playback_cancelled).await else { return };
                if playback_cancelled() {
                    return;
                }
                let fault = match first_packet {
                    Ok(Some(Ok(first_audio))) => {
                        if !activated {
                            if let Some(trace) = &trace { trace.record(crate::voice_timing::Stage::SpeakingActivation); }
                            if !self.activate_speaking(speech_gen).await {
                                return;
                            }
                            if let Some(trace) = &trace { trace.record(crate::voice_timing::Stage::SpeakingActivated); }
                            if !policy.skip_stop_all_for_bgm {
                                self.tts.stop_now();
                                if let Some(trace) = &trace { trace.record(crate::voice_timing::Stage::PreviousAudioStopSent); }
                            }
                            activated = true;
                        }
                        let output = player.get_or_insert_with(|| TurnPlayer::new(Arc::clone(&playback_cancelled)));
                        let (started, fault) = output.play_segment(first_audio, packets, trace.clone(), |at| async move {
                            if chunk == 0 {
                                if let Some(timing) = timing { self.record_qa_playback(timing, at, true).await; }
                            }
                        }).await;
                        backup = !started;
                        fault
                    }
                    Ok(Some(Err(reason))) => {
                        if !reason.starts_with("Fish Audio 返回了非 PCM 类型")
                            && !reason.starts_with("流式音频响应带有非 PCM 音频头")
                        {
                            offline_reason = Some(reason.clone());
                        }
                        Some(reason)
                    }
                    Ok(None) | Err(_) => {
                        let reason = format!("{engine} 未及时返回音频");
                        offline_reason = Some(reason.clone());
                        Some(reason)
                    }
                };
                if playback_cancelled() {
                    return;
                }
                if let Some(fault) = fault {
                    if let Some(timing) = timing {
                        timing.trace.provider(&req.provider)
                            .record(crate::voice_timing::Stage::StreamFailure);
                    }
                    streaming.store(false, Ordering::Release);
                    // Closing and draining precedes any fallback, including a
                    // failure before this sentence starts while the preceding
                    // sentence is still in the shared output queue.
                    if let Some(player) = player.take() {
                        if let Some(trace) = &trace { trace.record(crate::voice_timing::Stage::PlayerDrainStarted); }
                        let _ = player.finish().await;
                        if let Some(trace) = &trace { trace.record(crate::voice_timing::Stage::PlayerDrained); }
                    }
                    warn!(%engine, %fault, "TTS PCM stream failed");
                    let notice = if offline_reason.is_some() {
                        format!("{engine} 暂不可用，改用 Windows 离线语音。")
                    } else if backup {
                        format!("{engine} 流式播报失败，已切回常规语音。")
                    } else {
                        format!("{engine} 流式播报中断，后续内容改用常规语音。")
                    };
                    self.set_tts_notice(Some(notice)).await;
                } else if chunk == 0 {
                    self.set_tts_notice(None).await;
                }
            }

            if backup {
                let file_id = speech_gen.saturating_mul(100).saturating_add(chunk);
                let cancelled = Arc::clone(&playback_cancelled);
                let fallback = offline_reason.clone();
                let Ok(Some(prepared)) = tokio::task::spawn_blocking(move || {
                    (!cancelled()).then(|| {
                        if let Some(reason) = fallback {
                            let local_req = TtsSpeakRequest { provider: "local-sapi".to_string(), ..req };
                            let mut prepared = prepare_tts_audio(&local_req, file_id);
                            prepared.fallback_reason = Some(format!("{reason}，改用 Windows 离线语音"));
                            prepared
                        } else {
                            prepare_tts_audio(&req, file_id)
                        }
                    })
                })
                .await
                else {
                    return;
                };
                let can_play = if activated {
                    !playback_cancelled()
                } else {
                    self.activate_speaking(speech_gen).await
                };
                if !can_play {
                    if !prepared.persistent {
                        if let Some(path) = &prepared.path {
                            let _ = fs::remove_file(path);
                        }
                    }
                    return;
                }
                activated = true;
                if !self
                    .play_prepared_audio_and_wait_bounds(
                        prepared,
                        speech_gen,
                        70,
                        450,
                        30_000,
                        false,
                        "Streaming TTS fallback",
                        timing,
                    )
                    .await
                {
                    return;
                }
            }
            chunk += 1;
        }
        if let Some(player) = player {
            if let Err(error) = player.finish().await {
                warn!(%error, "Fish PCM output failed at end of turn");
                self.set_tts_notice(Some("Fish Audio 播放中断，本轮剩余内容请看文字。".into())).await;
            }
        }
    }

    /// Bailian accepts incremental text in a single duplex task. Keep its PCM
    /// stream and waveOut device alive across sentence boundaries.
    #[cfg(windows)]
    async fn play_bailian_turn(
        &self,
        base_req: TtsSpeakRequest,
        first: String,
        sentences: tokio::sync::mpsc::UnboundedReceiver<String>,
        speech_gen: u64,
        timing: Option<&ReplyTiming>,
        has_bgm: bool,
    ) {
        use crate::audio::fish_stream::{self, CancelCheck};
        use crate::audio::tts::FISH_FIRST_AUDIO_TIMEOUT;
        let generation = Arc::clone(&self.speech_generation);
        let cancelled: CancelCheck = Arc::new(move || generation.load(Ordering::SeqCst) != speech_gen);
        let input_cancelled = Arc::clone(&cancelled);
        let (text_tx, text_rx) = tokio::sync::mpsc::channel(4);
        // Retain text only for an all-or-nothing fallback before output starts.
        // No uncertain suffix is replayed after any PCM has been submitted.
        let input = tokio::spawn(forward_bailian_text(first, sentences, text_tx, input_cancelled));
        let trace = timing.map(|timing| timing.trace.provider(bailian::PROVIDER));
        let mut packets = fish_stream::start_bailian_turn(base_req.clone(), text_rx, Arc::clone(&cancelled), trace);
        let first = {
            let wait = tokio::time::timeout(FISH_FIRST_AUDIO_TIMEOUT, packets.recv());
            tokio::pin!(wait);
            loop {
                tokio::select! {
                    packet = &mut wait => break packet,
                    _ = tokio::time::sleep(Duration::from_millis(10)) => {
                        if cancelled() { input.abort(); return; }
                    }
                }
            }
        };
        let mut pending_packets = Some(packets);
        if cancelled() { input.abort(); return; }
        let mut played = false;
        let fault = match first {
            Ok(Some(Ok(first))) => {
                if !has_bgm {
                    if !self.activate_speaking(speech_gen).await { input.abort(); return; }
                    self.tts.stop_now();
                }
                let stop = Arc::clone(&cancelled);
                let packets = pending_packets.take().unwrap();
                let (started_tx, started_rx) = tokio::sync::oneshot::channel();
                let player = tokio::task::spawn_blocking(move || fish_stream::play(first, packets, stop, |at| {
                    let _ = started_tx.send(at);
                }));
                if let Ok(at) = started_rx.await {
                    played = true;
                    if let Some(timing) = timing { self.record_qa_playback(timing, at, false).await; }
                }
                match player.await {
                    Ok(Ok(())) if played => None,
                    Ok(Ok(())) => Some("百炼 PCM 播放没有开始".to_string()),
                    Ok(Err(error)) => Some(error),
                    Err(_) => Some("百炼 PCM 播放任务失败".to_string()),
                }
            }
            Ok(Some(Err(error))) => Some(error),
            _ => Some("百炼未及时返回音频".to_string()),
        };
        if cancelled() { input.abort(); return; }
        let Some(fault) = fault else {
            input.abort();
            self.set_tts_notice(None).await;
            return;
        };
        if let Some(timing) = timing {
            timing.trace.provider(bailian::PROVIDER).record(crate::voice_timing::Stage::StreamFailure);
        }
        if !bailian_needs_whole_reply_fallback(played, cancelled()) {
            input.abort();
            if cancelled() { return; }
            self.set_tts_notice(Some("百炼流式播报中断，本轮剩余内容请看文字。".into())).await;
            return;
        }
        drop(pending_packets);
        self.set_tts_notice(Some("百炼暂不可用，改用 Windows 离线语音。".into())).await;
        let Ok(Some(text)) = input.await else { return };
        if cancelled() || text.trim().is_empty() { return; }
        let local_req = TtsSpeakRequest { text, provider: "local-sapi".into(), ..base_req };
        let stop = Arc::clone(&cancelled);
        let prepared = tokio::task::spawn_blocking(move || {
            if stop() { return None; }
            let mut prepared = prepare_tts_audio(&local_req, speech_gen.saturating_mul(100));
            prepared.fallback_reason = Some(fault);
            Some(prepared)
        }).await;
        let Ok(Some(prepared)) = prepared else { return };
        if !has_bgm && !self.activate_speaking(speech_gen).await {
            if !prepared.persistent {
                if let Some(path) = prepared.path { let _ = fs::remove_file(path); }
            }
            return;
        }
        let _ = self.play_prepared_audio_and_wait_bounds(prepared, speech_gen, 70, 450, 30_000,
            false, "Bailian turn fallback", timing).await;
    }

    /// 构造强制本地 SAPI 的播报请求：严禁经过 companion_tts_config / make_tts_request_from_config，
    /// 确保未授权云 TTS 的来源（即使当前角色为 Custom 或配置了 Fish/Bailian）零密钥、零远程端点、零外呼。
    pub(super) fn build_local_sapi_announcer_request(
        text: &str,
        tone: PersonaTone,
    ) -> TtsSpeakRequest {
        TtsSpeakRequest {
            text: text.to_string(),
            provider: "local-sapi".into(),
            voice: String::new(),
            base_url: String::new(),
            model: String::new(),
            api_key: None,
            tone,
            persistent_cache: false,
        }
    }

    pub(super) async fn build_announcer_tts_request(
        &self,
        text: &str,
        local_tts_only: bool,
    ) -> TtsSpeakRequest {
        if local_tts_only {
            let tone = self.state.read().await.persona_config.tone.clone();
            Self::build_local_sapi_announcer_request(text, tone)
        } else {
            self.build_tts_request(text, false).await
        }
    }

    pub(super) fn announcer_channel_idle(&self, s: &SnapshotStatus) -> bool {
        matches!(
            s.voice_phase,
            VoicePhase::Listening | VoicePhase::Idle | VoicePhase::Interrupted
        ) && self.announcer_channel_safe_while_speaking(s)
    }

    pub(super) fn announcer_channel_safe_while_speaking(&self, s: &SnapshotStatus) -> bool {
        !self.qa_in_flight.load(Ordering::Acquire)
            && !self.mic_flags.recording.load(Ordering::Acquire)
            && !self.mic_flags.ptt_held.load(Ordering::Acquire)
            && s.pending_tool_approval.is_none()
            && !(s.coop_voice_active && s.audio_config.auto_protect_coop_voice)
            && !s.media_status.playing
            && !self.tts.music_state().is_some_and(|m| !m.paused)
            && self.pbz.try_lock().is_ok_and(|t| !t.boss_active())
    }

    /// 播报官专用发声通道：独立门禁、原子 CAS 抢占（绝不覆盖并发发声者）、不 stop_now / 不抢 BGM，
    /// 起声时推原生电影字幕（同一播放 ID），结束/失败/打断精准清理。
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn speak_announcer_text(
        &self,
        text: &str,
        playback_id: &str,
        expected_revision: u64,
        cancel_gen: u64,
        batch_id: Option<u64>,
        local_tts_only: bool,
        source: (&str, &str),
    ) -> AnnouncerSpeakOutcome {
        self.announcer_speak_reserved(
            text,
            playback_id,
            Some(expected_revision),
            cancel_gen,
            batch_id,
            local_tts_only,
            Some(source),
            false,
        )
        .await
    }

    /// 测试播报：绕过 enabled / desktop_mode，但严格保留战斗 / PvP / 静音档 / 通道空闲保护。
    pub(super) async fn speak_announcer_text_test(
        &self,
        text: &str,
        playback_id: &str,
        expected_revision: u64,
        cancel_gen: u64,
        batch_id: Option<u64>,
    ) -> AnnouncerSpeakOutcome {
        self.announcer_speak_reserved(
            text,
            playback_id,
            Some(expected_revision),
            cancel_gen,
            batch_id,
            false,
            None,
            true,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn announcer_speak_reserved(
        &self,
        text: &str,
        playback_id: &str,
        expected_revision: Option<u64>,
        cancel_gen: u64,
        batch_id: Option<u64>,
        local_tts_only: bool,
        source: Option<(&str, &str)>,
        is_test: bool,
    ) -> AnnouncerSpeakOutcome {
        let valid = |s: &SnapshotStatus| -> bool {
            let now = crate::pipeline::announcer::now_ms();
            if is_test {
                expected_revision.is_none_or(|rev| s.announcer.config.revision == rev)
                    && crate::pipeline::announcer::test_gate_allows(s, now).is_ok()
            } else {
                match expected_revision {
                    Some(rev) => self.announcer_gate_ok(s, rev),
                    None => true,
                }
            }
        };

        // 参照 speak_dice：持锁确认空闲后原子 CAS 抢占 speech_generation，绝不用 fetch_add 误抢其它发声者。
        let speech_gen = {
            let expected = self.speech_generation.load(Ordering::SeqCst);
            let s = self.state.read().await;
            if self.announcer.cancel_gen() != cancel_gen {
                return AnnouncerSpeakOutcome::Cancelled;
            }
            if !self.announcer_channel_idle(&s) {
                return AnnouncerSpeakOutcome::Busy;
            }
            if !valid(&s) {
                return AnnouncerSpeakOutcome::Cancelled;
            }
            if !self.synthetic && crate::pipeline::announcer::input::probe().locked {
                return AnnouncerSpeakOutcome::Cancelled;
            }
            let next = expected.wrapping_add(1);
            if self
                .speech_generation
                .compare_exchange(expected, next, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return AnnouncerSpeakOutcome::Busy;
            }
            self.announcer_speech_generation.store(next, Ordering::Release);
            next
        };

        // 合成前重读同步权威配置：核验代次、batch_id、来源与云 TTS 权限未被下调，下调则立即中止绝不外呼。
        let Some(effective_local_tts_only) = self.announcer_pre_tts_policy(
            expected_revision,
            cancel_gen,
            batch_id,
            source,
            local_tts_only,
            is_test,
        ) else {
            let _ = self.announcer_speech_generation.compare_exchange(
                speech_gen,
                0,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            return AnnouncerSpeakOutcome::Cancelled;
        };

        // 合成/离线运行时没有真实音频设备：门禁与合成前权威复核通过即视为已播（测试夹具用）。
        if self.synthetic {
            let _ = self.announcer_speech_generation.compare_exchange(
                speech_gen,
                0,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            return AnnouncerSpeakOutcome::Played;
        }
        if !self.activate_announcer_speaking(speech_gen, cancel_gen).await {
            let _ = self.announcer_speech_generation.compare_exchange(
                speech_gen,
                0,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            self.finish_speaking_if_current(speech_gen).await;
            return AnnouncerSpeakOutcome::Busy;
        }

        // 异步激活后、真正发起 TTS 合成前再次重读权威配置，封死激活期间的权限下调窗口。
        let Some(effective_local_tts_only) = self.announcer_pre_tts_policy(
            expected_revision,
            cancel_gen,
            batch_id,
            source,
            effective_local_tts_only,
            is_test,
        ) else {
            self.announcer_playback_finished(playback_id);
            self.finish_speaking_if_current(speech_gen).await;
            return AnnouncerSpeakOutcome::Cancelled;
        };

        let request = self
            .build_announcer_tts_request(text, effective_local_tts_only)
            .await;
        // P0-4：把最终权威权限/代次/batch_id 校验下沉到 spawn_blocking 闭包内、实际发起外呼的前一刻，
        // 若排队期间发生撤权或云 TTS 权限下调，立即返回 None 取消、零云端外呼。
        let announcer_ctrl = Arc::clone(&self.announcer);
        let speech_gen_atomic = Arc::clone(&self.speech_generation);
        let owned_source = source.map(|(k, id)| (k.to_string(), id.to_string()));
        let prepared = tokio::task::spawn_blocking(move || {
            prepare_announcer_tts_guarded(
                &announcer_ctrl,
                &speech_gen_atomic,
                speech_gen,
                expected_revision,
                cancel_gen,
                batch_id,
                owned_source
                    .as_ref()
                    .map(|(k, id)| (k.as_str(), id.as_str())),
                effective_local_tts_only,
                is_test,
                request,
                prepare_tts_audio,
            )
        })
        .await;
        let prep = match prepared {
            Ok(Some(p)) => p,
            Ok(None) => {
                self.announcer_playback_finished(playback_id);
                self.finish_speaking_if_current(speech_gen).await;
                return AnnouncerSpeakOutcome::Cancelled;
            }
            Err(_) => {
                self.announcer_playback_finished(playback_id);
                self.finish_speaking_if_current(speech_gen).await;
                return AnnouncerSpeakOutcome::Failed;
            }
        };

        // 播放前（第 4 次）复核权限、状态、revision、cancel_gen、锁屏与 speech_generation；
        // 严禁持 state.read() 锁调用 finish_speaking_if_current（内部会抢 state.write() 造成死锁）。
        let still_valid = {
            let s = self.state.read().await;
            self.speech_generation.load(Ordering::SeqCst) == speech_gen
                && self.announcer.cancel_gen() == cancel_gen
                && valid(&s)
                && self.announcer_channel_safe_while_speaking(&s)
                && (self.synthetic || !crate::pipeline::announcer::input::probe().locked)
        };
        if !still_valid {
            if !prep.persistent
                && let Some(ref p) = prep.path
            {
                let _ = fs::remove_file(p);
            }
            self.announcer_playback_finished(playback_id);
            self.finish_speaking_if_current(speech_gen).await;
            return AnnouncerSpeakOutcome::Cancelled;
        }

        let Some((play_gen, outcome, playback_done_rx)) =
            self.start_announcer_prepared_audio(prep, speech_gen).await
        else {
            self.announcer_playback_finished(playback_id);
            self.finish_speaking_if_current(speech_gen).await;
            return AnnouncerSpeakOutcome::Cancelled;
        };
        if outcome.playback_started_at.is_none() {
            let _ = self.announcer_play_gen.compare_exchange(
                play_gen,
                0,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            self.announcer_playback_finished(playback_id);
            self.finish_speaking_if_current(speech_gen).await;
            return AnnouncerSpeakOutcome::Failed;
        }
        // 起声：推原生电影字幕（同一播放 ID）；按真实音频播放结束/取消回执清字幕，估时仅作上限兜底。
        self.announcer_playback_started(playback_id, text);
        let max_wait_ms = (outcome.duration_ms + 300).clamp(900, 30_000);
        wait_for_playback_done_or_cancel(
            &self.speech_generation,
            speech_gen,
            playback_done_rx,
            max_wait_ms,
        )
        .await;
        let _ = self.announcer_play_gen.compare_exchange(
            play_gen,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
        self.announcer_playback_finished(playback_id);
        let still_current = self.speech_generation.load(Ordering::SeqCst) == speech_gen
            && self.announcer.cancel_gen() == cancel_gen;
        self.finish_speaking_if_current(speech_gen).await;
        if still_current {
            AnnouncerSpeakOutcome::Played
        } else {
            AnnouncerSpeakOutcome::Cancelled
        }
    }

    async fn start_announcer_prepared_audio(
        &self,
        prep: crate::audio::PreparedTtsAudio,
        speech_gen: u64,
    ) -> Option<(
        u64,
        crate::audio::TtsPlayOutcome,
        tokio::sync::oneshot::Receiver<()>,
    )> {
        let tts = Arc::clone(&self.tts);
        let cur = tts.playback_generation();
        if self.speech_generation.load(Ordering::SeqCst) != speech_gen {
            if let Some(path) = prep.path.filter(|_| !prep.persistent) {
                let _ = fs::remove_file(path);
            }
            return None;
        }
        let Some(play_gen) = tts.claim_playback(cur) else {
            if let Some(path) = prep.path.filter(|_| !prep.persistent) {
                let _ = fs::remove_file(path);
            }
            return None;
        };
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        self.announcer_play_gen.store(play_gen, Ordering::Release);
        let outcome = tokio::task::spawn_blocking(move || {
            tts.play_prepared_audio_with_done(prep, Some(play_gen), Some(done_tx))
        })
        .await
        .unwrap_or_else(|e| crate::audio::TtsPlayOutcome {
            engine_label: "error".to_string(),
            voice_used: String::new(),
            duration_ms: 1200,
            playback_started_at: None,
            fallback_reason: Some(e.to_string()),
        });
        if self.speech_generation.load(Ordering::SeqCst) == speech_gen {
            Some((play_gen, outcome, done_rx))
        } else {
            let _ = self.announcer_play_gen.compare_exchange(
                play_gen,
                0,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
            None
        }
    }

    async fn activate_announcer_speaking(&self, speech_gen: u64, cancel_gen: u64) -> bool {
        if !self.frame_playback_valid().await {
            return false;
        }
        let (duck_enabled, duck_pct) = {
            let mut guard = self.state.write().await;
            if self.speech_generation.load(Ordering::SeqCst) != speech_gen
                || self.announcer.cancel_gen() != cancel_gen
            {
                return false;
            }
            if !self.announcer_channel_idle(&guard) {
                return false;
            }
            self.tts.set_music_volume(0.20);
            self.mic_flags.suppress_auto_vad.store(true, Ordering::Relaxed);
            guard.voice_phase = VoicePhase::Speaking;
            let _ = self.events_tx.send(CoreEvent::VoicePhaseChanged {
                phase: VoicePhase::Speaking,
                mic_level: guard.mic_level,
            });
            (
                guard.audio_config.audio_ducking_enabled,
                guard.audio_config.ducking_percent,
            )
        };
        if duck_enabled
            && let Some(pid) = *self.attached_pid.read().await
        {
            let _ = self.ducker.lock().await.duck_pid(pid, duck_pct);
        }
        self.speech_generation.load(Ordering::SeqCst) == speech_gen
            && self.announcer.cancel_gen() == cancel_gen
    }

    pub(super) async fn speak_with_ducking(&self, text: &str, persistent_cache: bool) {
        self.speak_with_ducking_and_bgm(text, persistent_cache, None)
            .await;
    }

    pub(super) async fn preview_persona_voice(&self, tone: PersonaTone) -> Result<(), &'static str> {
        let sample_tone = tone.clone();
        let line = tokio::task::spawn_blocking(move || pick_sample_line(&sample_tone))
            .await
            .map_err(|err| command_failure("voice_preview_failed", err.to_string()))?;
        self.yield_proactive_speech_to_player().await;
        let speech_gen = self.begin_speaking_with_ducking().await;
        let request = self.build_tts_request_for_persona(&line, true, Some(tone)).await;
        #[cfg(windows)]
        if request.provider == bailian::PROVIDER && !has_persistent_cache_hit(&request) {
            let runtime = self.clone();
            tokio::spawn(async move {
                let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                drop(tx);
                let request = TtsSpeakRequest { persistent_cache: false, ..request };
                runtime
                    .play_pcm_sentences(request, line, rx, speech_gen, None, false)
                    .await;
                runtime.finish_speaking_if_current(speech_gen).await;
            });
            return Ok(());
        }
        let prep = match tokio::task::spawn_blocking(move || prepare_tts_audio(&request, speech_gen)).await {
            Ok(prep) => prep,
            Err(err) => {
                self.finish_speaking_if_current(speech_gen).await;
                return Err(command_failure("voice_preview_failed", err.to_string()));
            }
        };
        let Some(outcome) = self.start_prepared_audio(prep, speech_gen).await else {
            return Ok(());
        };
        self.set_tts_notice(outcome.fallback_reason).await;
        if outcome.playback_started_at.is_none() {
            self.finish_speaking_if_current(speech_gen).await;
            return Err("voice_preview_failed");
        }
        let runtime = self.clone();
        tokio::spawn(async move {
            let wait_ms = (outcome.duration_ms + 300).clamp(900, 30_000);
            sleep_unless_cancelled(&runtime.speech_generation, speech_gen, wait_ms).await;
            runtime.finish_speaking_if_current(speech_gen).await;
            runtime.refresh_prewarm_progress_and_emit().await;
        });
        Ok(())
    }

    pub(super) async fn speak_with_ducking_and_bgm(
        &self,
        text: &str,
        persistent_cache: bool,
        bgm: Option<(std::path::PathBuf, u16)>,
    ) {
        // 任何语音播报都算一次「活跃」：闲置闲聊靠它自然拉开两次搭话的间隔。
        *self.last_activity_at.lock().await = Instant::now();
        let speech_gen = self.begin_speaking_with_ducking().await;
        self.narrate_reserved(text, persistent_cache, bgm, speech_gen).await;
    }

    // Only cancel the narration reserved for this board. Never interrupt an
    // unrelated answer or clear a tool approval when editing a die.
    pub(super) fn stop_dice_voice(&self) {
        let id = self.dice_speech_generation.swap(0, Ordering::AcqRel);
        if id == 0 { return; }
        let next = id.wrapping_add(1);
        if self.speech_generation.compare_exchange(id, next, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return;
        }
        self.mic_flags.suppress_auto_vad.store(false, Ordering::Relaxed);
        self.tts.stop_now();
        self.tts.set_music_volume(1.0);
        let rt = self.clone();
        tokio::spawn(async move { rt.finish_speech_interrupt(next).await; });
    }

    pub(super) async fn speak_dice(
        &self, text: &str, report_at: Option<u64>, expected: u64, game_epoch: u64,
    ) {
        let id = expected.wrapping_add(1);
        {
            let state = self.state.read().await;
            if self.vault_epoch.load(Ordering::SeqCst) != game_epoch { return; }
            if let Some(at) = report_at {
                if state.dice.as_ref().is_none_or(|r| r.at != at || r.spoken != text)
                    || now_epoch_ms().saturating_sub(at) >= 90_000
                { return; }
            }
            if self.speech_generation.compare_exchange(expected, id, Ordering::SeqCst, Ordering::SeqCst).is_err()
            { return; }
            self.dice_speech_generation.store(id, Ordering::Release);
        }
        #[cfg(test)]
        if self.synthetic { return; }
        if !self.activate_speaking(id).await {
            let _ = self.dice_speech_generation.compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire);
            return;
        }
        *self.last_activity_at.lock().await = Instant::now();
        self.narrate_reserved(text, false, None, id).await;
    }

    async fn narrate_reserved(&self, text: &str, persistent_cache: bool,
        bgm: Option<(std::path::PathBuf, u16)>, speech_gen: u64,
    ) {
        if self.speech_generation.load(Ordering::SeqCst) != speech_gen { return; }
        let has_bgm = if let Some((bgm_path, bgm_vol)) = bgm {
            self.tts.start_bgm(bgm_path, bgm_vol);
            true
        } else {
            false
        };
        let base_req = self.build_tts_request(text, persistent_cache).await;
        let chunks = if persistent_cache {
            vec![text.to_string()]
        } else {
            let parts = split_tts_sentences(text);
            if parts.is_empty() {
                vec![text.to_string()]
            } else {
                parts
            }
        };

        let runtime = self.clone();
        tokio::spawn(async move {
            #[cfg(windows)]
            let uses_pcm =
                pcm_playback_policy(&base_req.provider, persistent_cache, cfg!(windows), has_bgm)
                    .uses_pcm;
            #[cfg(not(windows))]
            let uses_pcm = false;

            if uses_pcm {
                #[cfg(windows)]
                {
                    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                    let mut chunks = chunks.into_iter();
                    let first = chunks.next().expect("narration always contains a chunk");
                    for chunk in chunks {
                        let _ = tx.send(chunk);
                    }
                    drop(tx);
                    runtime
                        .play_pcm_sentences(base_req, first, rx, speech_gen, None, has_bgm)
                        .await;
                }
            } else if chunks.len() <= 1 {
                // Keep the BGM lane alive, just as in chunked narration. The general
                // synthesize_and_play helper sends Stop and would close both aliases.
                let prepared =
                    tokio::task::spawn_blocking(move || prepare_tts_audio(&base_req, speech_gen))
                        .await;
                let Ok(prepared) = prepared else {
                    if runtime.speech_generation.load(Ordering::SeqCst) == speech_gen {
                        runtime.tts.stop_bgm();
                        runtime.finish_speaking_if_current(speech_gen).await;
                    }
                    return;
                };
                if !runtime
                    .play_prepared_audio_and_wait_bounds(
                        prepared,
                        speech_gen,
                        300,
                        900,
                        30_000,
                        true,
                        "TTS narration",
                        None,
                    )
                    .await
                {
                    return;
                }
            } else {
                // Pipelined sentence-chunked playback: prefetch chunk[i+1] while chunk[i] plays.
                let first_req = TtsSpeakRequest {
                    text: chunks[0].clone(),
                    ..base_req.clone()
                };
                let first_id = speech_gen.saturating_mul(100);
                let mut current_prepared = match tokio::task::spawn_blocking(move || {
                    prepare_tts_audio(&first_req, first_id)
                })
                .await
                {
                    Ok(p) => Some(p),
                    Err(_) => None,
                };

                for idx in 0..chunks.len() {
                    if runtime.speech_generation.load(Ordering::SeqCst) != speech_gen {
                        if let Some(ref p) = current_prepared {
                            if !p.persistent {
                                if let Some(ref path) = p.path {
                                    let _ = fs::remove_file(path);
                                }
                            }
                        }
                        return;
                    }

                    let next_handle = if idx + 1 < chunks.len() {
                        let next_req = TtsSpeakRequest {
                            text: chunks[idx + 1].clone(),
                            ..base_req.clone()
                        };
                        let next_id = speech_gen
                            .saturating_mul(100)
                            .saturating_add((idx + 1) as u64);
                        Some(tokio::task::spawn_blocking(move || {
                            prepare_tts_audio(&next_req, next_id)
                        }))
                    } else {
                        None
                    };

                    if let Some(prep) = current_prepared.take() {
                        let pad_ms = if idx + 1 == chunks.len() { 260 } else { 90 };
                        let tag = format!("TTS chunk {}/{}", idx + 1, chunks.len());
                        if !runtime
                            .play_prepared_audio_and_wait(prep, speech_gen, pad_ms, idx == 0, &tag)
                            .await
                        {
                            if let Some(nh) = next_handle {
                                if let Ok(p) = nh.await {
                                    if !p.persistent {
                                        if let Some(ref path) = p.path {
                                            let _ = fs::remove_file(path);
                                        }
                                    }
                                }
                            }
                            return;
                        }
                    }

                    if let Some(nh) = next_handle {
                        current_prepared = nh.await.ok();
                    }
                }
            }

            if has_bgm {
                if !sleep_unless_cancelled(&runtime.speech_generation, speech_gen, 1_200).await {
                    return;
                }
                runtime.tts.stop_bgm_fade();
            }
            runtime.finish_speaking_if_current(speech_gen).await;
        });
    }
}

/// 阻塞线程内 TTS 合成前的最终权威策略守卫：在真正发起云端或本地合成的前一刻同步核验代次、
/// `speech_generation`、`batch_id` 与 `allow_cloud_tts`，失效则立刻返回 `None`，保证零云端外呼。
#[allow(clippy::too_many_arguments)]
fn prepare_announcer_tts_guarded<F, T>(
    announcer: &announcer::Control,
    speech_generation: &AtomicU64,
    speech_gen: u64,
    expected_revision: Option<u64>,
    cancel_gen: u64,
    batch_id: Option<u64>,
    source: Option<(&str, &str)>,
    initial_local_tts_only: bool,
    is_test: bool,
    request: TtsSpeakRequest,
    prepare_fn: F,
) -> Option<T>
where
    F: FnOnce(&TtsSpeakRequest, u64) -> T,
{
    if speech_generation.load(Ordering::SeqCst) != speech_gen {
        return None;
    }
    let effective_local = announcer.check_pre_tts_sync(
        expected_revision,
        cancel_gen,
        batch_id,
        source,
        initial_local_tts_only,
        is_test,
    )?;
    if effective_local && !request.provider.eq_ignore_ascii_case("local-sapi") {
        return None;
    }
    Some(prepare_fn(&request, speech_gen))
}

/// 等待音频真实播放结束/取消回执；`max_wait_ms` 仅作上限兜底，绝不硬等满估时。
async fn wait_for_playback_done_or_cancel(
    speech_generation: &AtomicU64,
    expected_gen: u64,
    done_rx: tokio::sync::oneshot::Receiver<()>,
    max_wait_ms: u64,
) {
    tokio::select! {
        _ = done_rx => {}
        _ = sleep_unless_cancelled(speech_generation, expected_gen, max_wait_ms) => {}
    }
}

#[cfg(test)]
mod dice_delivery_tests {
    use super::*;

    #[tokio::test]
    async fn dismiss_only_the_current_board_and_its_own_narration() {
        let rt = JarvisRuntime::new_synthetic();
        let r = rt.handle_command(CoreCommand::Dice(dice::Board {
            mode: "normal".into(), faces: "1153".into(), ..Default::default()
        })).await.unwrap().dice.unwrap();
        rt.speech_generation.store(7, Ordering::SeqCst);
        let snapshot = rt.state.read().await.clone();
        assert!(rt.dice_input("新开一局", &snapshot, false, 6).await);
        assert_eq!(rt.state.read().await.dice.as_ref().unwrap().board.faces, "1153");
        rt.dice_speech_generation.store(7, Ordering::SeqCst);
        assert!(rt.handle_command(CoreCommand::DismissDice(r.at - 1)).await.unwrap().dice.is_some());
        assert_eq!(rt.speech_generation.load(Ordering::SeqCst), 7);
        assert!(rt.handle_command(CoreCommand::DismissDice(r.at)).await.unwrap().dice.is_none());
        assert_eq!(rt.speech_generation.load(Ordering::SeqCst), 8);
        rt.speak_dice(&r.spoken, Some(r.at), 8, rt.vault_epoch.load(Ordering::SeqCst)).await;
        assert_eq!(rt.speech_generation.load(Ordering::SeqCst), 8);
        rt.dice_speech_generation.store(7, Ordering::SeqCst);
        rt.stop_dice_voice();
        assert_eq!(rt.speech_generation.load(Ordering::SeqCst), 8);
    }

    #[tokio::test]
    async fn dice_notices_never_replace_a_newer_turn_or_survive_a_switch() {
        let rt = JarvisRuntime::new_synthetic();
        let epoch = rt.vault_epoch.load(Ordering::SeqCst);
        let g = rt.speech_generation.load(Ordering::SeqCst);
        rt.speak_dice("上一手已过期", None, g, epoch).await;
        assert_eq!(rt.dice_speech_generation.load(Ordering::SeqCst), g + 1);
        rt.stop_dice_voice();
        let current = rt.speech_generation.load(Ordering::SeqCst);
        assert_eq!(current, g + 2);
        rt.speak_dice("旧冲突", None, g, epoch).await;
        rt.vault_epoch.fetch_add(1, Ordering::SeqCst);
        rt.speak_dice("旧对手", None, current, epoch).await;
        assert_eq!(rt.speech_generation.load(Ordering::SeqCst), current);
        assert_eq!(rt.dice_speech_generation.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn announcer_local_tts_only_never_routes_to_cloud_under_custom_bailian_or_fish() {
        let rt = JarvisRuntime::new_synthetic();
        {
            let mut s = rt.state.write().await;
            s.persona_config.tone = PersonaTone::Custom;
            s.persona_config.custom_companion = Some(crate::protocol::CustomCompanion {
                name: "自定义搭档".into(),
                fish_voice_id: "0123456789abcdef0123456789abcdef".into(),
                artwork_id: "abcdef0123456789abcdef0123456789".into(),
            });
            s.advanced_settings.api.tts_provider = bailian::PROVIDER.into();
            s.advanced_settings.api.tts_base_url = "https://cloud-tts.invalid".into();
            s.advanced_settings.api.character_voice_providers.insert(
                PersonaTone::GentleBuddy.as_id().to_string(),
                CompanionVoiceProvider::Bailian,
            );
            s.advanced_settings.api.character_voice_providers.insert(
                PersonaTone::TsundereTease.as_id().to_string(),
                CompanionVoiceProvider::Fish,
            );
        }

        // Custom 角色下 local_tts_only=true 绝不被 companion_tts_config 覆盖回 fish-tts。
        let req_custom = rt.build_announcer_tts_request("微信来了两条新消息。", true).await;
        assert_eq!(req_custom.provider, "local-sapi");
        assert!(req_custom.voice.is_empty());
        assert!(req_custom.base_url.is_empty());
        assert!(req_custom.model.is_empty());
        assert!(req_custom.api_key.is_none());
        assert!(!req_custom.persistent_cache);

        // Bailian / Fish 角色覆盖下 local_tts_only=true 同样纯本地零外呼。
        for tone in [PersonaTone::GentleBuddy, PersonaTone::TsundereTease] {
            rt.state.write().await.persona_config.tone = tone;
            let req = rt.build_announcer_tts_request("微信来了新消息。", true).await;
            assert_eq!(req.provider, "local-sapi");
            assert!(req.voice.is_empty());
            assert!(req.base_url.is_empty());
            assert!(req.model.is_empty());
            assert!(req.api_key.is_none());
        }
    }

    #[tokio::test]
    async fn announcer_speak_respects_busy_guards_and_never_hijacks_speech_generation() {
        let rt = JarvisRuntime::new_synthetic();
        {
            let mut s = rt.state.write().await;
            s.running = true;
            s.announcer.config.enabled = true;
            s.announcer.config.desktop_mode_enabled = true;
        }
        let rev = rt.state.read().await.announcer.config.revision;
        let cancel_gen = rt.announcer.cancel_gen();
        let initial_gen = rt.speech_generation.load(Ordering::SeqCst);

        // qa_in_flight -> Busy，不推进 speech_generation。
        rt.qa_in_flight.store(true, Ordering::Release);
        assert_eq!(
            rt.speak_announcer_text("hello", "p1", rev, cancel_gen, None, true, ("hook", "codex")).await,
            AnnouncerSpeakOutcome::Busy
        );
        assert_eq!(rt.speech_generation.load(Ordering::SeqCst), initial_gen);
        rt.qa_in_flight.store(false, Ordering::Release);

        // recording -> Busy。
        rt.mic_flags.recording.store(true, Ordering::Release);
        assert_eq!(
            rt.speak_announcer_text("hello", "p2", rev, cancel_gen, None, true, ("hook", "codex")).await,
            AnnouncerSpeakOutcome::Busy
        );
        rt.mic_flags.recording.store(false, Ordering::Release);

        // ptt_held -> Busy。
        rt.mic_flags.ptt_held.store(true, Ordering::Release);
        assert_eq!(
            rt.speak_announcer_text("hello", "p3", rev, cancel_gen, None, true, ("hook", "codex")).await,
            AnnouncerSpeakOutcome::Busy
        );
        rt.mic_flags.ptt_held.store(false, Ordering::Release);

        // coop_voice_active && auto_protect_coop_voice -> Busy。
        {
            let mut s = rt.state.write().await;
            s.coop_voice_active = true;
            s.audio_config.auto_protect_coop_voice = true;
        }
        assert_eq!(
            rt.speak_announcer_text("hello", "p4", rev, cancel_gen, None, true, ("hook", "codex")).await,
            AnnouncerSpeakOutcome::Busy
        );
        assert_eq!(rt.speech_generation.load(Ordering::SeqCst), initial_gen);

        // P0-4：合成前重读权威配置，云 TTS 权限下调时必须直接中止绝不外呼。
        {
            let mut s = rt.state.write().await;
            s.coop_voice_active = false;
        }
        let mut cfg = rt.announcer_test_config().await;
        cfg.enabled = true;
        cfg.desktop_mode_enabled = true;
        cfg.win_notify_enabled = true;
        cfg.win_notify_apps[0].allow_cloud_tts = false;
        rt.announcer_test_set_config(cfg).await;
        let rev2 = rt.announcer_test_config().await.revision;
        let cg2 = rt.announcer.cancel_gen();
        assert_eq!(
            rt.announcer_pre_tts_policy(Some(rev2), cg2, None, Some(("win_notify", "Weixin")), false, false),
            None,
            "云 TTS 权限被下调后合成前复核必须直接拒绝"
        );
        assert_eq!(
            rt.announcer_pre_tts_policy(Some(rev2), cg2, None, Some(("win_notify", "Weixin")), true, false),
            Some(true),
            "本地 SAPI 请求仍允许继续"
        );
    }

    #[tokio::test]
    async fn blocking_tts_guard_blocks_cloud_call_after_barrier_revocation() {
        let rt = JarvisRuntime::new_synthetic();
        {
            let mut s = rt.state.write().await;
            s.running = true;
        }
        let mut apps = crate::protocol::AnnouncerConfig::default().win_notify_apps;
        apps[0].allow_cloud_tts = true;
        rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
            expected_revision: 0,
            patch: serde_json::json!({
                "enabled": true,
                "desktop_mode_enabled": true,
                "win_notify_enabled": true,
                "win_notify_apps": apps,
            }),
        })
        .await
        .unwrap();

        let rev = rt.announcer_test_config().await.revision;
        let cancel_gen = rt.announcer.cancel_gen();
        let speech_gen = rt.speech_generation.load(Ordering::SeqCst);
        let batch_id = 42u64;
        {
            let cfg = rt.announcer_test_config().await;
            rt.announcer.sync_policy_snapshot(&cfg, Some(batch_id));
        }

        let entered = Arc::new(std::sync::Barrier::new(2));
        let release = Arc::new(std::sync::Barrier::new(2));
        let cloud_calls = Arc::new(AtomicUsize::new(0));

        let announcer_ctrl = Arc::clone(&rt.announcer);
        let speech_gen_atomic = Arc::clone(&rt.speech_generation);
        let entered_bg = Arc::clone(&entered);
        let release_bg = Arc::clone(&release);
        let calls_bg = Arc::clone(&cloud_calls);

        let blocking_task = tokio::task::spawn_blocking(move || {
            // 模拟已排队进入阻塞线程、即将发起云 TTS 外呼的前一刻。
            entered_bg.wait();
            release_bg.wait();
            let cloud_req = TtsSpeakRequest {
                text: "微信来了新消息。".into(),
                provider: "fish-tts".into(),
                voice: "v1".into(),
                base_url: "https://cloud.invalid".into(),
                model: "s2.1".into(),
                api_key: Some("fake-key".into()),
                tone: PersonaTone::GentleBuddy,
                persistent_cache: false,
            };
            prepare_announcer_tts_guarded(
                &announcer_ctrl,
                &speech_gen_atomic,
                speech_gen,
                Some(rev),
                cancel_gen,
                Some(batch_id),
                Some(("win_notify", "Weixin")),
                false,
                false,
                cloud_req,
                move |_req, _g| {
                    calls_bg.fetch_add(1, Ordering::SeqCst);
                    "fake-cloud-audio"
                },
            )
        });

        // 等阻塞任务进入排队点，立刻下调 allow_cloud_tts = false。
        entered.wait();
        let mut downgraded = rt.announcer_test_config().await.win_notify_apps;
        downgraded[0].allow_cloud_tts = false;
        rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
            expected_revision: rev,
            patch: serde_json::json!({ "win_notify_apps": downgraded }),
        })
        .await
        .unwrap();

        // 释放屏障，验证阻塞线程在真正发起网络请求前一刻中止且云调用次数严格为 0。
        release.wait();
        let res = blocking_task.await.unwrap();
        assert_eq!(res, None, "云 TTS 撤权后阻塞任务必须返回 None 取消");
        assert_eq!(cloud_calls.load(Ordering::SeqCst), 0, "假云端传输调用次数必须严格为 0");
    }

    #[tokio::test]
    async fn announcer_wait_clears_immediately_on_real_playback_done_signal() {
        let gen_counter = AtomicU64::new(7);
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let started = Instant::now();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(25)).await;
            let _ = tx.send(());
        });
        // 即使估时上限高达 10s，收到真实播放结束回执后必须毫秒级唤醒返回。
        wait_for_playback_done_or_cancel(&gen_counter, 7, rx, 10_000).await;
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "应按真实结束回执及时收尾，实际耗时 {:?}",
            started.elapsed()
        );
    }
}
