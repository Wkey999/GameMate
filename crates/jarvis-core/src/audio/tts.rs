//! Multi-backend interruptible Neural TTS engine with Rodio file playback and Windows SAPI 5 fallback.
//!
//! Backends:
//! - `edge-tts`: Microsoft Edge Neural TTS (`edge_tts` v7.3.1+ Python sidecar, zero console window)
//! - `minimax-tts`: MiniMax Cloud `t2a_v2` (0 MB VRAM, high-emotion Chinese AI-niang voices)
//! - `openai-tts`: OpenAI-compatible `/audio/speech` (OpenAI, GPT-SoVITS, Kokoro)
//! - `local-sapi` / `local-sherpa`: Windows SAPI 5 offline fallback (`ISpVoice`)
//!
//! A single Windows player thread owns the Rodio mixer and COM STA SAPI voice.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;
use tracing::{info, warn};

use crate::audio::bailian;
use crate::audio::masters::{load_master_entry, persona_to_master_key, resolve_master_wav};
use crate::brain::http::{base64_decode, base64_encode, winhttp_post_bytes};
#[cfg(not(windows))]
use crate::brain::http::winhttp_post_bytes_with_headers;
use crate::protocol::{ApiProviderConfig, PersonaTone};
use std::time::{Duration, Instant};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
pub(crate) const FISH_FIRST_AUDIO_TIMEOUT: Duration = Duration::from_secs(6);

#[derive(Debug, Clone)]
pub struct TtsSpeakRequest {
    pub text: String,
    pub provider: String,
    pub voice: String,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<String>,
    pub tone: PersonaTone,
    pub persistent_cache: bool,
}

#[derive(Debug, Clone)]
pub struct TtsPlayOutcome {
    pub engine_label: String,
    pub voice_used: String,
    pub duration_ms: u64,
    pub playback_started_at: Option<Instant>,
    pub fallback_reason: Option<String>,
}

/// Pre-synthesized audio asset ready for playback (used by pipelined prefetch).
#[derive(Debug, Clone)]
pub struct PreparedTtsAudio {
    pub path: Option<PathBuf>,
    pub is_wav: bool,
    pub engine_label: String,
    pub voice_used: String,
    pub persistent: bool,
    pub fallback_est_ms: u64,
    pub cleaned_text: String,
    pub fallback_reason: Option<String>,
}

pub fn bgm_percent_to_mci_volume(percent: u8) -> u16 {
    percent.min(100) as u16 * 10
}

pub fn bgm_fade_steps(from: u16, to: u16, steps: usize) -> Vec<u16> {
    if steps <= 1 { return vec![to]; }
    (0..steps).map(|i| {
        (from as i64 + (to as i64 - from as i64) * i as i64 / (steps - 1) as i64) as u16
    }).collect()
}

#[cfg(windows)]
#[path="dice_sapi.rs"]
mod dice_sapi;
enum PlayerMsg {
    Dice {
        play_gen:u64, text:String, reply:Sender<Instant>,
        #[cfg(test)] sink:Option<PathBuf>,
    },
    PlayFile {
        path: PathBuf,
        play_gen: u64,
        reply_tx: Sender<Result<(u64, mpsc::Receiver<Instant>), String>>,
        done_tx: Option<tokio::sync::oneshot::Sender<()>>,
    },
    PlaySapi {
        text: String,
        play_gen: u64,
        reply_tx: Option<Sender<Instant>>,
        done_tx: Option<tokio::sync::oneshot::Sender<()>>,
    },
    StartBgm {
        path: PathBuf,
        volume: u16,
        bgm_gen: u64,
    },
    PlayMusic { path: PathBuf, generation: u64, state: MusicState, reply: Sender<Result<(), String>> },
    StopBgmFade { bgm_gen: u64 },
    StopBgm,
    StopGeneration { play_gen: u64, reply_tx: Sender<()> },
    Stop,
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MusicState {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub path: PathBuf,
    pub paused: bool,
}

struct MusicTrack {
    state: MusicState,
    #[cfg(windows)]
    sink: Option<Arc<rodio::Sink>>,
}

struct MusicOutput {
    generation: Arc<AtomicU64>,
    volume: Arc<AtomicU32>,
    track: std::sync::Mutex<Option<MusicTrack>>,
    /// A track that drained on its own, kept until the runtime decides whether to continue.
    finished: std::sync::Mutex<Option<(u64, MusicState)>>,
    #[cfg(test)]
    synthetic_pos_ms: Arc<AtomicU64>,
}

impl Default for MusicOutput {
    fn default() -> Self {
        Self {
            generation: Arc::new(AtomicU64::new(0)),
            volume: Arc::new(AtomicU32::new(1.0_f32.to_bits())),
            track: std::sync::Mutex::new(None),
            finished: std::sync::Mutex::new(None),
            #[cfg(test)]
            synthetic_pos_ms: Arc::new(AtomicU64::new(0)),
        }
    }
}

impl MusicOutput {
    fn reserve(&self, expected: Option<u64>) -> Option<u64> {
        let mut track = self.track.lock().unwrap();
        let current = self.generation.load(Ordering::Acquire);
        if expected.is_some_and(|expected| expected != current) { return None; }
        let next = current.wrapping_add(1);
        self.generation.store(next, Ordering::Release);
        #[cfg(windows)]
        if let Some(sink) = track.as_ref().and_then(|track| track.sink.as_ref()) {
            sink.stop();
        }
        *track = None;
        // Any explicit stop or manual switch cancels a pending auto-continue.
        *self.finished.lock().unwrap() = None;
        Some(next)
    }

    fn state(&self) -> Option<MusicState> {
        let mut track = self.track.lock().unwrap();
        self.remove_finished(&mut track);
        track.as_ref().map(|track| track.state.clone())
    }

    /// Only a source that drained by itself counts; a paused track never does.
    #[cfg(any(windows, test))]
    fn record_finished(&self, track: Option<MusicTrack>) {
        if let Some(track) = track.filter(|track| !track.state.paused) {
            let generation = self.generation.load(Ordering::Acquire);
            *self.finished.lock().unwrap() = Some((generation, track.state));
        }
    }

    #[cfg(windows)]
    fn remove_finished(&self, track: &mut Option<MusicTrack>) {
        if track.as_ref().and_then(|track| track.sink.as_ref()).is_some_and(|sink| sink.empty()) {
            self.record_finished(track.take());
        }
    }

    #[cfg(not(windows))]
    fn remove_finished(&self, _: &mut Option<MusicTrack>) {}
}

pub struct TtsHandle {
    tx: Sender<PlayerMsg>,
    active_gen: Arc<AtomicU64>,
    bgm_gen: Arc<AtomicU64>,
    music: Arc<MusicOutput>,
    synthetic_music: bool,
    join_handle: Option<JoinHandle<()>>,
}

impl Default for TtsHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl TtsHandle {
    pub fn new() -> Self {
        Self::new_with_music(false)
    }

    pub(crate) fn new_with_music(synthetic_music: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let music = Arc::new(MusicOutput::default());
        let thread_music = music.clone();
        let active_gen = Arc::new(AtomicU64::new(0));
        let thread_gen = Arc::clone(&active_gen);
        let bgm_gen = Arc::new(AtomicU64::new(0));
        let thread_bgm_gen = Arc::clone(&bgm_gen);
        let join_handle = std::thread::Builder::new()
            .name("jarvis-tts-player".to_string())
            .spawn(move || {
                run_player_loop(rx, thread_gen, thread_bgm_gen, thread_music);
            })
            .ok();
        Self {
            tx,
            active_gen,
            bgm_gen,
            music,
            synthetic_music,
            join_handle,
        }
    }

    /// Reserve a new track immediately, independently of TTS and ambient audio.
    pub(crate) fn reserve_music(&self) -> u64 {
        self.music.reserve(None).expect("an unconditional music reservation cannot fail")
    }

    pub(crate) fn music_generation(&self) -> u64 {
        self.music.generation.load(Ordering::Acquire)
    }

    pub(crate) fn play_music(&self, path: PathBuf, generation: u64, state: MusicState) -> Result<(), String> {
        if self.synthetic_music {
            let mut track = self.music.track.lock().unwrap();
            if self.music_generation() != generation { return Err("播放已取消".into()); }
            *track = Some(MusicTrack {
                state,
                #[cfg(windows)]
                sink: None,
            });
            return Ok(());
        }

        let (reply, result) = mpsc::channel();
        self.tx.send(PlayerMsg::PlayMusic { path, generation, state, reply })
            .map_err(|_| "音频播放线程不可用".to_owned())?;
        match result.recv_timeout(Duration::from_secs(4)) {
            Ok(result) => result,
            Err(_) => {
                self.music.reserve(Some(generation));
                Err("音乐启动超时".into())
            }
        }
    }

    pub(crate) fn music_state(&self) -> Option<MusicState> { self.music.state() }

    pub(crate) fn music_position_ms(&self) -> Option<u64> {
        let mut track = self.music.track.lock().unwrap();
        self.music.remove_finished(&mut track);
        let current = track.as_ref()?;
        #[cfg(windows)]
        if let Some(sink) = current.sink.as_ref() {
            return Some(sink.get_pos().as_millis() as u64);
        }
        #[cfg(test)]
        if self.synthetic_music {
            return Some(self.music.synthetic_pos_ms.load(Ordering::Acquire));
        }
        let _ = current;
        Some(0)
    }

    #[cfg(test)]
    pub(crate) fn set_music_position_for_test(&self, pos_ms: u64) {
        self.music.synthetic_pos_ms.store(pos_ms, Ordering::Release);
    }

    /// A track that played to its natural end, still owned by the current generation.
    pub(crate) fn take_finished_music(&self) -> Option<(u64, MusicState)> {
        let mut track = self.music.track.lock().unwrap();
        self.music.remove_finished(&mut track);
        drop(track);
        let finished = self.music.finished.lock().unwrap().take()?;
        (finished.0 == self.music.generation.load(Ordering::Acquire)).then_some(finished)
    }

    #[cfg(test)]
    pub(crate) fn finish_music_for_test(&self) {
        let mut track = self.music.track.lock().unwrap();
        if track.as_ref().is_some_and(|track| !track.state.paused) {
            self.music.record_finished(track.take());
        }
    }

    pub(crate) fn stop_music(&self) { self.music.reserve(None); }

    pub(crate) fn pause_music(&self) -> bool { self.set_music_paused(true) }

    pub(crate) fn resume_music(&self) -> bool { self.set_music_paused(false) }

    fn set_music_paused(&self, paused: bool) -> bool {
        let mut track = self.music.track.lock().unwrap();
        self.music.remove_finished(&mut track);
        let Some(track) = track.as_mut() else { return false };
        track.state.paused = paused;
        #[cfg(windows)]
        if let Some(sink) = &track.sink {
            if paused { sink.pause(); } else { sink.play(); }
        }
        true
    }

    pub(crate) fn set_music_volume(&self, gain: f32) {
        self.music.volume.store(gain.clamp(0.0, 1.0).to_bits(), Ordering::Release);
    }

    #[cfg(test)]
    pub(crate) fn music_volume(&self) -> f32 {
        f32::from_bits(self.music.volume.load(Ordering::Acquire))
    }

