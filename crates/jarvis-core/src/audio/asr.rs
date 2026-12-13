//! Tiered Speech-to-Text (ASR) engine with strict 0 MB VRAM invariant in local mode.
//!
//! Local modes prewarm SenseVoice on two low-priority CPU threads. The cloud-only mode
//! sends captured speech to the configured OpenAI-compatible endpoint directly.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
#[cfg(windows)]
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(windows)]
use super::sensevoice::SenseVoiceWorker;
use crate::brain::http::winhttp_post_audio_transcription;
use crate::protocol::AsrRuntimeMode;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;

#[derive(Debug, Clone)]
pub struct AsrRequest {
    pub wav_bytes: Vec<u8>,
    pub mode: AsrRuntimeMode,
    pub asr_base_url: String,
    pub asr_model: String,
    pub asr_api_key: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AsrOutcome {
    pub text: String,
    pub engine_label: String,
}

pub(crate) struct AsrSession {
    stopped: AtomicBool,
    backend: Mutex<SessionBackend>,
}

struct SessionBackend {
    mode: AsrRuntimeMode,
    #[cfg(windows)]
    sensevoice: Option<Arc<SenseVoiceWorker>>,
}

impl AsrSession {
    pub(crate) fn start(mode: AsrRuntimeMode) -> Self {
        let session = Self {
            stopped: AtomicBool::new(false),
            backend: Mutex::new(SessionBackend {
                mode: mode.clone(),
                #[cfg(windows)]
                sensevoice: None,
            }),
        };
        session.set_mode(&mode);
        session
    }

    pub(crate) fn set_mode(&self, mode: &AsrRuntimeMode) {
        let mut backend = self.backend.lock().unwrap();
        if self.is_stopped() {
            return;
        }
        backend.mode = mode.clone();
        #[cfg(windows)]
        if *mode == AsrRuntimeMode::CloudOnly {
            if let Some(worker) = backend.sensevoice.take() {
                worker.stop();
            }
        } else {
            backend.sensevoice.get_or_insert_with(|| Arc::new(SenseVoiceWorker::prewarm()));
        }
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        #[cfg(windows)]
        if let Some(worker) = self.backend.lock().unwrap().sensevoice.take() {
            worker.stop();
        }
    }

    pub(crate) fn transcribe(
        &self,
        mut req: AsrRequest,
        load_cloud_key: impl FnOnce() -> Option<String>,
    ) -> Result<AsrOutcome, String> {
        if req.wav_bytes.len() <= 44 || !self.accepts_mode(&req.mode) {
            return Ok(empty_outcome());
        }

        #[cfg(windows)]
        if let Some(raw) = self.local_worker_for(&req.mode)
            .and_then(|worker| worker.transcribe(&req.wav_bytes))
        {
            let text = clean_asr_transcript(&raw);
            if !text.is_empty() {
                return Ok(AsrOutcome {
                    text,
                    engine_label: "本地 SenseVoice(CPU)".to_string(),
                });
            }
        }

        if !self.accepts_mode(&req.mode) {
            return Ok(empty_outcome());
        }
        match req.mode {
            AsrRuntimeMode::CloudLightFallback | AsrRuntimeMode::CloudOnly => {
                req.asr_api_key = load_cloud_key();
                if !self.accepts_mode(&req.mode) {
                    return Ok(empty_outcome());
                }
                transcribe_cloud(req)
            }
            AsrRuntimeMode::LocalCpuLowPriority => transcribe_local_cpu(req, false),
        }
    }

    fn accepts_mode(&self, mode: &AsrRuntimeMode) -> bool {
        !self.is_stopped() && self.backend.lock().unwrap().mode == *mode
    }

