//! File playback through a shared WASAPI output. Streaming PCM keeps its own FIFO.
use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink, Source, cpal::BufferSize};
use std::{
    fs::File,
    io::BufReader,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

pub(super) type PlaybackStart = (u64, Receiver<Instant>);

#[derive(Default)]
pub(super) struct FilePlayback {
    main: Option<Sink>,
    bgm: Option<Sink>,
    music: Option<Arc<Sink>>,
    stream: Option<OutputStream>,
    stream_failed: Arc<AtomicBool>,
}

impl FilePlayback {
    fn stream(&mut self) -> Result<&OutputStream, String> {
        if self.stream_failed.swap(false, Ordering::AcqRel) {
            self.stop_main();
            self.stop_bgm();
            if let Some(sink) = self.music.take() { sink.stop(); }
            self.stream = None;
        }
        if self.stream.is_none() {
            let failed = self.stream_failed.clone();
            let report_error = move |error| {
                failed.store(true, Ordering::Release);
                tracing::warn!(%error, "WASAPI output stream failed");
            };
            let builder = || {
                OutputStreamBuilder::from_default_device()
                    .map(|builder| builder.with_error_callback(report_error.clone()))
            };
            let mut stream = builder()
                .and_then(|builder| {
                    builder
                        .with_buffer_size(BufferSize::Fixed(256))
                        .open_stream()
                })
                .or_else(|_| builder()?.open_stream_or_fallback())
                .map_err(|error| format!("无法打开音频输出设备：{error}"))?;
            stream.log_on_drop(false);
            self.stream = Some(stream);
        }
        Ok(self.stream.as_ref().expect("output stream initialized"))
    }

    pub(super) fn play_main(
        &mut self,
        path: &Path,
        generation: &Arc<AtomicU64>,
        expected: u64,
        done: Option<tokio::sync::oneshot::Sender<()>>,
    ) -> Result<PlaybackStart, String> {
        let source = open_decoder(path)?;
        let len_ms = source.total_duration().map(duration_ms).unwrap_or(0);
        let sink = Sink::connect_new(self.stream()?.mixer());
        if generation.load(Ordering::Acquire) != expected {
            return Err("播放已取消".into());
        }
        let (started, first_sample) = mpsc::channel();
        sink.append(OwnedSource::new(
            source,
            generation,
            expected,
            Some(started),
            done,
        ));
        self.main = Some(sink);
        Ok((len_ms, first_sample))
    }

    pub(super) fn play_music(
        &mut self, path: &Path, generation: &Arc<AtomicU64>, expected: u64, volume: &Arc<AtomicU32>,
    ) -> Result<Arc<Sink>, String> {
        if generation.load(Ordering::Acquire) != expected { return Err("播放已取消".into()); }
        let source = open_decoder(path)?;
        let sink = Arc::new(Sink::connect_new(self.stream()?.mixer()));
        if generation.load(Ordering::Acquire) != expected { return Err("播放已取消".into()); }
        let source = OwnedSource::new(source, generation, expected, None, None);
        sink.append(MusicGain::new(source, volume.clone()));
        if let Some(old) = self.music.replace(sink.clone()) { old.stop(); }
        Ok(sink)
    }

    pub(super) fn music_device_failed(&self) -> bool {
        self.stream_failed.load(Ordering::Acquire)
    }

    pub(super) fn play_bgm(
        &mut self,
        path: &Path,
        generation: &Arc<AtomicU64>,
        expected: u64,
    ) -> Result<(), String> {
        self.stop_bgm();
        let file = File::open(path).map_err(|error| format!("无法读取背景音乐：{error}"))?;
        let bytes = file.metadata().map_err(|error| error.to_string())?.len();
        let source = Decoder::builder()
            .with_data(BufReader::new(file))
            .with_byte_len(bytes)
            .build_looped()
            .map_err(|error| format!("无法解码背景音乐：{error}"))?;
        let sink = Sink::connect_new(self.stream()?.mixer());
        if generation.load(Ordering::Acquire) != expected {
            return Err("播放已取消".into());
        }
        sink.set_volume(0.0);
        sink.append(OwnedSource::new(source, generation, expected, None, None));
        self.bgm = Some(sink);
        Ok(())
    }

    pub(super) fn set_bgm_volume(&self, volume: u16) {
        if let Some(sink) = &self.bgm {
            sink.set_volume(bgm_gain(volume));
        }
    }

    pub(super) fn stop_main(&mut self) {
        if let Some(sink) = self.main.take() {
            sink.stop();
        }
    }

    pub(super) fn stop_bgm(&mut self) {
        if let Some(sink) = self.bgm.take() {
            sink.stop();
        }
    }
}

// Ramp on the rendering thread so phase changes do not wait for the player queue.
struct MusicGain<S> {
    inner: S,
    target: Arc<AtomicU32>,
    gain: f32,
    step: f32,
}

impl<S: Source> MusicGain<S> {
    fn new(inner: S, target: Arc<AtomicU32>) -> Self {
        let gain = f32::from_bits(target.load(Ordering::Acquire));
        let step = 1.0 / (0.04 * inner.sample_rate() as f32 * f32::from(inner.channels())).max(1.0);
        Self { inner, target, gain, step }
    }
}

impl<S: Source> Iterator for MusicGain<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let sample = self.inner.next()?;
        let target = f32::from_bits(self.target.load(Ordering::Relaxed));
        self.gain += (target - self.gain).clamp(-self.step, self.step);
        Some(sample * self.gain)
    }
}

