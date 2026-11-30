//! CPU-only low-priority WASAPI microphone level, energy VAD gate, and 16kHz PCM16 utterance capture.
//! Strictly 0 MB VRAM and runs with `THREAD_PRIORITY_BELOW_NORMAL`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Lock-free runtime flags coordinating Push-to-Talk holding and TTS echo suppression.
#[derive(Debug, Default)]
pub struct MicRuntimeFlags {
    pub push_to_talk_mode: AtomicBool,
    pub ptt_held: AtomicBool,
    pub suppress_auto_vad: AtomicBool,
    pub recording: AtomicBool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VadTransition {
    None,
    SpeechStarted,
    SpeechEnded,
    BargeInDetected,
}

pub(super) const MIC_SAMPLE_RATE: u32 = 16_000;
pub(crate) const MAX_UTTERANCE_SECONDS: usize = 45;

pub enum CapturedSpeech {
    Complete {
        wav_bytes: Vec<u8>,
        // Automatic mode estimates this from the last voiced packet. PTT uses key release.
        input_ended_at: Instant,
    },
    TooLong,
}

const SHORT_PAUSE: Duration = Duration::from_millis(700);
const PAUSE_IN_LONG_UTTERANCE: Duration = Duration::from_millis(1100);
const LONG_UTTERANCE_AFTER: Duration = Duration::from_millis(1500);

#[cfg(any(windows, test))]
fn barge_in_detected(above_since: &mut Option<Instant>, level: f32, now: Instant) -> bool {
    const BARGE_IN_LEVEL: f32 = 0.08;
    const BARGE_IN_HOLD: Duration = Duration::from_millis(75);
    if level < BARGE_IN_LEVEL {
        *above_since = None;
        return false;
    }
    now.duration_since(*above_since.get_or_insert(now)) >= BARGE_IN_HOLD
}

/// Lightweight dual-threshold voice activity detection with elapsed-time end detection.
#[derive(Debug, Clone, Default)]
pub struct VadGate {
    started_at: Option<Instant>,
    last_voiced_at: Option<Instant>,
}

impl VadGate {
    pub fn force_start(&mut self, now: Instant) {
        self.started_at = Some(now);
        self.last_voiced_at = Some(now);
    }

    pub fn update(&mut self, level: f32, now: Instant) -> VadTransition {
        const ONSET_LEVEL: f32 = 0.05;
        const CONTINUE_LEVEL: f32 = 0.022;
        let Some(started_at) = self.started_at else {
            if level >= ONSET_LEVEL {
                self.force_start(now);
                return VadTransition::SpeechStarted;
            }
            return VadTransition::None;
        };

        if level >= CONTINUE_LEVEL {
            self.last_voiced_at = Some(now);
            return VadTransition::None;
        }

        let last_voiced_at = self.last_voiced_at.unwrap_or(started_at);
        let pause = if last_voiced_at.duration_since(started_at) >= LONG_UTTERANCE_AFTER {
            PAUSE_IN_LONG_UTTERANCE
        } else {
            SHORT_PAUSE
        };
        if now.duration_since(last_voiced_at) >= pause {
            self.started_at = None;
            return VadTransition::SpeechEnded;
        }
        VadTransition::None
    }

    pub fn is_speech_active(&self) -> bool {
        self.started_at.is_some()
    }
}

#[cfg(any(windows, test))]
#[derive(Default)]
struct UtteranceBuffer {
    pcm: Vec<i16>,
    too_long: bool,
}

#[cfg(any(windows, test))]
impl UtteranceBuffer {
    const MAX_SAMPLES: usize = MIC_SAMPLE_RATE as usize * MAX_UTTERANCE_SECONDS;
    const MIN_SAMPLES: usize = MIC_SAMPLE_RATE as usize / 4;

    fn clear(&mut self) {
        self.pcm.clear();
        self.too_long = false;
    }

    fn append(&mut self, samples: &[i16]) {
        if self.too_long {
            return;
        }
        if samples.len() > Self::MAX_SAMPLES - self.pcm.len() {
            self.pcm.clear();
            self.too_long = true;
        } else {
            self.pcm.extend_from_slice(samples);
        }
    }

