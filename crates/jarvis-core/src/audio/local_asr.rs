//! 本地识别（SenseVoice）组件的路径解析与可用性探测。
//!
//! 解析顺序（安装版 / 便携版 / 老用户 / 开发机四条路径共存，不复制任何模型文件）：
//! 1. `%LOCALAPPDATA%\GameJarvis\models\sensevoice`（老用户路径，保持不动）
//! 2. `<exe_dir>\resources\models\sensevoice`（NSIS 安装包随包模型）
//! 3. `<exe_dir>\models\sensevoice`（便携版）
//!
//! worker 同理：优先随包 `sensevoice-worker.exe`，其次遗留的 Python 解释器。
//! 每个失败分支都会落成 `LocalAsrStatus`，界面据此显示红/绿徽章，不允许静默降级。

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::protocol::{LocalAsrState, LocalAsrStatus};

const INTERPRETER_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const INTERPRETER_PROBE_CODE: &str = "import numpy, sherpa_onnx";

static STATUS: Mutex<Option<LocalAsrStatus>> = Mutex::new(None);
static INTERPRETER: OnceLock<Option<&'static str>> = OnceLock::new();

pub fn current_status() -> LocalAsrStatus {
    cached_status().unwrap_or_else(probe)
}

fn cached_status() -> Option<LocalAsrStatus> {
    STATUS.lock().ok().and_then(|slot| slot.clone())
}

pub fn set_status(status: LocalAsrStatus) {
    if let Ok(mut slot) = STATUS.lock() {
        *slot = Some(status);
    }
}

pub fn set_state(state: LocalAsrState, detail: impl Into<String>) {
    let mut status = current_status();
    status.state = state;
    status.detail = detail.into();
    set_status(status);
}

fn status_for(state: LocalAsrState, detail: impl Into<String>) -> LocalAsrStatus {
    LocalAsrStatus {
        state,
        detail: detail.into(),
        worker_path: worker_path().map(|p| p.to_string_lossy().to_string()),
        model_path: sensevoice_assets().map(|(model, _)| model.to_string_lossy().to_string()),
    }
}

/// 只做文件存在性 + 解释器探测，不启动进程。供引导页「重新检测」使用。
pub fn probe() -> LocalAsrStatus {
    // 下载进行中不要用静态探测覆盖实时进度。
    if super::model_fetch::is_running() && let Some(status) = cached_status() {
        return status;
    }
    if !cfg!(windows) {
        return LocalAsrStatus {
            state: LocalAsrState::Disabled,
            detail: "本地识别仅在 Windows 桌面版可用".to_string(),
            worker_path: None,
            model_path: None,
        };
    }
    let assets = sensevoice_assets();
    let worker = worker_path();
    let status = match (worker, assets) {
        (Some(_), Some(_)) => status_for(
            LocalAsrState::Ready,
            "本地识别组件就绪 · 断网也能用",
        ),
        (Some(_), None) => status_for(
            LocalAsrState::ModelMissing,
            "本地语音模型缺失，请重新安装 GameMate 或点击修复",
        ),
        (None, Some(_)) => match interpreter() {
            Some(prog) => status_for(
                LocalAsrState::Ready,
                format!("本地识别组件就绪（遗留 {prog} 解释器）"),
            ),
            None => status_for(
                LocalAsrState::InterpreterMissing,
                "本地语音组件缺失，请重新安装或点击修复",
            ),
        },
        (None, None) => {
            if interpreter().is_some() {
                status_for(
                    LocalAsrState::ModelMissing,
                    "本地语音模型缺失，请重新安装 GameMate 或点击修复",
                )
            } else {
                status_for(
                    LocalAsrState::WorkerMissing,
                    "本地语音组件缺失，请重新安装或点击修复",
                )
            }
        }
    };
    set_status(status.clone());
    status
}

/// 随包 / 便携版 worker 可执行文件。
pub fn worker_path() -> Option<PathBuf> {
    let exe_dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    worker_candidates(&exe_dir).into_iter().find(|p| p.is_file())
}

fn worker_candidates(exe_dir: &Path) -> Vec<PathBuf> {
    [
        "resources/sensevoice-worker/sensevoice-worker.exe",
        "sensevoice-worker/sensevoice-worker.exe",
        "_up_/resources/sensevoice-worker/sensevoice-worker.exe",
    ]
    .into_iter()
    .map(|rel| exe_dir.join(rel))
    .collect()
}

/// 模型目录候选：老用户路径优先，其次随包 / 便携版。
pub fn sensevoice_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(local) = dirs::data_local_dir() {
        dirs.push(local.join("GameJarvis/models/sensevoice"));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            dirs.push(parent.join("resources/models/sensevoice"));
            dirs.push(parent.join("models/sensevoice"));
        }
    }
    dirs
}

pub fn sensevoice_assets() -> Option<(PathBuf, PathBuf)> {
    for dir in sensevoice_dirs() {
        let Some(model) = find_model(&dir) else {
            continue;
        };
        let tokens = dir.join("tokens.txt");
        if tokens.is_file() {
            return Some((model, tokens));
        }
    }
    None
}

fn find_model(dir: &Path) -> Option<PathBuf> {
    if !dir.is_dir() {
        return None;
    }
    let int8 = dir.join("model.int8.onnx");
    if int8.is_file() {
        return Some(int8);
    }
    let fp32 = dir.join("model.onnx");
    fp32.is_file().then_some(fp32)
}

/// 遗留路径：探测 `python` / `py` 是否能导入 numpy + sherpa_onnx（结果缓存一次）。
pub fn interpreter() -> Option<&'static str> {
    *INTERPRETER.get_or_init(|| {
        ["python", "py"]
            .into_iter()
            .find(|prog| interpreter_has_deps(prog))
    })
}

fn interpreter_has_deps(prog: &str) -> bool {
    let mut cmd = Command::new(prog);
    cmd.args(["-c", INTERPRETER_PROBE_CODE])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let deadline = Instant::now() + INTERPRETER_PROBE_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_candidates_cover_installed_and_portable_layouts() {
        let dir = Path::new("C:/Program Files/GameMate");
        let found: Vec<String> = worker_candidates(dir)
            .iter()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .collect();
        assert!(found.iter().any(|p| p.ends_with("resources/sensevoice-worker/sensevoice-worker.exe")));
        assert!(found.iter().any(|p| p.ends_with("GameMate/sensevoice-worker/sensevoice-worker.exe")));
    }

    #[test]
    fn sensevoice_dirs_prefer_user_data_then_bundled() {
        let dirs = sensevoice_dirs();
        assert!(!dirs.is_empty());
        if let Some(local) = dirs::data_local_dir() {
            assert_eq!(dirs[0], local.join("GameJarvis/models/sensevoice"));
        }
    }
}