impl<S: Source> Source for MusicGain<S> {
    fn current_span_len(&self) -> Option<usize> { self.inner.current_span_len() }
    fn channels(&self) -> u16 { self.inner.channels() }
    fn sample_rate(&self) -> u32 { self.inner.sample_rate() }
    fn total_duration(&self) -> Option<Duration> { self.inner.total_duration() }
}

fn open_decoder(path: &Path) -> Result<Decoder<BufReader<File>>, String> {
    let file = File::open(path).map_err(|error| format!("无法读取音频文件：{error}"))?;
    Decoder::try_from(file).map_err(|error| format!("无法解码音频：{error}"))
}

fn duration_ms(duration: Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}

fn bgm_gain(volume: u16) -> f32 {
    f32::from(volume.min(1000)) / 1000.0
}

// Fence each source on the render thread without waiting for the control queue.
// The device can still have samples that were submitted before cancellation.
struct OwnedSource<S> {
    inner: S,
    generation: Arc<AtomicU64>,
    expected: u64,
    first_sample: Option<Sender<Instant>>,
    done: Option<tokio::sync::oneshot::Sender<()>>,
}

impl<S> OwnedSource<S> {
    fn new(
        inner: S,
        generation: &Arc<AtomicU64>,
        expected: u64,
        first_sample: Option<Sender<Instant>>,
        done: Option<tokio::sync::oneshot::Sender<()>>,
    ) -> Self {
        Self {
            inner,
            generation: generation.clone(),
            expected,
            first_sample,
            done,
        }
    }

    fn signal_done(&mut self) {
        if let Some(tx) = self.done.take() {
            let _ = tx.send(());
        }
    }
}

impl<S> Drop for OwnedSource<S> {
    fn drop(&mut self) {
        self.signal_done();
    }
}

impl<S: Source> Iterator for OwnedSource<S> {
    type Item = f32;
    fn next(&mut self) -> Option<Self::Item> {
        if self.generation.load(Ordering::Acquire) != self.expected {
            self.first_sample = None;
            self.signal_done();
            return None;
        }
        let Some(sample) = self.inner.next() else {
            self.signal_done();
            return None;
        };
        if let Some(started) = self.first_sample.take() {
            let _ = started.send(Instant::now());
        }
        Some(sample)
    }
}

