//! Cloud PCM download and interruptible Windows playback.

use super::tts::{
    FISH_PCM_RATE, TtsSpeakRequest, fish_request_body, format_text_for_tts_backend,
    resolve_fish_tts_endpoint, resolve_fish_tts_model,
};
use crate::brain::http::post_stream;
use crate::voice_timing::{Stage, VoiceTrace, mark};
use std::collections::VecDeque;
use std::mem::size_of;
use std::ptr::addr_of;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{self, Receiver, Sender, error::TryRecvError, error::TrySendError};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};
use windows::Win32::Media::Audio::*;
use windows::core::PSTR;

const FRAME_BYTES: usize = FISH_PCM_RATE as usize * 2 * 40 / 1000;
const BUFFERED_FRAMES: usize = 6;
const OUTPUT_FRAMES: usize = 3;
const POLL: Duration = Duration::from_millis(5);
pub(crate) type PcmPackets = Receiver<Result<Vec<u8>, String>>;
pub(crate) type CancelCheck = Arc<dyn Fn() -> bool + Send + Sync>;

const PREFETCH_SEGMENTS: usize = 2;
const NETWORK_REQUESTS: usize = 2;

pub(crate) struct FishSegment {
    pub(crate) request: TtsSpeakRequest,
    pub(crate) packets: Option<PcmPackets>,
    pub(crate) trace: Option<VoiceTrace>,
}

/// Drop a pending operation promptly on F9/barge-in, including empty text queues.
pub(crate) async fn unless_cancelled<F: std::future::Future>(
    future: F,
    cancelled: &CancelCheck,
) -> Option<F::Output> {
    tokio::pin!(future);
    loop {
        if cancelled() {
            return None;
        }
        tokio::select! {
            value = &mut future => return (!cancelled()).then_some(value),
            _ = tokio::time::sleep(POLL) => {}
        }
    }
}

pub(crate) fn prefetch(
    request: TtsSpeakRequest,
    first: String,
    sentences: mpsc::UnboundedReceiver<String>,
    cancelled: CancelCheck,
    streaming: Arc<std::sync::atomic::AtomicBool>,
    trace: Option<VoiceTrace>,
) -> Receiver<FishSegment> {
    prefetch_with(
        request, first, sentences, cancelled, streaming, trace, start,
    )
}

fn prefetch_with(
    request: TtsSpeakRequest,
    first: String,
    mut sentences: mpsc::UnboundedReceiver<String>,
    cancelled: CancelCheck,
    streaming: Arc<std::sync::atomic::AtomicBool>,
    trace: Option<VoiceTrace>,
    mut start: impl FnMut(
        TtsSpeakRequest,
        CancelCheck,
        OwnedSemaphorePermit,
        Option<VoiceTrace>,
    ) -> PcmPackets
    + Send
    + 'static,
) -> Receiver<FishSegment> {
    let (tx, rx) = mpsc::channel(PREFETCH_SEGMENTS);
    tokio::spawn(async move {
        let downstream = tx.clone();
        let cancelled: CancelCheck = Arc::new(move || cancelled() || downstream.is_closed());
        let network = Arc::new(Semaphore::new(NETWORK_REQUESTS));
        let mut text = first;
        let mut index = 0;
        loop {
            // Reserve bounded downstream space BEFORE holding a network permit.
            let Some(Ok(slot)) = unless_cancelled(tx.reserve(), &cancelled).await else {
                break;
            };
            let trace = trace.as_ref().map(|trace| trace.segment(index));
            let request = TtsSpeakRequest {
                text,
                ..request.clone()
            };
            let packets = if streaming.load(std::sync::atomic::Ordering::Acquire) {
                if let Some(trace) = &trace {
                    trace.record(Stage::NetworkQueued);
                }
                let Some(Ok(permit)) =
                    unless_cancelled(Arc::clone(&network).acquire_owned(), &cancelled).await
                else {
                    break;
                };
                if let Some(trace) = &trace {
                    trace.record(Stage::NetworkAcquired);
                }
                // Acquisition and launch happen in text order: the first request
                // has priority even if the next response is much faster.
                let stop = Arc::clone(&cancelled);
                let enabled = Arc::clone(&streaming);
                let stop: CancelCheck =
                    Arc::new(move || stop() || !enabled.load(std::sync::atomic::Ordering::Acquire));
                Some(start(request.clone(), stop, permit, trace.clone()))
            } else {
                None
            };
            slot.send(FishSegment {
                request,
                packets,
                trace,
            });
            index += 1;
            let Some(Some(next)) = unless_cancelled(sentences.recv(), &cancelled).await else {
                break;
            };
            text = next;
        }
    });
    rx
}

fn start(
    req: TtsSpeakRequest,
    cancelled: CancelCheck,
    permit: OwnedSemaphorePermit,
    trace: Option<VoiceTrace>,
) -> PcmPackets {
    let (tx, rx) = mpsc::channel(BUFFERED_FRAMES);
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        if cancelled() || tx.is_closed() {
            return;
        }
        if let Some(trace) = &trace {
            trace.record(Stage::DownloadWorkerStarted);
        }
        let download = || download(&req, &tx, &cancelled);
        let result = match trace {
            Some(trace) => trace.scope(download),
            None => download(),
        };
        if let Err(err) = result {
            let _ = send(&tx, Err(err), &*cancelled);
        }
    });
    rx
}

