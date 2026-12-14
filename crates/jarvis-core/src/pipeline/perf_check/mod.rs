use super::*;
use std::collections::BTreeMap;

#[cfg(windows)]
mod native;

// Match the entire addressed utterance before any screen, tool, or model enrichment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Metric {
    Overview,
    Cpu,
    Ram,
    Gpu,
    Vram,
}

pub(super) fn requested(q: &str) -> Option<Metric> {
    static PATTERN: OnceLock<regex::Regex> = OnceLock::new();
    let q = q
        .trim()
        .trim_end_matches(['？', '?', '！', '!', '。', '啊', '呀', '呢'])
        .replace([' ', '，', ','], "");
    let matched = PATTERN.get_or_init(|| regex::Regex::new(concat!(
        r"(?i)^(?:请|麻烦)?(?:帮我)?(?:查一下|看看|看一下|检查一下|诊断一下)?(?:现在|当前)?(?:我的)?",
        r"(?:(?:电脑|系统|整机|机器|游戏)(?:现在|当前)?(?:负载|负荷|性能)(?:怎么样|如何|高吗|高不高|是不是很高|情况)",
        r"|(?:电脑|游戏)?(?:的)?(?:(cpu|gpu|处理器|显卡)(?:现在|当前)?(?:的)?(?:占用率?|使用率|利用率|负载)?|(内存|显存)(?:现在|当前)?(?:的)?(?:占用率?|使用率|负载|容量|还剩下?|剩余|可用|还有)?)(?:够吗|够用吗|够不够|满了吗|是多少|多少|怎么样|高吗|高不高|用了多少)",
        r"|(?:电脑|游戏|画面)?(?:怎么|为什么)(?:突然|现在)?(?:这么卡|那么卡|卡顿了?|掉帧了?|很卡)",
        r"|(?:电脑|游戏|画面)(?:怎么|为什么)?(?:突然|一直|老是)?(?:卡顿|很卡|掉帧|帧数低|帧率低)(?:了|怎么办|怎么回事|是什么原因)?)$"
    )).unwrap()).captures(&q)?;
    Some(
        match matched
            .get(1)
            .or_else(|| matched.get(2))
            .map(|m| m.as_str().to_ascii_lowercase())
            .as_deref()
        {
            Some("cpu" | "处理器") => Metric::Cpu,
            Some("gpu" | "显卡") => Metric::Gpu,
            Some("内存") => Metric::Ram,
            Some("显存") => Metric::Vram,
            _ => Metric::Overview,
        },
    )
}

#[derive(Default)]
struct Sample {
    cpu: Option<f64>,
    top: Option<(u32, f64)>,
    memory: Option<(u64, u64)>,
    cards: BTreeMap<String, Card>,
}
#[derive(Default)]
struct Card {
    busy: Option<f64>,
    used: Option<u64>,
    capacity: Option<u64>,
}

fn percent(delta: u64, total: u64) -> Option<f64> {
    (total > 0 && delta <= total).then(|| delta as f64 * 100. / total as f64)
}
fn pct(v: Option<f64>) -> String {
    v.map_or("无数据".into(), |n| format!("{n:.0}%"))
}
fn gib(n: u64) -> String {
    format!("{:.2} GiB", n as f64 / 1073741824.)
}

