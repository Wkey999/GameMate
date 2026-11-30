# AGENTS.md · Game Jarvis Engineering Guardrails

Authoritative spec: `../PROJECT_SPEC.md` (Single Source of Truth).

## Architecture & Decoupling
- **`crates/jarvis-core`**: Pure Rust headless runtime. **MUST NEVER** depend on `tauri` or any GUI framework. All external hosts (`jarvis-tauri` desktop shell or `jarvis-daemon` plugin sidecar) communicate strictly through `protocol::{CoreCommand, CoreEvent, SnapshotStatus}`.
- **`crates/jarvis-daemon`**: Minimal headless host exposing `jarvis-core` for future third-party plugin embedding.
- **`crates/jarvis-tauri`**: Thin Tauri v2 + React 19 + Meta Astryx shell. No game/RAG/audio business logic belongs in TypeScript or `src-tauri`.

## Current Scope and Performance
- **Elden Ring only**: Validate offline single-player with fresh mod telemetry. Move Phantom Blade Zero to the next game phase after Elden Ring acceptance.
- **Measure overhead**: Use the game-only, game-with-mod, and game-with-mod-and-GameMate comparison in `../PROJECT_SPEC.md`. Keep idle and active workload results separate.
- **Local voice on CPU**: Run local inference with at most 2 threads and low priority. Never load CUDA/DirectML for local speech.
- **Reduce WebView2 work in-game**: Use the default appearance downgrade and measure the benefit of any further rendering changes.
- **Low-res death matcher**: When fresh mod data is unavailable, use low-frequency (`1.5–2.0 s`) downsampled (`320×180`) local matching. Never poll a cloud VLM.

## Safety & Anti-Cheat Redlines
- Run strictly with normal user privileges (no UAC elevation).
- **Desktop boundary**: The desktop shell and Rust core do not inject DLLs, hook game graphics, or directly read/write game process memory. The separate Elden Ring mod runs only for offline single-player and exports telemetry files for the desktop core to read.
- **Read-only saves**: Always copy save files to a temp snapshot and verify checksum/hash before parsing; never write to game save directories.
- **PvP auto-sleep**: Maintain a competitive PvP process list and automatically suspend capture/monitoring when a PvP game launches.
- **Honest refusal & tone safety**: Personality tones (`PureTool`, `GentleBuddy`, `TsundereTease`) may only style phrasing; never fabricate game facts or alter mechanics/numbers.

## Frontend Conventions (`crates/jarvis-tauri`)
- Built with **React 19 + TypeScript + Vite + Meta Astryx (`@astryxdesign/core`, `@astryxdesign/theme-neutral`, `@stylexjs/stylex`)**.
- Always check `@astryxdesign/cli` docs/rules before modifying or adding Astryx UI components.

## Update Versioning
- Give every user-facing update a new version before pushing or delivering it. Keep the workspace version in `Cargo.toml` and the workspace entries in `Cargo.lock` aligned.
- When delivering a desktop build or GitHub Release, verify that the app, installer name, and release tag use the same version.
