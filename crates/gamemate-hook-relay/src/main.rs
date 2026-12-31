//! GameMate Hook 轻量转发器：读有界 stdin JSON → 仅抽取最小字段 → 同用户同会话命名管道限时投递主程序。
//! 不联网、不等模型、不输出决策；失败或超时也立即 exit 0，绝不阻塞宿主 CLI。
use serde_json::{Map, Value};
use std::io::Read;
use std::time::{Duration, Instant};

const MAX_STDIN_BYTES: usize = 64 * 1024;
const MAX_STRING_CHARS: usize = 512;
const PIPE_PREFIX: &str = r"\\.\pipe\gamemate-announcer-hook";
const IO_BUDGET_MS: u64 = 180;

/// 仅转发播报官真正需要的最小白名单字段，绝不透传第三方完整上下文/环境变量/大段工具输出。
const ALLOWED_PAYLOAD_KEYS: &[&str] = &[
    "hook_event_name",
    "hookEventName",
    "event",
    "event_name",
    "event_id",
    "eventId",
    "hook_id",
    "session_id",
    "sessionId",
    "conversationId",
    "conversation_id",
    "turn_id",
    "turnId",
    "executionNum",
    "execution_num",
    "approval_id",
    "approvalId",
    "tool_use_id",
    "toolUseId",
    "request_id",
    "tool_name",
    "toolName",
    "notification_type",
    "notificationType",
    "terminationReason",
    "termination_reason",
    "fullyIdle",
    "fully_idle",
    "continuationActive",
    "continuation_active",
    "project",
    "cwd",
    "workspace",
    "project_hint",
    "message",
    "reason",
    "error",
    "last_assistant_message",
    "summary",
    "text",
    "title",
];

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn sanitize_scope(raw: &str) -> String {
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

fn pipe_name_for_scope(sid_or_user: &str, session_id: u32) -> String {
    format!("{PIPE_PREFIX}-{}-s{session_id}", sanitize_scope(sid_or_user))
}

fn resolve_pipe_name() -> String {
    if let Ok(custom) = std::env::var("GAMEMATE_HOOK_PIPE")
        && !custom.trim().is_empty()
    {
        return custom;
    }
    let scope = win_identity::current_user_sid()
        .or_else(|| std::env::var("USERNAME").ok())
        .unwrap_or_else(|| "default".to_string());
    pipe_name_for_scope(&scope, win_identity::current_session_id())
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

/// 抽取白名单标量字段（字符串截断到 512 字符），丢弃所有未知或嵌套字段。
fn filter_payload(payload: &Value) -> Option<Value> {
    let obj = payload.as_object()?;
    let mut out = Map::new();
    for key in ALLOWED_PAYLOAD_KEYS {
        let Some(val) = obj.get(*key) else {
            continue;
        };
        let filtered = match val {
            Value::String(s) => Value::String(truncate_chars(s, MAX_STRING_CHARS)),
            Value::Bool(b) => Value::Bool(*b),
            Value::Number(n) if n.is_i64() || n.is_u64() => Value::Number(n.clone()),
            _ => continue,
        };
        out.insert((*key).to_string(), filtered);
    }
    Some(Value::Object(out))
}

fn main() {
    let deadline = Instant::now() + Duration::from_millis(IO_BUDGET_MS);
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cli = arg_value(&args, "--cli")
        .or_else(|| arg_value(&args, "--antigravity").map(|_| "antigravity".to_string()))
        .unwrap_or_else(|| "codebuddy".to_string());
    let is_antigravity = cli == "antigravity" || args.iter().any(|a| a == "--antigravity");
    let pipe = resolve_pipe_name();

    // 有界读取 stdin；超限直接丢弃（不转发、不阻塞）。
    let mut raw = Vec::new();
    let mut stdin = std::io::stdin().take((MAX_STDIN_BYTES + 1) as u64);
    if stdin.read_to_end(&mut raw).is_ok() && raw.len() <= MAX_STDIN_BYTES {
        if let Ok(payload) = serde_json::from_slice::<Value>(&raw)
            && let Some(minimal) = filter_payload(&payload)
        {
            let msg = serde_json::json!({ "cli": cli, "payload": minimal });
            if let Ok(bytes) = serde_json::to_vec(&msg) {
                let _ = deliver(&pipe, &bytes, deadline);
            }
        }
    }
    // Antigravity 需要合法 JSON 响应；其它 CLI 静默 exit 0 表示不干预。
    if is_antigravity {
        println!("{{}}");
    }
}

#[cfg(windows)]
mod win_identity {
    use std::ffi::c_void;

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_USER_CLASS: i32 = 1;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetCurrentProcessId() -> u32;
        fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> *mut c_void;
        fn ProcessIdToSessionId(dwProcessId: u32, pSessionId: *mut u32) -> i32;
        fn GetNamedPipeServerProcessId(Pipe: *mut c_void, ServerProcessId: *mut u32) -> i32;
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
    }

    fn process_sid(process: *mut c_void) -> Option<String> {
        unsafe {
            let mut token: *mut c_void = std::ptr::null_mut();
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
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

    pub(super) fn current_user_sid() -> Option<String> {
        // SAFETY: 当前进程伪句柄始终有效。
        process_sid(unsafe { GetCurrentProcess() })
    }

    pub(super) fn current_session_id() -> u32 {
        let mut session = 0u32;
        unsafe {
            if ProcessIdToSessionId(GetCurrentProcessId(), &mut session) != 0 {
                session
            } else {
                0
            }
        }
    }

    /// 核验管道服务端进程属于当前同一用户且同一会话；不匹配则拒绝投递。
    pub(super) fn verify_pipe_server(pipe_handle: *mut c_void) -> bool {
        let Some(my_sid) = current_user_sid() else {
            return true;
        };
        let my_session = current_session_id();
        unsafe {
            let mut server_pid = 0u32;
            if GetNamedPipeServerProcessId(pipe_handle, &mut server_pid) == 0 || server_pid == 0 {
                return false;
            }
            let mut server_session = 0u32;
            if ProcessIdToSessionId(server_pid, &mut server_session) == 0
                || server_session != my_session
            {
                return false;
            }
            let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, server_pid);
            if proc_handle.is_null() {
                return false;
            }
            let server_sid = process_sid(proc_handle);
            CloseHandle(proc_handle);
            server_sid.as_deref() == Some(my_sid.as_str())
        }
    }
}

#[cfg(not(windows))]
mod win_identity {
    pub(super) fn current_user_sid() -> Option<String> {
        None
    }

    pub(super) fn current_session_id() -> u32 {
        0
    }
}

#[cfg(windows)]
fn deliver(pipe: &str, bytes: &[u8], deadline: Instant) -> Result<(), ()> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_PIPE_BUSY, GENERIC_WRITE, GetLastError, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, SECURITY_IDENTIFICATION,
        SECURITY_SQOS_PRESENT,
    };
    use windows_sys::Win32::System::Pipes::WaitNamedPipeW;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateEventW(
            lpEventAttributes: *const c_void,
            bManualReset: i32,
            bInitialState: i32,
            lpName: *const u16,
        ) -> *mut c_void;
    }

    let wide: Vec<u16> = pipe.encode_utf16().chain(std::iter::once(0)).collect();
    let handle = loop {
        let now = Instant::now();
        if now >= deadline {
            return Err(());
        }
        // SAFETY: SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION 阻止服务端冒充客户端凭据；OVERLAPPED 保证写入可控超时。
        let h = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                std::ptr::null_mut(),
            )
        };
        if h != INVALID_HANDLE_VALUE && !h.is_null() {
            break h;
        }
        let err = unsafe { GetLastError() };
        if err != ERROR_PIPE_BUSY {
            return Err(());
        }
        let rem = deadline.saturating_duration_since(Instant::now()).as_millis() as u32;
        if rem == 0 {
            return Err(());
        }
        unsafe {
            WaitNamedPipeW(wide.as_ptr(), rem.min(40).max(1));
        }
    };

    if !win_identity::verify_pipe_server(handle) {
        unsafe {
            CloseHandle(handle);
        }
        return Err(());
    }

    let event = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
    if event.is_null() {
        unsafe {
            CloseHandle(handle);
        }
        return Err(());
    }

    let result = write_overlapped_bounded(handle, event, bytes.to_vec(), deadline);

    unsafe {
        CloseHandle(event);
        CloseHandle(handle);
    }
    result
}

