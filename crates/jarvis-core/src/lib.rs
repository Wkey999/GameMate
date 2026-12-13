//! `jarvis-core` — Headless real-time engine for the AI Game Voice Companion.
//!
//! Strictly decoupled from any GUI framework so it can be embedded inside a
//! Tauri desktop app (`jarvis-tauri`) OR hosted as a standalone local daemon
//! (`jarvis-daemon`) for third-party plugin integration.

pub mod archive;
pub mod audio;
pub mod brain;
mod conversation;
mod local_models;
mod minecraft;
mod memory_suggestion;
pub mod memory_store;
pub mod pipeline;
pub mod protocol;
pub mod save;
pub mod secrets;
pub mod telemetry;
pub mod tools;
pub mod update;
pub mod vision;
mod voice_timing;
pub mod watcher;

pub use pipeline::JarvisRuntime;
pub use update::{check_github_release_update, AppUpdateInfo};
pub use protocol::{CoreCommand, CoreEvent, LocalAsrState, LocalAsrStatus, SnapshotStatus};

/// 本地识别组件探测（不启动进程），供 `GameMate.exe --probe-local-asr` 与 UI「重新检测」共用。
pub use audio::local_asr::probe as probe_local_asr;

/// 首启模型下载器（P0-4）：启动 / 暂停 / 状态 / 离线导入。
pub use audio::model_fetch::{
    import_from as import_local_model, is_running as model_download_running,
    model_dir as local_model_dir, pause as pause_model_download, start as start_model_download,
    verify_model_dir, DownloadProgress as ModelDownloadProgress, MODEL_FILES, MODEL_SOURCES,
};