/// The whole Bailian reply shares one network task and one PCM receiver.
pub(crate) fn start_bailian_turn(
    req: TtsSpeakRequest,
    text: tokio::sync::mpsc::Receiver<String>,
    cancelled: CancelCheck,
    trace: Option<VoiceTrace>,
) -> PcmPackets {
    let (tx, rx) = mpsc::channel(BUFFERED_FRAMES);
    tokio::task::spawn_blocking(move || {
        let stopped = || cancelled() || tx.is_closed();
        let work = || {
            mark(Stage::TtsRequest);
            let mut pcm = PcmFramer::new();
            super::bailian_stream::stream_turn(&req, text, stopped, |bytes| {
                pcm.push(bytes, |frame| send(&tx, Ok(frame), &stopped))
            })?;
            if let Some(tail) = pcm.finish()? {
                send(&tx, Ok(tail), &stopped)?;
            }
            Ok::<_, String>(())
        };
        let result = match trace {
            Some(trace) => trace.scope(work),
            None => work(),
        };
        if let Err(error) = result {
            let _ = send(&tx, Err(error), &stopped);
        }
    });
    rx
}

fn send(
    tx: &Sender<Result<Vec<u8>, String>>,
    mut packet: Result<Vec<u8>, String>,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), String> {
    loop {
        if cancelled() {
            return Err("stream cancelled".to_string());
        }
        match tx.try_send(packet) {
            Ok(()) => return Ok(()),
            Err(TrySendError::Full(pending)) => {
                packet = pending;
                std::thread::sleep(POLL);
            }
            Err(TrySendError::Closed(_)) => return Err("stream receiver closed".to_string()),
        }
    }
}

fn check_headers(status: u16, media_type: &str) -> Result<(), String> {
    if !(200..300).contains(&status) {
        return Err(format!("Fish Audio HTTP {status}"));
    }
    let media = media_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    match media.as_str() {
        ""
        | "application/octet-stream"
        | "audio/pcm"
        | "audio/x-pcm"
        | "audio/raw"
        | "audio/x-raw" => Ok(()),
        _ => Err(format!("Fish Audio 返回了非 PCM 类型：{media}")),
    }
}

struct PcmFramer {
    pending: Vec<u8>,
    emitted: bool,
}

impl PcmFramer {
    fn new() -> Self {
        Self {
            pending: Vec::with_capacity(FRAME_BYTES),
            emitted: false,
        }
    }