impl Sample {
    fn card_speech(&self, metric: Metric) -> String {
        let mut readings: Vec<_> = self.cards.values().enumerate().collect();
        // Keep the snapshot numbering, but prefer measured cards over unavailable ones.
        readings.sort_by_key(|(_, c)| {
            if metric == Metric::Gpu {
                u8::from(c.busy.is_none())
            } else {
                u8::from(c.used.is_none()) + u8::from(c.capacity.is_none())
            }
        });
        if readings.is_empty() {
            return if metric == Metric::Gpu {
                "未读到 GPU 引擎利用率。"
            } else {
                "未读到专用显存用量和容量。"
            }
            .into();
        }
        let mut parts = Vec::new();
        for (i, c) in readings.into_iter().take(2) {
            let label = format!("本次显卡 {}", i + 1);
            if metric == Metric::Gpu {
                parts.push(format!("{label} GPU 最忙引擎 {}", pct(c.busy)));
            } else {
                let mut line = format!(
                    "{label} 专用显存已用 {}，容量 {}",
                    c.used.map_or("无数据".into(), gib),
                    c.capacity.map_or("无数据".into(), gib)
                );
                if let Some((used, total)) =
                    c.used.zip(c.capacity).filter(|&(u, t)| t > 0 && u <= t)
                {
                    line.push_str(&format!(
                        "，约占 {}，按容量估算剩余 {}",
                        pct(percent(used, total)),
                        gib(total - used)
                    ));
                } else {
                    line.push_str("，无法估算剩余量");
                }
                parts.push(line);
            }
        }
        if self.cards.len() > 2 {
            parts.push("其余见对话".into());
        }
        if self.cards.len() > 1 {
            parts.push("未确认游戏用哪张卡".into());
        }
        format!("{}。", parts.join("。"))
    }

    fn report(&self, metric: Metric) -> (String, String) {
        let mut lines = vec![format!("整机 CPU {}", pct(self.cpu))];
        if let Some((pid, share)) = self.top {
            lines.push(format!(
                "可读进程中 PID {pid} 占整机 CPU {share:.1}%，可在任务管理器核对。"
            ));
        }
        let ram = self.memory.and_then(|(used, total)| percent(used, total));
        lines.push(match self.memory {
            Some((used, total)) => format!(
                "物理内存已用 {} / {}（{}）",
                gib(used),
                gib(total),
                pct(ram)
            ),
            None => "物理内存无数据".into(),
        });
        if self.cards.is_empty() {
            lines.push("GPU 利用率、专用显存无数据".into());
        }
        if self.top.is_none() {
            lines.push("未获得占整机 CPU 至少 5% 的可读进程线索。".into());
        }
        let mut pressure = None;
        let mut busy = None;
        for (i, card) in self.cards.values().enumerate() {
            let label = format!("本次显卡 {}", i + 1);
            let used = card.used.map_or("无数据".into(), gib);
            let cap = card.capacity.map_or("无数据".into(), gib);
            lines.push(format!(
                "{label} 最忙引擎 {}，专用显存已用 {used}，容量 {cap}",
                pct(card.busy)
            ));
            if let Some(load) = card.busy.filter(|n| *n >= 90.) {
                busy = Some(format!("{label} 最忙引擎约 {load:.0}%，可试降渲染分辨率。"));
            }
            if let Some(p) = card
                .used
                .zip(card.capacity)
                .and_then(|(u, c)| percent(u, c))
                .filter(|n| *n >= 90.)
            {
                pressure = Some(format!("{label} 专用显存已用约 {p:.0}%，可试降纹理质量。"));
            }
        }
        let advice = if let Some(msg) = pressure {
            msg
        } else if ram.is_some_and(|p| p >= 90.) {
            "物理内存已用九成以上，建议检查后台内存占用。".into()
        } else if self.cpu.is_some_and(|p| p >= 85.) {
            format!(
                "整机 CPU 约 {}，建议按 CPU 占用排序检查后台。",
                pct(self.cpu)
            )
        } else if let Some(msg) = busy {
            msg
        } else if self.cpu.is_none()
            && ram.is_none()
            && self.cards.values().all(|c| c.busy.is_none())
        {
            "这次负载数据不足，建议卡顿时再测。".into()
        } else {
            format!(
                "整机 CPU {}，内存 {}，已测负载暂未见明显高占用，建议卡顿时复测。",
                pct(self.cpu),
                pct(ram)
            )
        };
        lines.push("仅本机瞬时采样，未测帧率，无法确认掉帧原因或游戏使用哪张卡。".into());
        let spoken = match metric {
            Metric::Overview => advice.clone(),
            Metric::Cpu => self.cpu.map_or_else(
                || "本次未取得有效的整机 CPU 时间差。".into(),
                |n| format!("整机 CPU 占用约 {n:.0}%。"),
            ),
            Metric::Ram => self.memory.map_or_else(
                || "本次未读到物理内存数据。".into(),
                |(used, total)| {
                    format!(
                        "物理内存已用 {}，占 {}，可用 {}。",
                        gib(used),
                        pct(ram),
                        gib(total - used)
                    )
                },
            ),
            Metric::Gpu | Metric::Vram => self.card_speech(metric),
        };
        if spoken != advice {
            lines.push(advice);
        }
        (spoken.clone(), format!("{spoken}\n{}", lines.join("\n")))
    }
}

