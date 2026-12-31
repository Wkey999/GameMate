//! 同用户同会话命名管道服务：接收 `gamemate-hook-relay` 投递的最小 Hook JSON。
//!
//! - 管道名按当前用户 SID + Windows 会话 ID 隔离（与 `gamemate-hook-relay` 共用同一规则）；
//! - 使用 Owner-only DACL（`ConvertStringSecurityDescriptorToSecurityDescriptorW`）并拒绝远程客户端；
//! - 单持久管道句柄循环 `ConnectNamedPipe -> ReadFile -> DisconnectNamedPipe`（绝不逐条 `CloseHandle`）；
//! - 主程序与无头宿主并存时用 `FILE_FLAG_FIRST_PIPE_INSTANCE` 确定唯一接收者，失败退避重试自愈，不永久退出线程。
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub const PIPE_PREFIX: &str = r"\\.\pipe\gamemate-announcer-hook";
pub const MAX_MESSAGE_BYTES: usize = 64 * 1024;
pub const DEFAULT_READ_TIMEOUT_MS: u64 = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct PipeMessage {
    pub cli: String,
    pub payload: Value,
}

pub fn sanitize_scope(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        .take(96)
        .collect();
    if cleaned.is_empty() {
        "default".to_string()
    } else {
        cleaned
    }
}

pub fn pipe_name_for_scope(sid_or_user: &str, session_id: u32) -> String {
    format!("{PIPE_PREFIX}-{}-s{session_id}", sanitize_scope(sid_or_user))
}

/// 当前用户的 SID 字符串（如 `S-1-5-21-...`）；与 `heybox_companion` / `gamemate-hook-relay` 保持一致。
#[cfg(windows)]
pub fn current_user_sid() -> Option<String> {
    win_security::current_user_sid()
}

#[cfg(not(windows))]
pub fn current_user_sid() -> Option<String> {
    None
}

#[cfg(windows)]
pub fn current_session_id() -> u32 {
    win_security::current_session_id()
}

#[cfg(not(windows))]
pub fn current_session_id() -> u32 {
    0
}

/// 允许通过环境变量覆盖管道名（测试隔离用）；默认按当前用户 SID + 会话 ID 隔离。
pub fn pipe_name() -> String {
    if let Ok(custom) = std::env::var("GAMEMATE_HOOK_PIPE")
        && !custom.trim().is_empty()
    {
        return custom;
    }
    let scope = current_user_sid()
        .or_else(|| std::env::var("USERNAME").ok())
        .unwrap_or_else(|| "default".to_string());
    pipe_name_for_scope(&scope, current_session_id())
}

/// 解析转发器消息：`{"cli": "...", "payload": {...}}`。
pub fn parse_message(bytes: &[u8]) -> Option<PipeMessage> {
    if bytes.is_empty() || bytes.len() > MAX_MESSAGE_BYTES {
        return None;
    }
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let cli = value.get("cli")?.as_str()?.trim().to_string();
    if cli.is_empty() || cli.chars().count() > 32 {
        return None;
    }
    let payload = value.get("payload")?.clone();
    if !payload.is_object() {
        return None;
    }
    Some(PipeMessage { cli, payload })
}

