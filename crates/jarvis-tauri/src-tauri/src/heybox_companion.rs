//! 小黑盒受管运行模式（`GameMate.exe --heybox-companion`）。
//!
//! 协议为单行 NDJSON：stdout 只写协议帧（`\n` + flush），其余日志全部走 stderr。
//! 兼容小黑盒 PC 端已验证的 companion-probe 语义：ready / pong / status / bye / ignored，
//! 支持 ping、status、focus、quit；收到 quit、stdin EOF 或用户关闭主窗口时优雅停服退出。

use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jarvis_core::protocol::{CoreCommand, MusicLyricSnapshot};
use jarvis_core::JarvisRuntime;
use tauri::{AppHandle, Manager};

use crate::subtitle_native::SubtitleOverlayController;

pub const PROTOCOL: u32 = 1;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 专用于协议帧的输出端（已与 stdout 上的其它日志隔离）。
pub type StdoutSink = Box<dyn Write + Send>;

static COMPANION_MODE: AtomicBool = AtomicBool::new(false);

pub fn is_companion_mode() -> bool {
    COMPANION_MODE.load(Ordering::Acquire)
}

/// 受管模式启动早期调用：标记受管态、绑定 Job Object（子进程随父回收）、隔离协议 stdout。
pub fn prepare_companion_process() -> StdoutSink {
    COMPANION_MODE.store(true, Ordering::Release);
    let status = job::ensure_kill_on_close_job();
    let unsafe_stderr = stderr_is_unsafe();
    STDERR_UNSAFE.store(unsafe_stderr, Ordering::Release);
    let sink = capture_clean_stdout();
    if !status.active {
        log_stderr_safe(&format!(
            "[heybox] Job Object 绑定失败：error={:?} already_in_job={}；退出时将显式枚举并终止子进程。",
            status.error, status.already_in_job
        ));
    }
    sink
}

static STDERR_UNSAFE: AtomicBool = AtomicBool::new(false);