/// 堆分配 `OVERLAPPED` 与写缓冲，超时后调用 `CancelIoEx` 并阻塞等待 `GetOverlappedResult(..., TRUE)`
/// 确认内核 I/O 彻底终态后才释放内存，杜绝异步写取消晚于超时窗口导致的 UAF。
#[cfg(windows)]
fn write_overlapped_bounded(
    handle: *mut std::ffi::c_void,
    event: *mut std::ffi::c_void,
    data: Vec<u8>,
    deadline: Instant,
) -> Result<(), ()> {
    use windows_sys::Win32::Foundation::{ERROR_IO_PENDING, GetLastError, WAIT_OBJECT_0};
    use windows_sys::Win32::Storage::FileSystem::WriteFile;
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn WaitForSingleObject(hHandle: *mut std::ffi::c_void, dwMilliseconds: u32) -> u32;
    }

    let buf: Box<[u8]> = data.into_boxed_slice();
    let mut overlapped: Box<OVERLAPPED> = Box::new(unsafe { std::mem::zeroed() });
    overlapped.hEvent = event;

    let mut written = 0u32;
    // SAFETY: `buf` 与 `overlapped` 均在堆上固定地址，且在本函数确认内核 I/O 终态前绝不释放或移动。
    let write_ok = unsafe {
        WriteFile(
            handle,
            buf.as_ptr(),
            buf.len() as u32,
            &mut written,
            overlapped.as_mut(),
        )
    };
    let result = if write_ok != 0 {
        if written as usize == buf.len() {
            Ok(())
        } else {
            Err(())
        }
    } else {
        let err = unsafe { GetLastError() };
        if err == ERROR_IO_PENDING {
            let rem = deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .min(u32::MAX as u128) as u32;
            let wait = unsafe { WaitForSingleObject(event, rem.max(1)) };
            if wait == WAIT_OBJECT_0 {
                let mut transferred = 0u32;
                let done = unsafe {
                    GetOverlappedResult(handle, overlapped.as_ref(), &mut transferred, 1)
                };
                if done != 0 && transferred as usize == buf.len() {
                    Ok(())
                } else {
                    Err(())
                }
            } else {
                // 超时：发 CancelIoEx，随后必须调 GetOverlappedResult(..., TRUE) 等待内核真正归还缓冲区与 OVERLAPPED。
                let mut transferred = 0u32;
                unsafe {
                    CancelIoEx(handle, overlapped.as_mut());
                    let _ = GetOverlappedResult(handle, overlapped.as_ref(), &mut transferred, 1);
                }
                Err(())
            }
        } else {
            Err(())
        }
    };
    // 显式在内核确认终态后再释放堆上的 OVERLAPPED 与缓冲。
    drop(overlapped);
    drop(buf);
    result
}