    #[cfg(windows)]
    fn local_worker_for(&self, mode: &AsrRuntimeMode) -> Option<Arc<SenseVoiceWorker>> {
        let backend = self.backend.lock().unwrap();
        if backend.mode != *mode || *mode == AsrRuntimeMode::CloudOnly {
            return None;
        }
        backend.sensevoice.clone()
    }
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Resolve default ASR model ID from endpoint URL when user leaves model blank.
pub fn resolve_asr_model(base_url: &str, model: &str) -> String {
    let trimmed = model.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    let lower = base_url.trim().to_ascii_lowercase();
    if lower.contains("siliconflow") {
        "FunAudioLLM/SenseVoiceSmall".to_string()
    } else if lower.contains("groq") {
        "whisper-large-v3-turbo".to_string()
    } else {
        "whisper-1".to_string()
    }
}

/// Normalize frequent Chinese ASR homophone/near-homophone errors on Elden Ring
/// proper nouns without touching short or ambiguous everyday words.
fn normalize_game_asr_homophones(text: &str) -> String {
    const REPLACEMENTS: &[(&str, &str)] = &[
        ("洛得福杰", "洛德符节"),
        ("洛德福杰", "洛德符节"),
        ("洛得符节", "洛德符节"),
        ("罗德符节", "洛德符节"),
        ("罗得福杰", "洛德符节"),
        ("迪克达斯符节", "迪可达斯符节"),
        ("迪克达斯福杰", "迪可达斯符节"),
        ("圣树秘密福杰", "圣树秘密符节"),
        ("圣树秘密符结", "圣树秘密符节"),
        ("二尔登王座", "艾尔登宝座"),
        ("二尔登宝座", "艾尔登宝座"),
        ("二尔登法环", "艾尔登法环"),
        ("艾尔登发环", "艾尔登法环"),
        ("梅林娜", "梅琳娜"),
        ("梅琳那", "梅琳娜"),
        ("马莲妮亚", "玛莲妮亚"),
        ("玛莲妮雅", "玛莲妮亚"),
        ("马连尼亚", "玛莲妮亚"),
        ("玛连尼亚", "玛莲妮亚"),
        ("聂斐利", "涅斐丽"),
        ("名刀月引", "名刀月隐"),
        ("明刀月隐", "名刀月隐"),
        ("明刀月引", "名刀月隐"),
        ("老韩腿", "老寒腿"),
        ("老憨腿", "老寒腿"),
        ("寒霜塔地", "冻霜踏地"),
        ("寒霜踏地", "冻霜踏地"),
        ("冻霜塔地", "冻霜踏地"),
        ("大罗恩破碎", "大卢恩破碎"),
        ("幽影树庇户", "幽影树庇护"),
        ("幽影术庇护", "幽影树庇护"),
        ("灵灰庇户", "灵灰庇护"),
        ("玛利卡斯", "玛利喀斯"),
        ("马利喀斯", "玛利喀斯"),
        ("蒙格特", "蒙葛特"),
        ("仿生泪滴", "仿身泪滴"),
        ("猎犬步伐", "猎犬步法"),
        ("诗山血海", "尸山血海"),
        ("狮山血海", "尸山血海"),
        ("刺福", "赐福"),
        ("赐服", "赐福"),
        ("炉恩", "卢恩"),
        ("鲁恩", "卢恩"),
    ];
    let mut normalized = text.to_string();
    for (wrong, right) in REPLACEMENTS {
        if normalized.contains(wrong) {
            normalized = normalized.replace(wrong, right);
        }
    }
    // Short aliases can overlap with ordinary words. Match them in game context or as a standalone query.
    const GAME_CONTEXT: &[&str] = &[
        "法环",
        "老寒腿",
        "女武神",
        "战灰",
        "战技",
        "水鸟乱舞",
        "亵渎圣剑",
        "盖尔坑道",
        "居合",
    ];
    let game_context = GAME_CONTEXT.iter().any(|hint| normalized.contains(hint));
    for (wrong, right) in [("狗部", "狗步"), ("狗布", "狗步"), ("月饮", "月隐")] {
        let standalone = normalized.trim_matches(|c: char| {
            c.is_whitespace() || matches!(c, '。' | '？' | '！' | '?' | '!')
        }) == wrong;
        if (game_context || standalone) && normalized.contains(wrong) {
            normalized = normalized.replace(wrong, right);
        }
    }
    if game_context && normalized.contains("用狗不躲开") {
        normalized = normalized.replace("用狗不躲开", "用狗步躲开");
    }
    normalized
}

/// Strip SenseVoice inline metadata tags (e.g. `<|zh|>`, `<|NEUTRAL|>`, `<|Speech|>`, `<|woitn|>`).
pub fn clean_asr_transcript(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw.trim();
    while let Some(start) = rest.find("<|") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 2..].find("|>") {
            rest = &rest[start + 2 + end + 2..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    normalize_game_asr_homophones(&collapsed)
}

pub(super) fn configure_low_priority_hidden(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
}

fn app_local_data_dir() -> Result<PathBuf, String> {
    let base = dirs::data_local_dir().ok_or_else(|| "无法定位 LocalAppData 目录".to_string())?;
    Ok(base.join("GameJarvis"))
}

fn write_temp_wav(wav_bytes: &[u8]) -> Result<TempFileGuard, String> {
    let dir = app_local_data_dir()?.join("asr_cache");
    fs::create_dir_all(&dir).map_err(|e| format!("创建 ASR 临时目录失败: {e}"))?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let path = dir.join(format!("utt_{ts}.wav"));
    fs::write(&path, wav_bytes).map_err(|e| format!("写入 ASR 临时 WAV 失败: {e}"))?;
    Ok(TempFileGuard(path))
}

fn is_local_http_endpoint(base_url: &str) -> bool {
    let lower = base_url.trim().to_ascii_lowercase();
    lower.contains("127.0.0.1") || lower.contains("localhost")
}

fn empty_outcome() -> AsrOutcome {
    AsrOutcome {
        text: String::new(),
        engine_label: "empty-audio".to_string(),
    }
}

/// A readiness check must wait for a cold worker, and must never fall back to
/// a network service or a recognizer that writes a temporary recording.
pub(crate) fn check_local_speech(wav: &[u8], cancelled: &AtomicBool) -> Option<String> {
    #[cfg(windows)]
    {
        let worker = SenseVoiceWorker::prewarm();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while !cancelled.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            if worker.wait_ready(std::time::Duration::from_millis(100)) {
                if cancelled.load(Ordering::Acquire) { return None; }
                return worker.transcribe(wav).map(|s| clean_asr_transcript(&s));
            }
            if worker.has_stopped() { break; }
        }
    }
    #[cfg(not(windows))]
    let _ = (wav, cancelled);
    None
}

/// One-shot recognition for callers without a running voice companion session.
pub fn transcribe_wav(req: AsrRequest) -> Result<AsrOutcome, String> {
    if req.wav_bytes.len() <= 44 {
        return Ok(empty_outcome());
    }

    match req.mode {
        AsrRuntimeMode::CloudLightFallback | AsrRuntimeMode::CloudOnly => transcribe_cloud(req),
        AsrRuntimeMode::LocalCpuLowPriority => transcribe_local_cpu(req, true),
    }
}

fn transcribe_cloud(req: AsrRequest) -> Result<AsrOutcome, String> {
    let base = req.asr_base_url.trim();
    if base.is_empty() {
        return Err("尚未配置云端语音识别（ASR）接口地址，请到「模型与语音 → 语音识别」选择服务商。".to_string());
    }
    let token = req.asr_api_key.as_deref().map(str::trim).unwrap_or("");
    if token.is_empty() && !is_local_http_endpoint(base) {
        return Err("尚未配置云端语音识别（ASR）API Key，请到「模型与语音 → 语音识别」填入所选服务商的 Key。".to_string());
    }

    let model = resolve_asr_model(base, &req.asr_model);
    let raw = winhttp_post_audio_transcription(base, token, &model, &req.wav_bytes)?;
    let text = clean_asr_transcript(&raw);
    Ok(AsrOutcome {
        text,
        engine_label: format!("云端 ASR({model})"),
    })
}

fn transcribe_local_cpu(req: AsrRequest, try_cold_sensevoice: bool) -> Result<AsrOutcome, String> {
    let guard = write_temp_wav(&req.wav_bytes)?;
    let base_dir = app_local_data_dir()?;

    if try_cold_sensevoice {
        if let Some((model_file, tokens_file)) = sensevoice_assets() {
            if let Ok(text) = run_sherpa_sensevoice_cpu(&guard.0, &model_file, &tokens_file) {
                return Ok(AsrOutcome {
                    text: clean_asr_transcript(&text),
                    engine_label: "本地 SenseVoice(CPU)".to_string(),
                });
            }
        }
    }

    let whisper_dir = base_dir.join("models").join("whisper");
    if whisper_dir.is_dir() {
        if let Ok(text) = run_faster_whisper_cpu(&guard.0, &whisper_dir) {
            return Ok(AsrOutcome {
                text: clean_asr_transcript(&text),
                engine_label: "本地 Whisper(CPU)".to_string(),
            });
        }
    }

    let text = run_windows_sapi_recognizer(&guard.0)?;
    Ok(AsrOutcome {
        text: clean_asr_transcript(&text),
        engine_label: "Windows 离线识别".to_string(),
    })
}

pub(super) fn sensevoice_assets() -> Option<(PathBuf, PathBuf)> {
    super::local_asr::sensevoice_assets()
}

fn run_sherpa_sensevoice_cpu(
    wav_path: &Path,
    model_path: &Path,
    tokens_path: &Path,
) -> Result<String, String> {
    // 随包 worker 优先（零依赖），其次遗留 Python 解释器。
    let mut cmd = if let Some(worker) = super::local_asr::worker_path() {
        Command::new(worker)
    } else if let Some(prog) = super::local_asr::interpreter() {
        let mut cmd = Command::new(prog);
        cmd.arg("-c").arg(include_str!("sensevoice.py"));
        cmd
    } else {
        return Err("本地识别组件缺失".to_string());
    };
    configure_low_priority_hidden(&mut cmd);
    cmd.env("PYTHONIOENCODING", "utf-8")
        .arg(model_path)
        .arg(tokens_path)
        .arg(wav_path);
    let out = cmd
        .output()
        .map_err(|e| format!("启动本地识别组件失败: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).trim().to_string());
    }
    Err("sherpa_onnx CPU inference unavailable".to_string())
}

fn run_faster_whisper_cpu(wav_path: &Path, model_dir: &Path) -> Result<String, String> {
    let py = r#"
import sys
if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8")
from faster_whisper import WhisperModel
m = WhisperModel(sys.argv[2], device="cpu", compute_type="int8", cpu_threads=2, local_files_only=True)
segs, _ = m.transcribe(sys.argv[1], language="zh", beam_size=1)
print("".join(s.text for s in segs).strip())
"#;

    if let Some(prog) = super::local_asr::interpreter() {
        let mut cmd = Command::new(prog);
        configure_low_priority_hidden(&mut cmd);
        cmd.env("PYTHONIOENCODING", "utf-8")
            .arg("-c")
            .arg(py)
            .arg(wav_path)
            .arg(model_dir);
        if let Ok(out) = cmd.output() {
            if out.status.success() {
                return Ok(String::from_utf8_lossy(&out.stdout).trim().to_string());
            }
        }
    }
    Err("faster_whisper CPU inference unavailable".to_string())
}

#[cfg(windows)]
fn run_windows_sapi_recognizer(wav_path: &Path) -> Result<String, String> {
    let ps = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Speech
$engine = $null
try {
    $culture = [System.Globalization.CultureInfo]::GetCultureInfo('zh-CN')
    $engine = New-Object System.Speech.Recognition.SpeechRecognitionEngine($culture)
    $engine.LoadGrammar((New-Object System.Speech.Recognition.DictationGrammar))
    $engine.SetInputToWaveFile($env:JARVIS_ASR_WAV)
    $res = $engine.Recognize()
    if ($res -and $res.Text) { Write-Output $res.Text }
} finally {
    if ($engine) { $engine.Dispose() }
}
"#;

    let mut cmd = Command::new("powershell");
    configure_low_priority_hidden(&mut cmd);
    cmd.env("JARVIS_ASR_WAV", wav_path)
        .args(["-NoProfile", "-NonInteractive", "-Command", ps]);

    let out = cmd
        .output()
        .map_err(|e| format!("启动 Windows 离线语音识别失败: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("Windows 离线语音识别失败: {err}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

#[cfg(not(windows))]
fn run_windows_sapi_recognizer(_wav_path: &Path) -> Result<String, String> {
    Err("Offline SAPI speech recognition is only available on Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_default_asr_models_by_url() {
        assert_eq!(
            resolve_asr_model("https://api.siliconflow.cn/v1", ""),
            "FunAudioLLM/SenseVoiceSmall"
        );
        assert_eq!(
            resolve_asr_model("https://api.groq.com/openai/v1", ""),
            "whisper-large-v3-turbo"
        );
        assert_eq!(
            resolve_asr_model("https://api.openai.com/v1", "gpt-4o-mini-transcribe"),
            "gpt-4o-mini-transcribe"
        );
    }

    #[test]
    fn cleans_sensevoice_special_tags() {
        assert_eq!(
            clean_asr_transcript("<|zh|><|NEUTRAL|><|Speech|><|woitn|> 贾维斯，这瓶药水能喝吗 "),
            "贾维斯，这瓶药水能喝吗"
        );
        assert_eq!(clean_asr_transcript("闭嘴"), "闭嘴");
    }

    #[test]
    fn normalizes_elden_ring_asr_homophone_typos() {
        assert_eq!(
            clean_asr_transcript("洛得福杰有什么用?"),
            "洛德符节有什么用?"
        );
        assert_eq!(
            clean_asr_transcript("二尔登王座和仿生泪滴"),
            "艾尔登宝座和仿身泪滴"
        );
        assert_eq!(
            clean_asr_transcript("名刀月引打玛连尼亚，幽影树庇户跟灵灰庇户"),
            "名刀月隐打玛莲妮亚，幽影树庇护跟灵灰庇护"
        );
    }

    #[test]
    fn repairs_observed_slang_transcriptions_with_game_context() {
        assert_eq!(
            clean_asr_transcript("老寒腿和狗部怎么打女武神？月饮和亵渎圣剑怎么选？"),
            "老寒腿和狗步怎么打女武神？月隐和亵渎圣剑怎么选？"
        );
        assert_eq!(
            clean_asr_transcript("明刀月隐或明刀月引，大罗恩破碎，幽影术庇护"),
            "名刀月隐或名刀月隐，大卢恩破碎，幽影树庇护"
        );
        assert_eq!(clean_asr_transcript("月饮？"), "月隐？");
        assert_eq!(
            clean_asr_transcript("水鸟乱舞，我什么时候用狗布躲开？"),
            "水鸟乱舞，我什么时候用狗步躲开？"
        );
        assert_eq!(
            clean_asr_transcript("水鸟乱舞，我什么时候用狗不躲开？狗不理包子。"),
            "水鸟乱舞，我什么时候用狗步躲开？狗不理包子。"
        );
        assert_eq!(
            clean_asr_transcript("本月饮食要清淡，小狗部落明天开放。"),
            "本月饮食要清淡，小狗部落明天开放。"
        );
    }

    #[cfg(windows)]
    #[test]
    fn cloud_fallback_is_selected_when_local_is_unavailable_and_skipped_after_stop() {
        let session = AsrSession {
            stopped: AtomicBool::new(false),
            backend: Mutex::new(SessionBackend {
                mode: AsrRuntimeMode::CloudLightFallback,
                sensevoice: Some(Arc::new(SenseVoiceWorker::start(|| None))),
            }),
        };
        let request = cloud_request(vec![0; 64]);
        let key_loaded = std::cell::Cell::new(false);
        let err = session
            .transcribe(request.clone(), || {
                key_loaded.set(true);
                None
            })
            .unwrap_err();
        assert!(key_loaded.get());
        assert!(err.contains("尚未配置云端语音识别"));

        session.stop();
        assert!(session
            .transcribe(request, || panic!("stopped session loaded cloud key"))
            .unwrap()
            .text
            .is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn cloud_only_releases_local_worker_and_rejects_old_mode() {
        let worker = Arc::new(SenseVoiceWorker::start(|| None));
        let session = AsrSession {
            stopped: AtomicBool::new(false),
            backend: Mutex::new(SessionBackend {
                mode: AsrRuntimeMode::CloudLightFallback,
                sensevoice: Some(Arc::clone(&worker)),
            }),
        };
        session.set_mode(&AsrRuntimeMode::CloudOnly);
        assert!(session.backend.lock().unwrap().sensevoice.is_none());
        assert!(session
            .transcribe(cloud_request(vec![0; 64]), || panic!("old mode loaded a cloud key"))
            .unwrap()
            .text
            .is_empty());
    }

    #[test]
    fn cloud_only_starts_without_local_model_and_reports_missing_key() {
        let session = AsrSession::start(AsrRuntimeMode::CloudOnly);
        #[cfg(windows)]
        assert!(session.backend.lock().unwrap().sensevoice.is_none());
        let request = AsrRequest {
            wav_bytes: vec![0; 64],
            mode: AsrRuntimeMode::CloudOnly,
            asr_base_url: "https://api.siliconflow.cn/v1".to_string(),
            asr_model: String::new(),
            asr_api_key: None,
        };
        assert!(session
            .transcribe(request.clone(), || None)
            .unwrap_err()
            .contains("尚未配置云端语音识别（ASR）API Key"));
        assert!(transcribe_wav(request)
            .unwrap_err()
            .contains("尚未配置云端语音识别（ASR）API Key"));
    }

    #[cfg(windows)]
    fn cloud_request(wav_bytes: Vec<u8>) -> AsrRequest {
        AsrRequest {
            wav_bytes,
            mode: AsrRuntimeMode::CloudLightFallback,
            asr_base_url: String::new(),
            asr_model: String::new(),
            asr_api_key: None,
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires a local SenseVoice model, Python and five speech-N.wav fixture files"]
    fn benchmark_resident_sensevoice() {
        use std::os::windows::io::AsRawHandle;
        use std::time::Instant;

        #[derive(Default)]
        #[repr(C)]
        struct ProcessMemoryCountersEx {
            size: u32,
            page_faults: u32,
            peak_working_set: usize,
            working_set: usize,
            quota_peak_paged_pool: usize,
            quota_paged_pool: usize,
            quota_peak_non_paged_pool: usize,
            quota_non_paged_pool: usize,
            pagefile_usage: usize,
            peak_pagefile_usage: usize,
            private_usage: usize,
        }

        #[link(name = "psapi")]
        unsafe extern "system" {
            fn GetProcessMemoryInfo(
                process: std::os::windows::io::RawHandle,
                counters: *mut ProcessMemoryCountersEx,
                size: u32,
            ) -> i32;
        }

        let read_memory = |child: &std::process::Child| {
            let size = std::mem::size_of::<ProcessMemoryCountersEx>() as u32;
            let mut counters = ProcessMemoryCountersEx {
                size,
                ..Default::default()
            };
            let ok = unsafe { GetProcessMemoryInfo(child.as_raw_handle(), &mut counters, size) };
            assert_ne!(ok, 0, "GetProcessMemoryInfo failed");
            counters
        };
        let print_memory = |phase, counters: ProcessMemoryCountersEx| {
            let mib = (1024 * 1024) as f64;
            println!(
                "{phase}: resident={:.1} MiB, peak resident={:.1} MiB, private commit={:.1} MiB",
                counters.working_set as f64 / mib,
                counters.peak_working_set as f64 / mib,
                counters.private_usage as f64 / mib
            );
        };
        let fixture_dir = PathBuf::from(std::env::var_os("JARVIS_ASR_BENCH_FIXTURES").unwrap());
        let inputs: Vec<_> = (1..=5)
            .map(|i| cloud_request(fs::read(fixture_dir.join(format!("speech-{i}.wav"))).unwrap()))
            .collect();

        let started = Instant::now();
        let mode = AsrRuntimeMode::CloudLightFallback;
        let session = AsrSession::start(mode.clone());
        let worker = session.local_worker_for(&mode).unwrap();
        println!("background launch returned in {:?}", started.elapsed());
        worker.wait_for_ready();
        println!("ready in {:?}", started.elapsed());
        print_memory("ready", worker.with_child(read_memory).unwrap());
        for (i, request) in inputs.iter().enumerate() {
            let request = request.clone();
            let started = Instant::now();
            let outcome = session
                .transcribe(request, || panic!("local recognition should succeed"))
                .unwrap();
            assert_eq!(outcome.engine_label, "本地 SenseVoice(CPU)");
            println!(
                "warm {} in {:?}: {}",
                i + 1,
                started.elapsed(),
                outcome.text
            );
        }
        print_memory(
            "after five clips",
            worker.with_child(read_memory).unwrap(),
        );
        assert!(session
            .transcribe(cloud_request(vec![0; 64]), || None)
            .unwrap_err()
            .contains("尚未配置云端语音识别"));

        let started = Instant::now();
        session.stop();
        assert!(worker.with_child(|_| ()).is_none());
        println!("worker reaped in {:?}", started.elapsed());

        for (i, request) in inputs.into_iter().enumerate() {
            let started = Instant::now();
            let session = AsrSession::start(mode.clone());
            session.local_worker_for(&mode).unwrap().wait_for_ready();
            let outcome = session
                .transcribe(request, || panic!("local recognition should succeed"))
                .unwrap();
            assert_eq!(outcome.engine_label, "本地 SenseVoice(CPU)");
            println!("cold {} in {:?}", i + 1, started.elapsed());
            session.stop();
        }

        let starting = AsrSession::start(mode.clone());
        let worker = starting.local_worker_for(&mode).unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(3);
        while worker.with_child(|_| ()).is_none() {
            assert!(
                Instant::now() < deadline,
                "SenseVoice process did not start"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        starting.stop();
        assert!(worker.with_child(|_| ()).is_none());
        println!("worker reaped when stopped during startup");
    }
}
