use super::*;

impl JarvisRuntime {
    pub(super) async fn start_mic_monitor(
        &self,
        asr_session: Arc<AsrSession>,
    ) -> Result<(), String> {
        let mut mic_guard = self.mic_handle.lock().await;
        if mic_guard.is_some() {
            return Ok(());
        }
        let runtime = self.clone();
        let tokio_handle = tokio::runtime::Handle::current();
        let asr_in_flight = Arc::new(Mutex::new(()));

        let handle = MicMonitorHandle::start(
            Arc::clone(&self.mic_flags),
            move |level, transition, captured| {
                let runtime = runtime.clone();
                let asr_session = Arc::clone(&asr_session);
                let asr_in_flight = Arc::clone(&asr_in_flight);
                tokio_handle.spawn(async move {
                {
                    let mut guard = runtime.state.write().await;
                    if !guard.running || asr_session.is_stopped() {
                        return;
                    }
                    guard.mic_level = level;
                    let _ = runtime.events_tx.send(CoreEvent::VoicePhaseChanged {
                        phase: guard.voice_phase.clone(),
                        mic_level: level,
                    });
                }

                match transition {
                    VadTransition::BargeInDetected => {
                        *runtime.last_activity_at.lock().await = Instant::now();
                        runtime.interrupt_active_speech().await;
                    }
                    VadTransition::SpeechStarted => {
                        *runtime.last_activity_at.lock().await = Instant::now();
                        runtime.yield_proactive_speech_to_player().await;
                    }
                    VadTransition::SpeechEnded => {
                        *runtime.last_activity_at.lock().await = Instant::now();
                    }
                    _ => {}
                }

                if transition == VadTransition::SpeechEnded {
                    if let Some(speech) = captured {
                        let CapturedSpeech::Complete { wav_bytes, input_ended_at } = speech else {
                            runtime.set_tts_notice(Some(format!(
                                "这段录音超过 {MAX_UTTERANCE_SECONDS} 秒，请分两段再说。"
                            ))).await;
                            return;
                        };
                        if runtime.qa_in_flight.load(Ordering::SeqCst) {
                            warn!("QA already in flight; ignoring overlapping utterance");
                            runtime.set_tts_notice(Some("上一句还在处理，这句未发送。".to_string())).await;
                            return;
                        }
                        let Ok(asr_guard) = asr_in_flight.try_lock() else {
                            return;
                        };
                        let (api, speech_generation) = {
                            let mut guard = runtime.state.write().await;
                            if !guard.running || asr_session.is_stopped() {
                                return;
                            }
                            guard.voice_phase = VoicePhase::Transcribing;
                            let _ = runtime.events_tx.send(CoreEvent::VoicePhaseChanged {
                                phase: VoicePhase::Transcribing,
                                mic_level: guard.mic_level,
                            });
                            (guard.advanced_settings.api.clone(), runtime.speech_generation.load(Ordering::SeqCst))
                        };

                        let (llm_url, asr_url) = (api.base_url, api.asr_base_url);
                        let req = AsrRequest {
                            wav_bytes,
                            mode: api.asr_mode,
                            asr_base_url: asr_url.clone(),
                            asr_model: api.asr_model,
                            asr_api_key: None,
                        };
                        let asr_started = Instant::now();
                        let session = Arc::clone(&asr_session);
                        let transcript = tokio::task::spawn_blocking(move || {
                            session.transcribe(req, || load_cloud_asr_key(&asr_url, &llm_url))
                        }).await;
                        drop(asr_guard);
                        let asr_ms = asr_started.elapsed().as_millis().min(u32::MAX as u128) as u32;
                        if asr_session.is_stopped()
                            || runtime.speech_generation.load(Ordering::SeqCst) != speech_generation
                        {
                            return;
                        }

                        match transcript {
                            Ok(Ok(outcome)) => {
                                if !outcome.text.trim().is_empty() {
                                    runtime
                                        .execute_qa_pipeline(
                                            outcome.text,
                                            true,
                                            None,
                                            Some((outcome.engine_label, asr_ms, speech_generation)),
                                            input_ended_at,
                                        )
                                        .await;
                                    return;
                                }
                                runtime
                                    .set_tts_notice(Some(format!(
                                        "已录到语音但未识别出文字（当前：{}）。请重试，或检查设置中的云端兜底。",
                                        outcome.engine_label
                                    )))
                                    .await;
                                runtime.reset_to_listening().await;
                            }
                            Ok(Err(err)) => {
                                runtime.set_tts_notice(Some(err.clone())).await;
                                let active_tone = runtime.state.read().await.persona_config.tone.clone();
                                runtime
                                    .push_qa_record(QaEvidenceRecord {
                                        id: format!("asr-{}", now_epoch_ms()),
                                        timestamp_ms: now_epoch_ms(),
                                        question: "（语音输入未能完成识别）".to_string(),
                                        answer: err,
                                        screenshot_thumb_path: None,
                                        evidence_sources: vec!["ASR 语音识别".to_string()],
                                        first_token_ms: 0,
                                        refused: false,
                                        failure: Some(QaFailure::SpeechRecognition),
                                        news_references: Vec::new(),
                                        persona_tone: Some(active_tone),
                                        latency: None,
                                    })
                                    .await;
                                runtime.reset_to_listening().await;
                            }
                            Err(err) => {
                                warn!("ASR worker join failed: {err}");
                                runtime.reset_to_listening().await;
                            }
                        }
                    }
                }
            });
            },
        )?;
        info!("WASAPI mic monitor started: {}", handle.format_summary);
        *mic_guard = Some(handle);
        Ok(())
    }

    pub(super) async fn stop_mic_monitor(&self) {
        let mut mic_guard = self.mic_handle.lock().await;
        *mic_guard = None;
        self.ducker.lock().await.restore();
    }
}

pub(super) fn load_cloud_asr_key(asr_url: &str, llm_url: &str) -> Option<String> {
    if let Ok(Some(key)) = load_asr_api_key_dpapi() {
        if !key.trim().is_empty() {
            return Some(key);
        }
    }
    let same_host = parse_http_url(asr_url)
        .ok()
        .zip(parse_http_url(llm_url).ok())
        .is_some_and(|(asr, llm)| asr.host.eq_ignore_ascii_case(&llm.host));
    same_host
        .then(|| load_api_key_for_base_url_dpapi(llm_url).ok().flatten())
        .flatten()
}
