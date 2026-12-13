use super::*;
use crate::protocol::{AsrRuntimeMode, MicCheckPhase as Phase};
use std::sync::mpsc;

const WINDOW: Duration = Duration::from_secs(8);

#[derive(Default)]
struct Check {
    peak: f32,
    started: bool,
    device: String,
}

impl Check {
    fn timeout(&self) -> Phase {
        if self.started {
            Phase::Noise
        } else if self.peak == 0.0 {
            Phase::Silent
        } else {
            Phase::Weak
        }
    }

    fn event(&self, id: &str, phase: Phase, level: f32, remaining: u8) -> CoreEvent {
        let pct = |v: f32| (100.0 * v.clamp(0., 1.)).round() as u8;
        CoreEvent::MicCheck {
            request_id: id.into(),
            phase,
            level: pct(level),
            peak: pct(self.peak),
            remaining,
            device: self.device.clone(),
        }
    }

    fn run(
        &mut self,
        id: &str,
        cancel: &AtomicBool,
        cloud_only: bool,
        events: &broadcast::Sender<CoreEvent>,
    ) -> Phase {
        let (tx, rx) = mpsc::channel();
        let Ok(handle) = MicMonitorHandle::start(
            Arc::new(MicRuntimeFlags::default()),
            move |level, edge, audio| {
                let _ = tx.send((level, edge, audio));
            },
        ) else {
            return Phase::Unavailable;
        };
        self.device = handle.format_summary.clone();
        let deadline = Instant::now() + WINDOW;
        let wav_bytes = loop {
            if cancel.load(Ordering::Acquire) {
                return Phase::Cancelled;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return self.timeout();
            }
            let (level, edge, captured) = match rx.recv_timeout(Duration::from_millis(125)) {
                Ok(packet) => packet,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => return Phase::Unavailable,
            };
            self.peak = self.peak.max(level);
            self.started |= edge == VadTransition::SpeechStarted;
            if let Some(CapturedSpeech::Complete { wav_bytes, .. }) = captured {
                break wav_bytes;
            }
            let phase = if self.started {
                Phase::Speaking
            } else {
                Phase::Listening
            };
            let _ = events.send(self.event(id, phase, level, left.as_secs_f32().ceil() as u8));
        };
        drop(handle);
        if cancel.load(Ordering::Acquire) {
            return Phase::Cancelled;
        }
        if cloud_only {
            return Phase::CloudSkipped;
        }
        if !crate::audio::local_asr::probe().is_ready() {
            return Phase::MissingModel;
        }
        let _ = events.send(self.event(id, Phase::Recognizing, 0., 0));
        // Never load a cloud key or dispatch the transcript to chat, tools or history.
        match crate::audio::asr::check_local_speech(&wav_bytes, cancel) {
            Some(text) if mic_check_reply(&text).is_some() => Phase::Passed,
            Some(text) if !text.trim().is_empty() => Phase::Mismatch,
            _ => Phase::AsrFailed,
        }
    }
}

impl JarvisRuntime {
    pub(super) async fn begin_mic_check(&self, id: String) -> Result<(), &'static str> {
        if id.is_empty() || id.len() > 80 || self.synthetic {
            return Err("mic_check_invalid");
        }
        let session = self.asr_session.lock().await;
        let mut slot = self.mic_check.lock().await;
        if session.is_some() || slot.is_some() {
            return Err("mic_check_busy");
        }
        let status = self.state.read().await;
        if status.running || matches!(status.game_status, GameAttachStatus::PausedForPvp { .. }) {
            return Err("mic_check_busy");
        }
        let cloud = status.advanced_settings.api.asr_mode == AsrRuntimeMode::CloudOnly;
        let cancel = Arc::new(AtomicBool::new(false));
        *slot = Some((id.clone(), cancel.clone()));
        let events = self.events_tx.clone();
        let active = self.mic_check.clone();
        tokio::spawn(async move {
            let job_id = id.clone();
            let progress = events.clone();
            let flag = cancel.clone();
            let (check, phase) = tokio::task::spawn_blocking(move || {
                let mut check = Check::default();
                let phase = check.run(&job_id, &flag, cloud, &progress);
                (check, phase)
            })
            .await
            .unwrap_or((Check::default(), Phase::Unavailable));
            *active.lock().await = None;
            let phase = if cancel.load(Ordering::Acquire) {
                Phase::Cancelled
            } else {
                phase
            };
            let _ = events.send(check.event(&id, phase, 0., 0));
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mic_check_separates_silence_low_gain_and_missing_pause() {
        let mut c = Check::default();
        assert_eq!(c.timeout(), Phase::Silent);
        c.peak = 0.04;
        assert_eq!(c.timeout(), Phase::Weak);
        c.started = true;
        assert_eq!(c.timeout(), Phase::Noise);
        assert!(mic_check_reply("你听得到我说话吗？").is_some());
        assert!(mic_check_reply("播放音乐").is_none());
    }
}
