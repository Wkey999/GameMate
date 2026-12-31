use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

fn mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

fn ensure_hook_relay_resource() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let workspace_root = manifest_dir.join("..").join("..").join("..");
    let relay_dir = workspace_root.join("crates").join("gamemate-hook-relay");
    let relay_src = relay_dir.join("src").join("main.rs");
    let relay_toml = relay_dir.join("Cargo.toml");

    println!("cargo:rerun-if-changed={}", relay_src.display());
    println!("cargo:rerun-if-changed={}", relay_toml.display());

    let bin_name = if cfg!(windows) {
        "gamemate-hook-relay.exe"
    } else {
        "gamemate-hook-relay"
    };
    let dest_dir = manifest_dir.join("resources");
    let dest_bin = dest_dir.join(bin_name);
    let profile = std::env::var("PROFILE").unwrap_or_else(|_| "debug".into());

    let src_newest = [mtime(&relay_src), mtime(&relay_toml)]
        .into_iter()
        .flatten()
        .max();
    let dest_fresh = mtime(&dest_bin)
        .is_some_and(|dst| src_newest.is_none_or(|src| dst >= src));
    if dest_fresh && fs::metadata(&dest_bin).is_ok_and(|m| m.len() > 0) {
        return;
    }

    let _ = fs::create_dir_all(&dest_dir);

    // 若工作区已有更新的 release/profile 产物，优先复用以避免重复编译。
    let workspace_candidates = [
        workspace_root.join("target").join("release").join(bin_name),
        workspace_root.join("target").join(&profile).join(bin_name),
    ];
    for candidate in &workspace_candidates {
        let fresh = mtime(candidate)
            .is_some_and(|cand| src_newest.is_none_or(|src| cand >= src));
        if fresh && fs::metadata(candidate).is_ok_and(|m| m.len() > 0) {
            if fs::copy(candidate, &dest_bin).is_ok() {
                return;
            }
        }
    }

    // 使用独立 --target-dir 避免与外层 cargo 争抢 target 目录锁。
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let relay_target = out_dir.join("hook-relay-target");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let mut cmd = Command::new(cargo);
    cmd.arg("build")
        .arg("-p")
        .arg("gamemate-hook-relay")
        .arg("--manifest-path")
        .arg(workspace_root.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&relay_target);
    let sub_profile = if profile == "release" {
        cmd.arg("--release");
        "release"
    } else {
        "debug"
    };
    let status = cmd
        .status()
        .expect("failed to invoke cargo build for gamemate-hook-relay");
    assert!(
        status.success(),
        "building gamemate-hook-relay failed with status {status}"
    );
    let built = relay_target.join(sub_profile).join(bin_name);
    fs::copy(&built, &dest_bin).unwrap_or_else(|e| {
        panic!(
            "failed to copy {} to {}: {e}",
            built.display(),
            dest_bin.display()
        )
    });
}

fn main() {
    ensure_hook_relay_resource();
    tauri_build::build();
    // Tauri passes resource.lib only to binaries. The lib test harness also
    // imports TaskDialogIndirect and needs the Common Controls v6 manifest.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-search=native={}", std::env::var("OUT_DIR").unwrap());
    }
}
