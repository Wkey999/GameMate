//! Opt-in, content-free voice timing. Set GAMEMATE_VOICE_TIMING_LOG to a temporary
//! JSONL file before launching a diagnostic build. No text, URLs, voice IDs or keys
//! enter this format; normal runs do no file I/O. Times are relative to input end,
//! and playback_submitted means driver submission, not measured acoustic output.

use std::cell::RefCell;
use std::fs::File;
#[cfg(not(test))]
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Stage {
    CaptureComplete,
    AsrStarted,
    AsrFinished,
    PipelineEntered,
    InputAccepted,
    LlmRequest,
    LlmFirstToken,
    LlmFirstSegment,
    LlmFinished,
    TtsSegmentReady,
    SegmentDequeued,
    SpeakingActivation,
    SpeakingActivated,
    PreviousAudioStopSent,
    HttpSendStarted,
    HttpHeadersReceived,
    PlayerDrainStarted,
    PlayerDrained,
    NetworkQueued,
    NetworkAcquired,
    DownloadWorkerStarted,
    TtsRequest,
    SocketConnecting,
    SocketReady,
    RunTaskSent,
    TaskStarted,
    TextSent,
    FinishTaskSent,
    FirstAudioBytes,
    FirstPcmFrame,
    PlaybackSubmitted,
    StreamFailure,
    ReplyReady,
}

type Sink = Arc<Mutex<File>>;

#[derive(Clone)]
pub(crate) struct VoiceTrace {
    origin: Instant,
    input_id: i128,
    provider: &'static str,
    segment: Option<u64>,
    sink: Option<Sink>,
}

thread_local! {
    static CURRENT: RefCell<Option<VoiceTrace>> = const { RefCell::new(None) };
}

impl VoiceTrace {
    pub(crate) fn new(origin: Instant) -> Self {
        static EPOCH: OnceLock<Instant> = OnceLock::new();
        let epoch = EPOCH.get_or_init(|| origin);
        Self {
            origin,
            input_id: if origin >= *epoch {
                origin.duration_since(*epoch).as_nanos() as i128
            } else {
                -(epoch.duration_since(origin).as_nanos() as i128)
            },
            provider: "pipeline",
            segment: None,
            sink: default_sink(),
        }
    }

    pub(crate) fn provider(&self, provider: &str) -> Self {
        Self {
            provider: match provider.trim() {
                value if value.eq_ignore_ascii_case("fish-tts") => "fish",
                value if value.eq_ignore_ascii_case("bailian-tts") => "bailian",
                _ => "other",
            },
            ..self.clone()
        }
    }

    pub(crate) fn record(&self, stage: Stage) {
        self.record_at(stage, Instant::now());
    }

    pub(crate) fn segment(&self, segment: u64) -> Self {
        Self {
            segment: Some(segment),
            ..self.clone()
        }
    }

    pub(crate) fn record_at(&self, stage: Stage, at: Instant) {
        let Some(sink) = &self.sink else { return };
        if let Ok(mut file) = sink.lock() {
            let _ = writeln!(file, "{}", self.line(stage, at));
        }
    }

    fn line(&self, stage: Stage, at: Instant) -> String {
        let segment = self
            .segment
            .map(|id| format!(",\"segment\":{id}"))
            .unwrap_or_default();
        format!(
            "{{\"pid\":{},\"input_id\":{},\"provider\":\"{}\",\"stage\":\"{stage:?}\",\"elapsed_ms\":{}{segment}}}",
            std::process::id(),
            self.input_id,
            self.provider,
            at.saturating_duration_since(self.origin).as_millis(),
        )
    }

    #[cfg(test)]
    pub(crate) fn capture(origin: Instant) -> (Self, std::path::PathBuf) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "gamemate-timing-test-{}-{}.jsonl",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        let mut trace = Self::new(origin);
        trace.sink = Some(Arc::new(Mutex::new(file)));
        (trace, path)
    }

    /// Only use around synchronous workers; never hold thread-local context over await.
    pub(crate) fn scope<T>(&self, work: impl FnOnce() -> T) -> T {
        struct Restore(Option<VoiceTrace>);
        impl Drop for Restore {
            fn drop(&mut self) {
                CURRENT.with(|current| *current.borrow_mut() = self.0.take());
            }
        }
        let _restore = Restore(CURRENT.with(|current| current.replace(Some(self.clone()))));
        work()
    }
}

#[cfg(not(test))]
fn default_sink() -> Option<Sink> {
    static SINK: OnceLock<Option<Sink>> = OnceLock::new();
    SINK.get_or_init(|| {
        let path = std::env::var_os("GAMEMATE_VOICE_TIMING_LOG")?;
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
            .map(|file| Arc::new(Mutex::new(file)))
    })
    .clone()
}

#[cfg(test)]
fn default_sink() -> Option<Sink> {
    None
}

pub(crate) fn mark(stage: Stage) {
    CURRENT.with(|current| {
        if let Some(trace) = current.borrow().as_ref() {
            trace.record(stage);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn diagnostics_share_input_origin_and_only_serialize_allowed_metadata() {
        let origin = Instant::now();
        let trace = VoiceTrace::new(origin).provider("bailian-tts");
        let same_input = VoiceTrace::new(origin);
        assert_eq!(trace.input_id, same_input.input_id);
        assert_ne!(
            trace.input_id,
            VoiceTrace::new(origin - Duration::from_secs(1)).input_id
        );
        let value: serde_json::Value = serde_json::from_str(
            &trace.line(Stage::TaskStarted, origin + Duration::from_millis(345)),
        )
        .unwrap();
        assert_eq!(value.as_object().unwrap().len(), 5);
        assert_eq!(value["elapsed_ms"], 345);
        assert_eq!(value["provider"], "bailian");
        assert_eq!(value["stage"], "TaskStarted");
        assert_eq!(trace.provider("secret-canary").provider, "other");
        assert!(
            trace.sink.is_none(),
            "unit tests must not open the user's diagnostic file"
        );
        let value: serde_json::Value =
            serde_json::from_str(&trace.provider("fish-tts").segment(2).line(
                Stage::PlaybackSubmitted,
                origin + Duration::from_millis(400),
            ))
            .unwrap();
        assert_eq!(value.as_object().unwrap().len(), 6);
        assert_eq!(value["segment"], 2);
        assert_eq!(value["provider"], "fish");
    }

    #[test]
    fn nested_worker_context_is_restored_even_after_unwind() {
        let trace = VoiceTrace::new(Instant::now());
        trace.scope(|| {
            assert_eq!(
                CURRENT.with(|c| c.borrow().as_ref().unwrap().provider),
                "pipeline"
            );
            let _ =
                std::panic::catch_unwind(|| trace.provider("fish-tts").scope(|| panic!("fixture")));
            assert_eq!(
                CURRENT.with(|c| c.borrow().as_ref().unwrap().provider),
                "pipeline"
            );
        });
        assert!(CURRENT.with(|c| c.borrow().is_none()));
    }
}
