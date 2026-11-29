//! Audio pipeline (CPU-only low-priority WASAPI capture + VAD, Neural TTS + SAPI 5 fallback,
//! Windows Core Audio Ducking, global hotkeys, tiered ASR, and 0.1s Earcon feedback).
//! Performance invariant: 0 MB VRAM, BELOW_NORMAL thread priority.

pub mod asr;
pub mod ducking;
pub mod earcon;
#[cfg(windows)]
pub(crate) mod fish_stream;
pub mod hotkey;
pub mod masters;
pub mod mic;
#[cfg(windows)]
mod sensevoice;
pub mod songs;
pub mod tts;

pub use asr::{transcribe_wav, AsrOutcome, AsrRequest};
pub use ducking::AudioDucker;
pub use earcon::play_earcon_async;
pub use hotkey::{HotkeyConfigState, HotkeyMonitorHandle};
pub use masters::{
    list_available_master_persona_ids, list_fish_voice_options_by_persona, load_master_entry,
    resolve_master_wav,
};
pub use mic::{MicMonitorHandle, MicRuntimeFlags, VadTransition};
pub use songs::{match_song_request, ResolvedLocalSong};
pub use tts::{
    clear_persistent_cache_for_persona, describe_tts_engine, has_persistent_cache_hit,
    prepare_tts_audio, resolve_effective_voice_override, split_tts_sentences, PreparedTtsAudio,
    TtsHandle, TtsPlayOutcome, TtsSpeakRequest,
};