#[cfg(windows)]
mod win_security {
    use std::ffi::c_void;

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_USER_CLASS: i32 = 1;
    const SDDL_REVISION_1: u32 = 1;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetCurrentProcessId() -> u32;
        fn ProcessIdToSessionId(dwProcessId: u32, pSessionId: *mut u32) -> i32;
        fn CloseHandle(hObject: *mut c_void) -> i32;
        fn LocalFree(hMem: *mut c_void) -> *mut c_void;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn OpenProcessToken(
            ProcessHandle: *mut c_void,
            DesiredAccess: u32,
            TokenHandle: *mut *mut c_void,
        ) -> i32;
        fn GetTokenInformation(
            TokenHandle: *mut c_void,
            TokenInformationClass: i32,
            TokenInformation: *mut c_void,
            TokenInformationLength: u32,
            ReturnLength: *mut u32,
        ) -> i32;
        fn ConvertSidToStringSidW(Sid: *mut c_void, StringSid: *mut *mut u16) -> i32;
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            StringSecurityDescriptor: *const u16,
            StringSDRevision: u32,
            SecurityDescriptor: *mut *mut c_void,
            SecurityDescriptorSize: *mut u32,
        ) -> i32;
    }

    pub(super) fn current_session_id() -> u32 {
        let mut session = 0u32;
        // SAFETY: 标准 Win32 会话查询。
        unsafe {
            if ProcessIdToSessionId(GetCurrentProcessId(), &mut session) != 0 {
                session
            } else {
                0
            }
        }
    }

    pub(super) fn current_user_sid() -> Option<String> {
        // SAFETY: 标准 Win32 进程令牌查询；所有句柄和 LocalAlloc 内存均在返回前释放。
        unsafe {
            let mut token: *mut c_void = std::ptr::null_mut();
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return None;
            }
            let mut needed: u32 = 0;
            let _ = GetTokenInformation(
                token,
                TOKEN_USER_CLASS,
                std::ptr::null_mut(),
                0,
                &mut needed,
            );
            if needed == 0 {
                CloseHandle(token);
                return None;
            }
            let words = (needed as usize).div_ceil(std::mem::size_of::<usize>());
            let mut buffer = vec![0usize; words.max(1)];
            let ok = GetTokenInformation(
                token,
                TOKEN_USER_CLASS,
                buffer.as_mut_ptr().cast(),
                needed,
                &mut needed,
            );
            if ok == 0 {
                CloseHandle(token);
                return None;
            }
            let sid = *(buffer.as_ptr() as *const *mut c_void);
            CloseHandle(token);
            if sid.is_null() {
                return None;
            }
            let mut raw: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(sid, &mut raw) == 0 || raw.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *raw.add(len) != 0 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(raw, len));
            LocalFree(raw.cast());
            Some(text)
        }
    }

    /// RAII 封装由 `ConvertStringSecurityDescriptorToSecurityDescriptorW` 分配的安全描述符。
    pub(super) struct OwnerOnlySd {
        ptr: *mut c_void,
    }

    impl OwnerOnlySd {
        pub(super) fn create() -> Option<Self> {
            let sddl = match current_user_sid() {
                Some(sid) => format!("D:(A;;GA;;;{sid})"),
                None => "D:(A;;GA;;;OW)".to_string(),
            };
            let sddl_w: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
            let mut ptr: *mut c_void = std::ptr::null_mut();
            // SAFETY: SDDL 字符串以 NUL 结尾，返回的描述符由 Drop 调 LocalFree 释放。
            let ok = unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    sddl_w.as_ptr(),
                    SDDL_REVISION_1,
                    &mut ptr,
                    std::ptr::null_mut(),
                )
            };
            if ok != 0 && !ptr.is_null() {
                Some(Self { ptr })
            } else {
                None
            }
        }

        pub(super) fn as_ptr(&self) -> *mut c_void {
            self.ptr
        }
    }

    impl Drop for OwnerOnlySd {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                // SAFETY: `self.ptr` 来自 ConvertStringSecurityDescriptorToSecurityDescriptorW。
                unsafe {
                    LocalFree(self.ptr);
                }
                self.ptr = std::ptr::null_mut();
            }
        }
    }
}

pub fn serve<F>(name: String, on_message: F)
where
    F: Fn(PipeMessage) + Send + 'static,
{
    let never_stop = Arc::new(AtomicBool::new(false));
    serve_until(name, never_stop, on_message);
}

pub fn serve_until<F>(name: String, stop: Arc<AtomicBool>, on_message: F)
where
    F: Fn(PipeMessage) + Send + 'static,
{
    serve_until_with_timeout(name, stop, DEFAULT_READ_TIMEOUT_MS, on_message);
}