    fn push(
        &mut self,
        mut bytes: &[u8],
        mut emit: impl FnMut(Vec<u8>) -> Result<(), String>,
    ) -> Result<(), String> {
        while !bytes.is_empty() {
            let count = (FRAME_BYTES - self.pending.len()).min(bytes.len());
            self.pending.extend_from_slice(&bytes[..count]);
            bytes = &bytes[count..];
            if !self.emitted
                && self.pending.len() >= 4
                && (self.pending.starts_with(b"RIFF")
                    || self.pending.starts_with(b"OggS")
                    || self.pending.starts_with(b"ID3"))
            {
                return Err("流式音频响应带有非 PCM 音频头".to_string());
            }
            if self.pending.len() == FRAME_BYTES {
                if !self.emitted {
                    mark(Stage::FirstPcmFrame);
                }
                emit(std::mem::replace(
                    &mut self.pending,
                    Vec::with_capacity(FRAME_BYTES),
                ))?;
                self.emitted = true;
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<Option<Vec<u8>>, String> {
        if self.pending.len() % 2 != 0 {
            return Err("PCM 末尾样本不完整".to_string());
        }
        if self.pending.is_empty() && !self.emitted {
            return Err("没有返回 PCM 音频".to_string());
        }
        if !self.pending.is_empty() && !self.emitted {
            mark(Stage::FirstPcmFrame);
        }
        Ok((!self.pending.is_empty()).then_some(self.pending))
    }
}

fn download(
    req: &TtsSpeakRequest,
    tx: &Sender<Result<Vec<u8>, String>>,
    cancelled: &CancelCheck,
) -> Result<(), String> {
    let stopped = || cancelled() || tx.is_closed();
    let mut pcm = PcmFramer::new();
    let mut received_bytes = false;
    let mut on_pcm = |bytes: &[u8]| {
        if !received_bytes && !bytes.is_empty() {
            if !req.provider.eq_ignore_ascii_case(super::bailian::PROVIDER) {
                mark(Stage::FirstAudioBytes);
            }
            received_bytes = true;
        }
        pcm.push(bytes, |frame| send(tx, Ok(frame), &stopped))
    };
    if req.provider.eq_ignore_ascii_case(super::bailian::PROVIDER) {
        let text = format_text_for_tts_backend(&req.text, &req.provider, &req.model);
        if text.is_empty() {
            return Ok(());
        }
        let req = TtsSpeakRequest {
            text,
            ..req.clone()
        };
        mark(Stage::TtsRequest);
        super::bailian_stream::stream(&req, stopped, &mut on_pcm)?;
    } else {
        let token = req.api_key.as_deref().map(str::trim).unwrap_or_default();
        if token.is_empty() && req.base_url.trim().is_empty() {
            return Err("未配置 Fish Audio API Key".to_string());
        }
        let endpoint = resolve_fish_tts_endpoint(&req.base_url);
        let model = resolve_fish_tts_model(&req.model);
        let text = format_text_for_tts_backend(&req.text, &req.provider, &model);
        if text.is_empty() {
            return Ok(());
        }
        let body = fish_request_body(&text, req, true)?;
        mark(Stage::TtsRequest);
        post_stream(
            &endpoint,
            token,
            body.content_type,
            &model,
            body.bytes,
            stopped,
            check_headers,
            on_pcm,
        )?;
    }
    if let Some(tail) = pcm.finish()? {
        send(tx, Ok(tail), &stopped)?;
    }
    Ok(())
}

pub(crate) fn play(
    first: Vec<u8>,
    packets: PcmPackets,
    cancelled: CancelCheck,
    on_started: impl FnOnce(Instant),
) -> Result<(), String> {
    play_with_output(first, packets, cancelled, on_started, WaveOutput::open)
}

struct TurnFrame {
    bytes: Vec<u8>,
    submitted: Option<oneshot::Sender<Result<Instant, String>>>,
    trace: Option<VoiceTrace>,
}

/// Fish uses separate HTTP responses but a single output queue for the turn.
/// Successful sentence EOF never drains, resets, pads or reopens the device.
pub(crate) struct TurnPlayer {
    frames: Sender<TurnFrame>,
    worker: tokio::task::JoinHandle<Result<(), String>>,
    cancelled: CancelCheck,
}

impl TurnPlayer {
    pub(crate) fn new(cancelled: CancelCheck) -> Self {
        Self::with_output(cancelled, WaveOutput::open)
    }

    fn with_output<O: PcmOutput + 'static>(
        cancelled: CancelCheck,
        open: impl FnOnce() -> Result<O, String> + Send + 'static,
    ) -> Self {
        let (frames, rx) = mpsc::channel(BUFFERED_FRAMES);
        let stop = Arc::clone(&cancelled);
        let worker = tokio::task::spawn_blocking(move || play_turn(rx, stop, open));
        Self {
            frames,
            worker,
            cancelled,
        }
    }

    pub(crate) async fn push(
        &self,
        bytes: Vec<u8>,
        first_in_segment: bool,
        trace: Option<VoiceTrace>,
    ) -> Result<Option<Instant>, String> {
        let (tx, rx) = oneshot::channel();
        let frame = TurnFrame {
            bytes,
            submitted: first_in_segment.then_some(tx),
            trace,
        };
        unless_cancelled(self.frames.send(frame), &self.cancelled)
            .await
            .ok_or("stream cancelled")?
            .map_err(|_| "PCM player closed")?;
        if first_in_segment {
            let at = unless_cancelled(rx, &self.cancelled)
                .await
                .ok_or("stream cancelled")?
                .map_err(|_| "PCM player closed before submission")??;
            Ok(Some(at))
        } else {
            Ok(None)
        }
    }

    pub(crate) async fn play_segment<F: std::future::Future<Output = ()>>(
        &self,
        first: Vec<u8>,
        mut packets: PcmPackets,
        trace: Option<VoiceTrace>,
        on_started: impl FnOnce(Instant) -> F,
    ) -> (bool, Option<String>) {
        match self.push(first, true, trace).await {
            Ok(Some(at)) => on_started(at).await,
            Ok(None) => return (false, Some("PCM 播放没有开始".into())),
            Err(error) => return (false, Some(error)),
        }
        while let Some(packet) = unless_cancelled(packets.recv(), &self.cancelled).await {
            match packet {
                Some(Ok(frame)) => {
                    if let Err(error) = self.push(frame, false, None).await {
                        return (true, Some(error));
                    }
                }
                Some(Err(error)) => return (true, Some(error)),
                None => break,
            }
        }
        (true, None)
    }

    /// Must be awaited before starting a fallback voice. Drains on normal EOF
    /// and errors; cancellation instead drops/reset the device immediately.
    pub(crate) async fn finish(self) -> Result<(), String> {
        drop(self.frames);
        self.worker.await.map_err(|_| "PCM player task failed")?
    }
}

fn play_turn<O: PcmOutput>(
    mut frames: Receiver<TurnFrame>,
    cancelled: CancelCheck,
    open: impl FnOnce() -> Result<O, String>,
) -> Result<(), String> {
    if cancelled() {
        return Ok(());
    }
    let mut output = open()?;
    loop {
        if cancelled() {
            return Ok(());
        }
        output.reap()?;
        if output.queued() >= OUTPUT_FRAMES {
            std::thread::sleep(POLL);
            continue;
        }
        match frames.try_recv() {
            Ok(frame) => {
                if cancelled() {
                    return Ok(());
                }
                let result = output.write(frame.bytes);
                let at = Instant::now();
                if let Some(tx) = frame.submitted {
                    if result.is_ok() {
                        if let Some(trace) = frame.trace {
                            trace.record_at(Stage::PlaybackSubmitted, at);
                        }
                    }
                    let _ = tx.send(result.clone().map(|_| at));
                }
                result?;
            }
            Err(TryRecvError::Empty) => std::thread::sleep(POLL),
            Err(TryRecvError::Disconnected) => break,
        }
    }
    while output.queued() > 0 && !cancelled() {
        output.reap()?;
        if output.queued() > 0 {
            std::thread::sleep(POLL);
        }
    }
    Ok(())
}

trait PcmOutput {
    fn write(&mut self, bytes: Vec<u8>) -> Result<(), String>;
    fn reap(&mut self) -> Result<(), String>;
    fn queued(&self) -> usize;
}

fn play_with_output<O: PcmOutput>(
    first: Vec<u8>,
    mut packets: PcmPackets,
    cancelled: CancelCheck,
    on_started: impl FnOnce(Instant),
    open: impl FnOnce() -> Result<O, String>,
) -> Result<(), String> {
    if cancelled() {
        return Ok(());
    }
    let mut output = open()?;
    if cancelled() {
        return Ok(());
    }
    output.write(first)?;
    on_started(Instant::now());

    let failure = loop {
        if cancelled() {
            return Ok(());
        }
        output.reap()?;
        if output.queued() >= OUTPUT_FRAMES {
            std::thread::sleep(POLL);
            continue;
        }
        match packets.try_recv() {
            Ok(Ok(frame)) => output.write(frame)?,
            Ok(Err(err)) => break Some(err),
            Err(TryRecvError::Disconnected) => break None,
            Err(TryRecvError::Empty) => std::thread::sleep(POLL),
        }
    };
    while output.queued() > 0 && !cancelled() {
        output.reap()?;
        if output.queued() > 0 {
            std::thread::sleep(POLL);
        }
    }
    failure.map_or(Ok(()), Err)
}

struct WaveBlock {
    // WinMM borrows both allocations until the header can be unprepared.
    header: *mut WAVEHDR,
    _bytes: Vec<u8>,
}

impl Drop for WaveBlock {
    fn drop(&mut self) {
        // The queue only drops blocks that the driver has released.
        drop(unsafe { Box::from_raw(self.header) });
    }
}

struct WaveOutput {
    device: HWAVEOUT,
    queued: VecDeque<WaveBlock>,
}

impl PcmOutput for WaveOutput {
    fn write(&mut self, bytes: Vec<u8>) -> Result<(), String> {
        WaveOutput::write(self, bytes)
    }
    fn reap(&mut self) -> Result<(), String> {
        WaveOutput::reap(self)
    }
    fn queued(&self) -> usize {
        self.queued.len()
    }
}

fn mm_ok(result: u32, action: &str) -> Result<(), String> {
    if result == 0 {
        Ok(())
    } else {
        Err(format!("{action} failed ({result})"))
    }
}

impl WaveOutput {
    fn open() -> Result<Self, String> {
        let mut device = HWAVEOUT::default();
        let fmt = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: FISH_PCM_RATE,
            nAvgBytesPerSec: FISH_PCM_RATE * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        mm_ok(
            unsafe {
                waveOutOpen(
                    Some(&mut device),
                    WAVE_MAPPER,
                    &fmt,
                    None,
                    None,
                    CALLBACK_NULL,
                )
            },
            "waveOutOpen",
        )?;
        Ok(Self {
            device,
            queued: VecDeque::new(),
        })
    }

    fn write(&mut self, mut bytes: Vec<u8>) -> Result<(), String> {
        let block = WaveBlock {
            header: Box::into_raw(Box::new(WAVEHDR {
                lpData: PSTR(bytes.as_mut_ptr()),
                dwBufferLength: bytes.len() as u32,
                ..Default::default()
            })),
            _bytes: bytes,
        };
        let header = block.header;
        let size = size_of::<WAVEHDR>() as u32;
        mm_ok(
            unsafe { waveOutPrepareHeader(self.device, header, size) },
            "waveOutPrepareHeader",
        )?;
        // Register ownership before writing so the destructor also handles error paths.
        self.queued.push_back(block);
        mm_ok(
            unsafe { waveOutWrite(self.device, header, size) },
            "waveOutWrite",
        )
    }

    fn reap(&mut self) -> Result<(), String> {
        while let Some(block) = self.queued.front() {
            // The output driver updates the completion flag.
            let flags = unsafe { addr_of!((*block.header).dwFlags).read_volatile() };
            if flags & WHDR_DONE == 0 {
                break;
            }
            mm_ok(
                unsafe {
                    waveOutUnprepareHeader(self.device, block.header, size_of::<WAVEHDR>() as u32)
                },
                "waveOutUnprepareHeader",
            )?;
            self.queued.pop_front();
        }
        Ok(())
    }
}

impl Drop for WaveOutput {
    fn drop(&mut self) {
        if !self.queued.is_empty() {
            unsafe {
                waveOutReset(self.device);
            }
        }
        for block in self.queued.drain(..) {
            let result = unsafe {
                waveOutUnprepareHeader(self.device, block.header, size_of::<WAVEHDR>() as u32)
            };
            if result != 0 {
                // A faulty device may still own this header. Do not free native-owned buffers.
                tracing::warn!(result, "waveOut could not release a PCM buffer");
                std::mem::forget(block);
            }
        }
        let _ = unsafe { waveOutClose(self.device) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };

    fn request() -> TtsSpeakRequest {
        TtsSpeakRequest {
            text: String::new(),
            provider: "fish-tts".into(),
            voice: "fixture".into(),
            base_url: String::new(),
            model: "s2-pro".into(),
            api_key: None,
            tone: crate::protocol::PersonaTone::GentleBuddy,
            persistent_cache: false,
        }
    }

    #[derive(Default)]
    struct OutputLog {
        opens: AtomicUsize,
        closes: AtomicUsize,
        bytes: Mutex<Vec<u8>>,
        // Controlled logical costs, not acoustic or cloud measurements.
        clock: Mutex<u64>,
        submissions: Mutex<Vec<u64>>,
    }
    struct TestOutput {
        log: Arc<OutputLog>,
        queued: usize,
    }
    impl TestOutput {
        fn open(log: Arc<OutputLog>) -> Result<Self, String> {
            log.opens.fetch_add(1, Ordering::SeqCst);
            *log.clock.lock().unwrap() += 300;
            Ok(Self { log, queued: 0 })
        }
    }
    impl PcmOutput for TestOutput {
        fn write(&mut self, bytes: Vec<u8>) -> Result<(), String> {
            self.log.bytes.lock().unwrap().extend(bytes);
            self.log
                .submissions
                .lock()
                .unwrap()
                .push(*self.log.clock.lock().unwrap());
            self.queued += 1;
            assert!(self.queued <= OUTPUT_FRAMES);
            Ok(())
        }
        fn reap(&mut self) -> Result<(), String> {
            if self.queued > 0 {
                self.queued -= 1;
                *self.log.clock.lock().unwrap() += 40;
            }
            Ok(())
        }
        fn queued(&self) -> usize {
            self.queued
        }
    }
    impl Drop for TestOutput {
        fn drop(&mut self) {
            self.log.closes.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn two_prefetch_requests_overlap_before_first_completes_and_preserve_order() {
        let (text_tx, text_rx) = mpsc::unbounded_channel();
        for index in 2..=4 {
            text_tx.send(index.to_string()).unwrap();
        }
        drop(text_tx);
        let gate = Arc::new(tokio::sync::Notify::new());
        let (launched_tx, mut launched_rx) = mpsc::unbounded_channel();
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let finished = Arc::new(AtomicUsize::new(0));
        let mut segments = prefetch_with(
            request(),
            "1".into(),
            text_rx,
            Arc::new(|| false),
            Arc::new(AtomicBool::new(true)),
            None,
            {
                let (active, peak, finished, gate) =
                    (active.clone(), peak.clone(), finished.clone(), gate.clone());
                move |req, stop, permit, _| {
                    let id: u8 = req.text.parse().unwrap();
                    let current = active.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(current, Ordering::SeqCst);
                    launched_tx.send(id).unwrap();
                    let (tx, rx) = mpsc::channel(BUFFERED_FRAMES);
                    let (active, finished, gate) = (active.clone(), finished.clone(), gate.clone());
                    tokio::spawn(async move {
                        let _permit = permit;
                        if id == 1 {
                            gate.notified().await;
                        }
                        for _ in 0..BUFFERED_FRAMES + 1 {
                            if unless_cancelled(tx.send(Ok(vec![id; 2])), &stop)
                                .await
                                .is_none_or(|r| r.is_err())
                            {
                                break;
                            }
                        }
                        active.fetch_sub(1, Ordering::SeqCst);
                        finished.fetch_add(1, Ordering::SeqCst);
                    });
                    rx
                }
            },
        );
        assert_eq!(launched_rx.recv().await, Some(1));
        assert_eq!(launched_rx.recv().await, Some(2));
        assert!(
            tokio::time::timeout(Duration::from_millis(25), launched_rx.recv())
                .await
                .is_err()
        );
        assert_eq!(
            active.load(Ordering::SeqCst),
            2,
            "two bounded downloads are alive while the first is gated"
        );
        gate.notify_one();
        let mut order = Vec::new();
        while let Some(segment) = tokio::time::timeout(Duration::from_secs(2), segments.recv())
            .await
            .unwrap()
        {
            let id: u8 = segment.request.text.parse().unwrap();
            let mut packets = segment.packets.unwrap();
            let mut count = 0;
            while let Some(packet) = tokio::time::timeout(Duration::from_secs(2), packets.recv())
                .await
                .unwrap()
            {
                assert_eq!(packet.unwrap(), [id, id]);
                count += 1;
            }
            assert_eq!(count, BUFFERED_FRAMES + 1);
            order.push(id);
        }
        assert_eq!(order, [1, 2, 3, 4]);
        assert_eq!(peak.load(Ordering::SeqCst), 2);
        assert_eq!(finished.load(Ordering::SeqCst), 4);
        assert_eq!(active.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn first_sentence_plays_before_later_text_and_turn_reuses_one_output_with_segment_timing()
    {
        let (text_tx, text_rx) = mpsc::unbounded_channel();
        let (trace, path) = VoiceTrace::capture(Instant::now());
        let trace = trace.provider("fish-tts");
        let mut segments = prefetch_with(
            request(),
            "1".into(),
            text_rx,
            Arc::new(|| false),
            Arc::new(AtomicBool::new(true)),
            Some(trace.clone()),
            |req, _, permit, trace| {
                let (tx, rx) = mpsc::channel(BUFFERED_FRAMES);
                let id: u8 = req.text.parse().unwrap();
                if let Some(trace) = trace {
                    trace.record(Stage::FirstPcmFrame);
                }
                tx.try_send(Ok(vec![id; 2])).unwrap();
                drop(permit);
                rx
            },
        );
        let log = Arc::new(OutputLog::default());
        let output_log = log.clone();
        let player =
            TurnPlayer::with_output(Arc::new(|| false), move || TestOutput::open(output_log));
        let first = segments.recv().await.unwrap();
        let mut packets = first.packets.unwrap();
        let pcm = packets.recv().await.unwrap().unwrap();
        player.push(pcm, true, first.trace).await.unwrap().unwrap();
        assert_eq!(*log.bytes.lock().unwrap(), [1, 1]);
        assert_eq!(log.closes.load(Ordering::SeqCst), 0);
        // The second text is produced only after the first has been submitted.
        text_tx.send("2".into()).unwrap();
        drop(text_tx);
        let next = segments.recv().await.unwrap();
        let mut packets = next.packets.unwrap();
        player
            .push(packets.recv().await.unwrap().unwrap(), true, next.trace)
            .await
            .unwrap();
        assert!(segments.recv().await.is_none());
        player.finish().await.unwrap();
        assert_eq!(*log.bytes.lock().unwrap(), [1, 1, 2, 2]);
        assert_eq!(log.opens.load(Ordering::SeqCst), 1);
        assert_eq!(log.closes.load(Ordering::SeqCst), 1);
        assert_eq!(*log.submissions.lock().unwrap(), [300, 340]);
        let entries: Vec<serde_json::Value> = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        for segment in [0, 1] {
            for stage in ["NetworkQueued", "FirstPcmFrame", "PlaybackSubmitted"] {
                assert_eq!(
                    entries
                        .iter()
                        .filter(|e| e["segment"] == segment && e["stage"] == stage)
                        .count(),
                    1
                );
            }
        }
        let baseline = Arc::new(OutputLog::default());
        for id in [1, 2] {
            let (tx, rx) = mpsc::channel(1);
            drop(tx);
            play_with_output(
                vec![id; 2],
                rx,
                Arc::new(|| false),
                |_| {},
                || TestOutput::open(baseline.clone()),
            )
            .unwrap();
        }
        assert_eq!(*baseline.submissions.lock().unwrap(), [300, 640]);
        assert_eq!(baseline.opens.load(Ordering::SeqCst), 2);
        assert_eq!(baseline.closes.load(Ordering::SeqCst), 2);
        drop(trace);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn frames_pcm_across_arbitrary_http_boundaries_without_losing_samples() {
        let bytes: Vec<_> = (0..FRAME_BYTES * 2 + 6)
            .map(|index| (index % 255) as u8)
            .collect();
        let mut framer = PcmFramer::new();
        let mut delivered = Vec::new();
        for chunk in bytes.chunks(513) {
            framer
                .push(chunk, |frame| {
                    delivered.push(frame);
                    Ok(())
                })
                .unwrap();
        }
        assert_eq!(
            delivered.iter().map(Vec::len).collect::<Vec<_>>(),
            [FRAME_BYTES, FRAME_BYTES]
        );
        delivered.push(framer.finish().unwrap().unwrap());
        assert_eq!(delivered.concat(), bytes);
    }

    #[tokio::test]
    async fn request_failure_releases_its_permit_without_network_or_credentials() {
        let network = Arc::new(Semaphore::new(2));
        for _ in 0..4 {
            let permit = Arc::clone(&network).acquire_owned().await.unwrap();
            let mut packets = start(request(), Arc::new(|| false), permit, None);
            let error = tokio::time::timeout(Duration::from_secs(2), packets.recv())
                .await
                .unwrap()
                .unwrap()
                .unwrap_err();
            assert!(error.contains("未配置 Fish Audio API Key"));
            assert!(packets.recv().await.is_none());
        }
        let permits = tokio::time::timeout(Duration::from_secs(2), network.acquire_many(2))
            .await
            .unwrap()
            .unwrap();
        drop(permits);
        assert_eq!(network.available_permits(), 2);
    }

    #[tokio::test]
    async fn failure_before_and_after_submission_has_a_drained_closed_fallback_boundary() {
        for submitted in [false, true] {
            let log = Arc::new(OutputLog::default());
            let output_log = log.clone();
            let player = TurnPlayer::with_output(Arc::new(|| false), move || {
                if !submitted {
                    return Err::<TestOutput, _>("fixture open failure".into());
                }
                TestOutput::open(output_log)
            });
            let (tx, rx) = mpsc::channel(BUFFERED_FRAMES);
            let started = Arc::new(AtomicUsize::new(0));
            let (played, fault) = player
                .play_segment(vec![1, 2], rx, None, |_| {
                    started.fetch_add(1, Ordering::SeqCst);
                    tx.try_send(Err("fixture stream failure".into())).unwrap();
                    std::future::ready(())
                })
                .await;
            assert_eq!(played, submitted);
            assert!(fault.is_some());
            let finish = player.finish().await;
            assert_eq!(finish.is_ok(), submitted);
            assert_eq!(started.load(Ordering::SeqCst), usize::from(submitted));
            // The runtime only retries a sentence if this result is false.
            // Any local/file fallback starts after the player has joined.
            assert_eq!(
                log.opens.load(Ordering::SeqCst),
                log.closes.load(Ordering::SeqCst)
            );
            assert_eq!(
                *log.bytes.lock().unwrap(),
                if submitted { vec![1, 2] } else { vec![] }
            );
            assert_eq!(*log.clock.lock().unwrap(), if submitted { 340 } else { 0 });
        }
    }

    #[tokio::test]
    async fn cancelled_or_dropped_prefetch_releases_full_pcm_queues_and_network_slots() {
        for cancel_generation in [false, true] {
            let (text_tx, text_rx) = mpsc::unbounded_channel();
            for id in 2..=6 {
                text_tx.send(id.to_string()).unwrap();
            }
            let stop = Arc::new(AtomicBool::new(false));
            let stop_flag = stop.clone();
            let cancelled: CancelCheck = Arc::new(move || stop_flag.load(Ordering::SeqCst));
            let (launched_tx, mut launched_rx) = mpsc::unbounded_channel();
            let (done_tx, mut done_rx) = mpsc::unbounded_channel();
            let pending = prefetch_with(
                request(),
                "1".into(),
                text_rx,
                cancelled,
                Arc::new(AtomicBool::new(true)),
                None,
                move |_, stop, permit, _| {
                    launched_tx.send(()).unwrap();
                    let (tx, rx) = mpsc::channel(BUFFERED_FRAMES);
                    let done = done_tx.clone();
                    tokio::task::spawn_blocking(move || {
                        let network = permit.semaphore().clone();
                        for _ in 0..BUFFERED_FRAMES + 2 {
                            if send(&tx, Ok(vec![1, 2]), &*stop).is_err() {
                                break;
                            }
                        }
                        drop(permit);
                        done.send(network.available_permits()).unwrap();
                    });
                    rx
                },
            );
            for _ in 0..2 {
                tokio::time::timeout(Duration::from_secs(2), launched_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            }
            // Keep the LLM input sender open. Neither shutdown path may wait for EOF.
            if cancel_generation {
                stop.store(true, Ordering::SeqCst);
            }
            drop(pending);
            let mut permits = 0;
            for _ in 0..2 {
                permits = permits.max(
                    tokio::time::timeout(Duration::from_secs(2), done_rx.recv())
                        .await
                        .unwrap()
                        .unwrap(),
                );
            }
            assert_eq!(permits, 2);
            assert!(
                launched_rx.try_recv().is_err(),
                "no later requests after cancellation/receiver close"
            );
            drop(text_tx);
        }
    }

    #[tokio::test]
    async fn cancellation_releases_empty_text_wait_and_blocked_player_queue() {
        let (text_tx, text_rx) = mpsc::unbounded_channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let cancelled: CancelCheck = Arc::new(move || stop_flag.load(Ordering::SeqCst));
        let mut pending = prefetch_with(
            request(),
            "1".into(),
            text_rx,
            cancelled.clone(),
            Arc::new(AtomicBool::new(true)),
            None,
            |_, _, permit, _| {
                let (tx, rx) = mpsc::channel(1);
                drop(permit);
                drop(tx);
                rx
            },
        );
        drop(pending.recv().await.unwrap());
        stop.store(true, Ordering::SeqCst);
        assert!(
            tokio::time::timeout(Duration::from_secs(2), pending.recv())
                .await
                .unwrap()
                .is_none()
        );
        drop(text_tx);

        struct StalledOutput;
        impl PcmOutput for StalledOutput {
            fn write(&mut self, _: Vec<u8>) -> Result<(), String> {
                Ok(())
            }
            fn reap(&mut self) -> Result<(), String> {
                Ok(())
            }
            fn queued(&self) -> usize {
                OUTPUT_FRAMES
            }
        }
        stop.store(false, Ordering::SeqCst);
        let player = TurnPlayer::with_output(cancelled, || Ok(StalledOutput));
        for _ in 0..BUFFERED_FRAMES {
            player.push(vec![0, 0], false, None).await.unwrap();
        }
        {
            let push = player.push(vec![0, 0], false, None);
            tokio::pin!(push);
            tokio::select! {
                _ = &mut push => panic!("output backpressure must be present"),
                _ = tokio::time::sleep(Duration::from_millis(15)) => {}
            }
            stop.store(true, Ordering::SeqCst);
            assert!(
                tokio::time::timeout(Duration::from_secs(2), &mut push)
                    .await
                    .unwrap()
                    .is_err()
            );
        }
        tokio::time::timeout(Duration::from_secs(2), player.finish())
            .await
            .unwrap()
            .unwrap();
    }

    #[tokio::test]
    async fn stream_failure_releases_prefetch_backpressure_and_preserves_fallback_text_order() {
        let (text_tx, text_rx) = mpsc::unbounded_channel();
        for id in 2..=5 {
            text_tx.send(id.to_string()).unwrap();
        }
        drop(text_tx);
        let streaming = Arc::new(AtomicBool::new(true));
        let mut segments = prefetch_with(
            request(),
            "1".into(),
            text_rx,
            Arc::new(|| false),
            streaming.clone(),
            None,
            |req, stop, permit, _| {
                let (tx, rx) = mpsc::channel(BUFFERED_FRAMES);
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    if req.text == "1" {
                        let _ = send(&tx, Err("fixture".into()), &*stop);
                    } else {
                        for _ in 0..BUFFERED_FRAMES + 2 {
                            if send(&tx, Ok(vec![2, 2]), &*stop).is_err() {
                                break;
                            }
                        }
                    }
                });
                rx
            },
        );
        let mut first = segments.recv().await.unwrap();
        assert!(
            first
                .packets
                .as_mut()
                .unwrap()
                .recv()
                .await
                .unwrap()
                .is_err()
        );
        streaming.store(false, Ordering::Release);
        drop(first);
        let mut text = vec!["1".to_string()];
        while let Some(segment) = tokio::time::timeout(Duration::from_secs(2), segments.recv())
            .await
            .unwrap()
        {
            text.push(segment.request.text);
            // Production discards already-started streams after the fault.
            drop(segment.packets);
        }
        assert_eq!(text, ["1", "2", "3", "4", "5"]);
    }

    #[tokio::test]
    async fn following_request_failure_before_its_first_pcm_drains_prior_sentence_before_fallback()
    {
        let log = Arc::new(OutputLog::default());
        let output_log = log.clone();
        let player =
            TurnPlayer::with_output(Arc::new(|| false), move || TestOutput::open(output_log));
        player.push(vec![1, 2], true, None).await.unwrap();
        let permit = Arc::new(Semaphore::new(2)).acquire_owned().await.unwrap();
        let mut next = start(request(), Arc::new(|| false), permit, None);
        assert!(next.recv().await.unwrap().is_err());
        player.finish().await.unwrap();
        // A fallback can now begin without erasing/overlapping the prior PCM.
        assert_eq!(log.closes.load(Ordering::SeqCst), 1);
        assert_eq!(*log.bytes.lock().unwrap(), [1, 2]);
        assert_eq!(*log.clock.lock().unwrap(), 340);
    }

    #[test]
    fn rejects_error_and_non_pcm_responses_before_playback() {
        assert!(check_headers(200, "audio/pcm; rate=24000").is_ok());
        assert!(check_headers(429, "application/json").is_err());
        assert!(check_headers(200, "audio/mpeg").is_err());
        let mut framer = PcmFramer::new();
        assert!(framer.push(b"RI", |_| Ok(())).is_ok());
        assert!(
            framer
                .push(b"FF", |_| panic!("WAV must not be queued as PCM"))
                .is_err()
        );
        let mut framer = PcmFramer::new();
        framer.push(&[0, 1, 2], |_| Ok(())).unwrap();
        assert!(framer.finish().is_err());
    }

    #[test]
    fn first_pcm_diagnostic_marks_full_frames_and_short_eof_tails_once() {
        for size in [FRAME_BYTES + 2, 2] {
            let (trace, path) = VoiceTrace::capture(Instant::now());
            trace.scope(|| {
                let mut framer = PcmFramer::new();
                let mut samples = Vec::new();
                framer
                    .push(&vec![0; size], |frame| {
                        samples.extend(frame);
                        Ok(())
                    })
                    .unwrap();
                if let Some(tail) = framer.finish().unwrap() {
                    samples.extend(tail);
                }
                assert_eq!(samples.len(), size);
            });
            let log = std::fs::read_to_string(&path).unwrap();
            assert_eq!(log.lines().count(), 1);
            assert!(log.contains("FirstPcmFrame"));
            drop(trace);
            std::fs::remove_file(path).unwrap();
        }
    }

    #[test]
    fn full_pcm_queue_can_be_cancelled_without_waiting_for_the_consumer() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (tx, _rx) = mpsc::channel(1);
        tx.try_send(Ok(vec![0; FRAME_BYTES])).unwrap();
        let cancelled = Arc::new(AtomicBool::new(false));
        let stopped = cancelled.clone();
        let worker = std::thread::spawn(move || {
            send(&tx, Ok(vec![0; FRAME_BYTES]), &|| {
                stopped.load(Ordering::Acquire)
            })
        });
        cancelled.store(true, Ordering::Release);
        assert_eq!(worker.join().unwrap().unwrap_err(), "stream cancelled");
    }

    #[test]
    fn continuous_turn_opens_and_closes_one_player_and_never_replays_after_error() {
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicUsize, Ordering};
        #[derive(Default)]
        struct Counts {
            opens: AtomicUsize,
            closes: AtomicUsize,
            bytes: Mutex<Vec<u8>>,
        }
        struct Output(Arc<Counts>);
        impl PcmOutput for Output {
            fn write(&mut self, bytes: Vec<u8>) -> Result<(), String> {
                self.0.bytes.lock().unwrap().extend(bytes);
                Ok(())
            }
            fn reap(&mut self) -> Result<(), String> {
                Ok(())
            }
            fn queued(&self) -> usize {
                0
            }
        }
        impl Drop for Output {
            fn drop(&mut self) {
                self.0.closes.fetch_add(1, Ordering::SeqCst);
            }
        }
        for fail_after_first in [false, true] {
            let counts = Arc::new(Counts::default());
            let (tx, rx) = mpsc::channel(BUFFERED_FRAMES);
            let started = Arc::new(AtomicUsize::new(0));
            let result = play_with_output(
                vec![1, 2],
                rx,
                Arc::new(|| false),
                |_| {
                    started.fetch_add(1, Ordering::SeqCst);
                    assert_eq!(&*counts.bytes.lock().unwrap(), &[1, 2]);
                    // The rest of the turn arrives only after playback starts.
                    tx.try_send(if fail_after_first {
                        Err("fixture failure".into())
                    } else {
                        Ok(vec![3, 4])
                    })
                    .unwrap();
                    drop(tx);
                },
                || {
                    counts.opens.fetch_add(1, Ordering::SeqCst);
                    Ok(Output(counts.clone()))
                },
            );
            assert_eq!(result.is_err(), fail_after_first);
            assert_eq!(started.load(Ordering::SeqCst), 1);
            assert_eq!(counts.opens.load(Ordering::SeqCst), 1);
            assert_eq!(counts.closes.load(Ordering::SeqCst), 1);
            assert_eq!(
                &*counts.bytes.lock().unwrap(),
                if fail_after_first {
                    &[1, 2][..]
                } else {
                    &[1, 2, 3, 4][..]
                }
            );
        }
    }
}