    pub(crate) fn dice_sapi(&self, play_gen:u64, text:String, #[cfg(test)] sink:Option<PathBuf>)->mpsc::Receiver<Instant>{
        let (reply,rx)=mpsc::channel();
        let _=self.tx.send(PlayerMsg::Dice{play_gen,text,reply,#[cfg(test)] sink});
        rx
    }

    pub fn speak(&self, text: &str) {
        let cleaned = format_text_for_tts_backend(text, "local-sapi", "");
        if cleaned.is_empty() {
            return;
        }
        let play_gen = self.active_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send(PlayerMsg::Stop);
        let _ = self.tx.send(PlayerMsg::PlaySapi {
            text: cleaned,
            play_gen,
            reply_tx: None,
            done_tx: None,
        });
    }

    pub fn stop_now(&self) {
        self.bgm_gen.fetch_add(1, Ordering::SeqCst);
        self.active_gen.fetch_add(1, Ordering::SeqCst);
        let _ = self.tx.send(PlayerMsg::Stop);
    }

    pub fn start_bgm(&self, path: PathBuf, volume: u16) {
        let _ = self.tx.send(PlayerMsg::StartBgm {
            path,
            volume: volume.min(1000),
            bgm_gen: self.bgm_gen.fetch_add(1, Ordering::SeqCst) + 1,
        });
    }

    pub fn stop_bgm(&self) {
        self.bgm_gen.fetch_add(1, Ordering::SeqCst);
        let _ = self.tx.send(PlayerMsg::StopBgm);
    }

    pub fn stop_bgm_fade(&self) {
        let bgm_gen = self.bgm_gen.load(Ordering::SeqCst);
        let _ = self.tx.send(PlayerMsg::StopBgmFade { bgm_gen });
    }

    pub(crate) fn playback_generation(&self) -> u64 {
        self.active_gen.load(Ordering::SeqCst)
    }

    /// Reserve one cancellable file playback without letting a late task take a newer owner.
    pub(crate) fn claim_playback(&self, expected: u64) -> Option<u64> {
        self.active_gen.compare_exchange(expected, expected.wrapping_add(1),
            Ordering::SeqCst, Ordering::SeqCst).ok().map(|_| expected.wrapping_add(1))
    }

    pub(crate) fn stop_generation(&self, play_gen: u64) -> mpsc::Receiver<()> {
        // Invalidate queued playback first. The player also checks its actual owner, so a
        // delayed stop cannot close a newer file or SAPI voice already on the player thread.
        let _ = self.active_gen.compare_exchange(play_gen, play_gen.wrapping_add(1),
            Ordering::SeqCst, Ordering::SeqCst);
        let (reply_tx, reply_rx) = mpsc::channel();
        let _ = self.tx.send(PlayerMsg::StopGeneration { play_gen, reply_tx });
        reply_rx
    }

    pub fn synthesize_and_play(&self, req: TtsSpeakRequest) -> TtsPlayOutcome {
        let play_gen = self.active_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send(PlayerMsg::Stop);
        let prepared = prepare_tts_audio(&req, play_gen);
        self.play_prepared_audio(prepared, Some(play_gen))
    }

    /// Play an already-prepared audio file (supports pipelined next-sentence prefetching).
    pub fn play_prepared_audio(
        &self,
        prepared: PreparedTtsAudio,
        expected_gen: Option<u64>,
    ) -> TtsPlayOutcome {
        self.play_prepared_audio_with_done(prepared, expected_gen, None)
    }

    /// 播放已准备音频并可选挂载真实结束/取消完成回执 `done_tx`（用于播报官精准收字幕，估时仅作上限兜底）。
    pub fn play_prepared_audio_with_done(
        &self,
        prepared: PreparedTtsAudio,
        expected_gen: Option<u64>,
        mut done_tx: Option<tokio::sync::oneshot::Sender<()>>,
    ) -> TtsPlayOutcome {
        if prepared.path.is_none() && prepared.cleaned_text.is_empty() {
            return TtsPlayOutcome {
                engine_label: "empty".to_string(),
                voice_used: String::new(),
                duration_ms: 0,
                playback_started_at: None,
                fallback_reason: None,
            };
        }

        let play_gen = match expected_gen {
            Some(g) => {
                if self.active_gen.load(Ordering::SeqCst) != g {
                    if !prepared.persistent {
                        if let Some(ref p) = prepared.path {
                            let _ = fs::remove_file(p);
                        }
                    }
                    return TtsPlayOutcome {
                        engine_label: prepared.engine_label,
                        voice_used: prepared.voice_used,
                        duration_ms: 0,
                        playback_started_at: None,
                        fallback_reason: Some("interrupted before playback".to_string()),
                    };
                }
                g
            }
            None => {
                let g = self.active_gen.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = self.tx.send(PlayerMsg::Stop);
                g
            }
        };

        let Some(path) = prepared.path else {
            let playback_started_at =
                self.play_sapi_if_current(&prepared.cleaned_text, play_gen, done_tx);
            return TtsPlayOutcome {
                engine_label: prepared.engine_label,
                voice_used: prepared.voice_used,
                duration_ms: prepared.fallback_est_ms,
                playback_started_at,
                fallback_reason: prepared.fallback_reason,
            };
        };

        let (reply_tx, reply_rx) = mpsc::channel();
        // 文件播放失败兜底到 SAPI 时需要还能通知外部完成，因此先用内部 channel 桥接转发。
        let (file_done_tx, file_done_rx) = if done_tx.is_some() {
            let (tx, rx) = tokio::sync::oneshot::channel();
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        let start = self
            .tx
            .send(PlayerMsg::PlayFile {
                path: path.clone(),
                play_gen,
                reply_tx,
                done_tx: file_done_tx,
            })
            .map_err(|_| "音频播放线程不可用".to_owned())
            .and_then(|()| reply_rx.recv().map_err(|_| "音频播放线程已结束".to_owned())?)
            .and_then(|(duration, first_sample)| {
                first_sample
                    .recv_timeout(Duration::from_secs(2))
                    .map_err(|_| "音频输出没有开始".to_owned())
                    .map(|started| (duration, started))
            });

        if let Ok((duration_ms, playback_started_at)) = start {
            if self.active_gen.load(Ordering::SeqCst) == play_gen {
                if let (Some(outer), Some(inner_rx)) = (done_tx.take(), file_done_rx) {
                    std::thread::Builder::new()
                        .name("tts-done-bridge".into())
                        .spawn(move || {
                            let _ = inner_rx.blocking_recv();
                            let _ = outer.send(());
                        })
                        .ok();
                }
                if !prepared.persistent {
                    cleanup_old_cache_files(&path);
                }
                return TtsPlayOutcome {
                    engine_label: prepared.engine_label,
                    voice_used: prepared.voice_used,
                    duration_ms: if duration_ms > 0 {
                        duration_ms
                    } else {
                        prepared.fallback_est_ms
                    },
                    playback_started_at: Some(playback_started_at),
                    fallback_reason: prepared.fallback_reason,
                };
            }
        }

        if !prepared.persistent {
            let _ = fs::remove_file(&path);
        }
        if self.active_gen.load(Ordering::SeqCst) != play_gen {
            return TtsPlayOutcome {
                engine_label: prepared.engine_label,
                voice_used: prepared.voice_used,
                duration_ms: 0,
                playback_started_at: None,
                fallback_reason: Some("interrupted before playback".to_string()),
            };
        }

        let reason = start.err().unwrap_or_else(|| "音频输出没有开始".to_owned());
        warn!(%reason, "File audio playback failed");
        if prepared.cleaned_text.trim().is_empty() {
            let _ = self.stop_generation(play_gen);
            return TtsPlayOutcome {
                engine_label: prepared.engine_label,
                voice_used: prepared.voice_used,
                duration_ms: 0,
                playback_started_at: None,
                fallback_reason: Some(format!("音频播放失败：{reason}")),
            };
        }

        let playback_started_at =
            self.play_sapi_if_current(&prepared.cleaned_text, play_gen, done_tx);
        let (engine_label, voice_used, fallback_reason) = if playback_started_at.is_some() {
            (
                "Windows SAPI 5（离线兜底）".into(),
                "SAPI5".into(),
                format!("音频播放失败，已切换至 SAPI 5 离线兜底：{reason}"),
            )
        } else {
            (
                prepared.engine_label,
                prepared.voice_used,
                format!("音频播放失败，SAPI 5 也未能启动：{reason}"),
            )
        };
        TtsPlayOutcome {
            engine_label,
            voice_used,
            duration_ms: prepared.fallback_est_ms,
            playback_started_at,
            fallback_reason: Some(fallback_reason),
        }
    }

    fn play_sapi_if_current(
        &self,
        text: &str,
        play_gen: u64,
        done_tx: Option<tokio::sync::oneshot::Sender<()>>,
    ) -> Option<Instant> {
        if self.active_gen.load(Ordering::SeqCst) != play_gen {
            return None;
        }
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(PlayerMsg::PlaySapi {
                text: text.to_string(),
                play_gen,
                reply_tx: Some(reply_tx),
                done_tx,
            })
            .ok()?;
        reply_rx.recv_timeout(Duration::from_millis(500)).ok()
    }
}

/// Synthesize (or fetch from persistent cache) audio to disk without blocking current playback.
pub fn prepare_tts_audio(req: &TtsSpeakRequest, file_id: u64) -> PreparedTtsAudio {
    prepare_tts_audio_with(req, file_id, tts_persistent_dir, synthesize_fresh)
}

// Keep cache promotion and provider synthesis on the same path in offline fixtures.
fn prepare_tts_audio_with(
    req: &TtsSpeakRequest,
    file_id: u64,
    cache_dir: impl FnOnce() -> Result<PathBuf, String>,
    synthesize: impl FnOnce(&str, &str, &TtsSpeakRequest, u64)
        -> Result<(PathBuf, bool, String, String, Option<String>), String>,
) -> PreparedTtsAudio {
    let formatted = format_text_for_tts_backend(&req.text, &req.provider, &req.model);
    let trimmed = formatted.as_str();
    if trimmed.is_empty() {
        return PreparedTtsAudio {
            path: None,
            is_wav: false,
            engine_label: "empty".to_string(),
            voice_used: String::new(),
            persistent: req.persistent_cache,
            fallback_est_ms: 0,
            cleaned_text: String::new(),
            fallback_reason: None,
        };
    }

    let provider = req.provider.trim().to_ascii_lowercase();
    let fallback_est_ms = (trimmed.chars().count() as u64 * 230).clamp(1200, 15_000);

    if provider == "local-sapi" || provider == "local-sherpa" {
        return PreparedTtsAudio {
            path: None,
            is_wav: false,
            engine_label: "Windows SAPI 5".to_string(),
            voice_used: "SAPI5".to_string(),
            persistent: req.persistent_cache,
            fallback_est_ms,
            cleaned_text: formatted,
            fallback_reason: None,
        };
    }

    let synth_res: Result<(PathBuf, bool, String, String, Option<String>), String> =
        if req.persistent_cache {
            let dir = cache_dir().ok();
            if let Some((hit_path, is_wav, engine_label, voice_used)) = dir.as_ref()
                .and_then(|dir| find_existing_persistent_cache_in(dir, trimmed, req))
            {
                info!("TTS persistent cache hit: {}", hit_path.display());
                Ok((hit_path, is_wav, engine_label, voice_used, None))
            } else {
                synthesize(trimmed, &provider, req, file_id).map(
                    |(tmp_path, is_wav, engine_label, voice_used, fallback_note)| {
                        let final_path = if let Some(dir) = dir.filter(|_| fallback_note.is_none()) {
                            promote_to_persistent_cache(
                                &dir,
                                trimmed,
                                req,
                                &tmp_path,
                                is_wav,
                                &engine_label,
                            )
                            .unwrap_or(tmp_path)
                        } else {
                            tmp_path
                        };
                        (final_path, is_wav, engine_label, voice_used, fallback_note)
                    },
                )
            }
        } else {
            synthesize(trimmed, &provider, req, file_id)
        };

    match synth_res {
        Ok((path, is_wav, engine_label, voice_used, fallback_note)) => PreparedTtsAudio {
            path: Some(path),
            is_wav,
            engine_label,
            voice_used,
            persistent: req.persistent_cache && fallback_note.is_none(),
            fallback_est_ms,
            cleaned_text: formatted,
            fallback_reason: fallback_note,
        },
        Err(err) => {
            warn!("Neural TTS ({provider}) synthesis failed, falling back to SAPI 5: {err}");
            PreparedTtsAudio {
                path: None,
                is_wav: false,
                engine_label: "Windows SAPI 5（离线兜底）".to_string(),
                voice_used: "SAPI5".to_string(),
                persistent: req.persistent_cache,
                fallback_est_ms,
                cleaned_text: formatted,
                fallback_reason: Some(err),
            }
        }
    }
}

/// Split long dynamic LLM answers into balanced sentence chunks for pipelined prefetch TTS playback.
pub fn split_tts_sentences(text: &str) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.chars().count() <= 28 {
        return vec![trimmed.to_string()];
    }

    let mut raw_parts: Vec<String> = Vec::new();
    let mut current = String::new();
    for ch in trimmed.chars() {
        current.push(ch);
        if matches!(ch, '。' | '！' | '？' | '!' | '?' | '；' | ';' | '\n') {
            let piece = current.trim();
            if !piece.is_empty() {
                raw_parts.push(piece.to_string());
            }
            current.clear();
        }
    }
    let tail = current.trim();
    if !tail.is_empty() {
        raw_parts.push(tail.to_string());
    }

    if raw_parts.len() <= 1 {
        return raw_parts;
    }

    let mut merged: Vec<String> = Vec::new();
    for part in raw_parts {
        if let Some(prev) = merged.last_mut() {
            if prev.chars().count() < 10
                || (part.chars().count() < 8 && prev.chars().count() + part.chars().count() <= 42)
            {
                prev.push_str(&part);
                continue;
            }
        }
        merged.push(part);
    }

    if merged.len() >= 2 && merged.last().is_some_and(|s| s.chars().count() < 8) {
        if let Some(last) = merged.pop() {
            if let Some(prev) = merged.last_mut() {
                prev.push_str(&last);
            }
        }
    }

    merged
}

impl Drop for TtsHandle {
    fn drop(&mut self) {
        self.active_gen.fetch_add(1, Ordering::SeqCst);
        let _ = self.tx.send(PlayerMsg::Shutdown);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

/// Strip Emoji, pictographs, and Markdown markers before TTS synthesis so symbols are never spoken aloud.
pub fn sanitize_tts_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        let code = ch as u32;
        let is_emoji_or_sym = (0x1F300..=0x1FAFF).contains(&code)
            || (0x2600..=0x27BF).contains(&code)
            || code == 0xFE0F
            || code == 0xFE0E
            || code == 0x200D
            || code == 0x20E3;
        if is_emoji_or_sym || matches!(ch, '*' | '`' | '#' | '~' | '_') {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim().to_string()
}

/// Convert inline performance tags (`[停顿]`, `[轻笑]`, `[冷笑]`, `[打哈欠]`, `[耳语]`, `[结巴]`, `[笑]`, `[叹气]`)
/// into native MiniMax Speech 2.8 interjection tags, or clean pauses/stripping for Edge/OpenAI/SAPI.
pub fn format_text_for_tts_backend(input: &str, provider: &str, model: &str) -> String {
    let is_minimax_v28 = provider.trim().eq_ignore_ascii_case("minimax-tts")
        && (model.trim().is_empty()
            || !model.trim().to_ascii_lowercase().starts_with("speech-")
            || model.trim().to_ascii_lowercase().starts_with("speech-2.8"));

    let prepared = super::spoken::prepare_for_tts(input, super::spoken::SpokenStyle::Normal);
    let cleaned = sanitize_tts_text(&prepared.spoken_text);
    // Keep evidence/UI text intact; only the synthesis copy speaks these provenance tags.
    let mut text = cleaned
        .replace(
            "【剧透】【社区转述，任务原文待核】",
            "下面涉及剧透，这段来自社区转述、官方原文待核，",
        )
        .replace(
            "【社区转述，任务原文待核】",
            "这段来自社区转述、官方原文待核，",
        )
        .replace("【剧透】", "提醒一下，下面涉及剧透，");

    let pairs: &[(&str, &str, &str)] = &[
        ("[轻笑]", " (chuckle) ", " "),
        ("[冷笑]", " (chuckle) ", " "),
        ("[笑]", " (laughs) ", " "),
        ("[打哈欠]", " (yawns) ", " "),
        ("[叹气]", " (sighs) ", " "),
        ("[停顿]", "……", "……"),
        ("[耳语]", " ", " "),
        ("[结巴]", " ", " "),
    ];

    for (tag, minimax_rep, plain_rep) in pairs {
        let rep = if is_minimax_v28 {
            minimax_rep
        } else {
            plain_rep
        };
        if text.contains(tag) {
            text = text.replace(tag, rep);
        }
    }

    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Pure-Rust hex decoder for MiniMax `t2a_v2` inline `data.audio` strings.
pub fn decode_hex_string(hex: &str) -> Result<Vec<u8>, String> {
    let trimmed = hex.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if !trimmed.len().is_multiple_of(2) {
        return Err("Hex audio string has odd length".to_string());
    }
    let bytes = trimmed.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("Invalid hex character byte: 0x{b:02x}")),
    }
}

/// Resolve character-specific custom voice override if configured, otherwise fallback to manifest Fish ID (for fish-tts) or global `tts_voice`.
pub fn resolve_effective_voice_override(api: &ApiProviderConfig, tone: &PersonaTone) -> String {
    let is_fish = api.tts_provider.trim().eq_ignore_ascii_case("fish-tts");
    if let Some(custom) = api.voice_override_for(&api.tts_provider, tone.as_id()) {
        let trimmed = custom.trim();
        if trimmed.eq_ignore_ascii_case("auto") {
            return if is_fish {
                "auto".to_string()
            } else {
                api.tts_voice.clone()
            };
        }
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let global_voice = api.tts_voice.trim();
    if is_fish && (global_voice.is_empty() || global_voice.eq_ignore_ascii_case("auto"))
    {
        if let Some(entry) = load_master_entry(tone)
            && let Some(fish_id) = entry.first_fish_reference_id()
        {
            return fish_id.to_string();
        }
    }
    api.tts_voice.clone()
}

/// Pure helper resolving MiniMax `t2a_v2` voice ID, speed, pitch, and optional emotion from `PersonaTone`.
pub fn resolve_minimax_voice_and_style(
    voice: &str,
    tone: &PersonaTone,
) -> (String, f32, i32, Option<&'static str>) {
    let (default_voice, speed, pitch, emotion): (&str, f32, i32, Option<&'static str>) = match tone
    {
        PersonaTone::PureTool | PersonaTone::Custom => ("male-qn-jingying", 1.05, 0, None),
        PersonaTone::TsundereTease => ("Chinese (Mandarin)_Cute_Spirit", 1.02, 1, None),
        PersonaTone::GeminiQuirky => ("female-shaonv", 1.13, 2, Some("happy")),
        PersonaTone::LlamaSleepy => ("female-tianmei", 0.85, -1, None),
        PersonaTone::GentleBuddy => ("Chinese (Mandarin)_Wise_Women", 0.98, -2, None),
        PersonaTone::ClaudeGentle => ("female-chengshu", 0.95, -1, None),
        PersonaTone::QwenLively => ("Chinese (Mandarin)_Sweet_Lady", 0.97, 0, Some("happy")),
        PersonaTone::SavageRoast => ("female-yujie", 1.08, -1, Some("angry")),
        PersonaTone::KimiMoon => ("female-tianmei", 0.90, 0, None),
        PersonaTone::GlmFox => ("Chinese (Mandarin)_Warm_Girl", 1.06, 1, None),
        PersonaTone::ThanosBro => ("male-qn-jingying", 0.98, -4, None),
    };

    let trimmed = voice.trim();
    let chosen = if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        default_voice.to_string()
    } else {
        trimmed.to_string()
    };

    (chosen, speed, pitch, emotion)
}

/// Normalize MiniMax `t2a_v2` endpoint URL.
pub fn build_minimax_tts_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return "https://api.minimaxi.com/v1/t2a_v2".to_string();
    }
    if trimmed.ends_with("/t2a_v2") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/t2a_v2")
    }
}

/// Build JSON body for MiniMax `/v1/t2a_v2` endpoint.
pub fn build_minimax_tts_payload(
    text: &str,
    model: &str,
    voice: &str,
    tone: &PersonaTone,
) -> serde_json::Value {
    let trimmed_model = model.trim();
    let effective_model = if trimmed_model.to_ascii_lowercase().starts_with("speech-") {
        trimmed_model
    } else {
        "speech-2.8-turbo"
    };
    let (voice_id, speed, pitch, emotion) = resolve_minimax_voice_and_style(voice, tone);

    let mut voice_setting = serde_json::Map::new();
    voice_setting.insert("voice_id".to_string(), serde_json::Value::String(voice_id));
    voice_setting.insert("speed".to_string(), serde_json::json!(speed));
    voice_setting.insert("vol".to_string(), serde_json::json!(1.0));
    voice_setting.insert("pitch".to_string(), serde_json::json!(pitch));
    if let Some(emo) = emotion {
        voice_setting.insert(
            "emotion".to_string(),
            serde_json::Value::String(emo.to_string()),
        );
    }

    serde_json::json!({
        "model": effective_model,
        "text": text,
        "stream": false,
        "output_format": "hex",
        "voice_setting": serde_json::Value::Object(voice_setting),
        "audio_setting": {
            "sample_rate": 32000,
            "bitrate": 128000,
            "format": "mp3",
            "channel": 1
        }
    })
}

/// Pure helper resolving Edge Neural Chinese voice gradient (Free tier) + prosody from user override and `PersonaTone`.
pub fn resolve_edge_voice_and_prosody(
    voice: &str,
    tone: &PersonaTone,
) -> (String, &'static str, &'static str) {
    let (rate, pitch) = match tone {
        PersonaTone::PureTool | PersonaTone::Custom => ("+4%", "+0Hz"),
        PersonaTone::TsundereTease => ("+4%", "+4Hz"),
        PersonaTone::GeminiQuirky => ("+14%", "+7Hz"),
        PersonaTone::LlamaSleepy => ("-14%", "-2Hz"),
        PersonaTone::GentleBuddy => ("-2%", "-6Hz"),
        PersonaTone::ClaudeGentle => ("-3%", "-3Hz"),
        PersonaTone::QwenLively => ("-2%", "+2Hz"),
        PersonaTone::SavageRoast => ("+8%", "-9Hz"),
        PersonaTone::KimiMoon => ("-10%", "+1Hz"),
        PersonaTone::GlmFox => ("+3%", "-1Hz"),
        PersonaTone::ThanosBro => ("+2%", "-10Hz"),
    };

    let trimmed = voice.trim();
    let chosen = if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        match tone {
            PersonaTone::PureTool | PersonaTone::Custom => "zh-CN-YunxiNeural",
            PersonaTone::ThanosBro => "zh-CN-YunjianNeural",
            PersonaTone::TsundereTease
            | PersonaTone::GeminiQuirky
            | PersonaTone::GlmFox
            | PersonaTone::SavageRoast => "zh-CN-XiaoyiNeural",
            PersonaTone::GentleBuddy | PersonaTone::QwenLively => "zh-CN-XiaoxiaoNeural",
            PersonaTone::ClaudeGentle => "zh-TW-HsiaoChenNeural",
            PersonaTone::LlamaSleepy | PersonaTone::KimiMoon => "zh-TW-HsiaoYuNeural",
        }
        .to_string()
    } else {
        trimmed.to_string()
    };