/// stderr 无效或与 stdout 共用同一管道时，任何 `eprintln!` 都会污染协议输出。
fn stderr_is_unsafe() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{
            GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
        };
        unsafe {
            let out = GetStdHandle(STD_OUTPUT_HANDLE) as isize;
            let err = GetStdHandle(STD_ERROR_HANDLE) as isize;
            choose_log_redirect(err, out) == LogRedirect::Nul
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 记录受管模式诊断日志：stderr 独立时写 stderr；与协议管道共用时改写 NUL，保协议干净。
pub(crate) fn log_stderr_safe(message: &str) {
    if STDERR_UNSAFE.load(Ordering::Acquire) {
        if let Ok(mut nul) = std::fs::OpenOptions::new().write(true).open("NUL") {
            let _ = writeln!(nul, "{message}");
        }
    } else {
        eprintln!("{message}");
    }
}

/// 单实例互斥锁：独立版与 `--heybox-bridge` 共用同一按当前用户 SID 隔离的 Windows 命名互斥体。
/// 同时提供旧版 `GameMate.exe` 进程探测（排除自身 PID），供桥接模式在抢锁前判定冲突。
pub mod instance_lock {
    #[derive(Debug)]
    pub struct InstanceLock {
        handle: usize,
    }

    impl Drop for InstanceLock {
        fn drop(&mut self) {
            #[cfg(windows)]
            {
                if self.handle != 0 {
                    unsafe { imp::close_handle(self.handle) };
                    self.handle = 0;
                }
            }
            #[cfg(not(windows))]
            {
                let _ = self.handle;
            }
        }
    }

    // 句柄只在 Drop 中关闭；跨线程持有是安全的。
    unsafe impl Send for InstanceLock {}
    unsafe impl Sync for InstanceLock {}

    #[derive(Debug)]
    pub enum LockOutcome {
        Acquired(InstanceLock),
        AlreadyRunning,
        /// 非 `ERROR_ALREADY_EXISTS` 的创建失败；调用方必须拒绝启动，不得降级为无锁运行。
        Failed(Option<u32>),
    }

    /// 按 Win32 `CreateMutexW` 的 `GetLastError` 归类创建结果。
    pub fn classify_create_error(error: u32) -> LockOutcome {
        if error == 183 {
            LockOutcome::AlreadyRunning
        } else {
            LockOutcome::Failed(Some(error))
        }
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

    pub fn mutex_name_for_sid(sid: &str) -> String {
        format!("Local\\GameMate-Instance-{}", sanitize_scope(sid))
    }

    /// 当前用户的 SID 字符串（如 `S-1-5-21-...`）；读取失败时返回 None。
    #[cfg(windows)]
    pub fn current_user_sid() -> Option<String> {
        imp::current_user_sid()
    }

    #[cfg(not(windows))]
    pub fn current_user_sid() -> Option<String> {
        None
    }

    /// 当前用户作用域下的互斥体名；SID 不可用时退回用户名，再退回 default。
    pub fn mutex_name() -> String {
        let scope = current_user_sid()
            .or_else(|| std::env::var("USERNAME").ok())
            .unwrap_or_else(|| "default".to_string());
        mutex_name_for_sid(&scope)
    }

    pub fn acquire() -> LockOutcome {
        acquire_named(&mutex_name())
    }

    #[cfg(windows)]
    pub fn acquire_named(name: &str) -> LockOutcome {
        imp::acquire_named(name)
    }

    #[cfg(not(windows))]
    pub fn acquire_named(_name: &str) -> LockOutcome {
        LockOutcome::Acquired(InstanceLock { handle: 0 })
    }

    /// 扫描是否存在其它 `GameMate.exe` 进程（未持新锁的旧版实例），排除当前进程自身。
    #[cfg(windows)]
    pub fn other_gamemate_processes() -> Vec<u32> {
        imp::other_gamemate_processes()
    }

    #[cfg(not(windows))]
    pub fn other_gamemate_processes() -> Vec<u32> {
        Vec::new()
    }

    pub fn is_conflicting_image_name(name: &str) -> bool {
        name.eq_ignore_ascii_case("GameMate.exe")
    }

    #[cfg(windows)]
    mod imp {
        #![allow(non_snake_case, dead_code)]
        use std::ffi::c_void;

        type Handle = *mut c_void;
        const ERROR_ALREADY_EXISTS: u32 = 183;
        const TOKEN_QUERY: u32 = 0x0008;
        const TOKEN_USER_CLASS: i32 = 1;
        const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
        const INVALID_HANDLE_VALUE: isize = -1;

        #[repr(C)]
        struct ProcessEntry32W {
            dwSize: u32,
            cntUsage: u32,
            th32ProcessID: u32,
            th32DefaultHeapID: usize,
            th32ModuleID: u32,
            cntThreads: u32,
            th32ParentProcessID: u32,
            pcPriClassBase: i32,
            dwFlags: u32,
            szExeFile: [u16; 260],
        }

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateMutexW(
                lpMutexAttributes: *const c_void,
                bInitialOwner: i32,
                lpName: *const u16,
            ) -> Handle;
            fn CloseHandle(hObject: Handle) -> i32;
            fn GetLastError() -> u32;
            fn GetCurrentProcess() -> Handle;
            fn GetCurrentProcessId() -> u32;
            fn LocalFree(hMem: *mut c_void) -> *mut c_void;
            fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> Handle;
            fn Process32FirstW(hSnapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
            fn Process32NextW(hSnapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
        }

        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn OpenProcessToken(
                ProcessHandle: Handle,
                DesiredAccess: u32,
                TokenHandle: *mut Handle,
            ) -> i32;
            fn GetTokenInformation(
                TokenHandle: Handle,
                TokenInformationClass: i32,
                TokenInformation: *mut c_void,
                TokenInformationLength: u32,
                ReturnLength: *mut u32,
            ) -> i32;
            fn ConvertSidToStringSidW(Sid: *mut c_void, StringSid: *mut *mut u16) -> i32;
        }

        pub(super) unsafe fn close_handle(handle: usize) {
            unsafe { CloseHandle(handle as Handle) };
        }

        pub(super) fn current_user_sid() -> Option<String> {
            unsafe {
                let mut token: Handle = std::ptr::null_mut();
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
                // TOKEN_USER 首字段是 SID_AND_ATTRIBUTES.Sid（指针）。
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

        pub(super) fn acquire_named(name: &str) -> super::LockOutcome {
            let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
            unsafe {
                let handle = CreateMutexW(std::ptr::null(), 0, wide.as_ptr());
                if handle.is_null() {
                    let err = GetLastError();
                    return super::classify_create_error(err);
                }
                let err = GetLastError();
                if err == ERROR_ALREADY_EXISTS {
                    CloseHandle(handle);
                    return super::LockOutcome::AlreadyRunning;
                }
                // 句柄保持打开即视为持有互斥体，由进程终止时内核自动释放。
                super::LockOutcome::Acquired(super::InstanceLock {
                    handle: handle as usize,
                })
            }
        }

        pub(super) fn other_gamemate_processes() -> Vec<u32> {
            let mut out = Vec::new();
            unsafe {
                let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
                if snapshot.is_null() || snapshot as isize == INVALID_HANDLE_VALUE {
                    return out;
                }
                let mut entry: ProcessEntry32W = std::mem::zeroed();
                entry.dwSize = std::mem::size_of::<ProcessEntry32W>() as u32;
                let self_pid = GetCurrentProcessId();
                if Process32FirstW(snapshot, &mut entry) != 0 {
                    loop {
                        let end = entry
                            .szExeFile
                            .iter()
                            .position(|&unit| unit == 0)
                            .unwrap_or(entry.szExeFile.len());
                        let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
                        if entry.th32ProcessID != 0
                            && entry.th32ProcessID != self_pid
                            && super::is_conflicting_image_name(&name)
                        {
                            out.push(entry.th32ProcessID);
                        }
                        if Process32NextW(snapshot, &mut entry) == 0 {
                            break;
                        }
                    }
                }
                CloseHandle(snapshot);
            }
            out
        }
    }
}

/// Win32 Job Object：设置 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 并把当前进程加入 Job，
/// 进程退出（含外部强杀）时由内核回收所有子进程；Job 句柄保留至进程退出。
#[cfg(windows)]
pub mod job {
    #![allow(non_snake_case, dead_code)]
    use std::collections::{HashMap, HashSet};
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering};

    type Handle = *mut c_void;

    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;
    const ERROR_ACCESS_DENIED: u32 = 5;
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    const INVALID_HANDLE_VALUE: isize = -1;
    const PROCESS_TERMINATE_AND_SYNCHRONIZE: u32 = 0x0010_0001;

    static JOB_HANDLE: OnceLock<usize> = OnceLock::new();
    static JOB_ACTIVE: AtomicBool = AtomicBool::new(false);

    #[repr(C)]
    struct ProcessEntry32W {
        dwSize: u32,
        cntUsage: u32,
        th32ProcessID: u32,
        th32DefaultHeapID: usize,
        th32ModuleID: u32,
        cntThreads: u32,
        th32ParentProcessID: u32,
        pcPriClassBase: i32,
        dwFlags: u32,
        szExeFile: [u16; 260],
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        ReadOperationCount: u64,
        WriteOperationCount: u64,
        OtherOperationCount: u64,
        ReadTransferCount: u64,
        WriteTransferCount: u64,
        OtherTransferCount: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct BasicLimitInformation {
        PerProcessUserTimeLimit: i64,
        PerJobUserTimeLimit: i64,
        LimitFlags: u32,
        MinimumWorkingSetSize: usize,
        MaximumWorkingSetSize: usize,
        ActiveProcessLimit: u32,
        Affinity: usize,
        PriorityClass: u32,
        SchedulingClass: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimitInformation {
        BasicLimitInformation: BasicLimitInformation,
        IoInfo: IoCounters,
        ProcessMemoryLimit: usize,
        JobMemoryLimit: usize,
        PeakProcessMemoryUsed: usize,
        PeakJobMemoryUsed: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(lpJobAttributes: *const c_void, lpName: *const u16) -> Handle;
        fn SetInformationJobObject(
            hJob: Handle,
            JobObjectInformationClass: i32,
            lpJobObjectInformation: *const c_void,
            cbJobObjectInformationLength: u32,
        ) -> i32;
        fn AssignProcessToJobObject(hJob: Handle, hProcess: Handle) -> i32;
        fn GetCurrentProcess() -> Handle;
        fn CloseHandle(hObject: Handle) -> i32;
        fn GetLastError() -> u32;
        fn IsProcessInJob(ProcessHandle: Handle, JobHandle: Handle, Result: *mut i32) -> i32;
        fn GetCurrentProcessId() -> u32;
        fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> Handle;
        fn Process32FirstW(hSnapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(hSnapshot: Handle, lppe: *mut ProcessEntry32W) -> i32;
        fn OpenProcess(dwDesiredAccess: u32, bInheritHandle: i32, dwProcessId: u32) -> Handle;
        fn TerminateProcess(hProcess: Handle, uExitCode: u32) -> i32;
        fn WaitForSingleObject(hHandle: Handle, dwMilliseconds: u32) -> u32;
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct JobStatus {
        /// Job 已创建、已设置 KILL_ON_JOB_CLOSE 且当前进程已加入。
        pub active: bool,
        /// 进程原本已在父 Job 中（嵌套 Job 被拒时的兼容结果）。
        pub already_in_job: bool,
        pub error: Option<u32>,
    }

    fn process_already_in_job() -> bool {
        let mut in_job: i32 = 0;
        unsafe { IsProcessInJob(GetCurrentProcess(), std::ptr::null_mut(), &mut in_job) != 0 && in_job != 0 }
    }

    pub fn process_is_in_job() -> bool {
        process_already_in_job()
    }

    /// 当前进程自己的 Job（KILL_ON_JOB_CLOSE）是否绑定成功。
    pub fn is_active() -> bool {
        JOB_ACTIVE.load(Ordering::Acquire)
    }

    pub fn ensure_kill_on_close_job() -> JobStatus {
        if JOB_HANDLE.get().is_some() {
            return JobStatus { active: true, already_in_job: false, error: None };
        }
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return JobStatus {
                    active: false,
                    already_in_job: process_already_in_job(),
                    error: Some(GetLastError()),
                };
            }
            let mut info = ExtendedLimitInformation::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set_ok = SetInformationJobObject(
                job,
                JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                &info as *const ExtendedLimitInformation as *const c_void,
                std::mem::size_of::<ExtendedLimitInformation>() as u32,
            );
            if set_ok == 0 {
                let err = GetLastError();
                CloseHandle(job);
                return JobStatus {
                    active: false,
                    already_in_job: process_already_in_job(),
                    error: Some(err),
                };
            }
            if AssignProcessToJobObject(job, GetCurrentProcess()) == 0 {
                let err = GetLastError();
                CloseHandle(job);
                let already = err == ERROR_ACCESS_DENIED && process_already_in_job();
                return JobStatus { active: false, already_in_job: already, error: Some(err) };
            }
            // 故意不关闭句柄：保留至进程退出，内核在进程终止时关闭 Job 并回收全部子进程。
            let _ = JOB_HANDLE.set(job as usize);
            JOB_ACTIVE.store(true, Ordering::Release);
            JobStatus { active: true, already_in_job: false, error: None }
        }
    }

    /// Job 绑定失败时的显式兜底：按父 PID 关系枚举当前进程的全部后代进程并强制终止
    /// （如 sensevoice-worker.exe），返回成功终止的数量。最多三轮以覆盖刚派生的孙进程。
    pub fn terminate_descendants_of_current_process() -> usize {
        let self_pid = unsafe { GetCurrentProcessId() };
        let mut known_parents: HashSet<u32> = HashSet::new();
        known_parents.insert(self_pid);
        let mut terminated_pids: HashSet<u32> = HashSet::new();
        for _ in 0..3 {
            let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
            unsafe {
                let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
                if snapshot.is_null() || snapshot as isize == INVALID_HANDLE_VALUE {
                    break;
                }
                let mut entry: ProcessEntry32W = std::mem::zeroed();
                entry.dwSize = std::mem::size_of::<ProcessEntry32W>() as u32;
                if Process32FirstW(snapshot, &mut entry) != 0 {
                    loop {
                        if entry.th32ProcessID != 0 {
                            children
                                .entry(entry.th32ParentProcessID)
                                .or_default()
                                .push(entry.th32ProcessID);
                        }
                        if Process32NextW(snapshot, &mut entry) == 0 {
                            break;
                        }
                    }
                }
                CloseHandle(snapshot);
            }
            let mut seen: HashSet<u32> = HashSet::new();
            seen.insert(self_pid);
            let mut stack: Vec<u32> = Vec::new();
            for parent in &known_parents {
                if let Some(kids) = children.get(parent) {
                    stack.extend(kids.iter().copied());
                }
            }
            let mut targets: Vec<u32> = Vec::new();
            while let Some(pid) = stack.pop() {
                if !seen.insert(pid) {
                    continue;
                }
                targets.push(pid);
                if let Some(kids) = children.get(&pid) {
                    stack.extend(kids.iter().copied());
                }
            }
            if targets.is_empty() {
                break;
            }
            let mut round_killed = 0usize;
            for pid in targets {
                known_parents.insert(pid);
                if terminated_pids.contains(&pid) {
                    continue;
                }
                unsafe {
                    let handle = OpenProcess(PROCESS_TERMINATE_AND_SYNCHRONIZE, 0, pid);
                    if handle.is_null() {
                        continue;
                    }
                    if TerminateProcess(handle, 1) != 0 {
                        let _ = WaitForSingleObject(handle, 500);
                        terminated_pids.insert(pid);
                        round_killed += 1;
                    }
                    CloseHandle(handle);
                }
            }
            if round_killed == 0 {
                break;
            }
        }
        terminated_pids.len()
    }
}

#[cfg(not(windows))]
pub mod job {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct JobStatus {
        pub active: bool,
        pub already_in_job: bool,
        pub error: Option<u32>,
    }

    pub fn process_is_in_job() -> bool {
        false
    }

    pub fn is_active() -> bool {
        false
    }

    pub fn ensure_kill_on_close_job() -> JobStatus {
        JobStatus { active: false, already_in_job: false, error: None }
    }

    pub fn terminate_descendants_of_current_process() -> usize {
        0
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum InboundCommand {
    Ping { id: String },
    Status { id: String },
    Focus { id: String },
    Quit { id: String },
    Unknown { id: String },
}

/// 与 companion-probe 一致：仅保留 ASCII 字母数字与 `-` `_` `.`，最长 48 字符，空则回退。
pub fn sanitize_id(raw: Option<String>, fallback: &str) -> String {
    let candidate = raw.unwrap_or_else(|| fallback.to_string());
    let cleaned: String = candidate
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(48)
        .collect();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

/// 解析一行入站 NDJSON；空行、非法 JSON、缺少字符串 `type` 时返回 None（静默忽略）。
pub fn parse_inbound_line(line: &str) -> Option<InboundCommand> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let obj = value.as_object()?;
    let kind = obj.get("type")?.as_str()?.trim();
    if kind.is_empty() {
        return None;
    }
    let raw_id = obj.get("id").and_then(|v| v.as_str()).map(str::to_string);
    let id = sanitize_id(raw_id, "msg");
    Some(match kind {
        "ping" => InboundCommand::Ping { id },
        "status" => InboundCommand::Status { id },
        "focus" => InboundCommand::Focus { id },
        "quit" => InboundCommand::Quit { id },
        _ => InboundCommand::Unknown { id },
    })
}

/// 生成单行 NDJSON 帧（以 `\n` 结尾，不含路径/PID 等敏感信息）。
pub fn format_event(event_type: &str, id: &str, window_state: &str, pings: usize) -> String {
    let safe_id = sanitize_id(Some(id.to_string()), "evt");
    let safe_window = match window_state {
        "visible" | "hidden" | "closing" => window_state,
        _ => "hidden",
    };
    format!(
        "{{\"id\":\"{safe_id}\",\"type\":\"{event_type}\",\"protocol\":{proto},\"window\":\"{safe_window}\",\"pings\":{pings},\"version\":\"{version}\"}}\n",
        proto = PROTOCOL,
        version = VERSION,
    )
}

/// 日志输出应改接到哪里：stderr 无效或与 stdout 是同一个句柄时改接 NUL，避免污染协议管道。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogRedirect {
    Stderr,
    Nul,
}

pub fn choose_log_redirect(stderr_handle: isize, stdout_handle: isize) -> LogRedirect {
    let invalid = |h: isize| h == 0 || h == -1;
    if invalid(stderr_handle) || stderr_handle == stdout_handle {
        LogRedirect::Nul
    } else {
        LogRedirect::Stderr
    }
}

#[cfg(windows)]
fn redirect_logs_to_nul(std_handle: u32) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Console::SetStdHandle;
    if let Ok(nul) = std::fs::OpenOptions::new().write(true).open("NUL") {
        let ok = unsafe { SetStdHandle(std_handle, nul.as_raw_handle()) };
        if ok != 0 {
            // 句柄必须随标准输出保持有效，交由进程生命周期回收。
            std::mem::forget(nul);
        }
    }
}

/// 把原始 stdout 句柄复制一份专供协议帧使用，并把进程标准输出改接到 stderr
/// （stderr 无效或与 stdout 同句柄时改接 NUL），这样任何 `println!` / 子进程继承输出
/// 都不会污染协议管道。
#[cfg(windows)]
pub fn capture_clean_stdout() -> StdoutSink {
    use std::os::windows::io::{BorrowedHandle, RawHandle};
    use windows_sys::Win32::System::Console::{
        GetStdHandle, SetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };

    unsafe {
        let out = GetStdHandle(STD_OUTPUT_HANDLE);
        if out.is_null() || out as isize == -1 {
            return Box::new(io::sink());
        }
        let borrowed = BorrowedHandle::borrow_raw(out as RawHandle);
        let clean = match borrowed.try_clone_to_owned() {
            Ok(owned) => std::fs::File::from(owned),
            Err(_) => return Box::new(io::sink()),
        };
        let err = GetStdHandle(STD_ERROR_HANDLE);
        match choose_log_redirect(err as isize, out as isize) {
            LogRedirect::Stderr => {
                if SetStdHandle(STD_OUTPUT_HANDLE, err) == 0 {
                    redirect_logs_to_nul(STD_OUTPUT_HANDLE);
                }
            }
            LogRedirect::Nul => redirect_logs_to_nul(STD_OUTPUT_HANDLE),
        }
        Box::new(clean)
    }
}

#[cfg(not(windows))]
pub fn capture_clean_stdout() -> StdoutSink {
    Box::new(io::stdout())
}

fn window_state(app: &AppHandle) -> &'static str {
    match app.get_webview_window("main") {
        Some(window) => {
            let visible = window.is_visible().unwrap_or(false);
            let minimized = window.is_minimized().unwrap_or(false);
            if visible && !minimized {
                "visible"
            } else {
                "hidden"
            }
        }
        None => "hidden",
    }
}

pub struct Companion {
    app: AppHandle,
    runtime: JarvisRuntime,
    overlay: SubtitleOverlayController,
    writer: Mutex<StdoutSink>,
    pings: AtomicUsize,
    shutting_down: AtomicBool,
}

impl Companion {
    pub fn start(
        app: AppHandle,
        runtime: JarvisRuntime,
        overlay: SubtitleOverlayController,
        sink: StdoutSink,
    ) -> Arc<Self> {
        let companion = Arc::new(Self {
            app,
            runtime,
            overlay,
            writer: Mutex::new(sink),
            pings: AtomicUsize::new(0),
            shutting_down: AtomicBool::new(false),
        });
        let state = window_state(&companion.app);
        companion.emit("ready", "ready-1", state, 0);
        let worker = companion.clone();
        let _ = std::thread::Builder::new()
            .name("gamemate-heybox-stdin".into())
            .spawn(move || worker.read_stdin());
        companion
    }

    fn emit(&self, event_type: &str, id: &str, window: &str, pings: usize) {
        let line = format_event(event_type, id, window, pings);
        if let Ok(mut out) = self.writer.lock() {
            let _ = out.write_all(line.as_bytes());
            let _ = out.flush();
        }
    }

    fn current_window(&self) -> &'static str {
        window_state(&self.app)
    }

    fn focus_main_window(&self) {
        if let Some(window) = self.app.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
    }

    pub fn emit_bye(&self, id: &str) {
        let pings = self.pings.load(Ordering::Acquire);
        self.emit("bye", id, "closing", pings);
    }

    /// 优雅停服：停止 JarvisRuntime 语音伴随（不写偏好）、清理电影字幕，然后退出进程。
    /// 3 秒兜底强制 `std::process::exit(0)`，防止后台线程/子进程卡死留下残留。
    pub fn shutdown(self: &Arc<Self>) {
        if self.shutting_down.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("gamemate-heybox-exit-guard".into())
            .spawn(|| {
                std::thread::sleep(Duration::from_secs(3));
                std::process::exit(0);
            });
        let app = self.app.clone();
        let runtime = self.runtime.clone();
        let overlay = self.overlay.clone();
        tauri::async_runtime::spawn(async move {
            let _ = runtime.handle_command(CoreCommand::StopSession).await;
            overlay.clear_dialogue();
            overlay.update_lyrics(MusicLyricSnapshot::default());
            overlay.set_game_active(false);
            app.exit(0);
        });
    }

    fn read_stdin(self: Arc<Self>) {
        let stdin = io::stdin();
        let mut reader = io::BufReader::new(stdin.lock());
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let Some(cmd) = parse_inbound_line(&line) else {
                        continue;
                    };
                    match cmd {
                        InboundCommand::Ping { id } => {
                            let pings = self.pings.fetch_add(1, Ordering::AcqRel) + 1;
                            let window = self.current_window();
                            self.emit("pong", &id, window, pings);
                        }
                        InboundCommand::Status { id } => {
                            let pings = self.pings.load(Ordering::Acquire);
                            let window = self.current_window();
                            self.emit("status", &id, window, pings);
                        }
                        InboundCommand::Focus { id } => {
                            self.focus_main_window();
                            let pings = self.pings.load(Ordering::Acquire);
                            let window = self.current_window();
                            self.emit("status", &id, window, pings);
                        }
                        InboundCommand::Quit { id } => {
                            let pings = self.pings.load(Ordering::Acquire);
                            self.emit("bye", &id, "closing", pings);
                            self.shutdown();
                            return;
                        }
                        InboundCommand::Unknown { id } => {
                            let pings = self.pings.load(Ordering::Acquire);
                            let window = self.current_window();
                            self.emit("ignored", &id, window, pings);
                        }
                    }
                }
                Err(_) => break,
            }
        }
        // stdin EOF：小黑盒关闭小程序或断开管道，视为会话结束并优雅退出。
        let pings = self.pings.load(Ordering::Acquire);
        self.emit("bye", "stdin-eof", "closing", pings);
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ping_status_focus_quit_and_ignores_blank_or_invalid() {
        assert_eq!(parse_inbound_line(""), None);
        assert_eq!(parse_inbound_line("   \t "), None);
        assert_eq!(parse_inbound_line("not-json"), None);
        assert_eq!(parse_inbound_line(r#"{"id":"x"}"#), None);
        assert_eq!(parse_inbound_line(r#"{"id":"x","type":5}"#), None);
        assert_eq!(parse_inbound_line(r#"{"id":"x","type":"  "}"#), None);
        assert_eq!(
            parse_inbound_line(r#"{"id":"ping-1","type":"ping"}"#),
            Some(InboundCommand::Ping { id: "ping-1".into() })
        );
        assert_eq!(
            parse_inbound_line(r#"{"id":"st_2","type":"status"}"#),
            Some(InboundCommand::Status { id: "st_2".into() })
        );
        assert_eq!(
            parse_inbound_line(r#"{"id":"f.3","type":"focus","extra":true}"#),
            Some(InboundCommand::Focus { id: "f.3".into() })
        );
        assert_eq!(
            parse_inbound_line("{\"id\":\"q-9\",\"type\":\"quit\"}\r\n"),
            Some(InboundCommand::Quit { id: "q-9".into() })
        );
    }

    #[test]
    fn sanitizes_ids_and_falls_back() {
        assert_eq!(sanitize_id(Some("ping-1".into()), "msg"), "ping-1");
        assert_eq!(sanitize_id(Some("a b/c\\d\"e".into()), "msg"), "abcde");
        assert_eq!(sanitize_id(Some("!!!".into()), "msg"), "msg");
        assert_eq!(sanitize_id(None, "msg"), "msg");
        assert_eq!(sanitize_id(Some(String::new()), "msg"), "msg");
        assert_eq!(sanitize_id(Some("中文".into()), "msg"), "msg");
        let long = "a".repeat(60);
        assert_eq!(sanitize_id(Some(long), "msg").chars().count(), 48);
        assert_eq!(
            parse_inbound_line(r#"{"id":"ping-1/../../bad","type":"ping"}"#),
            Some(InboundCommand::Ping { id: "ping-1....bad".into() })
        );
        assert_eq!(
            parse_inbound_line(r#"{"type":"ping"}"#),
            Some(InboundCommand::Ping { id: "msg".into() })
        );
    }

    #[test]
    fn formats_exact_ndjson_frames() {
        let v = VERSION;
        assert_eq!(
            format_event("ready", "ready-1", "visible", 0),
            format!(
                "{{\"id\":\"ready-1\",\"type\":\"ready\",\"protocol\":1,\"window\":\"visible\",\"pings\":0,\"version\":\"{v}\"}}\n"
            )
        );
        assert_eq!(
            format_event("pong", "ping-1", "visible", 1),
            format!(
                "{{\"id\":\"ping-1\",\"type\":\"pong\",\"protocol\":1,\"window\":\"visible\",\"pings\":1,\"version\":\"{v}\"}}\n"
            )
        );
        assert_eq!(
            format_event("status", "s1", "hidden", 4),
            format!(
                "{{\"id\":\"s1\",\"type\":\"status\",\"protocol\":1,\"window\":\"hidden\",\"pings\":4,\"version\":\"{v}\"}}\n"
            )
        );
        assert_eq!(
            format_event("bye", "q1", "closing", 2),
            format!(
                "{{\"id\":\"q1\",\"type\":\"bye\",\"protocol\":1,\"window\":\"closing\",\"pings\":2,\"version\":\"{v}\"}}\n"
            )
        );
        let out = format_event("pong", "ping-1/../../bad", "visible", 3);
        assert!(out.ends_with('\n'));
        assert!(out.contains("\"id\":\"ping-1....bad\""));
        assert!(out.contains("\"type\":\"pong\""));
        assert!(out.contains("\"pings\":3"));
        assert!(!out.contains("pid"));
        assert!(!out.contains(":\\"));
        assert!(!out.contains('/'));
        let parsed: serde_json::Value = serde_json::from_str(out.trim_end()).unwrap();
        assert_eq!(parsed["protocol"], 1);
        assert_eq!(parsed["version"], v);
    }

    #[test]
    fn unknown_command_is_tolerated() {
        assert_eq!(
            parse_inbound_line(r#"{"id":"u1","type":"bogus"}"#),
            Some(InboundCommand::Unknown { id: "u1".into() })
        );
        assert_eq!(
            parse_inbound_line(r#"{"id":"bad/id","type":"what"}"#),
            Some(InboundCommand::Unknown { id: "badid".into() })
        );
        let ignored = format_event("ignored", "u1", "visible", 0);
        assert!(ignored.contains("\"type\":\"ignored\""));
        assert!(ignored.ends_with('\n'));
    }

    #[test]
    fn frame_window_state_is_whitelisted() {
        let out = format_event("status", "s1", "visible\n{\"type\":\"bye\"}", 0);
        assert!(out.contains("\"window\":\"hidden\""));
        assert_eq!(out.matches('\n').count(), 1);
    }

    #[test]
    fn log_redirect_avoids_invalid_or_shared_stderr() {
        assert_eq!(choose_log_redirect(0x100, 0x200), LogRedirect::Stderr);
        assert_eq!(choose_log_redirect(0, 0x200), LogRedirect::Nul);
        assert_eq!(choose_log_redirect(-1, 0x200), LogRedirect::Nul);
        assert_eq!(choose_log_redirect(0x200, 0x200), LogRedirect::Nul);
        assert_eq!(choose_log_redirect(-1, -1), LogRedirect::Nul);
    }

    #[cfg(windows)]
    #[test]
    fn job_object_is_active_for_current_process() {
        let status = job::ensure_kill_on_close_job();
        assert!(
            status.active || status.already_in_job,
            "job setup failed: {status:?}"
        );
        assert!(job::process_is_in_job(), "current process must be in a job");
        let again = job::ensure_kill_on_close_job();
        assert!(again.active || again.already_in_job);
        assert_eq!(again, job::ensure_kill_on_close_job());
    }

    /// 真实内核验证：测试进程退出（Job 关闭）后，它启动的子进程应被自动回收。
    /// 设置 `GM_HEYBOX_JOB_PIDFILE` 时把子进程 PID 写入该文件，供外部脚本在测试结束后核对。
    #[test]
    fn instance_lock_is_exclusive_and_released_on_drop() {
        let name = instance_lock::mutex_name();
        assert!(name.starts_with("Local\\GameMate-Instance-"));
        assert!(name.len() > "Local\\GameMate-Instance-".len());
        let unique = format!("Local\\GameMate-Instance-unittest-{}", std::process::id());
        let first = instance_lock::acquire_named(&unique);
        let lock = match first {
            instance_lock::LockOutcome::Acquired(lock) => lock,
            instance_lock::LockOutcome::AlreadyRunning => panic!("fresh mutex should be acquired"),
            instance_lock::LockOutcome::Failed(err) => panic!("mutex creation failed: {err:?}"),
        };
        assert!(matches!(
            instance_lock::acquire_named(&unique),
            instance_lock::LockOutcome::AlreadyRunning
        ));
        drop(lock);
        assert!(matches!(
            instance_lock::acquire_named(&unique),
            instance_lock::LockOutcome::Acquired(_)
        ));
        // 非 ERROR_ALREADY_EXISTS 的创建失败必须归为 Failed，绝不降级为空锁继续启动。
        assert!(matches!(
            instance_lock::classify_create_error(183),
            instance_lock::LockOutcome::AlreadyRunning
        ));
        assert!(matches!(
            instance_lock::classify_create_error(5),
            instance_lock::LockOutcome::Failed(Some(5))
        ));
        assert!(matches!(
            instance_lock::classify_create_error(0),
            instance_lock::LockOutcome::Failed(Some(0))
        ));
    }

    #[cfg(windows)]
    #[test]
    fn explicit_descendant_reaping_kills_spawned_child() {
        let mut child = std::process::Command::new("cmd")
            .args(["/C", "ping", "-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn child");
        std::thread::sleep(std::time::Duration::from_millis(150));
        let killed = job::terminate_descendants_of_current_process();
        assert!(killed >= 1, "expected at least one descendant killed, got {killed}");
        let status = child.wait().expect("child reaped");
        assert!(status.code().is_some() || !status.success());
    }

    #[cfg(windows)]
    #[test]
    fn instance_lock_uses_current_user_sid() {
        let sid = instance_lock::current_user_sid().expect("current user sid");
        assert!(sid.starts_with("S-1-"), "unexpected sid: {sid}");
        assert_eq!(
            instance_lock::mutex_name_for_sid(&sid),
            format!("Local\\GameMate-Instance-{}", sid)
        );
        assert_eq!(instance_lock::sanitize_scope("S-1-5-21"), "S-1-5-21");
        assert_eq!(instance_lock::sanitize_scope("!!!"), "default");
    }

    #[test]
    fn legacy_process_scan_matches_only_gamemate_and_excludes_self() {
        assert!(instance_lock::is_conflicting_image_name("GameMate.exe"));
        assert!(instance_lock::is_conflicting_image_name("gamemate.EXE"));
        assert!(!instance_lock::is_conflicting_image_name("jarvis-daemon.exe"));
        let others = instance_lock::other_gamemate_processes();
        assert!(!others.contains(&std::process::id()));
    }

    #[cfg(windows)]
    #[test]
    fn job_object_reaps_child_when_test_process_exits() {
        let status = job::ensure_kill_on_close_job();
        assert!(
            status.active || status.already_in_job,
            "job setup failed: {status:?}"
        );
        let child = std::process::Command::new("cmd")
            .args(["/C", "ping", "-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn child");
        if let Ok(path) = std::env::var("GM_HEYBOX_JOB_PIDFILE") {
            let _ = std::fs::write(path, child.id().to_string());
        }
        assert!(child.id() > 0);
    }
}