#[cfg(windows)]
pub fn serve_until_with_timeout<F>(
    name: String,
    stop: Arc<AtomicBool>,
    read_timeout_ms: u64,
    on_message: F,
) where
    F: Fn(PipeMessage) + Send + 'static,
{
    use std::ffi::c_void;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_PIPE_CONNECTED,
        GetLastError, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, PIPE_ACCESS_INBOUND, ReadFile,
    };
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
        PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
    };

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateEventW(
            lpEventAttributes: *const c_void,
            bManualReset: i32,
            bInitialState: i32,
            lpName: *const u16,
        ) -> *mut c_void;
        fn ResetEvent(hEvent: *mut c_void) -> i32;
        fn WaitForSingleObject(hHandle: *mut c_void, dwMilliseconds: u32) -> u32;
    }

    let name_w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut backoff_ms: u64 = 500;
    let read_budget = Duration::from_millis(read_timeout_ms.max(20));

    while !stop.load(Ordering::Acquire) {
        let Some(sd) = win_security::OwnerOnlySd::create() else {
            std::thread::sleep(Duration::from_millis(backoff_ms));
            backoff_ms = (backoff_ms * 2).min(5_000);
            continue;
        };
        let mut sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.as_ptr(),
            bInheritHandle: 0,
        };
        // SAFETY: 持久化单实例 OVERLAPPED 管道句柄在循环外创建一次，循环内复用并支持严格读超时。
        let handle = unsafe {
            CreateNamedPipeW(
                name_w.as_ptr(),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                MAX_MESSAGE_BYTES as u32,
                0,
                &mut sa,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let mut waited = 0u64;
            while waited < backoff_ms && !stop.load(Ordering::Acquire) {
                let step = (backoff_ms - waited).min(100);
                std::thread::sleep(Duration::from_millis(step));
                waited += step;
            }
            backoff_ms = (backoff_ms * 2).min(5_000);
            continue;
        }
        let io_event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if io_event.is_null() {
            unsafe {
                CloseHandle(handle);
            }
            std::thread::sleep(Duration::from_millis(backoff_ms));
            backoff_ms = (backoff_ms * 2).min(5_000);
            continue;
        }
        backoff_ms = 500;

        let mut overlapped: Box<OVERLAPPED> = Box::new(unsafe { std::mem::zeroed() });
        let mut buf: Box<[u8; 4096]> = Box::new([0u8; 4096]);

        // 持久复用同一管道句柄，绝不逐条消息 CloseHandle 重建。
        while !stop.load(Ordering::Acquire) {
            unsafe {
                ResetEvent(io_event);
                *overlapped = std::mem::zeroed();
                overlapped.hEvent = io_event;
            }
            let ok = unsafe { ConnectNamedPipe(handle, overlapped.as_mut()) };
            let connected = if ok != 0 {
                true
            } else {
                let err = unsafe { GetLastError() };
                if err == ERROR_PIPE_CONNECTED {
                    true
                } else if err == ERROR_IO_PENDING {
                    let mut got = false;
                    loop {
                        if stop.load(Ordering::Acquire) {
                            let mut dummy = 0u32;
                            unsafe {
                                CancelIoEx(handle, overlapped.as_mut());
                                let _ = GetOverlappedResult(
                                    handle,
                                    overlapped.as_ref(),
                                    &mut dummy,
                                    1,
                                );
                            }
                            break;
                        }
                        let w = unsafe { WaitForSingleObject(io_event, 100) };
                        if w == WAIT_OBJECT_0 {
                            let mut dummy = 0u32;
                            let done = unsafe {
                                GetOverlappedResult(handle, overlapped.as_ref(), &mut dummy, 1)
                            };
                            got = done != 0;
                            break;
                        }
                    }
                    got
                } else if err == ERROR_NO_DATA {
                    unsafe {
                        DisconnectNamedPipe(handle);
                    }
                    continue;
                } else {
                    break;
                }
            };

            if stop.load(Ordering::Acquire) {
                if connected {
                    unsafe {
                        DisconnectNamedPipe(handle);
                    }
                }
                break;
            }

            if connected {
                let read_deadline = Instant::now() + read_budget;
                let mut data = Vec::with_capacity(4096);
                let mut timed_out_or_invalid = false;
                loop {
                    let remaining = read_deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() || stop.load(Ordering::Acquire) {
                        timed_out_or_invalid = true;
                        break;
                    }
                    unsafe {
                        ResetEvent(io_event);
                        *overlapped = std::mem::zeroed();
                        overlapped.hEvent = io_event;
                    }
                    let mut read = 0u32;
                    let read_ok = unsafe {
                        ReadFile(
                            handle,
                            buf.as_mut_ptr().cast(),
                            buf.len() as u32,
                            &mut read,
                            overlapped.as_mut(),
                        )
                    };
                    if read_ok == 0 {
                        let err = unsafe { GetLastError() };
                        if err == ERROR_IO_PENDING {
                            let wait_ms = remaining.as_millis().min(u32::MAX as u128).max(1) as u32;
                            let w = unsafe { WaitForSingleObject(io_event, wait_ms) };
                            if w == WAIT_OBJECT_0 {
                                let done = unsafe {
                                    GetOverlappedResult(handle, overlapped.as_ref(), &mut read, 1)
                                };
                                if done == 0 {
                                    let done_err = unsafe { GetLastError() };
                                    if done_err != ERROR_BROKEN_PIPE && read == 0 {
                                        timed_out_or_invalid = true;
                                    }
                                    break;
                                }
                            } else {
                                // 慢/死客户端超限：取消异步读并等待内核确认终态，立刻踢掉连接防止挂死。
                                let mut cancelled = 0u32;
                                unsafe {
                                    CancelIoEx(handle, overlapped.as_mut());
                                    let _ = GetOverlappedResult(
                                        handle,
                                        overlapped.as_ref(),
                                        &mut cancelled,
                                        1,
                                    );
                                }
                                timed_out_or_invalid = true;
                                break;
                            }
                        } else {
                            if err != ERROR_BROKEN_PIPE && read == 0 {
                                timed_out_or_invalid = true;
                            }
                            break;
                        }
                    }
                    if read == 0 {
                        break;
                    }
                    if data.len().saturating_add(read as usize) > MAX_MESSAGE_BYTES {
                        timed_out_or_invalid = true;
                        break;
                    }
                    data.extend_from_slice(&buf[..read as usize]);
                }
                if !timed_out_or_invalid
                    && let Some(msg) = parse_message(&data)
                {
                    on_message(msg);
                }
                // SAFETY: 断开当前客户端会话并复用同一持久化管道句柄。
                unsafe {
                    DisconnectNamedPipe(handle);
                }
            }
        }
        // 确保堆上 OVERLAPPED 与缓冲在句柄关闭前已全部终态。
        drop(overlapped);
        drop(buf);
        unsafe {
            CloseHandle(io_event);
            CloseHandle(handle);
        }
    }
}

