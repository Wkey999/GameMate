use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use crate::save::SaveProgressSummary;
use crate::telemetry::LiveTelemetrySnapshot;
pub use crate::tools::media::{MediaAction, MediaControlConfig, MediaPlatform, MediaPlayerDetection, MediaStatus};

/// Audio trigger & isolation strategy.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ListeningMode {
    /// Default J.A.R.V.I.S. always-on mode with local directed-speech filtering.
    AutoJarvis,
    /// Require custom wake name (auto-enforced when Discord/KOOK/YY voice chat is active).
    WakeNameOnly,
    /// Optional push-to-talk fallback for noisy speaker environments.
    PushToTalk,
}

/// Companion personality tone (MUST NEVER alter factual game mechanics/values).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PersonaTone {
    PureTool,
    GentleBuddy,
    TsundereTease,
    SavageRoast,
    ClaudeGentle,
    QwenLively,
    GeminiQuirky,
    GlmFox,
    KimiMoon,
    LlamaSleepy,
    ThanosBro,
    Custom,
}

impl PersonaTone {
    pub(crate) fn into_selectable_companion(self) -> Self {
        if self == Self::PureTool {
            Self::TsundereTease
        } else {
            self
        }
    }

    /// Stable snake_case identifier matching serde representation and character roster IDs.
    pub fn as_id(&self) -> &'static str {
        match self {
            Self::PureTool => "pure_tool",
            Self::GentleBuddy => "gentle_buddy",
            Self::TsundereTease => "tsundere_tease",
            Self::SavageRoast => "savage_roast",
            Self::ClaudeGentle => "claude_gentle",
            Self::QwenLively => "qwen_lively",
            Self::GeminiQuirky => "gemini_quirky",
            Self::GlmFox => "glm_fox",
            Self::KimiMoon => "kimi_moon",
            Self::LlamaSleepy => "llama_sleepy",
            Self::ThanosBro => "thanos_bro",
            Self::Custom => "custom",
        }
    }

    /// Inverse of [`Self::as_id`]; resolves command payload persona ids.
    pub fn from_id(id: &str) -> Option<Self> {
        Some(match id {
            "pure_tool" => Self::PureTool,
            "gentle_buddy" => Self::GentleBuddy,
            "tsundere_tease" => Self::TsundereTease,
            "savage_roast" => Self::SavageRoast,
            "claude_gentle" => Self::ClaudeGentle,
            "qwen_lively" => Self::QwenLively,
            "gemini_quirky" => Self::GeminiQuirky,
            "glm_fox" => Self::GlmFox,
            "kimi_moon" => Self::KimiMoon,
            "llama_sleepy" => Self::LlamaSleepy,
            "thanos_bro" => Self::ThanosBro,
            "custom" => Self::Custom,
            _ => return None,
        })
    }
}

/// Spoiler policy for exploration vs. boss fights.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpoilerPolicy {
    /// Progressive disclosure: warn irreversible traps/missables first, never spoil plot.
    ProgressiveAntiTrap,
    /// Direct full guide answers.
    DirectFull,
}

/// Local vs. cloud ASR execution mode (strict 0 MB VRAM invariant in local mode).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AsrRuntimeMode {
    /// CPU-only Silero VAD + SenseVoiceSmall int8 (<= 2 threads, BELOW_NORMAL priority).
    LocalCpuLowPriority,
    /// Use local SenseVoice first during a session, and cloud ASR when it is unavailable or fails.
    CloudLightFallback,
    /// Send captured speech to cloud ASR without starting a local recognition engine.
    CloudOnly,
}

/// 本地识别（SenseVoice sidecar）可用性状态。
///
/// 设计约束：任何启动失败都必须落成一个可见状态，禁止静默降级——
/// 用户看到「语音坏了」时，界面必须能说清是缺组件、缺模型还是下载/校验失败。
/// 序列化为 `{"kind":"...","..."}`，前端按 `kind` 判等。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum LocalAsrState {
    /// 用户关闭了本地识别，只走云端 / Whisper / SAPI 兜底。
    Disabled,
    /// 正在加载模型（进程已拉起，READY 尚未到达）。
    Spawning,
    /// READY 已收到，或组件齐全可直接启动。
    Ready,
    /// 找不到 sensevoice-worker.exe，且没有可用 Python 解释器。
    WorkerMissing,
    /// 找不到 model.int8.onnx / tokens.txt（模型外置，首启需要下载）。
    ModelMissing,
    /// 模型在，但既没有 worker 也没有可用的 Python 解释器（遗留路径专用）。
    InterpreterMissing,
    /// 首启下载中（按两文件字节数加权）。
    ModelDownloading { received: u64, total: u64 },
    /// 正在做 sha256 校验。
    ModelVerifying,
    /// 校验不通过，需要换源或离线导入。
    ModelCorrupted,
    /// 进程拉起了但没就绪 / 启动参数异常。
    StartFailed { reason: String },
    /// 已就绪后进程异常退出（管道断开 / 被系统结束）。
    Crashed,
}

