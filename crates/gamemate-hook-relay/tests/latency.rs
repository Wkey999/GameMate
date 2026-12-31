//! 转发器实测：同步耗时 p95 < 100ms、主程序离线不挂起、Antigravity 返回 `{}`。
#![cfg(windows)]

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const RELAY: &str = env!("CARGO_BIN_EXE_gamemate-hook-relay");

fn unique_pipe(tag: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!(r"\\.\pipe\gamemate-relay-test-{tag}-{}-{nanos}", std::process::id())
}

#[cfg(windows)]
fn serve(pipe: String, stop: Arc<AtomicBool>, received: Arc<AtomicUsize>) {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{ReadFile, PIPE_ACCESS_INBOUND};
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
        PIPE_WAIT,
    };

    let wide: Vec<u16> = pipe.encode_utf16().chain(std::iter::once(0)).collect();
    while !stop.load(Ordering::SeqCst) {
        // SAFETY: 标准 Win32 命名管道服务端。
        unsafe {
            let handle = CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_INBOUND,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                0,
                65536,
                0,
                std::ptr::null_mut(),
            );
            if handle == INVALID_HANDLE_VALUE {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            let connected = ConnectNamedPipe(handle, std::ptr::null_mut()) != 0
                || GetLastError() == ERROR_PIPE_CONNECTED;
            if connected {
                let mut buf = [0u8; 8192];
                let mut total = 0usize;
                loop {
                    let mut read = 0u32;
                    let ok = ReadFile(
                        handle,
                        buf.as_mut_ptr().cast(),
                        buf.len() as u32,
                        &mut read,
                        std::ptr::null_mut(),
                    );
                    if ok == 0 || read == 0 {
                        break;
                    }
                    total += read as usize;
                }
                if total > 0 {
                    received.fetch_add(1, Ordering::SeqCst);
                }
            }
            DisconnectNamedPipe(handle);
            CloseHandle(handle);
        }
    }
}

/// 用一次空连接唤醒可能阻塞在 ConnectNamedPipe 上的测试服务端，使其检查 stop 标志退出。
fn poke_pipe(pipe: &str) {
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    let wide: Vec<u16> = pipe.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: 仅用于解除测试服务端阻塞。
    unsafe {
        let handle = CreateFileW(
            wide.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            std::ptr::null_mut(),
        );
        if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
            CloseHandle(handle);
        }
    }
}

fn run_relay(pipe: &str, cli: &str, stdin: &str) -> (std::process::ExitStatus, String, Duration) {
    let started = Instant::now();
    let mut child = Command::new(RELAY)
        .args(["--cli", cli])
        .env("GAMEMATE_HOOK_PIPE", pipe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn relay");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    let elapsed = started.elapsed();
    (out.status, String::from_utf8_lossy(&out.stdout).to_string(), elapsed)
}

#[test]
fn relay_p95_under_100ms_and_antigravity_returns_empty_json() {
    let pipe = unique_pipe("latency");
    let stop = Arc::new(AtomicBool::new(false));
    let received = Arc::new(AtomicUsize::new(0));
    let server = {
        let pipe = pipe.clone();
        let stop = stop.clone();
        let received = received.clone();
        std::thread::spawn(move || serve(pipe, stop, received))
    };
    // 等管道就绪。
    std::thread::sleep(Duration::from_millis(80));

    let payload = r#"{"hook_event_name":"PermissionRequest","session_id":"s1","tool_name":"Bash","message":"需要确认"}"#;
    let mut samples = Vec::new();
    for i in 0..40 {
        let cli = if i == 0 { "antigravity" } else { "codebuddy" };
        let (status, stdout, elapsed) = run_relay(&pipe, cli, payload);
        assert!(status.success(), "relay must exit 0");
        if i == 0 {
            assert_eq!(stdout.trim(), "{}", "Antigravity 必须返回 {{}}");
        }
        samples.push(elapsed.as_secs_f64() * 1000.0);
    }
    samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p95 = samples[(samples.len() as f64 * 0.95).ceil() as usize - 1];
    let received_count = received.load(Ordering::SeqCst);
    stop.store(true, Ordering::SeqCst);
    poke_pipe(&pipe);
    let _ = server.join();
    assert!(received_count >= 35, "server received {received_count} messages");
    assert!(p95 < 100.0, "relay p95 = {p95:.1}ms (samples: {:?})", &samples[..5]);
}

#[test]
fn relay_exits_zero_quickly_when_host_offline() {
    let pipe = unique_pipe("offline");
    let (status, stdout, elapsed) = run_relay(
        &pipe,
        "codex",
        r#"{"hook_event_name":"Stop","session_id":"s1"}"#,
    );
    assert!(status.success(), "主程序离线也必须 exit 0");
    assert!(stdout.is_empty(), "非 Antigravity 不输出决策");
    assert!(elapsed < Duration::from_millis(1500), "离线不能挂起：{elapsed:?}");
}