#[cfg(not(windows))]
pub fn serve_until_with_timeout<F>(
    _name: String,
    _stop: Arc<AtomicBool>,
    _read_timeout_ms: u64,
    _on_message: F,
) where
    F: Fn(PipeMessage) + Send + 'static,
{
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_parsing_is_bounded_and_requires_object_payload() {
        let ok = br#"{"cli":"codex","payload":{"hook_event_name":"Stop"}}"#;
        let msg = parse_message(ok).unwrap();
        assert_eq!(msg.cli, "codex");
        assert!(parse_message(b"{}").is_none());
        assert!(parse_message(br#"{"cli":"codex","payload":"str"}"#).is_none());
        assert!(parse_message(&vec![b' '; MAX_MESSAGE_BYTES + 1]).is_none());
        assert!(parse_message(br#"{"cli":"","payload":{}}"#).is_none());
    }

    #[test]
    fn pipe_name_isolates_by_user_sid_and_session() {
        let name = pipe_name_for_scope("S-1-5-21-100-200-300", 2);
        assert_eq!(name, r"\\.\pipe\gamemate-announcer-hook-S-1-5-21-100-200-300-s2");
        assert_eq!(pipe_name_for_scope("bad/..\\name!", 1), r"\\.\pipe\gamemate-announcer-hook-badname-s1");
        assert_eq!(pipe_name_for_scope("", 0), r"\\.\pipe\gamemate-announcer-hook-default-s0");
        #[cfg(windows)]
        {
            assert!(current_user_sid().is_some());
            assert!(pipe_name().starts_with(PIPE_PREFIX));
        }
    }

    #[cfg(windows)]
    #[test]
    fn persistent_pipe_handles_concurrent_multi_client_bursts_without_dropping() {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        use windows_sys::Win32::Foundation::{
            CloseHandle, ERROR_PIPE_BUSY, GENERIC_WRITE, GetLastError, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, WriteFile,
        };
        use windows_sys::Win32::System::Pipes::WaitNamedPipeW;

        fn send_one(pipe: &str, bytes: &[u8]) -> bool {
            let wide: Vec<u16> = pipe.encode_utf16().chain(std::iter::once(0)).collect();
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                let handle = unsafe {
                    CreateFileW(
                        wide.as_ptr(),
                        GENERIC_WRITE,
                        FILE_SHARE_READ | FILE_SHARE_WRITE,
                        std::ptr::null(),
                        OPEN_EXISTING,
                        0,
                        std::ptr::null_mut(),
                    )
                };
                if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                    let mut written = 0u32;
                    let ok = unsafe {
                        WriteFile(
                            handle,
                            bytes.as_ptr(),
                            bytes.len() as u32,
                            &mut written,
                            std::ptr::null_mut(),
                        )
                    };
                    unsafe {
                        CloseHandle(handle);
                    }
                    return ok != 0 && written as usize == bytes.len();
                }
                let err = unsafe { GetLastError() };
                if Instant::now() >= deadline {
                    return false;
                }
                if err == ERROR_PIPE_BUSY {
                    unsafe {
                        WaitNamedPipeW(wide.as_ptr(), 100);
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
        }

        let pipe = format!(
            r"\\.\pipe\gamemate-announcer-test-{}-{}",
            std::process::id(),
            crate::pipeline::announcer::now_ms()
        );
        let stop = Arc::new(AtomicBool::new(false));
        let received = Arc::new(Mutex::new(Vec::<String>::new()));
        let recv_clone = Arc::clone(&received);
        let pipe_server = pipe.clone();
        let stop_server = Arc::clone(&stop);
        let server = std::thread::spawn(move || {
            serve_until(pipe_server, stop_server, move |msg| {
                if let Some(id) = msg.payload.get("event_id").and_then(|v| v.as_str()) {
                    recv_clone.lock().unwrap().push(id.to_string());
                }
            });
        });

        // 等待服务端建好管道。
        std::thread::sleep(Duration::from_millis(80));

        // 8 并发线程 × 5 条 = 40 条连续多路投递，绝不丢事件且线程不退出。
        let mut handles = Vec::new();
        for worker in 0..8 {
            let p = pipe.clone();
            handles.push(std::thread::spawn(move || {
                for seq in 0..5 {
                    let body = serde_json::json!({
                        "cli": "codex",
                        "payload": {"hook_event_name": "Stop", "event_id": format!("w{worker}-{seq}")}
                    })
                    .to_string();
                    assert!(send_one(&p, body.as_bytes()), "send failed for w{worker}-{seq}");
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }

        // 等待所有事件处理完。
        let deadline = Instant::now() + Duration::from_secs(3);
        while received.lock().unwrap().len() < 40 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(received.lock().unwrap().len(), 40);

        // 停止服务（OVERLAPPED ConnectNamedPipe 会在 100ms 内自主响应 stop 退出）。
        stop.store(true, Ordering::Release);
        server.join().unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn slow_silent_client_times_out_and_subsequent_client_succeeds() {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        use windows_sys::Win32::Foundation::{
            CloseHandle, ERROR_PIPE_BUSY, GENERIC_WRITE, GetLastError, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, WriteFile,
        };
        use windows_sys::Win32::System::Pipes::WaitNamedPipeW;

        let pipe = format!(
            r"\\.\pipe\gamemate-announcer-slow-test-{}-{}",
            std::process::id(),
            crate::pipeline::announcer::now_ms()
        );
        let stop = Arc::new(AtomicBool::new(false));
        let received = Arc::new(Mutex::new(Vec::<String>::new()));
        let recv_clone = Arc::clone(&received);
        let pipe_server = pipe.clone();
        let stop_server = Arc::clone(&stop);
        let server = std::thread::spawn(move || {
            serve_until_with_timeout(pipe_server, stop_server, 120, move |msg| {
                if let Some(id) = msg.payload.get("event_id").and_then(|v| v.as_str()) {
                    recv_clone.lock().unwrap().push(id.to_string());
                }
            });
        });

        std::thread::sleep(Duration::from_millis(80));
        let wide: Vec<u16> = pipe.encode_utf16().chain(std::iter::once(0)).collect();

        // 慢/死客户端：连上后什么也不发，故意长持句柄。
        let slow_handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(slow_handle, INVALID_HANDLE_VALUE);

        // 等待服务端超过 120ms 读超时并踢掉慢客户端。
        std::thread::sleep(Duration::from_millis(240));

        // 第二个正常客户端必须能顺利连上并投递成功，即使慢客户端句柄尚未关闭。
        let body = br#"{"cli":"codex","payload":{"hook_event_name":"Stop","event_id":"after-slow"}}"#;
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut sent = false;
        while Instant::now() < deadline {
            let h = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    GENERIC_WRITE,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    0,
                    std::ptr::null_mut(),
                )
            };
            if h != INVALID_HANDLE_VALUE && !h.is_null() {
                let mut written = 0u32;
                let ok = unsafe {
                    WriteFile(h, body.as_ptr(), body.len() as u32, &mut written, std::ptr::null_mut())
                };
                unsafe {
                    CloseHandle(h);
                }
                if ok != 0 && written as usize == body.len() {
                    sent = true;
                    break;
                }
            } else if unsafe { GetLastError() } == ERROR_PIPE_BUSY {
                unsafe {
                    WaitNamedPipeW(wide.as_ptr(), 50);
                }
            } else {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(sent, "慢客户端超时断开后后续正常客户端必须成功投递");

        let deadline2 = Instant::now() + Duration::from_secs(2);
        while received.lock().unwrap().is_empty() && Instant::now() < deadline2 {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(received.lock().unwrap().as_slice(), ["after-slow"]);

        unsafe {
            CloseHandle(slow_handle);
        }
        stop.store(true, Ordering::Release);
        server.join().unwrap();
    }
}
