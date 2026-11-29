//! `jarvis-core` — Headless real-time engine for the AI Game Voice Companion.
//!
//! Strictly decoupled from any GUI framework so it can be embedded inside a
//! Tauri desktop app (`jarvis-tauri`) OR hosted as a standalone local daemon
//! (`jarvis-daemon`) for third-party plugin integration.

pub mod audio;
pub mod brain;
mod conversation;
mod memory_suggestion;
pub mod pipeline;
pub mod protocol;
pub mod save;
pub mod secrets;
pub mod telemetry;
pub mod vision;
pub mod watcher;

pub use pipeline::JarvisRuntime;
pub use protocol::{CoreCommand, CoreEvent, SnapshotStatus};