    fn finish(&mut self, input_ended_at: Instant) -> Option<CapturedSpeech> {
        let result = if self.too_long {
            Some(CapturedSpeech::TooLong)
        } else if self.pcm.len() >= Self::MIN_SAMPLES {
            Some(CapturedSpeech::Complete {
                wav_bytes: encode_pcm16_wav(&self.pcm, MIC_SAMPLE_RATE),
                input_ended_at,
            })
        } else {
            None
        };
        self.clear();
        result
    }
}

/// Encode mono 16-bit PCM samples into a valid RIFF/WAVE byte buffer.
pub fn encode_pcm16_wav(samples: &[i16], sample_rate: u32) -> Vec<u8> {
    let data_bytes = (samples.len() * 2) as u32;
    let riff_size = 36 + data_bytes;

    let mut buf = Vec::with_capacity(44 + data_bytes as usize);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&sample_rate.to_le_bytes());
    buf.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    buf.extend_from_slice(&2u16.to_le_bytes());
    buf.extend_from_slice(&16u16.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_bytes.to_le_bytes());
    for &s in samples {
        buf.extend_from_slice(&s.to_le_bytes());
    }
    buf
}

pub struct MicMonitorHandle {
    stop_flag: Arc<AtomicBool>,
    join_handle: Option<JoinHandle<()>>,
    pub format_summary: String,
}

impl MicMonitorHandle {
    pub fn start<F>(flags: Arc<MicRuntimeFlags>, on_sample: F) -> Result<Self, String>
    where
        F: Fn(f32, VadTransition, Option<CapturedSpeech>) + Send + 'static,
    {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop_flag);
        let (init_tx, init_rx) = mpsc::sync_channel::<Result<String, String>>(1);

        let join_handle = std::thread::Builder::new()
            .name("jarvis-mic-vad".to_string())
            .spawn(move || {
                run_capture_loop(thread_stop, flags, init_tx, on_sample);
            })
            .map_err(|e| format!("spawn mic thread failed: {e}"))?;

        let format_summary = match init_rx.recv_timeout(Duration::from_secs(4)) {
            Ok(Ok(summary)) => summary,
            Ok(Err(err)) => {
                stop_flag.store(true, Ordering::Relaxed);
                let _ = join_handle.join();
                return Err(err);
            }
            Err(_) => {
                stop_flag.store(true, Ordering::Relaxed);
                let _ = join_handle.join();
                return Err("初始化麦克风采集超时".to_string());
            }
        };

        Ok(Self {
            stop_flag,
            join_handle: Some(join_handle),
            format_summary,
        })
    }
}

