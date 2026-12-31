#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::Write;

/// 诊断入口：`GameMate.exe --probe-local-asr`
///
/// 用纯命令行打印本地识别组件的解析结果（不启 GUI、不加载模型），
/// 供打包验证与用户排查「到底缺哪个文件」使用。
/// 结果同时写入 `%LOCALAPPDATA%\GameJarvis\local_asr_probe.json`，
/// 因为 release 构建是 windows 子系统，stdout 不一定挂在控制台上。
fn probe_local_asr_cli() {
    let status = jarvis_core::probe_local_asr();
    let payload = serde_json::json!({
        "state": status.state,
        "detail": status.detail,
        "worker_path": status.worker_path,
        "model_path": status.model_path,
    });
    let text = payload.to_string();
    let mut stdout = std::io::stdout();
    let _ = writeln!(stdout, "{text}");
    let _ = stdout.flush();

    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let dir = std::path::PathBuf::from(local).join("GameJarvis");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("local_asr_probe.json"), &text);
    }
}

/// 诊断入口：`GameMate.exe --download-model`
/// 走真实下载链路（镜像优先 + 断点续传 + 哈希校验），把过程打到 stderr，用于打包验证与客服排查。
fn download_model_cli() -> i32 {
    let (tx, rx) = std::sync::mpsc::channel();
    let last_line = std::sync::atomic::AtomicU64::new(0);
    let started = std::time::Instant::now();
    let result = jarvis_core::start_model_download(
        move |progress| {
            // 每 5% 打一行，避免刷屏。
            let pct = if progress.overall_total > 0 {
                progress.overall_received * 100 / progress.overall_total
            } else {
                0
            };
            let prev = last_line.load(std::sync::atomic::Ordering::Relaxed);
            if pct >= prev + 5 || pct == 100 {
                last_line.store(pct - pct % 5, std::sync::atomic::Ordering::Relaxed);
                eprintln!(
                    "[{:>3}%] {} / {} · {}/s · 源 {}",
                    pct,
                    progress.overall_received,
                    progress.overall_total,
                    progress.bytes_per_sec,
                    progress.source
                );
            }
        },
        move |done| {
            let _ = tx.send(done);
        },
    );
    if let Err(err) = result {
        eprintln!("无法启动下载：{err}");
        return 2;
    }
    match rx.recv() {
        Ok(Ok(message)) => {
            eprintln!("完成（{:?}）：{message}", started.elapsed());
            0
        }
        Ok(Err(message)) => {
            eprintln!("失败：{message}");
            1
        }
        Err(_) => 1,
    }
}

/// 诊断入口：`GameMate.exe --install-companion`
/// 走真实的一键安装链路（下载 → 哈希校验 → 解压 → 落 DLL → 写配置），过程打到 stderr。
/// 装了 Mod Engine 2 的机器只会补配置、不重复下载，因此可反复跑。
fn install_companion_cli() -> i32 {
    let started = std::time::Instant::now();
    let mut last = std::time::Instant::now();
    let result = jarvis_tauri_lib::install_companion(
        std::env::var("GAMEMATE_ER_LAUNCHER").ok(),
        &mut |stage, message, received, total| {
            if stage == "downloading" {
                // 下载进度每 300ms 一行，避免刷屏。
                if last.elapsed() < std::time::Duration::from_millis(300) {
                    return;
                }
                last = std::time::Instant::now();
                eprintln!("[{stage}] {message}（{received}/{total} 字节）");
            } else {
                eprintln!("[{stage}] {message}");
            }
        },
    );
    match result {
        Ok(prep) => {
            eprintln!("完成（{:?}）", started.elapsed());
            eprintln!("启动脚本：{}", prep.launcher_path);
            eprintln!("{}", prep.notice);
            0
        }
        Err(err) => {
            eprintln!("失败：{err}");
            1
        }
    }
}

fn main() {
    if std::env::args().any(|arg| arg == "--heybox-bridge") {
        jarvis_tauri_lib::run_heybox_bridge();
        return;
    }
    if std::env::args().any(|arg| arg == "--heybox-companion") {
        jarvis_tauri_lib::run_heybox_companion();
        return;
    }

    #[cfg(windows)]
    if std::env::args().any(|arg| {
        arg == "--probe-local-asr" || arg == "--download-model" || arg == "--install-companion"
    }) {
        unsafe {
            use windows_sys::Win32::System::Console::AttachConsole;
            AttachConsole(u32::MAX);
        }
        if std::env::args().any(|arg| arg == "--probe-local-asr") {
            probe_local_asr_cli();
            std::process::exit(0);
        }
        if std::env::args().any(|arg| arg == "--install-companion") {
            std::process::exit(install_companion_cli());
        }
        std::process::exit(download_model_cli());
    }

    jarvis_tauri_lib::run();
}