    (chosen, rate, pitch)
}

/// Pure helper resolving voice ID for OpenAI-compatible `/audio/speech` providers.
pub fn resolve_openai_tts_voice(voice: &str, _model: &str, tone: &PersonaTone) -> String {
    let trimmed = voice.trim();
    if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("auto") {
        return trimmed.to_string();
    }

    match tone {
        PersonaTone::TsundereTease | PersonaTone::SavageRoast => "coral",
        PersonaTone::GentleBuddy
        | PersonaTone::ClaudeGentle
        | PersonaTone::KimiMoon
        | PersonaTone::LlamaSleepy => "shimmer",
        PersonaTone::QwenLively | PersonaTone::GeminiQuirky => "nova",
        PersonaTone::GlmFox => "sage",
        PersonaTone::PureTool | PersonaTone::ThanosBro | PersonaTone::Custom => "onyx",
    }
    .to_string()
}

/// Build JSON body for OpenAI-compatible `/audio/speech` endpoint.
pub fn build_openai_tts_payload(
    text: &str,
    model: &str,
    voice: &str,
    tone: &PersonaTone,
) -> serde_json::Value {
    let effective_model = if model.trim().is_empty() {
        "gpt-4o-mini-tts"
    } else {
        model.trim()
    };
    let effective_voice = resolve_openai_tts_voice(voice, effective_model, tone);
    let mut payload = serde_json::json!({
        "model": effective_model,
        "input": text,
        "voice": effective_voice,
        "response_format": "mp3",
    });

    if effective_model.to_ascii_lowercase().contains("gpt-4o-mini-tts") {
        let instruction = match tone {
            PersonaTone::Custom => "自然、清楚的中文搭档语音。",
            PersonaTone::PureTool => "冷静、干练、零情绪波动的战术语音核心，吐字清晰短促。",
            PersonaTone::GentleBuddy => "成熟大姐的声音，偏低、有磁性，气息很稳。自信，带一点慵懒的笑意，像见过大场面的人。",
            PersonaTone::TsundereTease => "15-17岁少女甜软带一点奶气的声音。被叫大肥鱼会气鼓鼓急促反驳，但只要听到开饭马上就软下来变乖。",
            PersonaTone::SavageRoast => "微微沙哑的年轻女声，带着坏笑，尾音往下压，懒洋洋又锋利。嘴上不饶人，心软时会突然放轻。",
            PersonaTone::ClaudeGentle => "二十多岁的女声，温暖、偏中低，语速从容，咬字干净。温柔藏在克制里，偶尔会不好意思地轻笑。",
            PersonaTone::QwenLively => "温婉端庄的年轻女声，字正腔圆，不急不缓。照顾人的时候带点俏皮，笑起来像拿扇子挡着。",
            PersonaTone::GeminiQuirky => "明亮、偏高的声音，语速很快，像一只突然发现新东西的猫。一兴奋话就打结，笑声藏不住。",
            PersonaTone::GlmFox => "清亮干脆的年轻女声，一字一顿，像认真检查错字的班长。被夸的时候会结巴，还要假装镇定。",
            PersonaTone::KimiMoon => "很轻的气声，安静、柔和，语速慢，像在月光下读书时凑近耳畔小声说话。",
            PersonaTone::LlamaSleepy => "软糯、带点鼻音的困倦女声，语速全场最慢，说着说着就把尾音拖长，像刚睡醒缩在被子里。",
            PersonaTone::ThanosBro => "电影反派般浑厚低沉的男低音炮，偏搞笑校园哥们儿松弛语气，急眼时重音咬字放狠话。",
        };
        if let Some(obj) = payload.as_object_mut() {
            obj.insert(
                "instructions".to_string(),
                serde_json::Value::String(instruction.to_string()),
            );
        }
    }

    payload
}

/// Resolve Fish Audio TTS endpoint (`POST https://api.fish.audio/v1/tts`).
pub fn resolve_fish_tts_endpoint(base_url: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return "https://api.fish.audio/v1/tts".to_string();
    }
    if trimmed.ends_with("/v1/tts") || trimmed.ends_with("/tts") {
        trimmed.to_string()
    } else if trimmed.ends_with("/v1") {
        format!("{trimmed}/tts")
    } else {
        format!("{trimmed}/v1/tts")
    }
}

/// Resolve Fish Audio model header (`s2.1-pro-free` default when unset or from another provider).
pub fn resolve_fish_tts_model(model: &str) -> String {
    let trimmed = model.trim();
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.is_empty()
        || lower.starts_with("mimo-")
        || lower.starts_with("funaudiollm/")
        || lower.starts_with("gpt-")
        || lower.starts_with("speech-")
        || lower == "kokoro"
    {
        "s2.1-pro-free".to_string()
    } else {
        trimmed.to_string()
    }
}

fn mp_write_map_len(out: &mut Vec<u8>, len: usize) {
    if len <= 15 {
        out.push(0x80 | (len as u8));
    } else if len <= u16::MAX as usize {
        out.push(0xde);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0xdf);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
}

fn mp_write_array_len(out: &mut Vec<u8>, len: usize) {
    if len <= 15 {
        out.push(0x90 | (len as u8));
    } else if len <= u16::MAX as usize {
        out.push(0xdc);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0xdd);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
}

fn mp_write_str(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len();
    if len <= 31 {
        out.push(0xa0 | (len as u8));
    } else if len <= u8::MAX as usize {
        out.push(0xd9);
        out.push(len as u8);
    } else if len <= u16::MAX as usize {
        out.push(0xda);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0xdb);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
    out.extend_from_slice(bytes);
}

fn mp_write_bin(out: &mut Vec<u8>, bytes: &[u8]) {
    let len = bytes.len();
    if len <= u8::MAX as usize {
        out.push(0xc4);
        out.push(len as u8);
    } else if len <= u16::MAX as usize {
        out.push(0xc5);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0xc6);
        out.extend_from_slice(&(len as u32).to_be_bytes());
    }
    out.extend_from_slice(bytes);
}

fn mp_write_bool(out: &mut Vec<u8>, val: bool) {
    out.push(if val { 0xc3 } else { 0xc2 });
}

/// Encode stateless Fish Audio `/v1/tts` request as zero-dependency MessagePack binary payload.
pub fn build_fish_tts_msgpack_payload(text: &str, ref_audio: &[u8], ref_text: &str) -> Vec<u8> {
    fish_msgpack_payload(text, ref_audio, ref_text, false)
}

pub(super) const FISH_PCM_RATE: u32 = 24_000;

fn fish_msgpack_payload(text: &str, ref_audio: &[u8], ref_text: &str, pcm: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(ref_audio.len() + text.len() + ref_text.len() + 128);
    mp_write_map_len(&mut out, 6);
    mp_write_str(&mut out, "text");
    mp_write_str(&mut out, text);
    mp_write_str(&mut out, "references");
    mp_write_array_len(&mut out, 1);
    mp_write_map_len(&mut out, 2);
    mp_write_str(&mut out, "audio");
    mp_write_bin(&mut out, ref_audio);
    mp_write_str(&mut out, "text");
    mp_write_str(&mut out, ref_text);
    mp_write_str(&mut out, "format");
    mp_write_str(&mut out, if pcm { "pcm" } else { "wav" });
    mp_write_str(&mut out, "sample_rate");
    out.push(0xcd);
    out.extend_from_slice(&(FISH_PCM_RATE as u16).to_be_bytes());
    mp_write_str(&mut out, "normalize");
    mp_write_bool(&mut out, true);
    mp_write_str(&mut out, "latency");
    mp_write_str(&mut out, "balanced");
    out
}

/// Build JSON body for Fish Audio fast-path with a cloud-uploaded `reference_id`.
pub fn build_fish_tts_json_payload(text: &str, reference_id: &str) -> serde_json::Value {
    serde_json::json!({
        "text": text,
        "reference_id": reference_id,
        "format": "wav",
        "sample_rate": FISH_PCM_RATE,
        "normalize": true,
        "latency": "balanced"
    })
}

