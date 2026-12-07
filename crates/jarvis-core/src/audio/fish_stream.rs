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
use tokio::sync::Semaphore;
use tokio::sync::mpsc::{self, Receiver, Sender, error::TryRecvError, error::TrySendError};
use windows::Win32::Media::Audio::*;
use windows::core::PSTR;

const FRAME_BYTES: usize = FISH_PCM_RATE as usize * 2 * 40 / 1000;
const BUFFERED_FRAMES: usize = 6;
const OUTPUT_FRAMES: usize = 3;
const POLL: Duration = Duration::from_millis(5);
pub(crate) type PcmPackets = Receiver<Result<Vec<u8>, String>>;
pub(crate) type CancelCheck = Arc<dyn Fn() -> bool + Send + Sync>;

pub(crate) fn start(
    req: TtsSpeakRequest,
    cancelled: CancelCheck,
    network: Arc<Semaphore>,
    trace: Option<VoiceTrace>,
) -> PcmPackets {
    let (tx, rx) = mpsc::channel(BUFFERED_FRAMES);
    tokio::spawn(async move {
        if let Some(trace) = &trace {
            trace.record(Stage::NetworkQueued);
        }
        let Ok(permit) = network.acquire_owned().await else {
            return;
        };
        if cancelled() || tx.is_closed() {
            return;
        }
        if let Some(trace) = &trace {
            trace.record(Stage::NetworkAcquired);
        }
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let download = || download(&req, &tx, &cancelled);
            let result = match trace {
                Some(trace) => trace.scope(download),
                None => download(),
            };
            if let Err(err) = result {
                let _ = send(&tx, Err(err), &*cancelled);
            }
        });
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
