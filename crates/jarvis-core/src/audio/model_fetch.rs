//! 首启语音模型下载器（模型外置方案）。
//!
//! 设计要点（对应实施规格 P0-4）：
//! - 三源轮询：镜像优先、官方兜底，每轮最多 2 次；
//! - `.part` 原子落盘：写临时文件 → sha256 校验 → rename 成正式文件名；
//! - 断点续传：字节数从 `.part` 的 `metadata().len()` 取，服务端回 206 才追加；
//! - 可暂停：进度回调返回 false 立即停写，`.part` 保留；
//! - 完成后立刻用 worker 自检（收到 READY），把状态推到 `Ready`；
//! - 全部失败给「离线导入」出口：选 `model.int8.onnx` / 目录 / zip 三种都认。
//!
//! 绝不后台静默下载：只能由用户点按触发。

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::protocol::{LocalAsrState, LocalAsrStatus};

pub struct ModelFile {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

pub const MODEL_FILES: &[ModelFile] = &[
    ModelFile {
        name: "model.int8.onnx",
        size: 239_233_841,
        sha256: "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51",
    },
    ModelFile {
        name: "tokens.txt",
        size: 315_894,
        sha256: "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc",
    },
];

/// 优先级：国内镜像 → 官方（直连多半不通，仅作兜底）。
pub const MODEL_SOURCES: &[&str] = &[
    "https://hf-mirror.com/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main",
    "https://huggingface.co/csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17/resolve/main",
];

const MAX_SOURCE_ROUNDS: usize = 2;

#[derive(Debug, Clone, serde::Serialize)]
pub struct DownloadProgress {
    pub file: String,
    pub source: String,
    /// 当前文件已收字节（含续传前已有的部分）。
    pub received: u64,
    pub total: u64,
    /// 两个文件加权后的总进度。
    pub overall_received: u64,
    pub overall_total: u64,
    pub bytes_per_sec: u64,
    pub eta_secs: u64,
}

#[derive(Default)]
struct Control {
    running: bool,
    paused: AtomicBool,
}

fn control() -> &'static Mutex<Control> {
    static CONTROL: OnceLock<Mutex<Control>> = OnceLock::new();
    CONTROL.get_or_init(|| Mutex::new(Control::default()))
}

pub fn is_running() -> bool {
    control().lock().map(|c| c.running).unwrap_or(false)
}

/// 暂停当前下载（保留 `.part`）。
pub fn pause() {
    if let Ok(c) = control().lock() {
        c.paused.store(true, Ordering::SeqCst);
    }
}

pub fn is_paused() -> bool {
    control()
        .lock()
        .map(|c| c.paused.load(Ordering::SeqCst))
        .unwrap_or(false)
}

fn overall_total() -> u64 {
    MODEL_FILES.iter().map(|f| f.size).sum()
}

/// 模型落位目录（`%LOCALAPPDATA%\GameJarvis\models\sensevoice`，与查表路径一致）。
///
/// `GAMEMATE_MODEL_DIR` 仅用于自动化测试与便携版调试，正常安装永远走 LocalAppData。
pub fn model_dir() -> Result<PathBuf, String> {
    if let Some(custom) = std::env::var_os("GAMEMATE_MODEL_DIR") {
        if !custom.is_empty() {
            let dir = PathBuf::from(custom);
            std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建模型目录：{e}"))?;
            return Ok(dir);
        }
    }
    let base = dirs::data_local_dir().ok_or_else(|| "无法定位 LocalAppData 目录".to_string())?;
    let dir = base.join("GameJarvis").join("models").join("sensevoice");
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建模型目录：{e}"))?;
    Ok(dir)
}

fn set_status(state: LocalAsrState, detail: impl Into<String>) {
    let dir = model_dir().ok();
    crate::audio::local_asr::set_status(LocalAsrStatus {
        state,
        detail: detail.into(),
        worker_path: crate::audio::local_asr::worker_path()
            .map(|p| p.to_string_lossy().to_string()),
        model_path: dir
            .map(|d| d.join("model.int8.onnx"))
            .filter(|p| p.is_file())
            .map(|p| p.to_string_lossy().to_string()),
    });
}