pub(super) struct FishRequestBody {
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
    label: String,
    voice_key: String,
}

pub(super) fn fish_request_body(text: &str, req: &TtsSpeakRequest, pcm: bool) -> Result<FishRequestBody, String> {
    let reference = req.voice.trim();
    if !reference.is_empty() && !reference.eq_ignore_ascii_case("auto") && !reference.starts_with("zh-") {
        let mut payload = build_fish_tts_json_payload(text, reference);
        if pcm {
            payload["format"] = "pcm".into();
            payload["sample_rate"] = FISH_PCM_RATE.into();
        }
        return Ok(FishRequestBody {
            content_type: "application/json",
            bytes: serde_json::to_vec(&payload).map_err(|err| format!("序列化 Fish JSON 失败: {err}"))?,
            label: format!("Fish Audio({reference})"),
            voice_key: reference.to_string(),
        });
    }
    let master = resolve_master_wav(&req.tone)
        .ok_or_else(|| format!("缺少 {}.wav 本地母带", persona_to_master_key(&req.tone)))?;
    Ok(FishRequestBody {
        content_type: "application/msgpack",
        bytes: fish_msgpack_payload(text, &master.bytes, &master.transcript, pcm),
        label: format!("Fish Audio({}.wav)", master.key),
        voice_key: master.key,
    })
}

pub fn resolve_mimo_tts_endpoint(base_url: &str, api_key: &str) -> String {
    let trimmed = base_url.trim().trim_end_matches('/');
    if !trimmed.is_empty() {
        if trimmed.ends_with("/chat/completions") {
            return trimmed.to_string();
        }
        return format!("{trimmed}/chat/completions");
    }
    if api_key.trim().starts_with("tp-") {
        "https://token-plan-cn.xiaomimimo.com/v1/chat/completions".to_string()
    } else {
        "https://api.xiaomimimo.com/v1/chat/completions".to_string()
    }
}

/// Build strict MiMo-V2.5-TTS `voiceclone` request body (empty `user` prompt, `wav` format).
pub fn build_mimo_tts_payload(text: &str, model: &str, master_wav_b64: &str) -> serde_json::Value {
    let trimmed_model = model.trim();
    let effective_model = if trimmed_model.to_ascii_lowercase().starts_with("mimo-") {
        trimmed_model
    } else {
        "mimo-v2.5-tts-voiceclone"
    };
    serde_json::json!({
        "model": effective_model,
        "messages": [
            { "role": "user", "content": "" },
            { "role": "assistant", "content": text }
        ],
        "audio": {
            "format": "wav",
            "voice": format!("data:audio/wav;base64,{master_wav_b64}")
        }
    })
}

/// Extract and Base64-decode lossless WAV audio from MiMo `choices[0].message.audio.data`.
pub fn extract_mimo_audio_wav(raw_json: &str) -> Result<Vec<u8>, String> {
    let json: serde_json::Value =
        serde_json::from_str(raw_json).map_err(|e| format!("MiMo 响应 JSON 无效: {e}"))?;
    let b64 = json
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("audio"))
        .and_then(|a| a.get("data"))
        .and_then(|d| d.as_str())
        .ok_or_else(|| "MiMo 响应缺少 choices[0].message.audio.data 音频字段".to_string())?;
    let bytes = base64_decode(b64)?;
    if bytes.len() < 128 {
        return Err(format!("MiMo 返回音频过短 ({} bytes)", bytes.len()));
    }
    Ok(bytes)
}

fn fnv1a_64_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in input.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Deterministic filename for 0ms persistent short-line cache (`tts_persistent/`).
pub fn persistent_cache_filename(
    provider: &str,
    persona_id: &str,
    fingerprint: &str,
    text: &str,
    is_wav: bool,
) -> String {
    let ext = if is_wav { "wav" } else { "mp3" };
    let clean_prov: String = provider
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let fp_hash = fnv1a_64_hex(fingerprint);
    let text_hash = fnv1a_64_hex(text);
    format!("{clean_prov}_{persona_id}_{fp_hash}_{text_hash}.{ext}")
}

/// Detect RIFF/WAVE bytes vs MP3 bytes returned by `/audio/speech`.
pub fn is_wav_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE"
}

/// Human-readable TTS engine/voice badge label for the evidence rail.
pub fn describe_tts_engine(
    provider: &str,
    voice: &str,
    model: &str,
    tone: &PersonaTone,
) -> String {
    match provider.trim().to_ascii_lowercase().as_str() {
        bailian::PROVIDER => bailian::LABEL.to_string(),
        "fish-tts" => {
            let trimmed_voice = voice.trim();
            if !trimmed_voice.is_empty()
                && !trimmed_voice.eq_ignore_ascii_case("auto")
                && !trimmed_voice.starts_with("zh-")
            {
                format!("Fish Audio({trimmed_voice})")
            } else if resolve_master_wav(tone).is_some() {
                format!("Fish Audio({}.wav)", persona_to_master_key(tone))
            } else {
                "Fish Audio(缺母带→降级Edge)".to_string()
            }
        }
        "mimo-tts" => {
            if resolve_master_wav(tone).is_some() {
                format!("小米 MiMo({}.wav)", persona_to_master_key(tone))
            } else {
                "小米 MiMo(缺母带→降级Edge)".to_string()
            }
        }
        "minimax-tts" => {
            let (resolved_voice, _, _, _) = resolve_minimax_voice_and_style(voice, tone);
            format!("MiniMax 云配音({resolved_voice})")
        }
        "openai-tts" => {
            let resolved_voice = resolve_openai_tts_voice(voice, model, tone);
            format!("OpenAI 兼容 TTS({resolved_voice})")
        }
        "local-sapi" | "local-sherpa" => "SAPI 5 离线兜底".to_string(),
        _ => {
            let (resolved_voice, _, _) = resolve_edge_voice_and_prosody(voice, tone);
            format!("Edge 神经语音({resolved_voice})")
        }
    }
}

fn tts_cache_dir() -> Result<PathBuf, String> {
    let base = dirs::data_local_dir()
        .or_else(dirs::config_dir)
        .ok_or_else(|| "无法定位本地缓存目录".to_string())?;
    let dir = base.join("GameJarvis").join("tts_cache");
    fs::create_dir_all(&dir).map_err(|e| format!("创建 TTS 缓存目录失败: {e}"))?;
    Ok(dir)
}

fn tts_persistent_dir() -> Result<PathBuf, String> {
    let base = dirs::data_local_dir()
        .or_else(dirs::config_dir)
        .ok_or_else(|| "无法定位本地持久化缓存目录".to_string())?;
    let dir = base.join("GameJarvis").join("tts_persistent");
    fs::create_dir_all(&dir).map_err(|e| format!("创建 TTS 持久化目录失败: {e}"))?;
    Ok(dir)
}

fn effective_cache_identity(req: &TtsSpeakRequest) -> (String, String, String, bool) {
    let prov = req.provider.trim().to_ascii_lowercase();
    let pid = req.tone.as_id().to_string();
    if prov == bailian::PROVIDER {
        return (
            prov,
            pid,
            format!("{}:{}:{}:reference-delivery", req.base_url, req.model, req.voice),
            true,
        );
    }
    if prov == "fish-tts" {
        let has_auth = req
            .api_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty())
            || !req.base_url.trim().is_empty();
        if has_auth {
            let eff_model = resolve_fish_tts_model(&req.model);
            let trimmed_voice = req.voice.trim();
            if !trimmed_voice.is_empty()
                && !trimmed_voice.eq_ignore_ascii_case("auto")
                && !trimmed_voice.starts_with("zh-")
            {
                return (
                    "fish-tts".to_string(),
                    pid,
                    format!("ref_{trimmed_voice}_{eff_model}"),
                    true,
                );
            }
            if let Some(master) = resolve_master_wav(&req.tone) {
                return (
                    "fish-tts".to_string(),
                    pid,
                    format!("{}_{eff_model}", master.fingerprint),
                    true,
                );
            }
        }
        let (v, rate, pitch) = resolve_edge_voice_and_prosody("auto", &req.tone);
        return (
            "edge-tts".to_string(),
            pid,
            format!("{v}_{rate}_{pitch}"),
            false,
        );
    }
    if prov == "mimo-tts" {
        if let Some(master) = resolve_master_wav(&req.tone) {
            if req
                .api_key
                .as_deref()
                .is_some_and(|k| !k.trim().is_empty())
                || !req.base_url.trim().is_empty()
            {
                return ("mimo-tts".to_string(), pid, master.fingerprint, true);
            }
        }
        let (v, rate, pitch) = resolve_edge_voice_and_prosody("auto", &req.tone);
        return (
            "edge-tts".to_string(),
            pid,
            format!("{v}_{rate}_{pitch}"),
            false,
        );
    }
    if prov == "minimax-tts" {
        let (v, speed, pitch, _) = resolve_minimax_voice_and_style(&req.voice, &req.tone);
        return (
            "minimax-tts".to_string(),
            pid,
            format!("{v}_{speed}_{pitch}_{}", req.model.trim()),
            false,
        );
    }
    if prov == "openai-tts" {
        let v = resolve_openai_tts_voice(&req.voice, &req.model, &req.tone);
        return (
            "openai-tts".to_string(),
            pid,
            format!("{v}_{}", req.model.trim()),
            false,
        );
    }
    let (v, rate, pitch) = resolve_edge_voice_and_prosody(&req.voice, &req.tone);
    (
        "edge-tts".to_string(),
        pid,
        format!("{v}_{rate}_{pitch}"),
        false,
    )
}

fn find_existing_persistent_cache(
    cleaned_text: &str,
    req: &TtsSpeakRequest,
) -> Option<(PathBuf, bool, String, String)> {
    let dir = tts_persistent_dir().ok()?;
    find_existing_persistent_cache_in(&dir, cleaned_text, req)
}

fn find_existing_persistent_cache_in(dir: &Path, cleaned_text: &str, req: &TtsSpeakRequest)
    -> Option<(PathBuf, bool, String, String)> {
    let (eff_prov, pid, fp, default_wav) = effective_cache_identity(req);
    for is_wav in [default_wav, !default_wav] {
        let name = persistent_cache_filename(&eff_prov, &pid, &fp, cleaned_text, is_wav);
        let path = dir.join(name);
        if fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > 256 {
            if eff_prov == "fish-tts" {
                use std::io::Read;
                let mut header = [0; 12];
                if fs::File::open(&path).and_then(|mut file| file.read_exact(&mut header)).is_err()
                    || is_wav_bytes(&header) != is_wav
                {
                    continue;
                }
            }
            let label = describe_tts_engine(&eff_prov, &req.voice, &req.model, &req.tone);
            return Some((path, is_wav, format!("0ms 缓存·{label}"), pid));
        }
    }
    None
}

/// Fast non-blocking check whether a fixed short phrase (e.g. 1s thinking filler) is already cached locally.
pub fn has_persistent_cache_hit(req: &TtsSpeakRequest) -> bool {
    let cleaned = format_text_for_tts_backend(&req.text, &req.provider, &req.model);
    if cleaned.is_empty() {
        return false;
    }
    find_existing_persistent_cache(&cleaned, req).is_some()
}

/// Cache-only preparation for optional feedback. Never synthesizes or falls back to a network.
pub(crate) fn prepare_cached_tts_audio(req: &TtsSpeakRequest) -> Option<PreparedTtsAudio> {
    prepare_cached_tts_audio_in(req, &tts_persistent_dir().ok()?)
}

fn prepare_cached_tts_audio_in(req: &TtsSpeakRequest, dir: &Path) -> Option<PreparedTtsAudio> {
    let cleaned = format_text_for_tts_backend(&req.text, &req.provider, &req.model);
    if cleaned.is_empty() { return None; }
    let (path, is_wav, engine_label, voice_used) = find_existing_persistent_cache_in(dir, &cleaned, req)?;
    Some(PreparedTtsAudio {
        path: Some(path), is_wav, engine_label, voice_used, persistent: true,
        fallback_est_ms: 0,
        // Failed optional feedback must not start an uncached SAPI fallback.
        cleaned_text: String::new(), fallback_reason: None,
    })
}

fn promote_to_persistent_cache(
    dir: &Path,
    cleaned_text: &str,
    req: &TtsSpeakRequest,
    tmp_path: &Path,
    is_wav: bool,
    engine_label: &str,
) -> Result<PathBuf, String> {
    let actual_prov = if engine_label.contains("Fish Audio") {
        "fish-tts"
    } else if engine_label == bailian::LABEL {
        bailian::PROVIDER
    } else if engine_label.contains("MiMo") {
        "mimo-tts"
    } else if engine_label.contains("MiniMax") {
        "minimax-tts"
    } else if engine_label.contains("OpenAI") {
        "openai-tts"
    } else {
        "edge-tts"
    };
    let (_, pid, fp, _) = effective_cache_identity(&TtsSpeakRequest {
        provider: actual_prov.to_string(),
        ..req.clone()
    });
    let dest = dir.join(persistent_cache_filename(
        actual_prov,
        &pid,
        &fp,
        cleaned_text,
        is_wav,
    ));
    fs::copy(tmp_path, &dest).map_err(|e| format!("保存持久化 TTS 缓存失败: {e}"))?;
    let _ = fs::remove_file(tmp_path);
    Ok(dest)
}