impl<S: Source> Source for OwnedSource<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }
    fn channels(&self) -> u16 {
        self.inner.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn audio_rodio_decodes_mp3_with_large_id3v23_cover() {
        // Create a valid ID3v2.3 APIC frame and synthetic silent MPEG-1 Layer III frames.
        // The JPEG payload is opaque to the audio decoder.
        let mut image = b"\0image/jpeg\0\x03\0\xff\xd8".to_vec();
        image.resize(130 * 1024, 0);
        image.extend_from_slice(b"\xff\xd9");
        let mut tag = b"APIC".to_vec();
        tag.extend_from_slice(&(image.len() as u32).to_be_bytes());
        tag.extend_from_slice(&[0, 0]);
        tag.extend_from_slice(&image);
        let len = tag.len();
        let mut bytes = b"ID3\x03\0\0".to_vec();
        bytes.extend([21, 14, 7, 0].map(|shift| ((len >> shift) & 0x7f) as u8));
        bytes.extend_from_slice(&tag);
        for _ in 0..16 {
            bytes.extend_from_slice(b"\xff\xfb\x90\xc4");
            bytes.extend([0; 413]);
        }
        let decoder = Decoder::try_from(Cursor::new(bytes)).unwrap();
        assert_eq!(decoder.sample_rate(), 44_100);
        let samples: Vec<_> = decoder.take(1_152 * 4).collect();
        assert_eq!(samples.len(), 1_152 * 4);
        assert!(samples.iter().all(|sample| sample.is_finite()));
    }


    #[test]
    fn audio_rodio_music_gain_ramps_without_stopping_the_source() {
        let volume = Arc::new(AtomicU32::new(1.0_f32.to_bits()));
        let samples = rodio::buffer::SamplesBuffer::new(2, 8_000, vec![1.0; 2_000]);
        let mut music = MusicGain::new(samples, volume.clone());
        assert_eq!(music.next(), Some(1.0));
        volume.store(0.2_f32.to_bits(), Ordering::Release);
        assert!(music.next().unwrap() > 0.2);
        assert!((music.nth(650).unwrap() - 0.2).abs() < 0.001);
        volume.store(1.0_f32.to_bits(), Ordering::Release);
        assert!(music.next().unwrap() < 1.0);
        assert_eq!(music.nth(650), Some(1.0));
    }

    #[test]
    fn audio_rodio_rejects_damaged_audio() {
        assert!(Decoder::try_from(Cursor::new(vec![0_u8; 1_024])).is_err());
    }

    #[test]
    fn audio_rodio_f9_fences_main_and_looping_bgm_on_next_sample() {
        let main = Arc::new(AtomicU64::new(7));
        let bgm = Arc::new(AtomicU64::new(4));
        let (done_tx, mut done_rx) = tokio::sync::oneshot::channel();
        let mut main_source = OwnedSource::new(
            rodio::source::SineWave::new(200.0),
            &main,
            7,
            None,
            Some(done_tx),
        );
        let mut bgm_source =
            OwnedSource::new(rodio::source::SineWave::new(100.0), &bgm, 4, None, None);
        assert!(main_source.next().is_some());
        assert!(bgm_source.next().is_some());
        assert!(done_rx.try_recv().is_err());
        main.fetch_add(1, Ordering::SeqCst);
        bgm.fetch_add(1, Ordering::SeqCst);
        assert!(main_source.next().is_none());
        assert!(done_rx.try_recv().is_ok(), "取消截断时必须立即触发真实播放结束回执");
        assert!(bgm_source.next().is_none());
        for (level, gain) in [(0, 0.0), (280, 0.28), (1_000, 1.0), (2_000, 1.0)] {
            assert_eq!(bgm_gain(level), gain);
        }
    }

    #[test]
    #[ignore = "requires GAMEMATE_AUDIO_SMOKE_TRACK and briefly plays on the default Windows output"]
    fn audio_rodio_local_track_device_smoke() {
        use crate::audio::{PreparedTtsAudio, TtsHandle};
        let track =
            std::path::PathBuf::from(std::env::var_os("GAMEMATE_AUDIO_SMOKE_TRACK").unwrap());
        let decoder = open_decoder(&track).unwrap();
        let metadata_ms = decoder.total_duration().map(duration_ms);
        let samples = decoder.sample_rate() as usize * usize::from(decoder.channels()) * 5;
        assert!(
            decoder.take(samples).any(|sample| sample.abs() > 0.0001),
            "track is silent"
        );
        let tts = TtsHandle::new();
        let owner = tts.playback_generation();
        let attempt = Instant::now();
        let outcome = tts.play_prepared_audio(
            PreparedTtsAudio {
                path: Some(track),
                is_wav: false,
                engine_label: "本机音频验证".into(),
                voice_used: String::new(),
                persistent: true,
                fallback_est_ms: 45_000,
                cleaned_text: String::new(),
                fallback_reason: None,
            },
            Some(owner),
        );
        let started = outcome
            .playback_started_at
            .unwrap_or_else(|| panic!("{:?}", outcome.fallback_reason));
        assert!(outcome.fallback_reason.is_none());
        assert_eq!(Some(outcome.duration_ms), metadata_ms);
        std::thread::sleep(Duration::from_millis(300));
        let stop = Instant::now();
        tts.stop_now();
        tts.stop_generation(owner)
            .recv_timeout(Duration::from_millis(500))
            .unwrap();
        eprintln!(
            "source_duration_ms={}, first_render_sample_ms={:.2}, stop_ack_ms={:.2}",
            outcome.duration_ms,
            started.duration_since(attempt).as_secs_f64() * 1000.0,
            stop.elapsed().as_secs_f64() * 1000.0
        );
    }
}