#[cfg(not(windows))]
fn deliver(_pipe: &str, _bytes: &[u8], _deadline: Instant) -> Result<(), ()> {
    Err(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_payload_keeps_only_minimal_allowlisted_fields() {
        let raw = serde_json::json!({
            "hookEventName": "Stop",
            "conversationId": "conv-1",
            "executionNum": 3,
            "terminationReason": "completed",
            "fullyIdle": true,
            "continuationActive": false,
            "message": "done",
            "env": {"OPENAI_API_KEY": "sk-secret"},
            "transcript": "full secret conversation",
            "nested": {"a": 1}
        });
        let filtered = filter_payload(&raw).unwrap();
        let obj = filtered.as_object().unwrap();
        assert_eq!(obj.get("hookEventName").and_then(|v| v.as_str()), Some("Stop"));
        assert_eq!(obj.get("conversationId").and_then(|v| v.as_str()), Some("conv-1"));
        assert_eq!(obj.get("executionNum").and_then(|v| v.as_i64()), Some(3));
        assert_eq!(obj.get("fullyIdle").and_then(|v| v.as_bool()), Some(true));
        assert!(obj.get("env").is_none());
        assert!(obj.get("transcript").is_none());
        assert!(obj.get("nested").is_none());

        // WorkBuddy / WorkBuddy AI Stop Hook 载荷保留 last_assistant_message / session_id / cwd。
        let wb = serde_json::json!({
            "hook_event_name": "Stop",
            "session_id": "wb-1",
            "cwd": r"C:\Users\demo\workspace",
            "last_assistant_message": "任务已完成",
            "transcript_path": r"C:\secret\transcript.jsonl"
        });
        let wb_out = filter_payload(&wb).unwrap();
        assert_eq!(wb_out["hook_event_name"], "Stop");
        assert_eq!(wb_out["session_id"], "wb-1");
        assert_eq!(wb_out["last_assistant_message"], "任务已完成");
        assert!(wb_out.get("transcript_path").is_none());
    }

    #[test]
    fn pipe_name_format_matches_core_isolation_rule() {
        assert_eq!(
            pipe_name_for_scope("S-1-5-21-1-2-3", 4),
            r"\\.\pipe\gamemate-announcer-hook-S-1-5-21-1-2-3-s4"
        );
        #[cfg(windows)]
        {
            assert!(win_identity::current_user_sid().is_some());
            assert!(resolve_pipe_name().starts_with(PIPE_PREFIX));
        }
    }

    #[cfg(windows)]
    #[test]
    fn overlapped_write_cancel_waits_for_kernel_completion_without_uaf() {
        use std::ffi::c_void;
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND,
        };
        use windows_sys::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_WAIT,
        };

        let pipe = format!(
            r"\\.\pipe\gamemate-relay-cancel-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let wide: Vec<u16> = pipe.encode_utf16().chain(std::iter::once(0)).collect();
        // 构造极小入缓冲（64 字节）且服务端不读，迫使大写入进入 ERROR_IO_PENDING 并触发 CancelIoEx + GetOverlappedResult(..., TRUE)。
        let server_handle = unsafe {
            CreateNamedPipeW(
                wide.as_ptr(),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                0,
                64,
                0,
                std::ptr::null_mut(),
            )
        };
        assert_ne!(server_handle, INVALID_HANDLE_VALUE);
        let raw_addr = server_handle as usize;
        let srv = std::thread::spawn(move || {
            let h = raw_addr as *mut c_void;
            unsafe {
                let _ = ConnectNamedPipe(h, std::ptr::null_mut());
            }
            // 保持句柄打开但不读取，覆盖超时后内核异步取消路径。
            std::thread::sleep(Duration::from_millis(120));
            unsafe {
                CloseHandle(h);
            }
        });

        let payload = vec![b'x'; 32 * 1024];
        let deadline = Instant::now() + Duration::from_millis(35);
        let res = deliver(&pipe, &payload, deadline);
        assert!(res.is_err(), "阻塞大写入超时后应安全取消并返回 Err");
        srv.join().unwrap();
    }
}