/// Remove persisted 0ms audio cache files belonging to the specified persona so lines re-synthesize cleanly.
pub fn clear_persistent_cache_for_persona(tone: &PersonaTone) -> Result<usize, String> {
    let dir = tts_persistent_dir()?;
    let marker = format!("_{}_", tone.as_id());
    let mut removed = 0usize;
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.contains(&marker) && fs::remove_file(&path).is_ok() {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

fn synthesize_fresh(
    trimmed: &str,
    provider: &str,
    req: &TtsSpeakRequest,
    play_gen: u64,
) -> Result<(PathBuf, bool, String, String, Option<String>), String> {
    match provider {
        "fish-tts" => synthesize_fish_or_fallback(trimmed, req, play_gen),
        bailian::PROVIDER => {
            #[cfg(windows)]
            {
                synthesize_bailian_wav(trimmed, req, play_gen)
                    .map(|path| (path, true, bailian::LABEL.to_string(), req.voice.clone(), None))
            }
            #[cfg(not(windows))]
            {
                Err("百炼 Plus 流式语音需要 Windows".to_string())
            }
        }
        "mimo-tts" => synthesize_mimo_or_fallback(trimmed, req, play_gen),
        "minimax-tts" => synthesize_minimax_to_file(trimmed, req, play_gen)
            .map(|(p, w, l, v)| (p, w, l, v, None)),
        "openai-tts" => synthesize_openai_to_file(trimmed, req, play_gen)
            .map(|(p, w, l, v)| (p, w, l, v, None)),
        _ => synthesize_edge_to_file(trimmed, req, play_gen)
            .map(|(p, w, l, v)| (p, w, l, v, None)),
    }
}

#[cfg(windows)]
fn synthesize_bailian_wav(
    text: &str,
    req: &TtsSpeakRequest,
    play_gen: u64,
) -> Result<PathBuf, String> {
    let mut pcm = Vec::new();
    let began = Instant::now();
    let request = TtsSpeakRequest { text: text.to_string(), ..req.clone() };
    super::bailian_stream::stream(
        &request,
        || began.elapsed() >= Duration::from_secs(30),
        |chunk| {
            if pcm.len() + chunk.len() > 24_000 * 2 * 60 {
                return Err("百炼返回的语音超过缓存长度上限".to_string());
            }
            pcm.extend_from_slice(chunk);
            Ok(())
        },
    )?;
    if pcm.is_empty() || pcm.len() % 2 != 0 {
        return Err("百炼未返回完整 PCM 音频".to_string());
    }
    let samples: Vec<_> = pcm.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]])).collect();
    let path = tts_cache_dir()?.join(format!("bailian_{play_gen}.wav"));
    fs::write(&path, super::mic::encode_pcm16_wav(&samples, FISH_PCM_RATE))
        .map_err(|err| format!("保存百炼音频失败：{err}"))?;
    Ok(path)
}

fn cleanup_old_cache_files(keep_path: &Path) {
    let Some(parent) = keep_path.parent() else {
        return;
    };
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.is_file() {
                return None;
            }
            let modified = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();

    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in files.into_iter().skip(4) {
        if path != keep_path {
            let _ = fs::remove_file(path);
        }
    }
}

fn configure_hidden_command(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
}

fn synthesize_edge_fallback(
    text: &str,
    req: &TtsSpeakRequest,
    play_gen: u64,
    note: String,
) -> Result<(PathBuf, bool, String, String, Option<String>), String> {
    synthesize_edge_to_file(
        text,
        &TtsSpeakRequest {
            voice: "auto".to_string(),
            ..req.clone()
        },
        play_gen,
    )
    .map(|(p, w, l, v)| (p, w, l, v, Some(note)))
}

fn compact_error_snippet(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw).trim().replace(['\r', '\n'], " ");
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= 80 {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

#[cfg(windows)]
fn fetch_fish_audio(
    endpoint: &str,
    token: &str,
    content_type: &str,
    model: &str,
    body: Vec<u8>,
) -> Result<(u16, Vec<u8>), String> {
    let start = Instant::now();
    let received = std::cell::Cell::new(false);
    let waiting_too_long = || !received.get() && start.elapsed() >= FISH_FIRST_AUDIO_TIMEOUT;
    let mut status = 0;
    let mut audio = Vec::new();
    crate::brain::http::post_stream(
        endpoint,
        token,
        content_type,
        model,
        body,
        waiting_too_long,
        |code, _| {
            status = code;
            Ok(())
        },
        |chunk| {
            received.set(true);
            audio.extend_from_slice(chunk);
            Ok(())
        },
    )
    .map_err(|err| {
        if waiting_too_long() {
            "Fish Audio 等待音频超时".to_string()
        } else {
            err
        }
    })?;
    Ok((status, audio))
}

#[cfg(not(windows))]
fn fetch_fish_audio(
    endpoint: &str,
    token: &str,
    content_type: &str,
    model: &str,
    body: Vec<u8>,
) -> Result<(u16, Vec<u8>), String> {
    winhttp_post_bytes_with_headers(endpoint, token, content_type, &[("model", model)], &body, |_| {})
}

fn synthesize_fish_or_fallback(
    text: &str,
    req: &TtsSpeakRequest,
    play_gen: u64,
) -> Result<(PathBuf, bool, String, String, Option<String>), String> {
    let token = req
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .unwrap_or("");
    if token.is_empty() && req.base_url.trim().is_empty() {
        return Err("Fish Audio API Key 未配置，改用 Windows 离线语音".to_string());
    }

    let endpoint = resolve_fish_tts_endpoint(&req.base_url);
    let model_id = resolve_fish_tts_model(&req.model);
    let FishRequestBody { content_type, bytes: body, label: source_tag, voice_key } = match fish_request_body(text, req, false) {
        Ok(body) => body,
        Err(err) => {
            return Err(format!("Fish Audio 请求失败（{err}），改用 Windows 离线语音"));
        }
    };

    match fetch_fish_audio(&endpoint, token, content_type, &model_id, body) {
        Ok((status, audio_bytes)) if (200..300).contains(&status) => {
            if audio_bytes.len() < 128 {
                return Err(format!(
                    "Fish Audio 返回音频过短（{} 字节），改用 Windows 离线语音",
                    audio_bytes.len()
                ));
            }
            let is_wav = is_wav_bytes(&audio_bytes);
            let ext = if is_wav { "wav" } else { "mp3" };
            let out_path = tts_cache_dir()?.join(format!("dyn_{play_gen}.{ext}"));
            fs::write(&out_path, &audio_bytes)
                .map_err(|e| format!("写入 Fish 缓存文件失败: {e}"))?;
            info!(
                "Fish Audio TTS synthesized key={voice_key} model={model_id} bytes={}",
                audio_bytes.len()
            );
            Ok((out_path, is_wav, source_tag, voice_key, None))
        }
        Ok((status, raw)) => {
            let snippet = compact_error_snippet(&raw);
            Err(format!("Fish Audio HTTP {status}（{snippet}），改用 Windows 离线语音"))
        }
        Err(err) => {
            Err(format!("Fish Audio 网络异常（{err}），改用 Windows 离线语音"))
        }
    }
}

fn synthesize_mimo_or_fallback(
    text: &str,
    req: &TtsSpeakRequest,
    play_gen: u64,
) -> Result<(PathBuf, bool, String, String, Option<String>), String> {
    let Some(master) = resolve_master_wav(&req.tone) else {
        let note = format!(
            "缺少 {}.wav 本地母带，MiMo 已自动降级 Edge 语音",
            persona_to_master_key(&req.tone)
        );
        warn!("{note}");
        return synthesize_edge_fallback(text, req, play_gen, note);
    };

    let token = req
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .unwrap_or("");
    if token.is_empty() && req.base_url.trim().is_empty() {
        let note = "MiMo API Key 未配置，已自动降级 Edge 免费神经语音".to_string();
        warn!("{note}");
        return synthesize_edge_fallback(text, req, play_gen, note);
    }

    let endpoint = resolve_mimo_tts_endpoint(&req.base_url, token);
    let master_b64 = base64_encode(&master.bytes);
    let payload = build_mimo_tts_payload(text, &req.model, &master_b64);
    let body = serde_json::to_vec(&payload).map_err(|e| format!("序列化 MiMo JSON 失败: {e}"))?;

    match winhttp_post_bytes(&endpoint, token, "application/json", &body, |_| {}) {
        Ok((status, raw)) if (200..300).contains(&status) => {
            let raw_text = String::from_utf8_lossy(&raw).to_string();
            match extract_mimo_audio_wav(&raw_text) {
                Ok(wav_bytes) => {
                    let out_path = tts_cache_dir()?.join(format!("dyn_{play_gen}.wav"));
                    fs::write(&out_path, &wav_bytes)
                        .map_err(|e| format!("写入 MiMo 缓存文件失败: {e}"))?;
                    info!(
                        "MiMo TTS synthesized key={} bytes={}",
                        master.key,
                        wav_bytes.len()
                    );
                    Ok((
                        out_path,
                        true,
                        format!("小米 MiMo({}.wav)", master.key),
                        master.key,
                        None,
                    ))
                }
                Err(err) => {
                    let note = format!("MiMo 响应解析失败（{err}），已自动降级 Edge");
                    warn!("{note}");
                    synthesize_edge_fallback(text, req, play_gen, note)
                }
            }
        }
        Ok((status, raw)) => {
            let snippet = compact_error_snippet(&raw);
            let note = format!("MiMo TTS HTTP {status}（{snippet}），已自动降级 Edge");
            warn!("{note}");
            synthesize_edge_fallback(text, req, play_gen, note)
        }
        Err(err) => {
            let note = format!("MiMo TTS 网络异常（{err}），已自动降级 Edge");
            warn!("{note}");
            synthesize_edge_fallback(text, req, play_gen, note)
        }
    }
}

fn synthesize_edge_to_file(
    text: &str,
    req: &TtsSpeakRequest,
    play_gen: u64,
) -> Result<(PathBuf, bool, String, String), String> {
    let dir = tts_cache_dir()?;
    let out_path = dir.join(format!("dyn_{play_gen}.mp3"));
    let out_str = out_path.to_string_lossy().to_string();
    let (voice, rate, pitch) = resolve_edge_voice_and_prosody(&req.voice, &req.tone);
    let rate_arg = format!("--rate={rate}");
    let pitch_arg = format!("--pitch={pitch}");

    let candidates: [(&str, Vec<&str>); 3] = [
        ("python", vec!["-m", "edge_tts"]),
        ("py", vec!["-m", "edge_tts"]),
        ("edge-tts", vec![]),
    ];

    let mut last_err = String::new();
    let mut succeeded = false;
    for (prog, prefix_args) in candidates {
        let mut cmd = Command::new(prog);
        configure_hidden_command(&mut cmd);
        cmd.args(&prefix_args)
            .arg("--voice")
            .arg(&voice)
            .arg(&rate_arg)
            .arg(&pitch_arg)
            .arg("--text")
            .arg(text)
            .arg("--write-media")
            .arg(&out_str);

        match cmd.output() {
            Ok(out) if out.status.success() => {
                let len = fs::metadata(&out_path).map(|m| m.len()).unwrap_or(0);
                if len > 256 {
                    succeeded = true;
                    break;
                }
                last_err = format!("{prog} 输出音频过短 ({len} bytes)");
            }
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                last_err = format!("{prog} 退出码 {:?}: {stderr}", out.status.code());
            }
            Err(e) => {
                last_err = format!("启动 {prog} 失败: {e}");
            }
        }
    }

    if !succeeded {
        let _ = fs::remove_file(&out_path);
        return Err(last_err);
    }

    info!("Edge Neural TTS synthesized voice={voice} rate={rate} pitch={pitch}");
    Ok((
        out_path,
        false,
        "Edge 神经语音".to_string(),
        voice,
    ))
}

fn synthesize_minimax_to_file(
    text: &str,
    req: &TtsSpeakRequest,
    play_gen: u64,
) -> Result<(PathBuf, bool, String, String), String> {
    let token = req
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .ok_or_else(|| "尚未配置 MiniMax TTS API Key，请在设置中填写独立 TTS Key".to_string())?;

    let endpoint = build_minimax_tts_endpoint(&req.base_url);
    let payload = build_minimax_tts_payload(text, &req.model, &req.voice, &req.tone);
    let voice_used = payload
        .get("voice_setting")
        .and_then(|v| v.get("voice_id"))
        .and_then(|v| v.as_str())
        .unwrap_or("female-yujie")
        .to_string();

    let body = serde_json::to_vec(&payload).map_err(|e| format!("序列化 MiniMax JSON 失败: {e}"))?;
    let (status, raw) = winhttp_post_bytes(&endpoint, token, "application/json", &body, |_| {})?;
    let raw_text = String::from_utf8_lossy(&raw).to_string();
    if !(200..300).contains(&status) {
        return Err(format!("MiniMax TTS HTTP {status}: {raw_text}"));
    }

    let json: serde_json::Value =
        serde_json::from_str(&raw_text).map_err(|e| format!("MiniMax 响应 JSON 无效: {e}"))?;
    if let Some(base_resp) = json.get("base_resp") {
        let code = base_resp
            .get("status_code")
            .and_then(|v| v.as_i64())
            .unwrap_or(0);
        if code != 0 {
            let msg = base_resp
                .get("status_msg")
                .and_then(|v| v.as_str())
                .unwrap_or("unknown error");
            return Err(format!("MiniMax TTS 接口报错 ({code}): {msg}"));
        }
    }

    let hex_audio = json
        .get("data")
        .and_then(|d| d.get("audio"))
        .and_then(|a| a.as_str())
        .ok_or_else(|| "MiniMax 响应中缺少 data.audio 音频字段".to_string())?;

    let audio_bytes = decode_hex_string(hex_audio)?;
    if audio_bytes.len() < 128 {
        return Err(format!(
            "MiniMax 返回音频过短 ({} bytes)",
            audio_bytes.len()
        ));
    }

    let out_path = tts_cache_dir()?.join(format!("tts_{play_gen}.mp3"));
    fs::write(&out_path, &audio_bytes).map_err(|e| format!("写入 MiniMax 缓存文件失败: {e}"))?;

    info!(
        "MiniMax TTS synthesized voice={voice_used} bytes={}",
        audio_bytes.len()
    );
    Ok((
        out_path,
        false,
        "MiniMax 云配音".to_string(),
        voice_used,
    ))
}

