use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::asr::configure_low_priority_hidden;
use super::local_asr;
use super::mic::MIC_SAMPLE_RATE;
use crate::protocol::LocalAsrState;

const RECOGNITION_TIMEOUT: Duration = Duration::from_secs(2);
const LONG_RECOGNITION_TIMEOUT: Duration = Duration::from_secs(5);
const SHORT_WAV_MAX_BYTES: usize = 44 + 16 * MIC_SAMPLE_RATE as usize * 2;

struct Utterance {
    wav: Box<[u8]>,
    result: SyncSender<String>,
}

#[derive(Default)]
struct WorkerProcess {
    stopped: AtomicBool,
    ready: AtomicBool,
    child: Mutex<Option<Child>>,
}

impl WorkerProcess {
    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(mut child) = self.child.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

pub(super) struct SenseVoiceWorker {
    process: Arc<WorkerProcess>,
    requests: Mutex<Option<SyncSender<Utterance>>>,
}

impl SenseVoiceWorker {
    pub(super) fn prewarm() -> Self {
        Self::start(|| {
            let (model, tokens) = local_asr::sensevoice_assets()?;
            Self::command(model, tokens)
        })
    }

    /// 优先随包 worker（安装/便携版），其次遗留 Python 解释器；两者都没有就返回 None
    /// （由 `start` 落成 WorkerMissing，走云端兜底，不静默）。
    fn command(model: PathBuf, tokens: PathBuf) -> Option<Command> {
        if let Some(worker) = local_asr::worker_path() {
            let mut command = Command::new(worker);
            command.env("PYTHONIOENCODING", "utf-8");
            command.arg(model).arg(tokens);
            return Some(command);
        }
        // 遗留路径：老用户与开发机保留，解释器由 local_asr 统一探测（python / py）。
        let prog = local_asr::interpreter()?;
        let mut command = Command::new(prog);
        command.env("PYTHONIOENCODING", "utf-8");
        command.args(["-u", "-c", include_str!("sensevoice.py")]);
        command.arg(model).arg(tokens);
        Some(command)
    }

    pub(super) fn start(command: impl FnOnce() -> Option<Command> + Send + 'static) -> Self {
        let (requests, pending) = mpsc::sync_channel(1);
        let process = Arc::new(WorkerProcess::default());
        let worker_process = Arc::clone(&process);
        let _ = std::thread::Builder::new()
            .name("sensevoice".into())
            .spawn(move || {
                match command() {
                    Some(command) => run_worker(command, &worker_process, pending),
                    // 组件缺失：让 local_asr 给出原因（ModelMissing / WorkerMissing），不静默。
                    None => {
                        local_asr::probe();
                    }
                }
                worker_process.stop();
            });
        Self {
            process,
            requests: Mutex::new(Some(requests)),
        }
    }

    pub(super) fn stop(&self) {
        self.process.stop();
        self.requests.lock().unwrap().take();
    }

    pub(super) fn transcribe(&self, wav: &[u8]) -> Option<String> {
        if !self.process.ready.load(Ordering::Acquire)
            || self.process.stopped.load(Ordering::Acquire)
        {
            return None;
        }
        let (result, response) = mpsc::sync_channel(1);
        self.requests
            .lock()
            .unwrap()
            .as_ref()?
            .try_send(Utterance {
                wav: Box::from(wav),
                result,
            })
            .ok()?;
        let timeout = if wav.len() > SHORT_WAV_MAX_BYTES {
            LONG_RECOGNITION_TIMEOUT
        } else {
            RECOGNITION_TIMEOUT
        };
        match response.recv_timeout(timeout) {
            Ok(text) => Some(text),
            Err(_) => {
                self.stop();
                None
            }
        }
    }

    #[cfg(test)]
    pub(super) fn wait_for_ready(&self) {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        while !self.process.ready.load(Ordering::Acquire) {
            assert!(
                !self.process.stopped.load(Ordering::Acquire),
                "SenseVoice failed to start"
            );
            assert!(
                std::time::Instant::now() < deadline,
                "SenseVoice startup timed out"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// 非测试用：等 READY，超时或进程退出返回 false（供下载/导入后的自检）。
    pub(super) fn wait_ready(&self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        while std::time::Instant::now() < deadline {
            if self.process.ready.load(Ordering::Acquire) {
                return true;
            }
            if self.process.stopped.load(Ordering::Acquire) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    pub(super) fn has_stopped(&self) -> bool {
        self.process.stopped.load(Ordering::Acquire)
    }

    #[cfg(test)]
    pub(super) fn with_child<T>(&self, inspect: impl FnOnce(&Child) -> T) -> Option<T> {
        self.process.child.lock().unwrap().as_ref().map(inspect)
    }
}

impl Drop for SenseVoiceWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_worker(mut command: Command, process: &WorkerProcess, pending: Receiver<Utterance>) {
    configure_low_priority_hidden(&mut command);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    local_asr::set_state(LocalAsrState::Spawning, "正在加载本地语音模型…");
    let (mut input, stdout) = {
        let mut child_slot = process.child.lock().unwrap();
        if process.stopped.load(Ordering::Acquire) {
            local_asr::set_state(LocalAsrState::Disabled, "本地识别已停止");
            return;
        }
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(err) => {
                local_asr::set_state(
                    LocalAsrState::StartFailed {
                        reason: err.to_string(),
                    },
                    format!("本地语音组件启动失败：{err}"),
                );
                return;
            }
        };
        let pipes = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        *child_slot = Some(child);
        pipes
    };

    let mut output = BufReader::new(stdout);
    let mut line = String::new();
    if output.read_line(&mut line).is_err() {
        local_asr::set_state(
            LocalAsrState::StartFailed {
                reason: "no_response".to_string(),
            },
            "本地语音组件启动后没有响应，请重新安装或点击修复",
        );
        return;
    }
    if line.trim() != "READY" {
        local_asr::set_state(
            LocalAsrState::StartFailed {
                reason: line.trim().to_string(),
            },
            format!("本地语音组件自检未通过：{}", line.trim()),
        );
        return;
    }
    process.ready.store(true, Ordering::Release);
    local_asr::set_state(LocalAsrState::Ready, "本地识别就绪 · 断网也能用");

    for utterance in pending {
        if process.stopped.load(Ordering::Acquire) {
            break;
        }
        if writeln!(input, "{}", utterance.wav.len())
            .and_then(|()| input.write_all(&utterance.wav))
            .is_err()
        {
            local_asr::set_state(LocalAsrState::Crashed, "本地语音组件已退出，重启语音伴随可恢复");
            break;
        }
        line.clear();
        if !matches!(output.read_line(&mut line), Ok(n) if n > 0) {
            local_asr::set_state(LocalAsrState::Crashed, "本地语音组件已退出，重启语音伴随可恢复");
            break;
        }
        let Ok(text) = serde_json::from_str::<String>(&line) else {
            local_asr::set_state(
                LocalAsrState::StartFailed {
                    reason: "bad_protocol".to_string(),
                },
                "本地语音组件返回了无法解析的结果，请重新安装或点击修复",
            );
            break;
        };
        let _ = utterance.result.send(text);
    }
}
