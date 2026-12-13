//! Audio pipeline (CPU-only low-priority WASAPI capture + VAD, Neural TTS + SAPI 5 fallback,
//! Windows Core Audio Ducking, global hotkeys, tiered ASR, and 0.1s Earcon feedback).
//! Performance invariant: 0 MB VRAM, BELOW_NORMAL thread priority.

pub mod asr;
pub(crate) mod bailian;
#[cfg(windows)]
mod bailian_stream;
pub mod ducking;
pub mod earcon;
#[cfg(windows)]
pub(crate) mod fish_stream;
pub mod hotkey;
pub mod local_asr;
pub mod lyrics;
pub mod masters;
pub mod mic;
pub mod model_fetch;
#[cfg(windows)]
mod sensevoice;
#[cfg(windows)]
mod playback;
pub mod songs;
pub mod spoken;
pub mod tts;

pub use asr::{transcribe_wav, AsrOutcome, AsrRequest};
pub use ducking::AudioDucker;
pub use earcon::play_earcon_async;
pub use hotkey::{HotkeyConfigState, HotkeyMonitorHandle};
pub use local_asr::{
    current_status as current_local_asr_status, probe as probe_local_asr,
    sensevoice_assets as local_asr_assets, worker_path as local_asr_worker_path,
};
pub use model_fetch::{DownloadProgress as ModelDownloadProgress, MODEL_FILES, MODEL_SOURCES};

/// 拉起 worker 并等 READY（≤25s），用于「下载/导入完成后立刻可用」的自检。
/// 自检用的进程用完即停，不常驻。
#[cfg(windows)]
pub fn validate_local_asr() -> bool {
    let worker = sensevoice::SenseVoiceWorker::prewarm();
    let ready = worker.wait_ready(std::time::Duration::from_secs(25));
    worker.stop();
    ready
}

#[cfg(not(windows))]
pub fn validate_local_asr() -> bool {
    false
}
pub use masters::{
    list_available_master_persona_ids, list_fish_voice_options_by_persona, load_master_entry,
    resolve_master_wav,
};
pub use mic::{MicMonitorHandle, MicRuntimeFlags, VadTransition};
pub use songs::{
    delete_local_song_entry, delete_local_song_entry_in_dir, import_local_song_audio_file,
    import_local_song_audio_file_to, upsert_local_song_entry, upsert_local_song_entry_in_dir,
    writable_song_dir,
    default_user_song_dir, ensure_default_song_dir_and_template, inspect_local_song_library,
    resolve_local_song_by_id,
    match_passive_death_song, match_song_request, match_song_request_for_game,
    match_story_easter_egg, ResolvedLocalSong, ResolvedStoryEasterEgg,
};
pub use tts::{
    bgm_fade_steps, bgm_percent_to_mci_volume,
    clear_persistent_cache_for_persona, describe_tts_engine, has_persistent_cache_hit,
    prepare_tts_audio, resolve_effective_voice_override, split_tts_sentences, PreparedTtsAudio,
    TtsHandle, TtsPlayOutcome, TtsSpeakRequest,
};