fn synthesize_openai_to_file(
    text: &str,
    req: &TtsSpeakRequest,
    play_gen: u64,
) -> Result<(PathBuf, bool, String, String), String> {
    let base = req.base_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("OpenAI 兼容 TTS 的接口地址 (Base URL) 不能为空".to_string());
    }
    let endpoint = format!("{base}/audio/speech");
    let payload = build_openai_tts_payload(text, &req.model, &req.voice, &req.tone);
    let voice_used = payload
        .get("voice")
        .and_then(|v| v.as_str())
        .unwrap_or("auto")
        .to_string();
    let body = serde_json::to_vec(&payload).map_err(|e| format!("序列化 TTS JSON 失败: {e}"))?;
    let token = req.api_key.as_deref().unwrap_or("");

    let (status, audio_bytes) =
        winhttp_post_bytes(&endpoint, token, "application/json", &body, |_| {})?;
    if !(200..300).contains(&status) {
        let preview = String::from_utf8_lossy(&audio_bytes);
        return Err(format!("TTS HTTP {status}: {preview}"));
    }
    if audio_bytes.len() < 128 {
        return Err(format!(
            "TTS 返回音频过短 ({} bytes)",
            audio_bytes.len()
        ));
    }

    let is_wav = is_wav_bytes(&audio_bytes);
    let ext = if is_wav { "wav" } else { "mp3" };
    let out_path = tts_cache_dir()?.join(format!("tts_{play_gen}.{ext}"));
    fs::write(&out_path, &audio_bytes).map_err(|e| format!("写入 TTS 缓存文件失败: {e}"))?;

    info!(
        "OpenAI-compatible TTS synthesized voice={voice_used} bytes={}",
        audio_bytes.len()
    );
    Ok((
        out_path,
        is_wav,
        "OpenAI 兼容 TTS".to_string(),
        voice_used,
    ))
}

#[cfg(windows)]
struct BgmFade {
    generation: u64,
    steps: std::vec::IntoIter<u16>,
    next_step: Instant,
    close_when_done: bool,
}

#[cfg(windows)]
fn run_player_loop(rx: mpsc::Receiver<PlayerMsg>, active_gen: Arc<AtomicU64>, bgm_gen: Arc<AtomicU64>, music: Arc<MusicOutput>) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::Speech::{ISpVoice, SpVoice, SPF_ASYNC, SPF_PURGEBEFORESPEAK};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };

    unsafe {
        let init_res = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let should_uninit = init_res.is_ok();
        if init_res.is_err() && init_res != RPC_E_CHANGED_MODE {
            return;
        }

        let voice: Option<ISpVoice> = CoCreateInstance(&SpVoice, None, CLSCTX_ALL).ok();
        let sapi_flags = (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0) as u32;

        let chinese=dice_sapi::mandarin().ok();
        let purge_sapi = || {
            if let Some(v)=&chinese{
                let _=v.Speak(windows::core::w!(""),sapi_flags,None);
            }
            if let Some(ref v) = voice {
                let empty: [u16; 1] = [0];
                let _ = v.Speak(PCWSTR(empty.as_ptr()), sapi_flags, None);
            }
        };

        let mut playback = super::playback::FilePlayback::default();
        let mut fade: Option<BgmFade> = None;
        let mut playing_generation = None;
        let mut active_sapi_done: Option<(u64, tokio::sync::oneshot::Sender<()>)> = None;
        let mut bgm_volume = 0;
        // Channel messages wake immediately: no sleep on the Stop or StopBgm path.
        loop {
            let received = if fade.is_some() {
                rx.recv_timeout(Duration::from_millis(4))
            } else if active_sapi_done.is_some() {
                rx.recv_timeout(Duration::from_millis(25))
            } else if music.state().is_some() {
                rx.recv_timeout(Duration::from_millis(100))
            } else {
                rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
            };
            let msg = match received {
                Ok(msg) => Some(msg),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            // 检查 SAPI5 真实播放完成或已被取消，立即触发回执。
            if let Some((gen_id, _)) = active_sapi_done.as_ref() {
                let sapi_done = active_gen.load(Ordering::SeqCst) != *gen_id
                    || voice.as_ref().is_none_or(|v| {
                        use windows::Win32::{
                            Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject,
                        };
                        WaitForSingleObject(v.SpeakCompleteEvent(), 0) == WAIT_OBJECT_0
                    });
                if sapi_done && let Some((_, tx)) = active_sapi_done.take() {
                    let _ = tx.send(());
                }
            }
            // Process a queued Stop before any fade step.
            if msg.is_none() && fade.as_ref().is_some_and(|f| f.generation != bgm_gen.load(Ordering::SeqCst)) {
                fade = None;
                bgm_volume = 0;
                playback.stop_bgm();
            }
            if let Some(f) = fade.as_mut().filter(|_| msg.is_none()) {
                if Instant::now() >= f.next_step {
                    if let Some(volume) = f.steps.next() {
                        playback.set_bgm_volume(volume);
                        bgm_volume = volume;
                        f.next_step = Instant::now() + Duration::from_millis(10);
                    } else {
                        if f.close_when_done { playback.stop_bgm(); bgm_volume = 0; }
                        fade = None;
                    }
                }
            }
            if playback.music_device_failed() && music.state().is_some() { music.reserve(None); }
            let Some(msg) = msg else { continue; };
            match msg {
                PlayerMsg::PlayFile {
                    path,
                    play_gen,
                    reply_tx,
                    done_tx,
                } => {
                    if active_gen.load(Ordering::SeqCst) != play_gen {
                        let _ = reply_tx.send(Err("interrupted".to_string()));
                        continue;
                    }
                    active_sapi_done = None;
                    playback.stop_main();
                    purge_sapi();
                    let res = playback.play_main(&path, &active_gen, play_gen, done_tx);
                    playing_generation = res.as_ref().ok().map(|_| play_gen);
                    let _ = reply_tx.send(res);
                }
                PlayerMsg::Dice{play_gen,text,reply,#[cfg(test)] sink}=>{
                    if active_gen.load(Ordering::SeqCst)!=play_gen {continue}
                    let Some(v)=&chinese else {continue};
                    if text.is_empty(){let _=reply.send(Instant::now());continue}
                    #[cfg(test)]
                    let stream=match sink {
                        Some(path)=>match dice_sapi::redirect(v,&path){Ok(s)=>Some(s),Err(_)=>continue},
                        None=>continue, // tests cannot use a real audio endpoint
                    };
                    let line:Vec<_>=text.encode_utf16().chain([0]).collect();
                    if active_gen.load(Ordering::SeqCst)!=play_gen {continue}
                    playback.stop_main();
                    purge_sapi();
                    if active_gen.load(Ordering::SeqCst)==play_gen && v.Speak(PCWSTR(line.as_ptr()),sapi_flags,None).is_ok(){
                        playing_generation=Some(play_gen);
                        let _=reply.send(Instant::now());
                        #[cfg(test)]
                        if let Some(stream)=stream{
                            use windows::Win32::{Foundation::WAIT_OBJECT_0,System::Threading::WaitForSingleObject};
                            let done=v.SpeakCompleteEvent();
                            let deadline=Instant::now()+Duration::from_secs(10);
                            while WaitForSingleObject(done,2)!=WAIT_OBJECT_0{
                                if active_gen.load(Ordering::SeqCst)!=play_gen || Instant::now()>deadline{
                                    purge_sapi();
                                    break
                                }
                            }
                            let _=stream.Close();
                        }
                    }
                }
                PlayerMsg::PlaySapi {
                    text,
                    play_gen,
                    reply_tx,
                    done_tx,
                } => {
                    if active_gen.load(Ordering::SeqCst) != play_gen {
                        continue;
                    }
                    active_sapi_done = None;
                    playback.stop_main();
                    purge_sapi();
                    playing_generation = Some(play_gen);
                    if let Some(ref v) = voice {
                        let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                        if v.Speak(PCWSTR(utf16.as_ptr()), sapi_flags, None).is_ok() {
                            if let Some(tx) = done_tx {
                                active_sapi_done = Some((play_gen, tx));
                            }
                            if let Some(reply_tx) = reply_tx {
                                let _ = reply_tx.send(Instant::now());
                            }
                        }
                    }
                }
                PlayerMsg::StartBgm { path, volume, bgm_gen: expected } => {
                    if bgm_gen.load(Ordering::SeqCst) != expected { continue; }
                    fade = None;
                    bgm_volume = 0;
                    if volume == 0 {
                        playback.stop_bgm();
                        continue;
                    }
                    match playback.play_bgm(&path, &bgm_gen, expected) {
                        Ok(()) => fade = Some(BgmFade {
                            generation: expected, steps: bgm_fade_steps(0, volume, 21).into_iter(),
                            next_step: Instant::now(), close_when_done: false,
                        }),
                        Err(error) => warn!(%error, "BGM playback failed"),
                    }
                }
                PlayerMsg::PlayMusic { path, generation, state, reply } => {
                    let result = playback.play_music(&path, &music.generation, generation, &music.volume)
                        .and_then(|sink| {
                            let mut track = music.track.lock().unwrap();
                            if music.generation.load(Ordering::Acquire) != generation {
                                sink.stop();
                                return Err("播放已取消".into());
                            }
                            *track = Some(MusicTrack { state, sink: Some(sink) });
                            Ok(())
                        });
                    let _ = reply.send(result);
                }
                PlayerMsg::StopBgmFade { bgm_gen: expected } => {
                    if bgm_gen.load(Ordering::SeqCst) == expected {
                        fade = Some(BgmFade {
                            generation: expected, steps: bgm_fade_steps(bgm_volume, 0, 17).into_iter(),
                            next_step: Instant::now(), close_when_done: true,
                        });
                    }
                }
                PlayerMsg::StopBgm => {
                    fade = None;
                    bgm_volume = 0;
                    playback.stop_bgm();
                }
                PlayerMsg::StopGeneration { play_gen, reply_tx } => {
                    if playing_generation == Some(play_gen) {
                        active_sapi_done = None;
                        playback.stop_main();
                        purge_sapi();
                        playing_generation = None;
                    }
                    let _ = reply_tx.send(());
                }
                PlayerMsg::Stop => {
                    active_sapi_done = None;
                    playing_generation = None;
                    fade = None;
                    bgm_volume = 0;
                    playback.stop_main();
                    playback.stop_bgm();
                    purge_sapi();
                }
                PlayerMsg::Shutdown => break,
            }
        }

        playback.stop_main();
        playback.stop_bgm();
        purge_sapi();
        drop(playback);
        drop(chinese);
        drop(voice);
        if should_uninit {
            CoUninitialize();
        }
    }
}