fn sha256_of(path: &Path) -> Result<String, String> {
    let mut file = std::fs::File::open(path).map_err(|e| format!("无法读取文件：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let read = file.read(&mut buf).map_err(|e| format!("读取文件失败：{e}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn file_matches(path: &Path, meta: &ModelFile) -> bool {
    if !path.is_file() {
        return false;
    }
    let Ok(stat) = std::fs::metadata(path) else {
        return false;
    };
    if stat.len() != meta.size {
        return false;
    }
    sha256_of(path).map(|hash| hash == meta.sha256).unwrap_or(false)
}

/// 目录里两个文件是否都已就位并通过校验。
pub fn verify_model_dir(dir: &Path) -> bool {
    MODEL_FILES
        .iter()
        .all(|meta| file_matches(&dir.join(meta.name), meta))
}

/// 启动下载：立即返回，实际传输在后台线程里，进度通过 `on_event` 回调上报。
/// 已有下载在跑时返回 `Err`。
pub fn start(
    on_event: impl Fn(DownloadProgress) + Send + 'static,
    on_done: impl FnOnce(Result<String, String>) + Send + 'static,
) -> Result<(), String> {
    {
        let mut c = control().lock().map_err(|_| "下载状态异常".to_string())?;
        if c.running {
            return Err("已经在下载中".to_string());
        }
        c.running = true;
        c.paused.store(false, Ordering::SeqCst);
    }

    std::thread::Builder::new()
        .name("model-fetch".into())
        .spawn(move || {
            let result = run_download(&on_event);
            if let Ok(mut c) = control().lock() {
                c.running = false;
                c.paused.store(false, Ordering::SeqCst);
            }
            match &result {
                Ok(_) => {
                    set_status(LocalAsrState::Ready, "本地识别就绪 · 断网也能用");
                }
                Err(err) => {
                    let paused = is_paused();
                    if !paused {
                        let state = if err.contains("校验") {
                            LocalAsrState::ModelCorrupted
                        } else {
                            LocalAsrState::ModelMissing
                        };
                        set_status(state, err.clone());
                    }
                }
            }
            on_done(result);
        })
        .map_err(|e| format!("无法启动下载线程：{e}"))?;
    Ok(())
}

fn run_download(on_event: &impl Fn(DownloadProgress)) -> Result<String, String> {
    let dir = model_dir()?;
    let total_all = overall_total();
    let mut last_error = String::from("模型下载失败");

    for _round in 0..MAX_SOURCE_ROUNDS {
        for source in MODEL_SOURCES {
            let mut downloaded_ok = 0u64;
            for meta in MODEL_FILES {
                let final_path = dir.join(meta.name);
                if file_matches(&final_path, meta) {
                    downloaded_ok += meta.size;
                    continue;
                }
                let part = dir.join(format!("{}.part", meta.name));
                let resume_from = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                if resume_from == meta.size {
                    // 上次下完但没来得及校验/改名。
                    set_status(LocalAsrState::ModelVerifying, "正在校验语音模型…");
                    if sha256_of(&part).is_ok_and(|hash| hash == meta.sha256) {
                        std::fs::rename(&part, &final_path)
                            .map_err(|e| format!("无法落位模型文件：{e}"))?;
                        downloaded_ok += meta.size;
                        continue;
                    }
                    let _ = std::fs::remove_file(&part);
                }

                set_status(
                    LocalAsrState::ModelDownloading {
                        received: downloaded_ok,
                        total: total_all,
                    },
                    format!("正在下载 {}（{} / 2）…", meta.name, if meta.name == "model.int8.onnx" { 1 } else { 2 }),
                );

                let url = format!("{source}/{}", meta.name);
                let started = Instant::now();
                let mut last_emit = Instant::now() - Duration::from_secs(1);
                let mut last_received = 0u64;
                let outcome = crate::brain::http::winhttp_get_to_file(
                    &url,
                    &part,
                    resume_from,
                    |received, total| {
                        if is_paused() {
                            return false;
                        }
                        let overall_received = downloaded_ok + received;
                        if last_emit.elapsed() >= Duration::from_millis(200) {
                            let window = last_emit.elapsed().as_secs_f64().max(0.001);
                            let speed =
                                ((received.saturating_sub(last_received)) as f64 / window) as u64;
                            let elapsed = started.elapsed().as_secs_f64().max(0.001);
                            let avg_speed =
                                (received.saturating_sub(resume_from) as f64 / elapsed) as u64;
                            let effective = if speed > 0 { speed } else { avg_speed };
                            let remaining = total.saturating_sub(received);
                            on_event(DownloadProgress {
                                file: meta.name.to_string(),
                                source: (*source).to_string(),
                                received,
                                total,
                                overall_received,
                                overall_total: total_all.max(overall_received),
                                bytes_per_sec: effective,
                                eta_secs: if effective > 0 { remaining / effective } else { 0 },
                            });
                            last_emit = Instant::now();
                            last_received = received;
                        }
                        true
                    },
                );

                match outcome {
                    Ok(done) => {
                        let stopped = is_paused();
                        let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                        if stopped {
                            set_status(
                                LocalAsrState::ModelMissing,
                                "模型下载已暂停，点「继续下载」可从断点续传",
                            );
                            return Err("已暂停".to_string());
                        }
                        if have < meta.size && done.total > 0 && have < done.total {
                            last_error = format!("{} 下载中断（{have} / {} 字节）", meta.name, meta.size);
                            continue;
                        }
                        set_status(LocalAsrState::ModelVerifying, "正在校验语音模型…");
                        let hash = sha256_of(&part)?;
                        if hash != meta.sha256 {
                            let _ = std::fs::remove_file(&part);
                            last_error =
                                format!("{} 校验不通过，已删除临时文件并尝试换源", meta.name);
                            continue;
                        }
                        std::fs::rename(&part, &final_path)
                            .map_err(|e| format!("无法落位模型文件：{e}"))?;
                        downloaded_ok += meta.size;
                    }
                    Err(err) => {
                        last_error = format!("{}：{err}", meta.name);
                        continue;
                    }
                }
            }

            if verify_model_dir(&dir) {
                // 下载完成立即自检：拉起 worker 等 READY，成功才算就绪。
                set_status(LocalAsrState::Spawning, "正在加载本地语音模型…");
                let ready = crate::audio::validate_local_asr();
                if ready {
                    return Ok("本地识别就绪 · 断网也能用".to_string());
                }
                return Ok("模型已就位，本地识别组件下次启动时生效".to_string());
            }
        }
    }
    Err(format!("全部下载源都不可用：{last_error}。可以用「离线导入」直接选模型文件。"))
}

/// 离线导入：接受目录、`model.int8.onnx` 文件、或含这两个文件的 zip。
pub fn import_from(src: &Path) -> Result<String, String> {
    let dir = model_dir()?;
    let (model_src, tokens_src) = if src.is_dir() {
        (src.join("model.int8.onnx"), src.join("tokens.txt"))
    } else if src.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("zip")) {
        extract_model_zip(src, &dir)?;
        (dir.join("model.int8.onnx"), dir.join("tokens.txt"))
    } else {
        let parent = src
            .parent()
            .ok_or_else(|| "无法识别所选文件的目录".to_string())?;
        (src.to_path_buf(), parent.join("tokens.txt"))
    };

    if !model_src.is_file() {
        return Err("没有找到 model.int8.onnx，请选择解压后的模型文件夹或 zip 包。".to_string());
    }
    if !tokens_src.is_file() {
        return Err("同一目录下缺少 tokens.txt，两个文件必须放在一起。".to_string());
    }

    set_status(LocalAsrState::ModelVerifying, "正在校验导入的语音模型…");
    for meta in MODEL_FILES {
        let candidate = if meta.name == "model.int8.onnx" {
            &model_src
        } else {
            &tokens_src
        };
        if !file_matches(candidate, meta) {
            set_status(
                LocalAsrState::ModelCorrupted,
                format!("{} 校验不通过，可能不是官方模型或文件不完整", meta.name),
            );
            return Err(format!(
                "{} 校验不通过：期望 {} 字节 / SHA-256 {}。请使用官方发布页提供的模型包。",
                meta.name, meta.size, meta.sha256
            ));
        }
    }

    for meta in MODEL_FILES {
        let candidate = if meta.name == "model.int8.onnx" {
            &model_src
        } else {
            &tokens_src
        };
        let target = dir.join(meta.name);
        if candidate != &target {
            std::fs::copy(candidate, &target).map_err(|e| format!("复制模型文件失败：{e}"))?;
        }
    }

    let ready = crate::audio::validate_local_asr();
    if ready {
        set_status(LocalAsrState::Ready, "本地识别就绪 · 断网也能用");
        Ok("导入成功，本地识别已就绪 · 断网也能用".to_string())
    } else {
        set_status(
            LocalAsrState::StartFailed { reason: "worker 未能就绪".to_string() },
            "模型已导入，但本地语音组件启动失败，请重新安装或点击修复",
        );
        Err("模型已导入，但本地语音组件启动失败（可能安装不完整）。".to_string())
    }
}

/// 极简 ZIP 解包：只取 `model.int8.onnx` 与 `tokens.txt`，支持 stored / deflate。
fn extract_model_zip(zip_path: &Path, out_dir: &Path) -> Result<(), String> {
    use flate2::read::DeflateDecoder;

    let raw = std::fs::read(zip_path).map_err(|e| format!("无法读取 zip：{e}"))?;
    let eocd = find_eocd(&raw).ok_or_else(|| "不是有效的 zip 文件".to_string())?;
    let entry_count = read_u16(&raw, eocd + 10)? as usize;
    let cd_offset = read_u32(&raw, eocd + 16)? as usize;
    let mut cursor = cd_offset;
    let mut wanted: Vec<(&'static str, bool)> =
        MODEL_FILES.iter().map(|m| (m.name, false)).collect();

    for _ in 0..entry_count {
        if read_u32(&raw, cursor)? != 0x0201_4b50 {
            break;
        }
        let method = read_u16(&raw, cursor + 10)?;
        let comp_size = read_u32(&raw, cursor + 20)? as usize;
        let name_len = read_u16(&raw, cursor + 28)? as usize;
        let extra_len = read_u16(&raw, cursor + 30)? as usize;
        let comment_len = read_u16(&raw, cursor + 32)? as usize;
        let local_offset = read_u32(&raw, cursor + 42)? as usize;
        let name_bytes = raw
            .get(cursor + 46..cursor + 46 + name_len)
            .ok_or_else(|| "zip 目录损坏".to_string())?;
        let name = String::from_utf8_lossy(name_bytes).replace('\\', "/");
        let file_name = name.rsplit('/').next().unwrap_or(&name).to_string();

        if let Some(slot) = wanted.iter_mut().find(|(want, done)| *want == file_name && !*done) {
            let data_start = local_offset + 30 + read_u16(&raw, local_offset + 26)? as usize
                + read_u16(&raw, local_offset + 28)? as usize;
            let body = raw
                .get(data_start..data_start + comp_size)
                .ok_or_else(|| "zip 数据区被截断".to_string())?;
            let mut out = Vec::new();
            match method {
                0 => out.extend_from_slice(body),
                8 => {
                    DeflateDecoder::new(body)
                        .read_to_end(&mut out)
                        .map_err(|e| format!("解压 {file_name} 失败：{e}"))?;
                }
                other => return Err(format!("不支持的压缩方式（{other}），请解压后选择文件夹")),
            }
            std::fs::write(out_dir.join(slot.0), &out)
                .map_err(|e| format!("写入 {file_name} 失败：{e}"))?;
            slot.1 = true;
        }
        cursor += 46 + name_len + extra_len + comment_len;
    }

    if wanted.iter().any(|(_, done)| !done) {
        return Err("zip 里没有同时包含 model.int8.onnx 与 tokens.txt".to_string());
    }
    Ok(())
}

fn find_eocd(raw: &[u8]) -> Option<usize> {
    if raw.len() < 22 {
        return None;
    }
    let start = raw.len().saturating_sub(66_000);
    (start..=raw.len() - 4)
        .rev()
        .find(|&i| raw[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
}

fn read_u16(raw: &[u8], at: usize) -> Result<u16, String> {
    raw.get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(|| "zip 结构越界".to_string())
}

fn read_u32(raw: &[u8], at: usize) -> Result<u32, String> {
    raw.get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "zip 结构越界".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_sizes_and_hashes_are_pinned() {
        assert_eq!(MODEL_FILES.len(), 2);
        assert_eq!(MODEL_FILES[0].name, "model.int8.onnx");
        assert_eq!(MODEL_FILES[0].size, 239_233_841);
        assert_eq!(
            MODEL_FILES[0].sha256,
            "c71f0ce00bec95b07744e116345e33d8cbbe08cef896382cf907bf4b51a2cd51"
        );
        assert_eq!(MODEL_FILES[1].size, 315_894);
        assert!(MODEL_SOURCES[0].contains("hf-mirror.com"));
    }

    #[test]
    fn overall_total_matches_documented_bytes() {
        assert_eq!(overall_total(), 239_233_841 + 315_894);
    }

    #[test]
    fn rejects_file_with_wrong_size_before_hashing() {
        let dir = std::env::temp_dir().join("gm-model-fetch-test");
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("model.int8.onnx");
        std::fs::write(&path, b"not a model").unwrap();
        assert!(!file_matches(&path, &MODEL_FILES[0]));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn missing_eocd_means_invalid_zip() {
        assert!(find_eocd(b"definitely not a zip").is_none());
    }

    /// 联网验证：真实从小镜像拉 tokens.txt（315 KB），并验证断点续传第二次请求走 206。
    /// 手动跑：cargo test -p jarvis-tauri -- --ignored download_tokens
    #[test]
    #[ignore = "network"]
    fn download_tokens_from_mirror_and_resume() {
        let tokens = &MODEL_FILES[1];
        let dir = std::env::temp_dir().join("gm-model-fetch-net");
        let _ = std::fs::create_dir_all(&dir);
        let part = dir.join("tokens.txt.part");
        let _ = std::fs::remove_file(&part);

        let url = format!("{}/{}", MODEL_SOURCES[0], tokens.name);
        let mut paused_once = false;
        let outcome = crate::brain::http::winhttp_get_to_file(&url, &part, 0, |received, total| {
            assert!(total >= tokens.size);
            if received > 100_000 && !paused_once {
                paused_once = true;
                return false;
            }
            true
        })
        .expect("first request failed");
        assert!(outcome.written > 0);
        let half = std::fs::metadata(&part).unwrap().len();
        assert!(half > 0 && half < tokens.size, "expected partial file, got {half}");

        let outcome2 = crate::brain::http::winhttp_get_to_file(&url, &part, half, |_, _| true)
            .expect("resume request failed");
        assert!(outcome2.resumed, "server should answer 206 for Range");
        let full = std::fs::metadata(&part).unwrap().len();
        assert_eq!(full, tokens.size);
        assert_eq!(sha256_of(&part).unwrap(), tokens.sha256);
        let _ = std::fs::remove_file(&part);
    }
}