impl Drop for MicMonitorHandle {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(windows)]
fn run_capture_loop<F>(
    stop_flag: Arc<AtomicBool>,
    runtime_flags: Arc<MicRuntimeFlags>,
    init_tx: mpsc::SyncSender<Result<String, String>>,
    on_sample: F,
) where
    F: Fn(f32, VadTransition, Option<CapturedSpeech>),
{
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Audio::{
        eCapture, eCommunications, eConsole, IAudioCaptureClient, IAudioClient,
        IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_SHAREMODE_SHARED, WAVEFORMATEX,
        WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };

    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
    const PREROLL_SAMPLES: usize = MIC_SAMPLE_RATE as usize * 45 / 100;

    unsafe {
        // Yield CPU priority to active games.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);

        let init_res = CoInitializeEx(None, COINIT_MULTITHREADED);
        let should_uninit = init_res.is_ok();
        if init_res.is_err() && init_res != RPC_E_CHANGED_MODE {
            let _ = init_tx.send(Err(format!("COM 初始化失败: {init_res:?}")));
            return;
        }

        let setup_res: Result<
            (
                IAudioClient,
                IAudioCaptureClient,
                bool,
                u16,
                u16,
                u32,
                String,
            ),
            String,
        > = (|| {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    .map_err(|e| format!("MMDeviceEnumerator failed: {e}"))?;
            let (role_label, device) =
                match enumerator.GetDefaultAudioEndpoint(eCapture, eCommunications) {
                    Ok(dev) => ("默认通信麦克风", dev),
                    Err(_) => (
                        "默认录制麦克风",
                        enumerator
                            .GetDefaultAudioEndpoint(eCapture, eConsole)
                            .map_err(|e| format!("未找到可用的默认麦克风设备: {e}"))?,
                    ),
                };

            let audio_client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("激活麦克风设备失败: {e}"))?;

            let fmt_ptr: *mut WAVEFORMATEX = audio_client
                .GetMixFormat()
                .map_err(|e| format!("读取麦克风格式失败: {e}"))?;
            let format_tag = (*fmt_ptr).wFormatTag;
            let channels = (*fmt_ptr).nChannels.max(1);
            let sample_rate = (*fmt_ptr).nSamplesPerSec.max(8_000);
            let bits_per_sample = (*fmt_ptr).wBitsPerSample;

            let is_float = if format_tag == WAVE_FORMAT_IEEE_FLOAT {
                true
            } else if format_tag == WAVE_FORMAT_EXTENSIBLE {
                let ext = &*(fmt_ptr as *const WAVEFORMATEXTENSIBLE);
                ext.SubFormat.data1 == 3
            } else {
                false
            };

            let init_client =
                audio_client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, fmt_ptr, None);
            CoTaskMemFree(Some(fmt_ptr as *const _));
            init_client.map_err(|e| format!("初始化 WASAPI 录音流失败: {e}"))?;

            let capture_client: IAudioCaptureClient = audio_client
                .GetService()
                .map_err(|e| format!("获取 IAudioCaptureClient 失败: {e}"))?;
            audio_client
                .Start()
                .map_err(|e| format!("启动麦克风采集失败: {e}"))?;

            let summary = format!(
                "{role_label} ({sample_rate}Hz/{channels}ch/{bits_per_sample}bit {})",
                if is_float { "float" } else { "pcm" }
            );
            Ok((
                audio_client,
                capture_client,
                is_float,
                bits_per_sample,
                channels,
                sample_rate,
                summary,
            ))
        })();

        let (audio_client, capture_client, is_float, bits_per_sample, channels, src_rate, summary) =
            match setup_res {
                Ok(ok) => ok,
                Err(err) => {
                    let _ = init_tx.send(Err(err));
                    if should_uninit {
                        CoUninitialize();
                    }
                    return;
                }
            };
        let _ = init_tx.send(Ok(summary));

        let mut vad = VadGate::default();
        let mut smoothed = 0.0_f32;
        let mut last_emit = Instant::now() - Duration::from_millis(200);
        let mut preroll_pcm: VecDeque<i16> = VecDeque::with_capacity(PREROLL_SAMPLES + 256);
        let mut utterance = UtteranceBuffer::default();
        let mut resample_accum = 0.0_f64;
        let mut ptt_recording = false;
        let mut above_barge_in_since = None;
        let step = src_rate as f64 / MIC_SAMPLE_RATE as f64;
        let ch = channels as usize;

        while !stop_flag.load(Ordering::Relaxed) {
            let mut packet_frames = capture_client.GetNextPacketSize().unwrap_or(0);
            let mut peak_rms = 0.0_f32;
            let mut got_audio_packet = false;
            let mut packet_mono: Vec<i16> = Vec::new();

            while packet_frames > 0 {
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames = 0_u32;
                let mut flags = 0_u32;
                if capture_client
                    .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                    .is_err()
                {
                    break;
                }
                if !data_ptr.is_null() && num_frames > 0 {
                    got_audio_packet = true;
                    let frames = num_frames as usize;
                    if (flags & 0x2) != 0 {
                        packet_mono.resize(packet_mono.len() + frames, 0);
                    } else {
                        let mut sum_sq = 0.0_f32;
                        let mut mono_samples = Vec::with_capacity(frames);

                        if is_float && bits_per_sample == 32 {
                            let samples =
                                std::slice::from_raw_parts(data_ptr as *const f32, frames * ch);
                            for frame in samples.chunks_exact(ch) {
                                let mut best = 0.0_f32;
                                for &s in frame {
                                    let clamped = s.clamp(-1.0, 1.0);
                                    if clamped.abs() > best.abs() {
                                        best = clamped;
                                    }
                                }
                                sum_sq += best * best;
                                mono_samples.push((best * i16::MAX as f32) as i16);
                            }
                        } else if !is_float && bits_per_sample == 16 {
                            let samples =
                                std::slice::from_raw_parts(data_ptr as *const i16, frames * ch);
                            for frame in samples.chunks_exact(ch) {
                                let mut best = 0_i16;
                                for &s in frame {
                                    if s.saturating_abs() > best.saturating_abs() {
                                        best = s;
                                    }
                                }
                                let norm = best as f32 / i16::MAX as f32;
                                sum_sq += norm * norm;
                                mono_samples.push(best);
                            }
                        } else if !is_float && bits_per_sample == 24 {
                            let bytes = std::slice::from_raw_parts(data_ptr, frames * ch * 3);
                            for frame in bytes.chunks_exact(ch * 3) {
                                let mut best = 0_i32;
                                for ch_bytes in frame.chunks_exact(3) {
                                    let raw = ((ch_bytes[2] as i8 as i32) << 16)
                                        | ((ch_bytes[1] as i32) << 8)
                                        | (ch_bytes[0] as i32);
                                    if raw.abs() > best.abs() {
                                        best = raw;
                                    }
                                }
                                let norm = best as f32 / 8_388_608.0_f32;
                                sum_sq += norm * norm;
                                mono_samples.push((best >> 8) as i16);
                            }
                        } else if !is_float && bits_per_sample == 32 {
                            let samples =
                                std::slice::from_raw_parts(data_ptr as *const i32, frames * ch);
                            for frame in samples.chunks_exact(ch) {
                                let mut best = 0_i32;
                                for &s in frame {
                                    if s.saturating_abs() > best.saturating_abs() {
                                        best = s;
                                    }
                                }
                                let norm = best as f32 / 2_147_483_648.0_f32;
                                sum_sq += norm * norm;
                                mono_samples.push((best >> 16) as i16);
                            }
                        }

                        if !mono_samples.is_empty() {
                            let rms = (sum_sq / mono_samples.len() as f32).sqrt();
                            peak_rms = peak_rms.max((rms * 10.0).clamp(0.0, 1.0));
                            packet_mono.extend_from_slice(&mono_samples);
                        }
                    }
                }
                let _ = capture_client.ReleaseBuffer(num_frames);
                packet_frames = capture_client.GetNextPacketSize().unwrap_or(0);
            }

            if got_audio_packet {
                smoothed = smoothed * 0.5 + peak_rms * 0.5;
            } else {
                smoothed *= 0.92;
            }

            let is_ptt_mode = runtime_flags.push_to_talk_mode.load(Ordering::Relaxed);
            let ptt_held = runtime_flags.ptt_held.load(Ordering::Relaxed);
            let suppressed = runtime_flags.suppress_auto_vad.load(Ordering::Relaxed);
            let was_ptt_recording = ptt_recording;
            let now = Instant::now();

            let (transition, actively_recording) = if is_ptt_mode || ptt_recording || ptt_held {
                vad = VadGate::default();
                above_barge_in_since = None;
                if !ptt_recording && ptt_held {
                    ptt_recording = true;
                    let onset = if suppressed {
                        VadTransition::BargeInDetected
                    } else {
                        VadTransition::SpeechStarted
                    };
                    (onset, true)
                } else if ptt_recording && !ptt_held {
                    ptt_recording = false;
                    (VadTransition::SpeechEnded, false)
                } else {
                    (VadTransition::None, ptt_recording)
                }
            } else if suppressed {
                let input_level = if got_audio_packet { smoothed } else { 0.0 };
                if barge_in_detected(&mut above_barge_in_since, input_level, now) {
                    above_barge_in_since = None;
                    runtime_flags
                        .suppress_auto_vad
                        .store(false, Ordering::Relaxed);
                    vad.force_start(now);
                    (VadTransition::BargeInDetected, true)
                } else {
                    vad = VadGate::default();
                    utterance.clear();
                    (VadTransition::None, false)
                }
            } else {
                above_barge_in_since = None;
                let tr = vad.update(if got_audio_packet { smoothed } else { 0.0 }, now);
                (tr, vad.is_speech_active())
            };

            runtime_flags.recording.store(
                actively_recording || transition == VadTransition::SpeechEnded,
                Ordering::Release,
            );
            if transition == VadTransition::SpeechStarted
                || transition == VadTransition::BargeInDetected
            {
                utterance.clear();
                utterance.append(preroll_pcm.make_contiguous());
                preroll_pcm.clear();
                resample_accum = 0.0;
            }

            if !packet_mono.is_empty() {
                let mut resampled_chunk = Vec::new();
                let mut idx = resample_accum;
                while (idx as usize) < packet_mono.len() {
                    resampled_chunk.push(packet_mono[idx as usize]);
                    idx += step;
                }
                resample_accum = idx - packet_mono.len() as f64;

                if actively_recording
                    || transition == VadTransition::SpeechStarted
                    || transition == VadTransition::BargeInDetected
                {
                    utterance.append(&resampled_chunk);
                } else {
                    for s in resampled_chunk {
                        if preroll_pcm.len() >= PREROLL_SAMPLES {
                            preroll_pcm.pop_front();
                        }
                        preroll_pcm.push_back(s);
                    }
                }
            }

            let wav_out = if transition == VadTransition::SpeechEnded {
                let input_ended_at = if was_ptt_recording {
                    now
                } else {
                    vad.last_voiced_at.unwrap_or(now)
                };
                utterance.finish(input_ended_at)
            } else {
                None
            };

            if transition != VadTransition::None
                || last_emit.elapsed() >= Duration::from_millis(100)
            {
                on_sample(smoothed, transition, wav_out);
                last_emit = Instant::now();
            }

            std::thread::sleep(Duration::from_millis(15));
        }

        let _ = audio_client.Stop();

        if should_uninit {
            CoUninitialize();
        }
    }
}

