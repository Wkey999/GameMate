use super::*;
use std::{
    io::Read,
    process::{Command, Stdio},
    sync::Mutex,
    time::Instant,
};

pub struct NativeExecutor;
impl ToolExecutor for NativeExecutor {
    fn execute(
        &self,
        invocation: Invocation,
        cancelled: Arc<AtomicBool>,
        timeout: Duration,
    ) -> ExecutionFuture {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || run(invocation, cancelled, timeout))
                .await
                .unwrap_or(ExecutionResult {
                    state: TaskState::Failed,
                    output: Vec::new(),
                })
        })
    }
}

fn drain(mut reader: impl Read, output: Arc<Mutex<Vec<u8>>>) {
    let mut buf = [0u8; 4096];
    loop {
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let mut out = output.lock().unwrap();
                let keep = n.min(OUTPUT_LIMIT.saturating_sub(out.len()));
                out.extend_from_slice(&buf[..keep]);
            }
        }
    }
}

// PowerShell -File does NOT consume `--`: it reaches $args literally. A fixed adapter
// removes precisely that one boundary before array-splatting into the trusted PATH shim.
// No executable/task/model text is ever interpolated into PowerShell source.
const SCRIPT_ADAPTER: &str = r#"
if ($args.Count -lt 2 -or $args[0] -cne '--') { exit 64 }
# Windows PowerShell 5.1 otherwise uses legacy console / native pipeline encodings.
$utf8 = New-Object System.Text.UTF8Encoding $false
[Console]::InputEncoding = $utf8
[Console]::OutputEncoding = $utf8
$OutputEncoding = $utf8
$entry = $args[1]
$forward = @()
if ($args.Count -gt 2) { $forward = @($args[2..($args.Count - 1)]) }
$global:LASTEXITCODE = 0
try {
    & $entry @forward
    if (-not $?) { exit 1 }
    exit $LASTEXITCODE
} catch { [Console]::Error.WriteLine('agent_script_failed'); exit 1 }
"#;
struct ScriptAdapter(std::path::PathBuf);
impl Drop for ScriptAdapter {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_dir(self.0.parent().unwrap());
    }
}
fn prepare_script(invocation: &mut Invocation) -> std::io::Result<Option<ScriptAdapter>> {
    if invocation.args.len() < 5
        || invocation.args[0..3] != ["-NoProfile", "-NonInteractive", "-File"]
        || invocation.args[4] != "--"
    {
        return Ok(None);
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "gamemate-agent-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir(&dir)?;
    let adapter = ScriptAdapter(dir.join("argv-adapter.ps1"));
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&adapter.0)?;
    // 5.1 treats BOM-less files as ANSI. Keep the fixed adapter UTF-8 in both hosts.
    file.write_all(b"\xef\xbb\xbf")?;
    file.write_all(SCRIPT_ADAPTER.as_bytes())?;
    let entry = std::mem::replace(
        &mut invocation.args[3],
        adapter.0.to_string_lossy().into_owned(),
    );
    invocation.args.insert(5, entry);
    Ok(Some(adapter))
}

fn run(
    mut invocation: Invocation,
    cancelled: Arc<AtomicBool>,
    timeout: Duration,
) -> ExecutionResult {
    let failed = || ExecutionResult {
        state: TaskState::Failed,
        output: Vec::new(),
    };
    if cancelled.load(Ordering::Acquire) {
        return ExecutionResult {
            state: TaskState::Cancelled,
            output: Vec::new(),
        };
    }
    let _adapter = match prepare_script(&mut invocation) {
        Ok(adapter) => adapter,
        Err(_) => return failed(),
    };
    let mut command = Command::new(&invocation.executable);
    command.args(&invocation.args);
    run_command(command, &cancelled, timeout)
}

pub(super) fn run_command(
    mut command: Command,
    cancelled: &AtomicBool,
    timeout: Duration,
) -> ExecutionResult {
    if cancelled.load(Ordering::Acquire) {
        return ExecutionResult { state: TaskState::Cancelled, output: Vec::new() };
    }
    let failed = || ExecutionResult { state: TaskState::Failed, output: Vec::new() };
    let started = Instant::now();
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Spawn suspended: no descendant can escape before assignment to the kill-on-close job.
        command.creation_flags(0x08000000 | 0x00000004);
    }
    let Ok(mut child) = command.spawn() else {
        return failed();
    };
    #[cfg(windows)]
    let job = match job::Job::attach_and_resume(&child) {
        Ok(job) => job,
        Err(()) => {
            let _ = child.kill();
            let _ = child.wait();
            return failed();
        }
    };
    let output = Arc::new(Mutex::new(Vec::new()));
    let out = output.clone();
    let stdout = child.stdout.take().unwrap();
    let stdout_reader = std::thread::spawn(move || drain(stdout, out));
    let out = output.clone();
    let stderr = child.stderr.take().unwrap();
    let stderr_reader = std::thread::spawn(move || drain(stderr, out));
    let state = loop {
        if cancelled.load(Ordering::Acquire) {
            break TaskState::Cancelled;
        }
        if started.elapsed() >= timeout {
            break TaskState::Expired;
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                break if status.success() {
                    TaskState::Succeeded
                } else {
                    TaskState::Failed
                };
            }
            Err(_) => break TaskState::Failed,
            _ => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    #[cfg(windows)]
    drop(job); // Kill descendants even when the parent exited normally.
    let _ = child.kill();
    let _ = child.wait();
    let _ = stdout_reader.join();
    let _ = stderr_reader.join();
    let bytes = std::mem::take(&mut *output.lock().unwrap());
    ExecutionResult {
        state,
        output: bounded_utf8(&bytes).into_bytes(),
    }
}

#[cfg(windows)]
mod job {
    use std::{
        mem::{size_of, zeroed},
        os::windows::io::AsRawHandle,
        process::Child,
    };
    use windows_sys::Win32::{
        Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First,
                Thread32Next,
            },
            JobObjects::{
                AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
                SetInformationJobObject,
            },
            Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME},
        },
    };
    pub struct Job(HANDLE);
    impl Drop for Job {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    impl Job {
        pub fn attach_and_resume(child: &Child) -> Result<Self, ()> {
            unsafe {
                let handle = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if handle.is_null() {
                    return Err(());
                }
                let job = Self(handle);
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                if SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as _,
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                ) == 0
                    || AssignProcessToJobObject(handle, child.as_raw_handle() as _) == 0
                {
                    return Err(());
                }
                let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
                if snapshot == INVALID_HANDLE_VALUE {
                    return Err(());
                }
                let mut entry: THREADENTRY32 = zeroed();
                entry.dwSize = size_of::<THREADENTRY32>() as u32;
                let mut next = Thread32First(snapshot, &mut entry);
                let mut resumed = false;
                while next != 0 {
                    if entry.th32OwnerProcessID == child.id() {
                        let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                        if !thread.is_null() {
                            resumed = ResumeThread(thread) != u32::MAX;
                            CloseHandle(thread);
                        }
                        break;
                    }
                    next = Thread32Next(snapshot, &mut entry);
                }
                CloseHandle(snapshot);
                if resumed { Ok(job) } else { Err(()) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn already_cancelled_never_spawns() {
        let result = NativeExecutor
            .execute(
                Invocation {
                    executable: "does-not-exist.exe".into(),
                    args: vec![],
                },
                Arc::new(AtomicBool::new(true)),
                TIMEOUT,
            )
            .await;
        assert_eq!(result.state, TaskState::Cancelled);
    }
}