#[cfg(not(windows))]
fn run_player_loop(rx: mpsc::Receiver<PlayerMsg>, _active_gen: Arc<AtomicU64>, _bgm_gen: Arc<AtomicU64>, _music: Arc<MusicOutput>) {
    while let Ok(msg) = rx.recv() {
        match msg {
            PlayerMsg::StopGeneration { reply_tx, .. } => { let _ = reply_tx.send(()); }
            PlayerMsg::PlayFile { reply_tx, .. } => {
                let _ = reply_tx.send(Err("Audio playback is only implemented on Windows".to_string()));
            }
            PlayerMsg::PlayMusic { reply, .. } => {
                let _ = reply.send(Err("Audio playback is only implemented on Windows".into()));
            }
            PlayerMsg::Shutdown => break,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    #[cfg(windows)]
    #[test]
    fn audio_music_sink_completion_clears_track_and_resume_stays_idle() {
        let tts = TtsHandle::new_with_music(true);
        let generation = tts.reserve_music();
        let (sink, mut render) = rodio::Sink::new();
        sink.append(rodio::buffer::SamplesBuffer::new(1, 8_000, vec![0.1; 32]));
        *tts.music.track.lock().unwrap() = Some(MusicTrack {
            state: MusicState { id: "id".into(), title: "短曲".into(), artist: String::new(), path: PathBuf::new(), paused: false },
            sink: Some(Arc::new(sink)),
        });
        assert!(tts.music_state().is_some());
        assert_eq!(tts.music_generation(), generation);
        assert!(render.by_ref().take(1_024).any(|sample| sample != 0.0));
        for _ in 0..1_024 { let _ = render.next(); }
        assert!(tts.music_state().is_none());
        assert!(!tts.resume_music());
    }

    #[test]
    fn optional_feedback_cold_synthesis_persists_once_and_next_request_hits_cache() {
        let dir = std::env::temp_dir().join(format!("gamemate-filler-cold-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&dir).unwrap();
        let req = TtsSpeakRequest { text: "正在核对来源。".into(), provider: "openai-tts".into(),
            voice: "alloy".into(), base_url: "http://127.0.0.1:9".into(), model: "offline-fixture".into(),
            api_key: None, tone: PersonaTone::PureTool, persistent_cache: true };
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let synthesize = |_: &str, _: &str, _: &TtsSpeakRequest, _: u64| {
            calls.fetch_add(1, Ordering::SeqCst);
            let path = dir.join("fake-synthesis.wav");
            fs::write(&path, [0; 300]).unwrap();
            Ok((path, true, "OpenAI fixture".into(), "alloy".into(), None))
        };
        assert!(prepare_cached_tts_audio_in(&req, &dir).is_none());
        let first = prepare_tts_audio_with(&req, 1, || Ok(dir.clone()), &synthesize);
        let path = first.path.unwrap();
        assert!(first.persistent);
        assert_eq!(path.parent(), Some(dir.as_path()));
        assert_eq!(fs::read(&path).unwrap(), [0; 300]);
        assert!(!dir.join("fake-synthesis.wav").exists());
        let hot = prepare_cached_tts_audio_in(&req, &dir).unwrap();
        assert_eq!(hot.path.as_ref(), Some(&path));
        let again = prepare_tts_audio_with(&req, 2, || Ok(dir.clone()), &synthesize);
        assert_eq!(again.path.as_ref(), Some(&path));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn optional_cached_feedback_handles_cold_hot_truncated_and_missing_files_offline() {
        let dir = std::env::temp_dir().join(format!("gamemate-filler-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&dir).unwrap();
        let req = TtsSpeakRequest { text: "正在核对来源。".into(), provider: "openai-tts".into(),
            voice: "alloy".into(), base_url: "http://127.0.0.1:9".into(), model: "offline-fixture".into(),
            api_key: None, tone: PersonaTone::PureTool, persistent_cache: true };
        assert!(prepare_cached_tts_audio_in(&req, &dir).is_none());
        let cleaned = format_text_for_tts_backend(&req.text, &req.provider, &req.model);
        let (provider, persona, fingerprint, wav) = effective_cache_identity(&req);
        let path = dir.join(persistent_cache_filename(&provider, &persona, &fingerprint, &cleaned, wav));
        fs::write(&path, [0; 257]).unwrap();
        let prepared = prepare_cached_tts_audio_in(&req, &dir).unwrap();
        assert_eq!(prepared.path.as_ref(), Some(&path));
        assert!(prepared.persistent);
        assert!(prepared.cleaned_text.is_empty(), "failed feedback cannot speak an uncached fallback");
        fs::write(&path, [0; 10]).unwrap();
        assert!(prepare_cached_tts_audio_in(&req, &dir).is_none());
        fs::remove_file(&path).unwrap();
        assert!(prepare_cached_tts_audio_in(&req, &dir).is_none());
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn owned_feedback_cancellation_invalidates_late_play_without_taking_a_new_owner() {
        let (tx, rx) = mpsc::channel();
        let tts = TtsHandle { tx, active_gen: Arc::new(AtomicU64::new(0)),
            bgm_gen: Arc::new(AtomicU64::new(0)), music: Arc::default(),
            synthetic_music: false, join_handle: None };
        let filler = tts.claim_playback(0).unwrap();
        assert!(tts.claim_playback(0).is_none());
        let _ = tts.stop_generation(filler);
        let body = tts.claim_playback(tts.playback_generation()).unwrap();
        let _ = tts.stop_generation(filler);
        assert_eq!(tts.playback_generation(), body);
        // Late file work is rejected before touching the player or SAPI.
        let outcome = tts.play_prepared_audio(PreparedTtsAudio {
            path: Some(PathBuf::from("missing-offline-filler.wav")), is_wav: true,
            engine_label: "fixture".into(), voice_used: "fixture".into(), persistent: true,
            fallback_est_ms: 0, cleaned_text: String::new(), fallback_reason: None,
        }, Some(filler));
        assert!(outcome.playback_started_at.is_none());
        for _ in 0..2 {
            assert!(matches!(rx.try_recv().unwrap(), PlayerMsg::StopGeneration { play_gen, .. } if play_gen == filler));
        }
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn evidence_tags_are_spoken_naturally_only_in_the_synthesis_copy() {
        for (written, spoken) in [
            (
                "【剧透】【社区转述，任务原文待核】他与主角结盟。",
                "下面涉及剧透，这段来自社区转述、官方原文待核，他与主角结盟。",
            ),
            (
                "【社区转述，任务原文待核】他与主角结盟。",
                "这段来自社区转述、官方原文待核，他与主角结盟。",
            ),
            (
                "【剧透】他与主角结盟。",
                "提醒一下，下面涉及剧透，他与主角结盟。",
            ),
        ] {
            for (provider, model) in [
                ("local-sapi", ""),
                ("edge-tts", ""),
                ("minimax-tts", "speech-2.8-turbo"),
            ] {
                assert_eq!(
                    format_text_for_tts_backend(written, provider, model),
                    spoken
                );
                assert!(written.starts_with('【'));
            }
        }
    }

    #[test]
    fn bgm_volume_clamps_and_maps_percent() {
        assert_eq!(bgm_percent_to_mci_volume(0), 0);
        assert_eq!(bgm_percent_to_mci_volume(28), 280);
        assert_eq!(bgm_percent_to_mci_volume(100), 1000);
        assert_eq!(bgm_percent_to_mci_volume(255), 1000);
    }

    #[test]
    fn bgm_fades_have_exact_endpoints_and_monotonic_steps() {
        assert_eq!(bgm_fade_steps(0, 100, 6), vec![0, 20, 40, 60, 80, 100]);
        assert_eq!(bgm_fade_steps(100, 0, 5), vec![100, 75, 50, 25, 0]);
        assert_eq!(bgm_fade_steps(80, 30, 0), vec![30]);
        assert_eq!(bgm_fade_steps(80, 30, 1), vec![30]);
        assert_eq!(bgm_fade_steps(28, 28, 3), vec![28; 3]);
        let steps = bgm_fade_steps(280, 0, 6);
        assert!(steps.windows(2).all(|s| s[0] >= s[1]));
        assert_eq!(steps.last(), Some(&0));
    }

    #[test]
    fn edge_voice_defaults_match_persona_tone() {
        assert_eq!(
            resolve_edge_voice_and_prosody("auto", &PersonaTone::TsundereTease),
            ("zh-CN-XiaoyiNeural".to_string(), "+4%", "+4Hz")
        );
        assert_eq!(
            resolve_edge_voice_and_prosody("auto", &PersonaTone::SavageRoast),
            ("zh-CN-XiaoyiNeural".to_string(), "+8%", "-9Hz")
        );
        assert_eq!(
            resolve_edge_voice_and_prosody("", &PersonaTone::GentleBuddy),
            ("zh-CN-XiaoxiaoNeural".to_string(), "-2%", "-6Hz")
        );
        assert_eq!(
            resolve_edge_voice_and_prosody("auto", &PersonaTone::ClaudeGentle),
            ("zh-TW-HsiaoChenNeural".to_string(), "-3%", "-3Hz")
        );
        assert_eq!(
            resolve_edge_voice_and_prosody("auto", &PersonaTone::LlamaSleepy),
            ("zh-TW-HsiaoYuNeural".to_string(), "-14%", "-2Hz")
        );
        assert_eq!(
            resolve_edge_voice_and_prosody("auto", &PersonaTone::PureTool),
            ("zh-CN-YunxiNeural".to_string(), "+4%", "+0Hz")
        );
        assert_eq!(
            resolve_edge_voice_and_prosody("zh-CN-YunjianNeural", &PersonaTone::PureTool),
            ("zh-CN-YunjianNeural".to_string(), "+4%", "+0Hz")
        );
    }

    #[test]
    fn character_voice_override_prioritizes_per_role_binding() {
        let mut api = ApiProviderConfig::default();
        api.character_voice_overrides
            .insert("glm_fox".to_string(), "my-cloned-fox-id".to_string());
        assert_eq!(
            resolve_effective_voice_override(&api, &PersonaTone::GlmFox),
            "my-cloned-fox-id"
        );
        assert_eq!(
            resolve_effective_voice_override(&api, &PersonaTone::KimiMoon),
            "auto"
        );

        let mut fish_api = ApiProviderConfig::default();
        fish_api.tts_provider = "fish-tts".to_string();
        fish_api.tts_voice = "auto".to_string();
        fish_api
            .character_voice_overrides
            .insert("thanos_bro".to_string(), "auto".to_string());
        assert_eq!(
            resolve_effective_voice_override(&fish_api, &PersonaTone::ThanosBro),
            "auto"
        );
        fish_api
            .character_voice_overrides
            .insert("thanos_bro".to_string(), "16e11e2ec37d4e028549a9c45671f168".to_string());
        assert_eq!(
            resolve_effective_voice_override(&fish_api, &PersonaTone::ThanosBro),
            "16e11e2ec37d4e028549a9c45671f168"
        );
        fish_api.tts_provider = "edge-tts".to_string();
        fish_api.tts_voice = "zh-CN-XiaoxiaoNeural".to_string();
        assert_eq!(
            resolve_effective_voice_override(&fish_api, &PersonaTone::ThanosBro),
            "zh-CN-XiaoxiaoNeural"
        );
        fish_api
            .character_voice_overrides
            .insert("thanos_bro".to_string(), "auto".to_string());
        assert_eq!(
            resolve_effective_voice_override(&fish_api, &PersonaTone::ThanosBro),
            "zh-CN-XiaoxiaoNeural"
        );
    }

    #[test]
    fn openai_voice_resolves_openai_defaults() {
        assert_eq!(
            resolve_openai_tts_voice("auto", "tts-1", &PersonaTone::TsundereTease),
            "coral"
        );
        assert_eq!(
            resolve_openai_tts_voice("auto", "gpt-4o-mini-tts", &PersonaTone::GentleBuddy),
            "shimmer"
        );
        assert_eq!(
            resolve_openai_tts_voice("my-custom-speaker", "tts-1", &PersonaTone::PureTool),
            "my-custom-speaker"
        );
    }

    #[test]
    fn builds_openai_speech_payload_with_instructions_only_for_gpt4o_mini_tts() {
        let p_tts1 = build_openai_tts_payload(
            "别慌，先翻滚。",
            "tts-1",
            "auto",
            &PersonaTone::GentleBuddy,
        );
        assert_eq!(p_tts1["response_format"], "mp3");
        assert!(p_tts1.get("instructions").is_none());

        let p_gpt = build_openai_tts_payload(
            "这都能吃满伤害？",
            "gpt-4o-mini-tts",
            "auto",
            &PersonaTone::TsundereTease,
        );
        assert_eq!(p_gpt["voice"], "coral");
        assert!(p_gpt.get("instructions").and_then(|v| v.as_str()).is_some());
    }

    #[test]
    fn detects_wav_vs_mp3_headers() {
        let wav_hdr = b"RIFF\x24\x00\x00\x00WAVEfmt ";
        assert!(is_wav_bytes(wav_hdr));
        let mp3_hdr = b"ID3\x04\x00\x00\x00\x00\x00\x00\xff\xfb";
        assert!(!is_wav_bytes(mp3_hdr));
        assert!(!is_wav_bytes(b"tiny"));
    }

    #[test]
    fn describe_tts_engine_formats_clean_labels() {
        assert_eq!(
            describe_tts_engine("edge-tts", "auto", "", &PersonaTone::TsundereTease),
            "Edge 神经语音(zh-CN-XiaoyiNeural)"
        );
        assert_eq!(
            describe_tts_engine("minimax-tts", "auto", "speech-2.8-turbo", &PersonaTone::SavageRoast),
            "MiniMax 云配音(female-yujie)"
        );
        assert_eq!(
            describe_tts_engine("local-sapi", "auto", "", &PersonaTone::PureTool),
            "SAPI 5 离线兜底"
        );
    }

    #[test]
    fn sanitize_tts_text_strips_emoji_and_markdown() {
        let cleaned = sanitize_tts_text("**别贪刀** 🔥 赶紧翻滚 `B键` 😅");
        assert_eq!(cleaned, "别贪刀 赶紧翻滚 B键");
    }

    #[test]
    fn decode_hex_string_roundtrips_and_rejects_invalid() {
        let decoded = decode_hex_string("49443304\n").unwrap();
        assert_eq!(decoded, vec![0x49, 0x44, 0x33, 0x04]);
        assert!(decode_hex_string("abc").is_err());
        assert!(decode_hex_string("zzzz").is_err());
    }

    #[test]
    fn minimax_endpoint_and_payload_builder_work_across_ai_niang_roles() {
        assert_eq!(
            build_minimax_tts_endpoint(""),
            "https://api.minimaxi.com/v1/t2a_v2"
        );
        assert_eq!(
            build_minimax_tts_endpoint("https://api.minimax.io/v1/"),
            "https://api.minimax.io/v1/t2a_v2"
        );
        assert_eq!(
            build_minimax_tts_endpoint("https://api.minimaxi.com/v1/t2a_v2"),
            "https://api.minimaxi.com/v1/t2a_v2"
        );

        let p = build_minimax_tts_payload(
            "血瓶留着过年呢？",
            "tts-1",
            "auto",
            &PersonaTone::SavageRoast,
        );
        assert_eq!(p["model"], "speech-2.8-turbo");
        assert_eq!(p["output_format"], "hex");
        assert_eq!(p["voice_setting"]["voice_id"], "female-yujie");
        assert_eq!(p["voice_setting"]["emotion"], "angry");

        let (claude_voice, _, _) = resolve_edge_voice_and_prosody("auto", &PersonaTone::ClaudeGentle);
        assert_eq!(claude_voice, "zh-TW-HsiaoChenNeural");
        let (qwen_voice, _, _, _) =
            resolve_minimax_voice_and_style("auto", &PersonaTone::QwenLively);
        assert_eq!(qwen_voice, "Chinese (Mandarin)_Sweet_Lady");
        let (gemini_voice, _, _, _) =
            resolve_minimax_voice_and_style("auto", &PersonaTone::GeminiQuirky);
        assert_eq!(gemini_voice, "female-shaonv");
    }

    #[test]
    fn inline_tags_convert_for_minimax_28_and_strip_for_edge() {
        let line = "[打哈欠]唔……别着急。[轻笑]我会一直在这里[停顿]。";
        let minimax = format_text_for_tts_backend(line, "minimax-tts", "speech-2.8-turbo");
        assert!(minimax.contains("(yawns)"));
        assert!(minimax.contains("(chuckle)"));
        assert!(!minimax.contains("[打哈欠]"));

        let edge = format_text_for_tts_backend(line, "edge-tts", "");
        assert!(!edge.contains("[打哈欠]"));
        assert!(!edge.contains("[轻笑]"));
        assert!(!edge.contains("(yawns)"));
        assert!(edge.contains("……"));
    }

    #[test]
    fn mimo_endpoint_routes_sk_vs_tp_and_custom_base() {
        assert_eq!(
            resolve_mimo_tts_endpoint("", "sk-abc123"),
            "https://api.xiaomimimo.com/v1/chat/completions"
        );
        assert_eq!(
            resolve_mimo_tts_endpoint("", "tp-xyz789"),
            "https://token-plan-cn.xiaomimimo.com/v1/chat/completions"
        );
        assert_eq!(
            resolve_mimo_tts_endpoint("https://proxy.example.com/v1/", "sk-abc123"),
            "https://proxy.example.com/v1/chat/completions"
        );
    }

    #[test]
    fn builds_mimo_tts_payload_with_empty_user_prompt_and_wav_format() {
        let p = build_mimo_tts_payload("就这？小杂鱼。", "", "UklGRg==");
        assert_eq!(p["model"], "mimo-v2.5-tts-voiceclone");
        assert_eq!(p["messages"][0]["role"], "user");
        assert_eq!(p["messages"][0]["content"], "");
        assert_eq!(p["messages"][1]["role"], "assistant");
        assert_eq!(p["messages"][1]["content"], "就这？小杂鱼。");
        assert_eq!(p["audio"]["format"], "wav");
        assert_eq!(p["audio"]["voice"], "data:audio/wav;base64,UklGRg==");
    }

    #[test]
    fn extracts_mimo_audio_wav_from_response_json() {
        let payload = vec![0x52u8; 200];
        let b64 = base64_encode(&payload);
        let raw = serde_json::json!({
            "choices": [{
                "message": {
                    "audio": { "data": b64 }
                }
            }]
        })
        .to_string();
        let decoded = extract_mimo_audio_wav(&raw).unwrap();
        assert_eq!(decoded.len(), 200);
    }

    #[test]
    fn persistent_cache_filename_distinguishes_fingerprint_and_text() {
        let a = persistent_cache_filename("mimo-tts", "savage_roast", "431020_100", "就这？", true);
        let b = persistent_cache_filename("mimo-tts", "savage_roast", "431020_200", "就这？", true);
        let c = persistent_cache_filename("mimo-tts", "savage_roast", "431020_100", "下一把稳住", true);
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert!(a.ends_with(".wav"));
    }

    #[test]
    fn thanos_bro_resolves_deep_voice_across_backends() {
        assert_eq!(
            resolve_edge_voice_and_prosody("auto", &PersonaTone::ThanosBro),
            ("zh-CN-YunjianNeural".to_string(), "+2%", "-10Hz")
        );
        let (v, _, pitch, _) = resolve_minimax_voice_and_style("auto", &PersonaTone::ThanosBro);
        assert_eq!(v, "male-qn-jingying");
        assert_eq!(pitch, -4);
    }

    #[test]
    fn splits_long_chinese_replies_into_balanced_tts_chunks() {
        let short = "红光不可弹反，立刻向右侧闪避！";
        assert_eq!(split_tts_sentences(short), vec![short.to_string()]);

        let long = "千万别把药水给涅斐丽喝，喂了会直接断掉后续支线并失去古龙岩锻造石。你可以拿去交给百智爵士处理，或者留给食粪者走傀儡线。需要我细说步骤吗？";
        let chunks = split_tts_sentences(long);
        assert!(chunks.len() >= 2);
        assert!(chunks[0].contains("古龙岩锻造石"));
        assert!(chunks.iter().all(|c| c.chars().count() >= 8));
    }

    #[test]
    fn fish_endpoint_and_model_resolve_cleanly() {
        assert_eq!(
            resolve_fish_tts_endpoint(""),
            "https://api.fish.audio/v1/tts"
        );
        assert_eq!(
            resolve_fish_tts_endpoint("https://proxy.example.com/v1/"),
            "https://proxy.example.com/v1/tts"
        );
        assert_eq!(
            resolve_fish_tts_endpoint("https://proxy.example.com"),
            "https://proxy.example.com/v1/tts"
        );
        assert_eq!(resolve_fish_tts_model(""), "s2.1-pro-free");
        assert_eq!(
            resolve_fish_tts_model("mimo-v2.5-tts-voiceclone"),
            "s2.1-pro-free"
        );
        assert_eq!(resolve_fish_tts_model("s2.1-pro"), "s2.1-pro");
    }

    #[test]
    fn builds_fish_msgpack_and_json_payloads() {
        let wav_bytes = vec![0x52u8; 300];
        let packed = build_fish_tts_msgpack_payload("你好哥们", &wav_bytes, "参考台词");
        // Six fields include the explicit 24 kHz output rate for file and stream requests.
        assert_eq!(packed[0], 0x86);
        assert_eq!(&packed[1..6], b"\xa4text");
        // Contains 16-bit bin header 0xc5 + big-endian length 300 (0x01, 0x2c) followed by wav_bytes
        let bin_hdr = [0xc5u8, 0x01, 0x2c];
        assert!(packed.windows(3).any(|w| w == bin_hdr));
        assert!(packed.windows(wav_bytes.len()).any(|w| w == wav_bytes.as_slice()));

        let json = build_fish_tts_json_payload("别送了", "cloud-ref-99");
        assert_eq!(json["reference_id"], "cloud-ref-99");
        assert_eq!(json["format"], "wav");
        assert_eq!(json["sample_rate"], 24_000);
        assert_eq!(json["normalize"], true);
        assert_eq!(json["latency"], "balanced");
        assert!(packed.windows(4).any(|w| w == b"\xa3wav"));
        assert!(packed.windows(15).any(|w| w == b"\xabsample_rate\xcd\x5d\xc0"));
        let stream = fish_msgpack_payload("你好哥们", &wav_bytes, "参考台词", true);
        assert!(stream.windows(4).any(|w| w == b"\xa3pcm"));
        assert!(stream.windows(15).any(|w| w == b"\xabsample_rate\xcd\x5d\xc0"));
    }

    #[test]
    fn fish_filler_and_body_keep_persona_reference_and_default_speed_with_wav_and_pcm() {
        let manifest: crate::audio::masters::VoiceMasterManifest = serde_json::from_str(
            include_str!("../../../../assets/voice_masters/manifest.json")).unwrap();
        let tone = PersonaTone::TsundereTease;
        let original_reference = manifest.voices.get("deepseek").or_else(|| manifest.voices.get(tone.as_id()))
            .expect("DeepSeek persona entry").first_fish_reference_id().unwrap();
        let mut api = ApiProviderConfig::default();
        api.tts_provider = "fish-tts".into();
        api.character_voice_overrides.insert(tone.as_id().into(), original_reference.into());
        let voice = resolve_effective_voice_override(&api, &tone);
        assert_eq!(voice, original_reference);
        let filler = crate::brain::tease::TeaseEngine::default().pick_web_search_filler(&tone);
        let req = TtsSpeakRequest { text: filler.clone(), provider: "fish-tts".into(), voice,
            base_url: "http://127.0.0.1:9".into(), model: "s2.1-pro-free".into(),
            api_key: None, tone, persistent_cache: true };
        for (text, pcm) in [(filler.as_str(), false), ("这是一段正常回答的测试正文。", true)] {
            let body = fish_request_body(text, &req, pcm).unwrap();
            let json: serde_json::Value = serde_json::from_slice(&body.bytes).unwrap();
            assert_eq!(json["reference_id"], original_reference);
            assert_eq!(json["format"], if pcm { "pcm" } else { "wav" });
            assert_eq!(json["sample_rate"], 24_000);
            assert!(json.get("prosody").is_none(), "both requests keep Fish's default speed");
            assert!(json.get("speed").is_none());
        }
    }

    #[test]
    fn fish_cache_prefers_wav_and_reuses_legacy_mp3_with_the_correct_playback_type() {
        let dir = std::env::temp_dir().join(format!("gamemate-fish-format-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&dir).unwrap();
        let req = TtsSpeakRequest { text: "鱼片等我一下，我去查查最新消息。".into(), provider: "fish-tts".into(),
            voice: "offline-reference".into(), base_url: "http://127.0.0.1:9".into(), model: "s2.1-pro-free".into(),
            api_key: None, tone: PersonaTone::TsundereTease, persistent_cache: true };
        let (provider, persona, fingerprint, default_wav) = effective_cache_identity(&req);
        assert!(default_wav);
        let mp3_path = dir.join(persistent_cache_filename(&provider, &persona, &fingerprint, &req.text, false));
        let wav_path = dir.join(persistent_cache_filename(&provider, &persona, &fingerprint, &req.text, true));
        let wav = super::super::mic::encode_pcm16_wav(&vec![0; 240], FISH_PCM_RATE);
        assert_eq!(&wav[22..24], &1u16.to_le_bytes());
        assert_eq!(&wav[24..28], &24_000u32.to_le_bytes());
        assert_eq!(&wav[34..36], &16u16.to_le_bytes());
        let cold = prepare_tts_audio_with(&req, 6, || Ok(dir.clone()), |_, _, _, _| {
            let temp = dir.join("response.wav"); fs::write(&temp, &wav).unwrap();
            Ok((temp, is_wav_bytes(&wav), "Fish Audio fixture".into(), req.voice.clone(), None))
        });
        assert!(cold.is_wav);
        assert_eq!(cold.path.as_ref(), Some(&wav_path));
        assert_eq!(fs::read(&wav_path).unwrap(), wav);
        let hot = prepare_tts_audio_with(&req, 7, || Ok(dir.clone()), |_, _, _, _| panic!("hot WAV must skip synthesis"));
        assert_eq!(hot.path.as_ref(), Some(&wav_path));
        fs::remove_file(&wav_path).unwrap();
        let mut mp3 = vec![0; 300]; mp3[..3].copy_from_slice(b"ID3");
        fs::write(&mp3_path, &mp3).unwrap();
        let old = prepare_cached_tts_audio_in(&req, &dir).unwrap();
        assert_eq!(old.path.as_ref(), Some(&mp3_path));
        assert!(!old.is_wav);
        fs::write(&wav_path, &mp3).unwrap();
        assert_eq!(prepare_cached_tts_audio_in(&req, &dir).unwrap().path.as_ref(), Some(&mp3_path), "MP3 under a WAV filename must not be loaded as WAV");
        fs::remove_file(&wav_path).unwrap();
        let legacy = prepare_tts_audio_with(&req, 8, || Ok(dir.clone()), |_, _, _, _| panic!("legacy MP3 must skip synthesis"));
        assert_eq!(legacy.path.as_ref(), Some(&mp3_path), "a valid legacy file is still a cache hit");
        // A cold WAV response is promoted and then preferred, without deleting the old cache.
        let temp = dir.join("response.wav"); fs::write(&temp, &wav).unwrap();
        let promoted = promote_to_persistent_cache(&dir, &req.text, &req, &temp, true, "Fish Audio fixture").unwrap();
        assert_eq!(promoted, wav_path);
        let hot = prepare_cached_tts_audio_in(&req, &dir).unwrap();
        assert!(hot.is_wav);
        assert_eq!(hot.path.as_ref(), Some(&wav_path));
        assert!(mp3_path.exists());
        for path in [mp3_path, wav_path, temp] { if path.exists() { fs::remove_file(path).unwrap(); } }
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn describe_fish_engine_formats_cloud_ref_or_master() {
        assert_eq!(
            describe_tts_engine("fish-tts", "ref-abc", "s2.1-pro-free", &PersonaTone::SavageRoast),
            "Fish Audio(ref-abc)"
        );
        let auto_desc = describe_tts_engine("fish-tts", "auto", "", &PersonaTone::SavageRoast);
        assert!(auto_desc.starts_with("Fish Audio("));
    }

    #[cfg(windows)]
    #[test]
    fn unavailable_fish_file_request_uses_offline_voice() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let server = std::thread::spawn(move || {
            let deadline = Instant::now() + FISH_FIRST_AUDIO_TIMEOUT;
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                    Err(error) => panic!("Fish test server could not accept a request: {error}"),
                }
            };
            socket.set_nonblocking(false).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut length = 0;
            loop {
                let mut line = String::new();
                assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap();
                }
            }
            reader.read_exact(&mut vec![0; length]).unwrap();
            socket.write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
        });
        let prepared = prepare_tts_audio(
            &TtsSpeakRequest {
                text: "本地播报测试".to_string(),
                provider: "fish-tts".to_string(),
                voice: "fixture".to_string(),
                base_url,
                model: String::new(),
                api_key: None,
                tone: PersonaTone::PureTool,
                persistent_cache: false,
            },
            1,
        );
        server.join().unwrap();
        assert!(prepared.path.is_none());
        assert_eq!(prepared.voice_used, "SAPI5");
        assert!(prepared.fallback_reason.unwrap().contains("Fish Audio HTTP 503"));
    }

    #[test]
    fn failed_audio_file_uses_sapi_only_when_text_is_available() {
        for text in ["", "这句仍可播报"] {
            let (tx, rx) = mpsc::channel();
            let tts = TtsHandle {
                tx,
                active_gen: Arc::new(AtomicU64::new(0)),
                bgm_gen: Arc::new(AtomicU64::new(0)),
                music: Arc::default(),
                synthetic_music: false,
                join_handle: None,
            };
            let player = std::thread::spawn(move || {
                let PlayerMsg::PlayFile { reply_tx, .. } = rx.recv().unwrap() else {
                    panic!("expected audio file")
                };
                reply_tx.send(Err("损坏的音频".into())).unwrap();
                match rx.recv_timeout(Duration::from_secs(1)).unwrap() {
                    PlayerMsg::StopGeneration { .. } => false,
                    PlayerMsg::PlaySapi { text, reply_tx, .. } => {
                        assert!(!text.is_empty());
                        reply_tx.unwrap().send(Instant::now()).unwrap();
                        true
                    }
                    _ => panic!("expected cancel or SAPI fallback"),
                }
            });
            let outcome = tts.play_prepared_audio(PreparedTtsAudio {
                path: Some(PathBuf::from("damaged-audio.mp3")),
                is_wav: false,
                engine_label: "本地歌曲".into(),
                voice_used: String::new(),
                persistent: true,
                fallback_est_ms: 100,
                cleaned_text: text.to_owned(),
                fallback_reason: None,
            }, Some(0));
            assert_eq!(player.join().unwrap(), !text.is_empty());
            let reason = outcome.fallback_reason.unwrap();
            if text.is_empty() {
                assert!(!reason.contains("SAPI"));
                assert!(reason.contains("损坏的音频"));
                assert_eq!(outcome.engine_label, "本地歌曲");
                assert!(outcome.playback_started_at.is_none());
            } else {
                assert!(reason.contains("已切换至 SAPI 5"));
                assert!(outcome.playback_started_at.is_some());
            }
        }
    }

    #[test]
    fn play_prepared_audio_does_not_drop_file_backed_song_with_empty_text() {
        let tts = TtsHandle::new();
        let prep = PreparedTtsAudio {
            path: Some(PathBuf::from("dummy.mp3")),
            is_wav: false,
            engine_label: "本地真唱曲库(测试)".to_string(),
            voice_used: "365_miles".to_string(),
            persistent: true,
            fallback_est_ms: 45_000,
            cleaned_text: String::new(),
            fallback_reason: None,
        };
        // Future generation keeps the unit test quiet: no audio playback happens.
        let outcome = tts.play_prepared_audio(prep, Some(tts.playback_generation() + 999));
        assert_eq!(outcome.engine_label, "本地真唱曲库(测试)");
        assert_eq!(outcome.fallback_reason.as_deref(), Some("interrupted before playback"));

        let empty_prep = PreparedTtsAudio {
            path: None,
            is_wav: false,
            engine_label: "local-sapi".to_string(),
            voice_used: String::new(),
            persistent: false,
            fallback_est_ms: 0,
            cleaned_text: String::new(),
            fallback_reason: None,
        };
        let outcome = tts.play_prepared_audio(empty_prep, None);
        assert_eq!(outcome.engine_label, "empty");
        assert!(outcome.fallback_reason.is_none());
    }
}
