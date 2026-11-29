use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::asr::{configure_low_priority_hidden, sensevoice_assets};
use super::mic::MIC_SAMPLE_RATE;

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
            let (model, tokens) = sensevoice_assets()?;
            Some(Self::command(model, tokens))
        })
    }

    fn command(model: PathBuf, tokens: PathBuf) -> Command {
        // Launch the interpreter directly so stopping it releases the actual model process.
        let mut command = Command::new("python");
        command.args(["-u", "-c", include_str!("sensevoice.py")]);
        command.arg(model).arg(tokens);
        command
    }

    pub(super) fn start(command: impl FnOnce() -> Option<Command> + Send + 'static) -> Self {
        let (requests, pending) = mpsc::sync_channel(1);
        let process = Arc::new(WorkerProcess::default());
        let worker_process = Arc::clone(&process);
        let _ = std::thread::Builder::new()
            .name("sensevoice".into())
            .spawn(move || {
                if let Some(command) = command() {
                    run_worker(command, &worker_process, pending);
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
    let (mut input, stdout) = {
        let mut child_slot = process.child.lock().unwrap();
        if process.stopped.load(Ordering::Acquire) {
            return;
        }
        let Ok(mut child) = command.spawn() else {
            return;
        };
        let pipes = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        *child_slot = Some(child);
        pipes
    };

    let mut output = BufReader::new(stdout);
    let mut line = String::new();
    if output.read_line(&mut line).is_err() || line.trim() != "READY" {
        return;
    }
    process.ready.store(true, Ordering::Release);

    for utterance in pending {
        if process.stopped.load(Ordering::Acquire) {
            break;
        }
        if writeln!(input, "{}", utterance.wav.len())
            .and_then(|()| input.write_all(&utterance.wav))
            .is_err()
        {
            break;
        }
        line.clear();
        if !matches!(output.read_line(&mut line), Ok(n) if n > 0) {
            break;
        }
        let Ok(text) = serde_json::from_str::<String>(&line) else {
            break;
        };
        let _ = utterance.result.send(text);
    }
}