#[cfg(not(windows))]
fn run_capture_loop<F>(
    stop_flag: Arc<AtomicBool>,
    _runtime_flags: Arc<MicRuntimeFlags>,
    init_tx: mpsc::SyncSender<Result<String, String>>,
    _on_sample: F,
) where
    F: Fn(f32, VadTransition, Option<CapturedSpeech>),
{
    let _ = init_tx.send(Ok("non-windows stub".to_string()));
    while !stop_flag.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_voice_can_interrupt_but_brief_noise_does_not() {
        let base = Instant::now();
        let mut active = None;
        assert!(!barge_in_detected(&mut active, 0.1, base));
        assert!(!barge_in_detected(
            &mut active,
            0.03,
            base + Duration::from_millis(50)
        ));
        assert!(!barge_in_detected(
            &mut active,
            0.1,
            base + Duration::from_millis(85)
        ));
        assert!(barge_in_detected(
            &mut active,
            0.1,
            base + Duration::from_millis(160)
        ));
    }

    #[test]
    fn vad_ends_short_utterances_after_700_ms_regardless_of_poll_count() {
        let mut vad = VadGate::default();
        let now = Instant::now();
        assert_eq!(vad.update(0.01, now), VadTransition::None);
        assert_eq!(vad.update(0.06, now), VadTransition::SpeechStarted);
        for _ in 0..100 {
            assert_eq!(
                vad.update(0.01, now + SHORT_PAUSE - Duration::from_millis(1)),
                VadTransition::None
            );
        }
        assert_eq!(
            vad.update(0.01, now + SHORT_PAUSE),
            VadTransition::SpeechEnded
        );
        assert!(!vad.is_speech_active());
    }

    #[test]
    fn vad_preserves_speech_on_both_sides_of_a_pause_in_a_long_utterance() {
        let mut vad = VadGate::default();
        let now = Instant::now();
        let continued = now + Duration::from_secs(2);
        assert_eq!(vad.update(0.06, now), VadTransition::SpeechStarted);
        assert_eq!(vad.update(0.03, continued), VadTransition::None);
        assert_eq!(
            vad.update(0.01, continued + Duration::from_millis(900)),
            VadTransition::None
        );
        let resumed = continued + Duration::from_secs(1);
        assert_eq!(vad.update(0.03, resumed), VadTransition::None);
        assert_eq!(
            vad.update(0.01, resumed + PAUSE_IN_LONG_UTTERANCE),
            VadTransition::SpeechEnded
        );
        assert_eq!(vad.last_voiced_at, Some(resumed));
    }

    #[test]
    fn capture_keeps_long_audio_and_rejects_overflow_as_one_utterance() {
        let mut buffer = UtteranceBuffer::default();
        let now = Instant::now();
        let samples = vec![42; UtteranceBuffer::MAX_SAMPLES];
        buffer.append(&samples);
        let Some(CapturedSpeech::Complete { wav_bytes, .. }) = buffer.finish(now) else {
            panic!("capture at the limit should produce a complete WAV");
        };
        assert_eq!(wav_bytes.len(), 44 + samples.len() * 2);
        assert_eq!(wav_bytes[wav_bytes.len() - 2..], 42_i16.to_le_bytes());

        buffer.append(&samples);
        buffer.append(&[99]);
        assert!(matches!(buffer.finish(now), Some(CapturedSpeech::TooLong)));
        buffer.append(&samples[..UtteranceBuffer::MIN_SAMPLES]);
        assert!(matches!(
            buffer.finish(now),
            Some(CapturedSpeech::Complete { .. })
        ));
    }

    #[test]
    fn encode_pcm16_wav_writes_valid_header_and_payload() {
        let samples = vec![0i16, 1000, -1000, 32767];
        let wav = encode_pcm16_wav(&samples, 16_000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(wav.len(), 44 + samples.len() * 2);
    }
}