impl JarvisRuntime {
    pub(super) async fn performance_reply(
        &self,
        q: &str,
        metric: Metric,
        s: &SnapshotStatus,
        generation: u64,
        start: Instant,
    ) {
        let fence = fc::FcFence::new(s, generation);
        let mut interrupt = self.qa_interrupts.subscribe();
        if !self.fc_fence_valid(&fence).await {
            return;
        }
        self.clear_companion_context();
        self.clear_shader_topic();
        let result = if let Ok(slot) = self.perf_slot.clone().try_acquire_owned() {
            let token = self.speech_generation.clone();
            let synthetic = self.synthetic;
            #[cfg(test)]
            let unavailable = self.perf_unavailable;
            // Keep the permit on the blocking thread even when interrupted or timed out.
            let start_sampling = Instant::now();
            let job = tokio::task::spawn_blocking(move || {
                let _permit = slot;
                let cancelled = || {
                    token.load(Ordering::SeqCst) != generation
                        || start_sampling.elapsed() >= Duration::from_secs(2)
                };
                if cancelled() {
                    return None;
                }
                if synthetic {
                    #[cfg(test)]
                    return (!unavailable).then(|| Sample {
                        cpu: Some(88.),
                        memory: Some((15 << 30, 16 << 30)),
                        cards: BTreeMap::from([(
                            "fixture".into(),
                            Card {
                                busy: Some(23.),
                                used: Some(4 << 30),
                                capacity: Some(8 << 30),
                            },
                        )]),
                        ..Default::default()
                    });
                    #[cfg(not(test))]
                    return None;
                }
                #[cfg(windows)]
                return native::read(cancelled);
                #[cfg(not(windows))]
                None
            });
            tokio::select! {
                _=interrupt.changed()=>return,
                result=tokio::time::timeout(Duration::from_secs(2),job)=>result.ok().and_then(Result::ok).flatten().ok_or("本机负载采样超时或不可用，请稍后再试。")
            }
        } else {
            Err("上次本机采样尚未结束，请稍后再试。")
        };
        let (spoken, answer) = match result {
            Ok(sample) => sample.report(metric),
            Err(msg) => (msg.to_owned(), msg.to_owned()),
        };
        let timing = Arc::new(ReplyTiming::new(start, None));
        let mut state = self.state.write().await;
        if !self.fc_state_valid(&state, &fence) {
            return;
        }
        let mut record = QaEvidenceRecord {
            id: timing.id.clone(),
            timestamp_ms: now_epoch_ms(),
            question: q.into(),
            answer,
            screenshot_thumb_path: None,
            evidence_sources: vec!["本机性能快照".into()],
            first_token_ms: timing.ms_at(Instant::now()),
            refused: false,
            failure: None,
            news_references: vec![],
            persona_tone: Some(s.persona_config.tone.clone()),
            latency: None,
        };
        Self::set_record_latency(&mut record, &timing);
        self.insert_qa_record(&mut state, record);
        let turn = speech::StreamingSpeechTurn::new(generation);
        #[cfg(test)]
        let turn = {
            let mut turn = turn;
            turn.observed = self.perf_observer.clone();
            turn
        };
        #[cfg(test)]
        let silent = self.synthetic && turn.observed.is_none();
        #[cfg(not(test))]
        let silent = self.synthetic;
        if silent {
            state.voice_phase = if state.running {
                VoicePhase::Listening
            } else {
                VoicePhase::Idle
            };
            let _ = self.events_tx.send(CoreEvent::VoicePhaseChanged {
                phase: state.voice_phase.clone(),
                mic_level: state.mic_level,
            });
            return;
        }
        drop(state);
        let req = self.build_tts_request("", false).await;
        if self
            .spawn_owned_streaming_tts_consumer(turn, req, timing)
            .send(spoken)
            .is_err()
        {
            self.finish_speaking_if_current(generation).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn directed_questions_only() {
        for q in [
            "现在电脑负载高吗",
            "怎么突然这么卡",
            "游戏掉帧",
            "显存够吗？",
            "帮我看看GPU占用率高吗",
            "游戏怎么突然掉帧了",
            "内存够不够",
        ] {
            assert!(requested(q).is_some(), "{q}");
        }
        for q in [
            "网络卡顿，GPU占用率是多少",
            "网页显示显存还剩多少",
            "游戏提示CPU占用多少",
            "帮我搜索GPU占用率是多少",
            "CPU还剩多少",
            "显存还剩多少就关游戏",
            "卡牌游戏掉帧特效",
            "游戏卡牌",
            "显卡是什么",
            "我卡关了",
            "网络怎么突然这么卡",
            "延迟高吗",
            "聊天好卡",
            "网页说游戏掉帧",
            "请朗读显存够吗",
            "不要检查电脑负载",
            "提醒我游戏掉帧",
            "帮我关掉游戏",
            "你在干嘛",
        ] {
            assert!(requested(q).is_none(), "{q}");
        }
    }
    #[test]
    fn one_busy_core_of_eight() {
        assert_eq!(percent(400, 3200), Some(12.5));
        assert_eq!(percent(0, 0), None);
        assert_eq!(percent(123, 100), None);
    }
    #[test]
    fn missing_usage_never_inferred_from_capacity() {
        let mut s = Sample::default();
        s.cards.entry("a".into()).or_default().capacity = Some(8 << 30);
        let (spoken, report) = s.report(Metric::Vram);
        assert!(spoken.contains("无法估算剩余量"));
        assert!(report.contains("已用 无数据"));
        assert!(report.contains("容量 8.00 GiB"));
        assert!(report.contains("未测帧率"));
        assert!(report.contains("CPU 无数据"));
    }
    #[test]
    fn high_vram_and_process_detail() {
        let mut s = Sample {
            top: Some((123, 12.5)),
            ..Default::default()
        };
        s.cards.insert(
            "a".into(),
            Card {
                busy: None,
                used: Some(15 << 30),
                capacity: Some(16 << 30),
            },
        );
        let (spoken, report) = s.report(Metric::Vram);
        assert!(spoken.contains("94%") && !spoken.contains("PID"));
        assert!(report.contains("PID 123 占整机 CPU 12.5%"));
    }
    #[test]
    fn multiple_cards_and_unavailable_metrics() {
        let mut s = Sample::default();
        for (metric, word) in [
            (Metric::Cpu, "CPU"),
            (Metric::Ram, "物理内存"),
            (Metric::Gpu, "GPU"),
            (Metric::Vram, "专用显存"),
        ] {
            let (spoken, _) = s.report(metric);
            assert!(spoken.contains(word) && spoken.contains("未"), "{spoken}");
        }
        for (id, n) in [("a", 12.), ("b", 99.)] {
            s.cards.insert(
                id.into(),
                Card {
                    busy: Some(n),
                    ..Default::default()
                },
            );
        }
        let (spoken, _) = s.report(Metric::Gpu);
        assert!(
            spoken.contains("12%")
                && spoken.contains("99%")
                && spoken.contains("未确认游戏用哪张卡")
        );
    }

    #[tokio::test]
    async fn requested_metric_reaches_tts_even_when_other_metrics_are_high() {
        for (q, expected) in [
            ("GPU占用率是多少", "GPU 最忙引擎 23%"),
            ("显卡利用率多少", "GPU 最忙引擎 23%"),
            (
                "显存还剩多少",
                "已用 4.00 GiB，容量 8.00 GiB，约占 50%，按容量估算剩余 4.00 GiB",
            ),
            ("CPU占用多少", "整机 CPU 占用约 88%"),
            ("内存使用率是多少", "物理内存已用 15.00 GiB，占 94%"),
        ] {
            let mut rt = JarvisRuntime::new_synthetic();
            let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
            rt.perf_observer = Some(tx);
            {
                let mut s = rt.state.write().await;
                s.running = true;
                s.voice_phase = VoicePhase::Transcribing;
            }
            assert!(requested(q).is_some(), "{q}");
            rt.execute_qa_pipeline(
                q.into(),
                true,
                None,
                Some(("synthetic-asr".into(), 0, 0)),
                Instant::now(),
            )
            .await;
            tokio::time::timeout(Duration::from_secs(2), async {
                let spoken = rx.recv().await.unwrap();
                assert!(
                    spoken.contains(expected) && !spoken.contains("PID"),
                    "{q}: {spoken}"
                );
                assert_eq!(
                    rt.state.read().await.recent_qa[0].answer.lines().next(),
                    Some(spoken.as_str())
                );
                while !matches!(rt.state.read().await.voice_phase, VoicePhase::Listening) {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
        }
    }

    #[tokio::test]
    async fn silent_failure_releases_transcription_and_accepts_next_question() {
        let mut rt = JarvisRuntime::new_synthetic();
        rt.perf_unavailable = true;
        {
            let mut s = rt.state.write().await;
            s.running = true;
            s.voice_phase = VoicePhase::Transcribing;
        }
        voice(&rt).await;
        {
            let s = rt.state.read().await;
            assert!(matches!(s.voice_phase, VoicePhase::Listening));
            assert!(s.recent_qa[0].answer.contains("不可用"));
        }
        rt.perf_unavailable = false;
        rt.state.write().await.running = false;
        voice(&rt).await;
        let s = rt.state.read().await;
        assert!(matches!(s.voice_phase, VoicePhase::Idle));
        assert_eq!(s.recent_qa.len(), 2);
        assert!(s.recent_qa[0].answer.contains("88%"));
    }
    async fn voice(rt: &JarvisRuntime) {
        rt.execute_qa_pipeline(
            "游戏掉帧".into(),
            true,
            None,
            Some(("synthetic-asr".into(), 0, 0)),
            Instant::now(),
        )
        .await;
    }
    #[tokio::test]
    async fn voice_before_screenshot_or_model() {
        let rt = JarvisRuntime::new_synthetic();
        voice(&rt).await;
        let state = rt.state.read().await;
        let record = &state.recent_qa[0];
        assert!(record.answer.contains("88%") && record.screenshot_thumb_path.is_none());
        assert_eq!(record.evidence_sources, ["本机性能快照"]);
    }
    #[tokio::test]
    async fn pvp_and_interrupted_voice_are_silent() {
        let rt = JarvisRuntime::new_synthetic();
        rt.state.write().await.game_status = GameAttachStatus::PausedForPvp {
            process_name: "fixture".into(),
        };
        voice(&rt).await;
        assert!(rt.state.read().await.recent_qa.is_empty());
        rt.state.write().await.game_status = GameAttachStatus::NoGame;
        rt.cancel_for_input();
        voice(&rt).await;
        assert!(rt.state.read().await.recent_qa.is_empty());
    }
    #[tokio::test]
    async fn concurrent_request_does_not_resample() {
        let rt = JarvisRuntime::new_synthetic();
        let _held = rt.perf_slot.acquire().await.unwrap();
        voice(&rt).await;
        assert!(
            rt.state.read().await.recent_qa[0]
                .answer
                .contains("尚未结束")
        );
    }
}