impl LocalAsrState {
    /// 稳定的字符串标签，便于前端判等与日志检索。
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Spawning => "spawning",
            Self::Ready => "ready",
            Self::WorkerMissing => "worker_missing",
            Self::ModelMissing => "model_missing",
            Self::InterpreterMissing => "interpreter_missing",
            Self::ModelDownloading { .. } => "model_downloading",
            Self::ModelVerifying => "model_verifying",
            Self::ModelCorrupted => "model_corrupted",
            Self::StartFailed { .. } => "start_failed",
            Self::Crashed => "crashed",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalAsrStatus {
    pub state: LocalAsrState,
    /// 面向用户的中文原因说明，可直接渲染。
    pub detail: String,
    pub worker_path: Option<String>,
    pub model_path: Option<String>,
}

impl Default for LocalAsrStatus {
    fn default() -> Self {
        Self {
            state: LocalAsrState::WorkerMissing,
            detail: "本地语音组件缺失，请重新安装或点击修复".to_string(),
            worker_path: None,
            model_path: None,
        }
    }
}

impl LocalAsrStatus {
    pub fn is_ready(&self) -> bool {
        matches!(self.state, LocalAsrState::Ready)
    }
}

fn default_ptt_hotkey() -> String {
    "F8".to_string()
}

fn default_stop_hotkey() -> String {
    "F9".to_string()
}

fn default_bgm_volume_percent() -> u8 {
    28
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalSongSummary {
    pub id: String,
    pub title: String,
    pub aliases: Vec<String>,
    pub easter_egg_triggers: Vec<String>,
    pub game_filter: Vec<String>,
    pub passive_death_trigger_at: Option<u32>,
    pub audio_ready: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_size_bytes: Option<u64>,
    pub resolved_file_name: Option<String>,
    /// Catalog filename to show when the audio is missing (basename only).
    #[serde(default)]
    pub expected_file_name: Option<String>,
    #[serde(default)]
    pub default_file: String,
    #[serde(default)]
    pub intro_line: String,
    #[serde(default)]
    pub cooldown_secs: u64,
    #[serde(default)]
    pub passive_intro_line: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalSongUpsertRequest {
    pub id: String,
    pub title: String,
    pub aliases: Vec<String>,
    pub default_file: String,
    pub intro_line: String,
    pub easter_egg_triggers: Vec<String>,
    pub game_filter: Vec<String>,
    pub cooldown_secs: u64,
    pub passive_death_trigger_at: Option<u32>,
    pub passive_intro_line: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalSongLibraryInfo {
    pub active_dir: Option<String>,
    pub default_dir: Option<String>,
    pub catalog_exists: bool,
    #[serde(default)]
    pub catalog_error: Option<String>,
    #[serde(default)]
    pub fallback_filename_mode: bool,
    pub songs: Vec<LocalSongSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioConfig {
    pub mode: ListeningMode,
    pub wake_name: String,
    pub audio_ducking_enabled: bool,
    pub ducking_percent: u8,
    #[serde(default = "default_bgm_volume_percent")]
    pub bgm_volume_percent: u8,
    pub earcon_enabled: bool,
    pub auto_protect_coop_voice: bool,
    #[serde(default = "default_ptt_hotkey")]
    pub ptt_hotkey: String,
    #[serde(default = "default_stop_hotkey")]
    pub stop_hotkey: String,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            mode: ListeningMode::AutoJarvis,
            wake_name: "贾维斯".to_string(),
            audio_ducking_enabled: true,
            ducking_percent: 35,
            bgm_volume_percent: default_bgm_volume_percent(),
            earcon_enabled: true,
            auto_protect_coop_voice: true,
            ptt_hotkey: default_ptt_hotkey(),
            stop_hotkey: default_stop_hotkey(),
        }
    }
}

fn default_proactive_radar() -> bool {
    true
}

fn default_proactive_radar_range_m() -> u32 {
    115
}

fn default_idle_banter_enabled() -> bool {
    true
}

fn default_idle_banter_after_secs() -> u32 {
    300
}

fn default_pickup_intro_enabled() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomCompanion {
    pub name: String,
    pub fish_voice_id: String,
    pub artwork_id: String,
}

impl CustomCompanion {
    pub(crate) fn is_valid(&self) -> bool {
        let name = self.name.trim();
        !name.is_empty()
            && name.chars().count() <= 24
            && !name.chars().any(char::is_control)
            && self.fish_voice_id.len() == 32
            && self.fish_voice_id.bytes().all(|b| b.is_ascii_hexdigit())
            && self.artwork_id.len() == 32
            && self.artwork_id.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum ProactivePreset {
    Quiet,
    #[default]
    Natural,
    Lively,
    Custom,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ProactiveConfig {
    pub proactive_companion_preset: ProactivePreset,
    pub hourly_chime_enabled: bool,
    pub idle_companion_enabled: bool,
    pub idle_interval_mins: u32,
    pub recommend_music: bool,
    pub recommend_news: bool,
    pub casual_chat: bool,
    pub quiet_hours_enabled: bool,
    pub quiet_start_hour: u32,
    pub quiet_end_hour: u32,
}

impl Default for ProactiveConfig {
    fn default() -> Self {
        Self {
            proactive_companion_preset: ProactivePreset::Natural,
            hourly_chime_enabled: true,
            idle_companion_enabled: true,
            idle_interval_mins: 45,
            recommend_music: true,
            recommend_news: true,
            casual_chat: true,
            quiet_hours_enabled: true,
            quiet_start_hour: 1,
            quiet_end_hour: 8,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonaConfig {
    #[serde(flatten)]
    pub proactive: ProactiveConfig,
    pub tone: PersonaTone,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_companion: Option<CustomCompanion>,
    pub spoiler_policy: SpoilerPolicy,
    pub death_tease_enabled: bool,
    pub death_tease_cooldown_secs: u32,
    #[serde(default = "default_proactive_radar")]
    pub proactive_radar_enabled: bool,
    #[serde(default = "default_proactive_radar_range_m")]
    pub proactive_radar_range_m: u32,
    /// 闲置主动搭话（打趣/讲段子）：脱战闲置超过阈值后低频轮换，绝不连讲同一条。
    #[serde(default = "default_idle_banter_enabled")]
    pub idle_banter_enabled: bool,
    /// 闲置多久后开始搭话（秒）。搭话本身会刷新活跃计时，所以这也是两次搭话的最小间隔。
    #[serde(default = "default_idle_banter_after_secs")]
    pub idle_banter_after_secs: u32,
    /// 拾取新装备时主动搭一句（想知道来头可追问）。
    #[serde(default = "default_pickup_intro_enabled")]
    pub pickup_intro_enabled: bool,
    /// 附着《鸣潮》后自动待机并在方块对决时用当前搭档语音/电影字幕指导（默认开启并持久化）。
    #[serde(default = "default_auto_wuwa_dice_enabled")]
    pub auto_wuwa_dice_enabled: bool,
}

fn default_auto_wuwa_dice_enabled() -> bool {
    true
}

impl PersonaConfig {
    pub(crate) fn normalize_selection(&mut self) {
        let p = &mut self.proactive;
        p.idle_companion_enabled &= self.idle_banter_enabled;
        p.idle_interval_mins = p.idle_interval_mins.clamp(10, 180);
        p.quiet_start_hour = p.quiet_start_hour.min(23);
        p.quiet_end_hour = p.quiet_end_hour.min(23);
        self.tone = self.tone.clone().into_selectable_companion();
        if self.custom_companion.as_ref().is_some_and(|profile| !profile.is_valid()) {
            self.custom_companion = None;
        }
        if self.tone == PersonaTone::Custom && self.custom_companion.is_none() {
            self.tone = PersonaTone::TsundereTease;
        }
    }
}

impl Default for PersonaConfig {
    fn default() -> Self {
        Self {
            tone: PersonaTone::TsundereTease,
            custom_companion: None,
            spoiler_policy: SpoilerPolicy::ProgressiveAntiTrap,
            death_tease_enabled: false,
            death_tease_cooldown_secs: 300,
            proactive_radar_enabled: true,
            proactive_radar_range_m: 115,
            proactive: ProactiveConfig::default(),
            idle_banter_enabled: true,
            idle_banter_after_secs: 300,
            pickup_intro_enabled: true,
            auto_wuwa_dice_enabled: true,
        }
    }
}

#[cfg(test)]
mod persona_tests {
    use super::*;

    #[test]
    fn retired_tool_selection_loads_as_the_default_companion() {
        let saved = serde_json::from_str::<PersonaTone>("\"pure_tool\"").unwrap();
        assert_eq!(saved.into_selectable_companion(), PersonaConfig::default().tone);
        assert_eq!(PersonaTone::KimiMoon.into_selectable_companion(), PersonaTone::KimiMoon);
    }
}

fn default_tts_model() -> String {
    String::new()
}

fn default_tts_voice() -> String {
    "auto".to_string()
}

fn default_asr_base_url() -> String {
    "https://api.siliconflow.cn/v1".to_string()
}

fn default_asr_model() -> String {
    "FunAudioLLM/SenseVoiceSmall".to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompanionVoiceProvider {
    Fish,
    Bailian,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiProviderConfig {
    pub base_url: String,
    pub vision_model: String,
    pub tts_provider: String,
    #[serde(default)]
    pub tts_base_url: String,
    #[serde(default = "default_tts_model")]
    pub tts_model: String,
    #[serde(default = "default_tts_voice")]
    pub tts_voice: String,
    #[serde(default)]
    pub character_voice_overrides: HashMap<String, String>,
    #[serde(default)]
    pub character_voice_bindings: HashMap<String, HashMap<String, String>>,
    #[serde(default)]
    pub character_voice_providers: HashMap<String, CompanionVoiceProvider>,
    #[serde(default)]
    pub bailian_workspace_id: String,
    #[serde(default)]
    pub bailian_voice_map_path: String,
    #[serde(default)]
    pub bailian_voice_ids: HashMap<String, String>,
    #[serde(default)]
    pub tts_api_key_configured: bool,
    pub asr_mode: AsrRuntimeMode,
    #[serde(default = "default_asr_base_url")]
    pub asr_base_url: String,
    #[serde(default = "default_asr_model")]
    pub asr_model: String,
    #[serde(default)]
    pub asr_api_key_configured: bool,
    #[serde(default)]
    pub siliconflow_key_configured: bool,
    #[serde(default)]
    pub deepseek_key_configured: bool,
    /// Security invariant: snapshots never return raw API secrets, only presence status.
    pub api_key_configured: bool,
}

impl Default for ApiProviderConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.siliconflow.cn/v1".to_string(),
            vision_model: "deepseek-ai/DeepSeek-V4.1-Flash".to_string(),
            tts_provider: "local-sapi".to_string(),
            tts_base_url: String::new(),
            tts_model: default_tts_model(),
            tts_voice: default_tts_voice(),
            character_voice_overrides: HashMap::new(),
            character_voice_bindings: HashMap::new(),
            character_voice_providers: HashMap::new(),
            bailian_workspace_id: String::new(),
            bailian_voice_map_path: String::new(),
            bailian_voice_ids: HashMap::new(),
            tts_api_key_configured: false,
            asr_mode: AsrRuntimeMode::LocalCpuLowPriority,
            asr_base_url: default_asr_base_url(),
            asr_model: default_asr_model(),
            asr_api_key_configured: false,
            siliconflow_key_configured: false,
            deepseek_key_configured: false,
            api_key_configured: false,
        }
    }
}

impl ApiProviderConfig {
    /// Normalize provider identifier so short aliases (`fish`, `bailian`) map to canonical keys.
    pub fn normalized_provider_key(provider: &str) -> String {
        let lower = provider.trim().to_ascii_lowercase();
        match lower.as_str() {
            "fish" | "fish-tts" => "fish-tts".to_owned(),
            "bailian" | "bailian-tts" => "bailian-tts".to_owned(),
            "mimo" | "mimo-tts" => "mimo-tts".to_owned(),
            "minimax" | "minimax-tts" => "minimax-tts".to_owned(),
            "openai" | "openai-tts" | "siliconflow" => "openai-tts".to_owned(),
            "edge" | "edge-tts" => "edge-tts".to_owned(),
            "" => "local-sapi".to_owned(),
            _ => lower,
        }
    }

    fn is_fish_hex_id(v: &str) -> bool {
        v.len() == 32 && v.bytes().all(|b| b.is_ascii_hexdigit())
    }

    fn is_compatible_legacy_override(provider_key: &str, trimmed: &str) -> bool {
        if trimmed.is_empty() {
            return false;
        }
        if trimmed.eq_ignore_ascii_case("auto") {
            return provider_key == "fish-tts";
        }
        if Self::is_fish_hex_id(trimmed) {
            return provider_key == "fish-tts";
        }
        if trimmed.starts_with("speech:") {
            return provider_key == "openai-tts";
        }
        if trimmed.starts_with("cosyvoice-") {
            return provider_key == "bailian-tts";
        }
        true
    }

    /// Read custom voice binding for `(provider, persona_id)` with backward-compatible fallback.
    pub fn voice_override_for(&self, provider: &str, persona_id: &str) -> Option<String> {
        let key = Self::normalized_provider_key(provider);
        if let Some(bound) = self
            .character_voice_bindings
            .get(&key)
            .and_then(|map| map.get(persona_id))
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
        {
            return Some(bound.to_owned());
        }
        if key == "bailian-tts"
            && let Some(bailian_id) = self
                .bailian_voice_ids
                .get(persona_id)
                .map(|v| v.trim())
                .filter(|v| !v.is_empty())
        {
            return Some(bailian_id.to_owned());
        }
        self.character_voice_overrides
            .get(persona_id)
            .map(|v| v.trim())
            .filter(|v| Self::is_compatible_legacy_override(&key, v))
            .map(ToOwned::to_owned)
    }

    /// Write or remove custom voice binding strictly for `(provider, persona_id)` without touching other providers.
    pub fn set_voice_override_for(&mut self, provider: &str, persona_id: &str, voice_id: &str) {
        let key = Self::normalized_provider_key(provider);
        let trimmed = voice_id.trim();
        if trimmed.is_empty() {
            if let Some(map) = self.character_voice_bindings.get_mut(&key) {
                map.remove(persona_id);
                if map.is_empty() {
                    self.character_voice_bindings.remove(&key);
                }
            }
            return;
        }
        self.character_voice_bindings
            .entry(key)
            .or_default()
            .insert(persona_id.to_owned(), trimmed.to_owned());
    }

    /// Only retire the bundled preset. Explicit third-party endpoints own their model names.
    pub(crate) fn migrate_deprecated_cosyvoice2_tts(&mut self) -> bool {
        const OLD_MODEL: &str = "FunAudioLLM/CosyVoice2-0.5B";
        let old_voice = |id: &str| id.trim().split_once(':')
            .is_some_and(|(model, _)| model.eq_ignore_ascii_case(OLD_MODEL));
        let endpoint = self.tts_base_url.trim();
        let inherited = endpoint.is_empty();
        let siliconflow = crate::brain::http::is_siliconflow_api_url(
            if inherited { self.base_url.trim() } else { endpoint },
        );
        let legacy = self.tts_model.trim().eq_ignore_ascii_case(OLD_MODEL);
        let provider = self.tts_provider.trim();
        let retired = Self::normalized_provider_key(provider) == "openai-tts"
            && ((siliconflow && self.tts_model.trim().is_empty())
                || (provider.eq_ignore_ascii_case("siliconflow") && self.tts_model.trim().is_empty())
                || ((inherited || siliconflow) && (legacy || old_voice(&self.tts_voice))));
        if retired || (matches!(provider, "local-sapi" | "edge-tts") && legacy) {
            if retired {
                self.tts_provider = "local-sapi".into();
                self.tts_voice = default_tts_voice();
                self.tts_api_key_configured = false;
            }
            self.tts_model.clear();
            self.tts_base_url.clear();
        }
        if retired || siliconflow || inherited {
            self.character_voice_overrides.retain(|_, id| !old_voice(id));
            if let Some(bindings) = self.character_voice_bindings.get_mut("openai-tts") {
                bindings.retain(|_, id| !old_voice(id));
            }
        }
        retired
    }
}

fn default_elden_ring_mod_launcher_path() -> String {
    r"D:\ModEngine-2.1.0.0-win64\launchmod_eldenring.bat".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaveIntegrationConfig {
    pub auto_detect_steam_vdf: bool,
    pub elden_ring_save_path: String,
    pub phantom_blade_zero_save_dir: String,
    #[serde(default = "default_elden_ring_mod_launcher_path")]
    pub elden_ring_mod_launcher_path: String,
    pub pvp_auto_sleep_enabled: bool,
    pub live_search_whitelist_enabled: bool,
}

impl Default for SaveIntegrationConfig {
    fn default() -> Self {
        Self {
            auto_detect_steam_vdf: true,
            elden_ring_save_path: String::new(),
            phantom_blade_zero_save_dir: String::new(),
            elden_ring_mod_launcher_path: default_elden_ring_mod_launcher_path(),
            pvp_auto_sleep_enabled: true,
            live_search_whitelist_enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdvancedSettings {
    #[serde(default)]
    pub save_backup_source: Option<String>,
    #[serde(default)]
    pub minecraft_instance_dir: Option<String>,
    #[serde(default)]
    pub mcp: crate::tools::mcp::McpConfig,
    #[serde(default)]
    pub media_control: MediaControlConfig,
    #[serde(default)]
    pub external_agents: crate::tools::ExternalAgentsConfig,
    #[serde(default)]
    pub desktop_plugins: crate::tools::desktop_plugins::DesktopPluginsConfig,
    pub api: ApiProviderConfig,
    pub save: SaveIntegrationConfig,
    #[serde(default)]
    pub player_preferences: String,
    #[serde(default = "default_auto_memory_enabled")]
    pub auto_memory_enabled: bool,
}

fn default_auto_memory_enabled() -> bool {
    true
}

impl Default for AdvancedSettings {
    fn default() -> Self {
        Self {
            save_backup_source: None,
            minecraft_instance_dir: None,
            mcp: crate::tools::mcp::McpConfig::default(),
            api: ApiProviderConfig::default(),
            media_control: MediaControlConfig::default(),
            external_agents: crate::tools::ExternalAgentsConfig::default(),
            desktop_plugins: crate::tools::desktop_plugins::DesktopPluginsConfig::default(),
            save: SaveIntegrationConfig::default(),
            player_preferences: String::new(),
            auto_memory_enabled: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GameNote {
    #[serde(default)]
    pub revision:u64,
    pub game_id:String,
    pub progress:String,
    pub goal:String,
    pub source:String,
    pub updated_ms:i64,
    pub muted:bool,
    pub completed:bool,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub diagnostic:Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemoryItem {
    pub id: String,
    pub text: String,
    pub kind: String,
    pub source: String,
    pub source_turn_id: Option<String>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
    pub last_used_ms: Option<u64>,
    pub hits: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum VoicePhase {
    Idle,
    Listening,
    Transcribing,
    Retrieving,
    PreparingSpeech,
    Speaking,
    Interrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GameAttachStatus {
    NoGame,
    Attached {
        game_id: String,
        display_name: String,
        save_tier: String,
    },
    PausedForPvp {
        process_name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewsReference {
    pub title: String,
    pub source: String,
    pub published_date: String,
    pub url: String,
    pub official: bool,
    pub cached: bool,
    pub fetched_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QaEvidenceRecord {
    pub id: String,
    pub timestamp_ms: u64,
    pub question: String,
    pub answer: String,
    pub screenshot_thumb_path: Option<String>,
    pub evidence_sources: Vec<String>,
    pub first_token_ms: u32,
    pub refused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<QaFailure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub news_references: Vec<NewsReference>,
    #[serde(default)]
    pub persona_tone: Option<PersonaTone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latency: Option<QaLatency>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QaFailure {
    MissingKey,
    KeyUnreadable,
    Authentication,
    Balance,
    ServiceAccess,
    RateLimited,
    ServiceUnavailable,
    Connection,
    RequestFailed,
    EmptyReply,
    SpeechRecognition,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QaLatency {
    pub asr_ms: Option<u32>,
    pub reply_ready_ms: u32,
    pub playback_start_ms: Option<u32>,
    #[serde(default)]
    pub fish_streaming: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FishVoiceOption {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EnvironmentHealthReport {
    pub api_key_ready: bool,
    pub mod_launcher_ready: bool,
    pub mod_dll_ready: bool,
    pub telemetry_live: bool,
    pub save_synced: bool,
    pub voice_cache_ready: bool,
    pub boss_db_count: usize,
    pub quest_db_count: usize,
    pub item_db_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemorySuggestion {
    pub id: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnapshotStatus {
    #[serde(default)]
    pub announcer: crate::pipeline::announcer::AnnouncerState,
    #[serde(default)]
    pub continuity: Option<GameNote>,
    #[serde(default)] pub dice_auto: crate::pipeline::dice::auto::AutoStatus,
    #[serde(default)] pub dice: Option<crate::pipeline::dice::Report>,
    #[serde(default)]
    pub minecraft_pack: Option<crate::minecraft::modpack::Overview>,
    #[serde(skip)]
    pub(crate) minecraft_cache: Option<std::sync::Arc<crate::minecraft::modpack::Pack>>,
    #[serde(default)]
    pub mcp_statuses: Vec<crate::tools::mcp::McpServerStatus>,
    #[serde(default)]
    pub mcp_revision: u64,
    #[serde(default)]
    pub media_status: MediaStatus,
    #[serde(default)]
    pub agent_revision: u64,
    #[serde(default)]
    pub agent_detections: Vec<crate::tools::AgentDetection>,
    #[serde(default)]
    pub plugin_detections: Vec<crate::tools::desktop_plugins::DesktopPluginDetection>,
    #[serde(default)]
    pub agent_tasks: Vec<crate::tools::AgentTask>,
    #[serde(default)]
    pub pending_tool_approval: Option<crate::tools::PendingToolApproval>,
    pub running: bool,
    pub game_status: GameAttachStatus,
    pub hdr_tonemap_active: bool,
    pub coop_voice_active: bool,
    pub last_capture_summary: Option<String>,
    pub voice_phase: VoicePhase,
    pub mic_level: f32,
    pub cpu_percent_estimate: f32,
    pub vram_mb: u32,
    pub audio_config: AudioConfig,
    pub persona_config: PersonaConfig,
    pub advanced_settings: AdvancedSettings,
    pub save_summary: Option<SaveProgressSummary>,
    #[serde(default)]
    pub live_telemetry: Option<LiveTelemetrySnapshot>,
    #[serde(skip)]
    pub live_game_context: Option<String>,
    pub wiki_entry_count: usize,
    pub death_count: u32,
    #[serde(default)]
    pub conversation_turns: usize,
    #[serde(default)]
    pub conversation_revision: u64,
    #[serde(default)]
    pub conversation_archives: Vec<ConversationArchive>,
    #[serde(default)]
    pub memory_suggestion: Option<MemorySuggestion>,
    #[serde(default)]
    pub memories: Vec<MemoryItem>,
    #[serde(default)]
    pub pending_reminders: Vec<PendingReminder>,
    /// True only after a successful DB read; blocks duplicate legacy injection.
    #[serde(default)]
    pub memories_migrated: bool,
    #[serde(default)]
    pub mimo_master_personas: Vec<String>,
    #[serde(default)]
    pub fish_voice_options: HashMap<String, Vec<FishVoiceOption>>,
    #[serde(default)]
    pub bailian_voice_personas: Vec<String>,
    #[serde(default)]
    pub effective_voice: Option<String>,
    #[serde(default)]
    pub effective_voice_key_ready: bool,
    #[serde(default)]
    pub last_tts_notice: Option<String>,
    #[serde(default)]
    pub last_launcher_notice: Option<String>,
    #[serde(default)]
    pub prewarm_cached_count: usize,
    #[serde(default)]
    pub prewarm_total_count: usize,
    #[serde(default)]
    pub env_health: EnvironmentHealthReport,
    /// 本地识别组件状态：缺失必须可见，不允许静默降级到云端。
    #[serde(default)]
    pub local_asr: LocalAsrStatus,
    pub recent_qa: Vec<QaEvidenceRecord>,
    #[serde(default)]
    pub system_activities: Vec<SystemActivityItem>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SystemActivityKind { Media, Agent, Mcp, Desktop, Extension }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemActivityItem {
    pub id: String,
    pub timestamp_ms: u64,
    pub kind: SystemActivityKind,
    pub summary: String,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub action_hint: Option<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub output_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConversationArchive {
    pub id: u64,
    pub title: String,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonaVoicePreview {
    #[serde(default)]
    pub persona_id: Option<String>,
}

// ===== Announcer（全通道 AI 播报官）配置与协议 =====

/// 播报详细度：正常 / 简短 / 静音（不发声，仅保留记录）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AnnouncerVerbosity {
    #[default]
    Normal,
    Brief,
    Muted,
}

impl AnnouncerVerbosity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Brief => "brief",
            Self::Muted => "muted",
        }
    }
    /// 「太吵了」：降一级详细度。
    pub fn quieter(self) -> Self {
        match self {
            Self::Normal => Self::Brief,
            Self::Brief | Self::Muted => Self::Muted,
        }
    }
}

/// 桌面通知来源的取文模式：仅来源与计数（默认）/ 允许带正文摘要。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WinNotifySourceMode {
    #[default]
    SourceCountOnly,
    SummaryWithBody,
}

/// 单个桌面通知应用（微信 / Teams / WorkBuddy 等）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WinNotifyAppConfig {
    pub app_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub mode: WinNotifySourceMode,
    pub allow_cloud_summary: bool,
    pub allow_cloud_tts: bool,
    pub aumid_candidates: Vec<String>,
    pub learned_aumid: Option<String>,
}

impl Default for WinNotifyAppConfig {
    fn default() -> Self {
        Self {
            app_id: String::new(),
            display_name: String::new(),
            enabled: true,
            mode: WinNotifySourceMode::SourceCountOnly,
            allow_cloud_summary: false,
            allow_cloud_tts: true,
            aumid_candidates: Vec::new(),
            learned_aumid: None,
        }
    }
}

impl WinNotifyAppConfig {
    fn im_preset(app_id: &str, display_name: &str, aumid_candidates: &[&str]) -> Self {
        Self {
            app_id: app_id.into(),
            display_name: display_name.into(),
            enabled: true,
            mode: WinNotifySourceMode::SourceCountOnly,
            allow_cloud_summary: false,
            allow_cloud_tts: true,
            aumid_candidates: aumid_candidates.iter().map(|s| s.to_string()).collect(),
            learned_aumid: None,
        }
    }

    fn tool_preset(app_id: &str, display_name: &str, aumid_candidates: &[&str]) -> Self {
        Self {
            app_id: app_id.into(),
            display_name: display_name.into(),
            enabled: true,
            mode: WinNotifySourceMode::SummaryWithBody,
            allow_cloud_summary: true,
            allow_cloud_tts: true,
            aumid_candidates: aumid_candidates.iter().map(|s| s.to_string()).collect(),
            learned_aumid: None,
        }
    }

    /// 是否匹配给定的 WinRT AUMID（支持完整大小写无关匹配，以及路径尾段文件名/无 `.exe` 主干匹配，
    /// 例如兼容本机微信 `D:\program\Weixin\Weixin.exe` 匹配 `Weixin`）。
    pub fn matches_aumid(&self, aumid: &str) -> bool {
        let aumid = aumid.trim();
        if aumid.is_empty() {
            return false;
        }
        let tail = aumid.rsplit(['\\', '/']).next().unwrap_or(aumid).trim();
        let stem = tail
            .strip_suffix(".exe")
            .or_else(|| tail.strip_suffix(".EXE"))
            .unwrap_or(tail);
        let matches_candidate = |cand: &str| {
            let c = cand.trim();
            if c.is_empty() {
                return false;
            }
            c.eq_ignore_ascii_case(aumid)
                || c.eq_ignore_ascii_case(tail)
                || c.eq_ignore_ascii_case(stem)
        };
        matches_candidate(&self.app_id)
            || self.learned_aumid.as_deref().is_some_and(matches_candidate)
            || self.aumid_candidates.iter().any(|c| matches_candidate(c))
    }
}

/// 一个 CLI / Harness 转发来源（CodeBuddy / WorkBuddy / WorkBuddy AI / Codex / Antigravity / Claude Code / DSH）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CliSourceConfig {
    pub cli_id: String,
    pub enabled: bool,
}

impl Default for CliSourceConfig {
    fn default() -> Self {
        Self {
            cli_id: String::new(),
            enabled: true,
        }
    }
}

pub const ANNOUNCER_CLI_IDS: &[&str] = &[
    "codebuddy",
    "workbuddy",
    "workbuddy_ai",
    "codex",
    "antigravity",
    "claude",
    "dsh",
];
pub const ANNOUNCER_WEBHOOK_DEFAULT_PORT: u16 = 18765;

/// 全通道播报官配置。所有字段带 serde 默认值，旧版本配置档可直接加载。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AnnouncerConfig {
    pub version: u32,
    pub revision: u64,
    pub enabled: bool,
    pub desktop_mode_enabled: bool,
    pub verbosity: AnnouncerVerbosity,
    pub quiet_until: Option<i64>,
    pub use_fast_model: bool,
    pub idle_defer_enabled: bool,
    pub idle_pause_secs: u32,
    pub approval_reminder_enabled: bool,
    pub approval_reminder_secs: u32,
    pub cooldown_secs: u32,
    pub merge_window_secs: u32,
    pub event_ttl_secs: u32,
    pub webhook_enabled: bool,
    pub webhook_port: u16,
    pub webhook_token: String,
    pub cli_sources: Vec<CliSourceConfig>,
    pub win_notify_enabled: bool,
    pub win_notify_apps: Vec<WinNotifyAppConfig>,
}

/// 常用桌面通知应用默认预设：
/// - 统一默认 `allow_cloud_tts = true`（沿用当前搭档音色，不再默认降级为本地 SAPI）；
/// - 分层隐私：聊天 IM（微信 / Teams / QQ / 飞书 / 钉钉）默认 `source_count_only` + `allow_cloud_summary = false`；
///   AI 工具（WorkBuddy / WorkBuddy AI / ChatGPT / Orca / Muse）默认 `summary_with_body` + `allow_cloud_summary = true`。
pub fn default_win_notify_apps() -> Vec<WinNotifyAppConfig> {
    vec![
        WinNotifyAppConfig::im_preset("Weixin", "微信", &["Weixin", "WeChat"]),
        WinNotifyAppConfig::im_preset(
            "MSTeams_8wekyb3d8bbwe!MSTeams",
            "Microsoft Teams",
            &["MSTeams_8wekyb3d8bbwe!MSTeams", "Teams"],
        ),
        WinNotifyAppConfig::im_preset("QQ", "QQ", &["QQ", "Tencent.QQ"]),
        WinNotifyAppConfig::im_preset(
            "Feishu",
            "飞书",
            &[
                "Feishu",
                "Lark",
                "Bytedance.Feishu",
                "com.bytedance.feishu",
                "com.electron.Feishu",
            ],
        ),
        WinNotifyAppConfig::im_preset("DingTalk", "钉钉", &["DingTalk", "DingTalkLauncher"]),
        WinNotifyAppConfig::tool_preset(
            "WorkBuddy.WorkBuddy",
            "WorkBuddy",
            &["WorkBuddy.WorkBuddy"],
        ),
        WinNotifyAppConfig::tool_preset(
            "WorkBuddy.WorkBuddyAI",
            "WorkBuddy AI",
            &["WorkBuddy.WorkBuddyAI"],
        ),
        WinNotifyAppConfig::tool_preset(
            "OpenAI.Codex_2p2nqsd0c76g0!App",
            "ChatGPT",
            &[
                "OpenAI.Codex_2p2nqsd0c76g0!App",
                "OpenAI.ChatGPT-Desktop_2p2nqsd0c76g0!App",
                "ChatGPT",
            ],
        ),
        WinNotifyAppConfig::tool_preset("com.stablyai.orca", "Orca", &["com.stablyai.orca", "Orca"]),
        WinNotifyAppConfig::tool_preset(
            "Facebook.Muse_8xx8rvfyw5nnt!App",
            "Muse",
            &["Facebook.Muse_8xx8rvfyw5nnt!App", "Muse"],
        ),
    ]
}

impl Default for AnnouncerConfig {
    fn default() -> Self {
        Self {
            version: 2,
            revision: 0,
            enabled: false,
            desktop_mode_enabled: true,
            verbosity: AnnouncerVerbosity::Normal,
            quiet_until: None,
            use_fast_model: true,
            idle_defer_enabled: false,
            idle_pause_secs: 2,
            approval_reminder_enabled: true,
            approval_reminder_secs: 60,
            cooldown_secs: 5,
            merge_window_secs: 1,
            event_ttl_secs: 120,
            webhook_enabled: false,
            webhook_port: ANNOUNCER_WEBHOOK_DEFAULT_PORT,
            webhook_token: String::new(),
            cli_sources: ANNOUNCER_CLI_IDS
                .iter()
                .map(|id| CliSourceConfig {
                    cli_id: (*id).into(),
                    enabled: true,
                })
                .collect(),
            win_notify_enabled: false,
            win_notify_apps: default_win_notify_apps(),
        }
    }
}

impl AnnouncerConfig {
    /// 补齐新增的固定 CLI 来源（如 `workbuddy` / `workbuddy_ai`），绝不覆盖用户已有条目。
    pub fn ensure_default_cli_sources(&mut self) {
        for cli_id in ANNOUNCER_CLI_IDS {
            if !self.cli_sources.iter().any(|s| s.cli_id == *cli_id) {
                self.cli_sources.push(CliSourceConfig {
                    cli_id: (*cli_id).into(),
                    enabled: true,
                });
            }
        }
    }

    /// 加载旧配置档时自动补齐新增的默认 CLI 来源、常用桌面通知软件预设及缺失 AUMID 候选，
    /// 并对纯旧版 `version < 2` 默认延迟参数做温和升级（绝不覆盖用户已有自定义开关与参数）。
    pub fn ensure_default_sources(&mut self) {
        self.ensure_default_cli_sources();
        for preset in default_win_notify_apps() {
            if let Some(existing) = self
                .win_notify_apps
                .iter_mut()
                .find(|existing| existing.app_id.eq_ignore_ascii_case(&preset.app_id))
            {
                for cand in preset.aumid_candidates {
                    if !existing
                        .aumid_candidates
                        .iter()
                        .any(|c| c.eq_ignore_ascii_case(&cand))
                    {
                        existing.aumid_candidates.push(cand);
                    }
                }
            } else {
                self.win_notify_apps.push(preset);
            }
        }
        if self.version < 2 {
            if self.idle_defer_enabled
                && self.idle_pause_secs == 5
                && self.merge_window_secs == 3
                && self.cooldown_secs == 20
            {
                self.idle_defer_enabled = false;
                self.idle_pause_secs = 2;
                self.merge_window_secs = 1;
                self.cooldown_secs = 5;
            }
            self.version = 2;
        }
    }

    /// 校验配置范围；任何越界都拒绝落盘，避免半损坏配置。
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.version == 0 {
            return Err("announcer_invalid_version");
        }
        if self.webhook_port == 0 {
            return Err("announcer_invalid_port");
        }
        if self.webhook_token.chars().count() > 128 {
            return Err("announcer_invalid_token");
        }
        if self.idle_pause_secs > 60
            || !(10..=600).contains(&self.approval_reminder_secs)
            || self.cooldown_secs > 300
            || self.merge_window_secs > 30
            || !(10..=600).contains(&self.event_ttl_secs)
        {
            return Err("announcer_invalid_timing");
        }
        let mut seen = std::collections::HashSet::new();
        for source in &self.cli_sources {
            if !ANNOUNCER_CLI_IDS.contains(&source.cli_id.as_str()) || !seen.insert(source.cli_id.as_str()) {
                return Err("announcer_invalid_cli_source");
            }
        }
        let mut seen_apps = std::collections::HashSet::new();
        for app in &self.win_notify_apps {
            if app.app_id.trim().is_empty()
                || app.app_id.chars().count() > 128
                || !seen_apps.insert(app.app_id.as_str())
            {
                return Err("announcer_invalid_win_app");
            }
        }
        Ok(())
    }

    /// 当前是否处于「安静」窗口（到期自动恢复原档，不需要额外状态）。
    pub fn quiet_active(&self, now_ms: i64) -> bool {
        self.quiet_until.is_some_and(|until| until > now_ms)
    }

    /// 有效详细度：安静窗口内按静音处理。
    pub fn effective_verbosity(&self, now_ms: i64) -> AnnouncerVerbosity {
        if self.quiet_active(now_ms) {
            AnnouncerVerbosity::Muted
        } else {
            self.verbosity
        }
    }

    pub fn cli_enabled(&self, cli_id: &str) -> bool {
        self.cli_sources
            .iter()
            .any(|s| s.cli_id == cli_id && s.enabled)
    }
}

/// Commands accepted by `jarvis-core` from any UI shell or plugin host.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "payload", rename_all = "snake_case")]
pub enum CoreCommand {
    BindOfflineGame { executable: Option<String>, name: String },
    InstallMusicdl,
    RefreshMcpServers,
    RefreshMcpServer { server_id: String },
    DisconnectMcpServer { server_id: String },
    MediaControl { action: MediaAction },
    PlayExternalSong { query: String, platform: Option<MediaPlatform> },
    RefreshMediaStatus,
    LaunchMusicdlDownload { query: String },
    SyncDownloadedSongs,
    OpenRecommendedPluginUrl { plugin_id: String },
    DetectDesktopPlugins,
    OpenDesktopPluginUrl { plugin_id: String },
    /// 用户在扩展页显式点击「一键安装」触发；不在 LLM 工具面暴露。
    InstallDesktopPlugin { plugin_id: String },
    DetectExternalAgents,
    DispatchExternalAgent(crate::tools::AgentRequest),
    RequestSaveBackup,
    OpenSaveBackups,
    ResolveToolApproval { task_id: String, accept: bool },
    CancelAgentTask { task_id: String },
    ListAgentTasks,
    StartSession,
    StopSession,
    UpdateAudioConfig(AudioConfig),
    UpdateWeatherCity(String),
    UpdatePersonaConfig(PersonaConfig),
    SaveCustomCompanion(CustomCompanion),
    UpdateAdvancedSettings {
        settings: AdvancedSettings,
        new_api_key: Option<String>,
        #[serde(default)]
        new_deepseek_api_key: Option<String>,
        #[serde(default)]
        new_tts_api_key: Option<String>,
        #[serde(default)]
        new_asr_api_key: Option<String>,
        #[serde(default)]
        bailian_voice_map_json: Option<String>,
    },
    ConfigureBailianTts {
        new_tts_api_key: Option<String>,
        voice_map_json: Option<String>,
        #[serde(default)]
        persona: Option<PersonaTone>,
    },
    InterruptSpeech,
    PreviewLocalSong { song_id: String },
    ClearConversation,
    OpenConversationArchive(u64),
    UpdatePlayerPreferences(String),
    DiceAuto(bool),
    DismissDice(u64),
    Dice(crate::pipeline::dice::Board),
    Continuity { revision:u64, game_id:String, action:String, #[serde(default)] progress:Option<String>, #[serde(default)] goal:Option<String> },
    ListMemories,
    AddMemory { text: String, kind: String },
    UpdateMemory { id: String, text: String, kind: String },
    DeleteMemory { id: String },
    PurgeMemories,
    CancelReminder(String),
    DeleteConversationArchive(u64),
    ResolveMemorySuggestion { id: String, accept: bool },
    AskTextQuestion {
        question: String,
        include_screenshot: bool,
        #[serde(default)]
        image_base64: Option<String>,
    },
    AskPreparationQuestion {
        request_id: String,
        question: String,
        #[serde(default)]
        history: Vec<[String; 2]>,
        #[serde(default)]
        report: Vec<[String; 2]>,
        #[serde(default)]
        speak: bool,
        #[serde(default)]
        local_fallback: Option<String>,
    },
    TestEarcon,
    TestScreenCapture,
    TestDeathTease,
    /// 旧客户端省略整个 payload，仍然试听当前出战搭档。
    PreviewPersonaVoice(Option<PersonaVoicePreview>),
    PrewarmPersonaVoiceCache,
    ClearPersonaVoiceCache,
    SyncSaveNow,
    ReloadKnowledgeBase,
    LaunchEldenRingMod,
    /// 不启动进程，只重新检查 worker / 模型 / 解释器是否存在（引导页「重新检测」）。
    ProbeLocalAsr,
    StartMicCheck { request_id: String },
    CancelMicCheck { request_id: String },
    ToggleMinecraftMod { file_name: String, enable: bool },
    GetSnapshotStatus,
    // ===== Announcer 窄命令（全通道播报官） =====
    AnnouncerGetState,
    AnnouncerUpdateConfig {
        expected_revision: u64,
        patch: serde_json::Value,
    },
    AnnouncerPreviewHookInstall {
        cli_id: String,
    },
    AnnouncerApplyHookInstall {
        cli_id: String,
        #[serde(default)]
        preview_id: Option<String>,
    },
    AnnouncerRemoveHookInstall {
        cli_id: String,
    },
    AnnouncerRequestWinNotifyAccess,
    AnnouncerRunWinNotifyDiagnostics,
    AnnouncerTestSpeak {
        #[serde(default)]
        sample_kind: String,
        #[serde(default)]
        text_override: Option<String>,
    },
    AnnouncerClearQueue,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MusicLyricSnapshot {
    pub active: bool,
    pub paused: bool,
    pub title: String,
    pub artist: String,
    pub current_line: String,
    pub next_line: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MicCheckPhase {
    Listening, Speaking, Recognizing, Passed, Mismatch, CloudSkipped,
    MissingModel, Unavailable, Silent, Weak, Noise, AsrFailed, Cancelled,
}

/// Real-time events pushed from `jarvis-core` to any subscribed shell/plugin host.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", content = "payload", rename_all = "snake_case")]
pub enum CoreEvent {
    PluginInstallStage { plugin_id: String, component: String },
    MicCheck {
        request_id: String,
        phase: MicCheckPhase,
        level: u8,
        peak: u8,
        remaining: u8,
        device: String,
    },
    SystemActivityAdded(SystemActivityItem),
    MinecraftPackChanged(crate::minecraft::modpack::Overview),
    McpStatusChanged { revision: u64, statuses: Vec<crate::tools::mcp::McpServerStatus> },
    MediaStatusChanged(MediaStatus),
    MusicLyricChanged(MusicLyricSnapshot),
    AgentTasksChanged {
        revision: u64,
        tasks: Vec<crate::tools::AgentTask>,
        pending: Option<crate::tools::PendingToolApproval>,
        detections: Vec<crate::tools::AgentDetection>,
    },
    PreparationAnswered {
        request_id: String,
        reply: Result<String, String>,
    },
    ConversationTurnsChanged(usize),
    ConversationChanged {
        conversation_revision: u64,
        conversation_turns: usize,
        conversation_archives: Vec<ConversationArchive>,
        recent_qa: Vec<QaEvidenceRecord>,
    },
    ConversationStorageFailed,
    ConversationStorageRecovered,
    MemorySuggestionChanged(Option<MemorySuggestion>),
    DiceAutoChanged(crate::pipeline::dice::auto::AutoStatus),
    AnnouncerStateChanged(Box<crate::pipeline::announcer::AnnouncerState>),
    DiceDismissed(u64),
    DiceChanged(crate::pipeline::dice::Report),
    ContinuityChanged(Option<GameNote>),
    ContinuityNotice { game_id:String, text:String },
    MemoriesChanged(Vec<MemoryItem>),
    RemindersChanged(Vec<PendingReminder>),
    PlayerPreferencesUpdated(String),
    QaPlaybackStarted {
        id: String,
        playback_start_ms: u32,
        #[serde(default)]
        fish_streaming: bool,
    },
    GameStateChanged(GameAttachStatus),
    SaveSynced {
        game_id: String,
        summary: String,
        synced_at_ms: u64,
    },
    TelemetryUpdated(Option<LiveTelemetrySnapshot>),
    VoicePhaseChanged {
        phase: VoicePhase,
        mic_level: f32,
    },
    DiagnosticsUpdated {
        hdr_tonemap_active: bool,
        coop_voice_active: bool,
        last_capture_summary: Option<String>,
        #[serde(default)]
        last_tts_notice: Option<String>,
        #[serde(default)]
        prewarm_cached_count: usize,
        #[serde(default)]
        prewarm_total_count: usize,
    },
    QaCompleted(QaEvidenceRecord),
    MediaChatUpdated(QaEvidenceRecord),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_persona_voice_accepts_with_and_without_persona() {
        for (json, expected) in [
            (
                serde_json::json!({"cmd": "preview_persona_voice", "payload": {"persona_id": "thanos_bro"}}),
                Some("thanos_bro"),
            ),
            (serde_json::json!({"cmd": "preview_persona_voice", "payload": {"persona_id": null}}), None),
            (serde_json::json!({"cmd": "preview_persona_voice", "payload": {}}), None),
            (serde_json::json!({"cmd": "preview_persona_voice", "payload": null}), None),
            (serde_json::json!({"cmd": "preview_persona_voice"}), None),
        ] {
            let command: CoreCommand = serde_json::from_value(json).unwrap();
            match command {
                CoreCommand::PreviewPersonaVoice(preview) => {
                    let persona_id = preview.and_then(|payload| payload.persona_id);
                    assert_eq!(persona_id.as_deref(), expected);
                }
                other => panic!("unexpected command: {other:?}"),
            }
        }

        assert_eq!(PersonaTone::from_id("glm_fox"), Some(PersonaTone::GlmFox));
        assert_eq!(PersonaTone::from_id("not_a_tone"), None);
    }

    #[test]
    fn legacy_song_library_defaults_catalog_status() {
        let info: LocalSongLibraryInfo = serde_json::from_str(
            r#"{"active_dir":null,"default_dir":null,"catalog_exists":false,"songs":[]}"#,
        ).unwrap();
        assert!(info.catalog_error.is_none());
        assert!(!info.fallback_filename_mode);
    }

    #[test]
    fn legacy_audio_config_defaults_bgm_and_preview_command_roundtrips() {
        let mut old = serde_json::to_value(AudioConfig::default()).unwrap();
        old.as_object_mut().unwrap().remove("bgm_volume_percent");
        assert_eq!(serde_json::from_value::<AudioConfig>(old).unwrap().bgm_volume_percent, 28);
        let command: CoreCommand = serde_json::from_str(r#"{"cmd":"preview_local_song","payload":{"song_id":"365_miles"}}"#).unwrap();
        assert!(matches!(&command, CoreCommand::PreviewLocalSong { song_id } if song_id == "365_miles"));
        assert_eq!(serde_json::to_value(command).unwrap()["cmd"], "preview_local_song");
    }

    #[test]
    fn voice_bindings_isolate_providers_without_overwriting() {
        let mut api = ApiProviderConfig::default();
        let fish_id = "0123456789abcdef0123456789abcdef";
        api.set_voice_override_for("fish-tts", "deepseek", fish_id);
        api.set_voice_override_for("openai-tts", "deepseek", "speech:alex");
        api.set_voice_override_for("bailian-tts", "deepseek", "cosyvoice-v3.5-plus-gm1");
        api.set_voice_override_for("minimax-tts", "deepseek", "female-yujie");

        assert_eq!(api.voice_override_for("fish-tts", "deepseek").as_deref(), Some(fish_id));
        assert_eq!(api.voice_override_for("openai-tts", "deepseek").as_deref(), Some("speech:alex"));
        assert_eq!(api.voice_override_for("bailian-tts", "deepseek").as_deref(), Some("cosyvoice-v3.5-plus-gm1"));
        assert_eq!(api.voice_override_for("minimax-tts", "deepseek").as_deref(), Some("female-yujie"));

        // Clearing one provider leaves all other providers intact
        api.set_voice_override_for("openai-tts", "deepseek", "");
        assert!(api.voice_override_for("openai-tts", "deepseek").is_none());
        assert_eq!(api.voice_override_for("fish-tts", "deepseek").as_deref(), Some(fish_id));
    }

    #[test]
    fn voice_bindings_prevent_cross_provider_leakage_and_keep_legacy_fallback() {
        let mut api = ApiProviderConfig::default();
        let fish_id = "abcdef0123456789abcdef0123456789";
        api.character_voice_overrides.insert("deepseek".into(), fish_id.into());
        api.character_voice_overrides.insert("claude".into(), "speech:claire".into());
        api.bailian_voice_ids.insert("deepseek".into(), "cosyvoice-v3.5-plus-legacy".into());

        // Legacy Fish 32-hex ID is readable for fish-tts, never leaked to openai/minimax
        assert_eq!(api.voice_override_for("fish-tts", "deepseek").as_deref(), Some(fish_id));
        assert!(api.voice_override_for("openai-tts", "deepseek").is_none());
        assert!(api.voice_override_for("minimax-tts", "deepseek").is_none());

        // Legacy speech: ID is readable for openai-tts, never leaked to fish-tts
        assert_eq!(api.voice_override_for("openai-tts", "claude").as_deref(), Some("speech:claire"));
        assert!(api.voice_override_for("fish-tts", "claude").is_none());

        // Legacy bailian_voice_ids fallback still works
        assert_eq!(
            api.voice_override_for("bailian-tts", "deepseek").as_deref(),
            Some("cosyvoice-v3.5-plus-legacy")
        );
    }

    #[test]
    fn migrates_deprecated_siliconflow_cosyvoice2_without_breaking_other_providers() {
        let mut legacy = ApiProviderConfig {
            tts_provider: "openai-tts".to_string(),
            tts_model: "FunAudioLLM/CosyVoice2-0.5B".to_string(),
            tts_voice: "FunAudioLLM/CosyVoice2-0.5B:bella".to_string(),
            base_url: "https://api.siliconflow.cn/v1".to_string(),
            asr_base_url: "https://api.siliconflow.cn/v1".to_string(),
            asr_model: "FunAudioLLM/SenseVoiceSmall".to_string(),
            ..ApiProviderConfig::default()
        };
        legacy.migrate_deprecated_cosyvoice2_tts();
        assert_eq!(legacy.tts_provider, "local-sapi");
        assert!(legacy.tts_model.is_empty());
        assert_eq!(legacy.tts_voice, "auto");
        assert_eq!(legacy.base_url, "https://api.siliconflow.cn/v1");
        assert_eq!(legacy.asr_model, "FunAudioLLM/SenseVoiceSmall");
        assert!(!legacy.migrate_deprecated_cosyvoice2_tts());
        legacy.tts_provider = "siliconflow".into();
        assert!(legacy.migrate_deprecated_cosyvoice2_tts());
        assert_eq!(legacy.tts_provider, "local-sapi");

        let mut custom_openai = ApiProviderConfig {
            tts_provider: "openai-tts".to_string(),
            tts_base_url: "https://speech.example.test/v1".to_string(),
            tts_model: "tts-1".to_string(),
            tts_voice: "alloy".to_string(),
            ..ApiProviderConfig::default()
        };
        custom_openai.migrate_deprecated_cosyvoice2_tts();
        assert_eq!(custom_openai.tts_provider, "openai-tts");
        assert_eq!(custom_openai.tts_model, "tts-1");
        assert_eq!(custom_openai.tts_voice, "alloy");
        custom_openai.tts_model = "FunAudioLLM/CosyVoice2-0.5B".into();
        assert!(!custom_openai.migrate_deprecated_cosyvoice2_tts());
        assert_eq!(custom_openai.tts_provider, "openai-tts");

        let mut bailian = ApiProviderConfig {
            tts_provider: "bailian-tts".to_string(),
            tts_model: "cosyvoice-v3.5-plus".to_string(),
            ..ApiProviderConfig::default()
        };
        bailian.migrate_deprecated_cosyvoice2_tts();
        assert_eq!(bailian.tts_provider, "bailian-tts");
        assert_eq!(bailian.tts_model, "cosyvoice-v3.5-plus");
        assert!(ApiProviderConfig::default().tts_model.is_empty());
    }

    #[test]
    fn retired_preset_uses_local_speech_without_moving_credentials_or_other_voices() {
        let mut api = ApiProviderConfig {
            tts_provider: "openai-tts".into(),
            tts_base_url: "https://api.siliconflow.cn/v1".into(),
            tts_api_key_configured: true,
            tts_model: "FunAudioLLM/CosyVoice2-0.5B".into(),
            ..ApiProviderConfig::default()
        };
        let bindings = api.character_voice_bindings.entry("openai-tts".into()).or_default();
        bindings.insert("one".into(), "FunAudioLLM/CosyVoice2-0.5B:alex".into());
        bindings.insert("two".into(), "coral".into());
        assert!(api.migrate_deprecated_cosyvoice2_tts());
        assert_eq!(api.tts_provider, "local-sapi");
        assert!(!api.tts_api_key_configured);
        assert!(api.tts_base_url.is_empty());
        assert!(!api.character_voice_bindings["openai-tts"].contains_key("one"));
        assert_eq!(api.character_voice_bindings["openai-tts"]["two"], "coral");
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingReminder {
    pub id: String,
    pub kind: String,
    pub text: String,
    pub due_at_ms: i64,
}

impl std::fmt::Debug for PendingReminder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingReminder").field("kind", &self.kind).finish_non_exhaustive()
    }
}
