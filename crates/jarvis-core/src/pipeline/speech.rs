use super::*;
use crate::audio::bailian;
use crate::protocol::CompanionVoiceProvider;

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
        let _ = self.proactive_speech_generation.compare_exchange(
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
