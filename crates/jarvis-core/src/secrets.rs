use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use crate::brain::http::{is_siliconflow_api_url, parse_http_url};
use crate::protocol::{AdvancedSettings, ApiProviderConfig, AudioConfig, PersonaConfig};

pub(crate) const SILICONFLOW_API_URL: &str = "https://api.siliconflow.cn/v1";
pub(crate) const DEEPSEEK_API_URL: &str = "https://api.deepseek.com/v1";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PersistedConfig {
    pub audio_config: AudioConfig,
    pub persona_config: PersonaConfig,
    pub advanced_settings: AdvancedSettings,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mcp_auth_dpapi: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    announcer_webhook_token_dpapi: Option<Vec<u8>>,
    #[serde(default)]
    legacy_asr_endpoint: Option<String>,
    #[serde(default)]
    legacy_openai_tts_endpoint: Option<String>,
    /// 全通道播报官配置（全字段默认，旧档可直接加载）。
    #[serde(default)]
    pub announcer: crate::protocol::AnnouncerConfig,
}

static CONFIG_FILE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn app_config_dir() -> Result<PathBuf, String> {
    #[cfg(test)]
    {
        // Unit tests must never read user config, keys, or the real memory database.
        static NEXT: AtomicU64 = AtomicU64::new(0);
        thread_local! {
            static DIR: PathBuf = std::env::temp_dir().join(format!("gamemate-config-test-{}-{}",
                std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        }
        return Ok(DIR.with(Clone::clone));
    }
    #[cfg(not(test))]
    {
        let base = dirs::config_dir().ok_or_else(|| "Unable to resolve OS config directory".to_string())?;
        Ok(base.join("GameJarvis"))
    }
}

fn config_file_path() -> Result<PathBuf, String> {
    Ok(app_config_dir()?.join("config.json"))
}

fn api_key_file_path() -> Result<PathBuf, String> {
    Ok(app_config_dir()?.join("api_key.dpapi"))
}

fn tts_api_key_file_path() -> Result<PathBuf, String> {
    Ok(app_config_dir()?.join("tts_api_key.dpapi"))
}

fn endpoint_scope(url: &str) -> Option<String> {
    let url = parse_http_url(url).ok()?;
    let scheme = if url.is_https { "https" } else { "http" };
    Some(format!("{scheme}://{}:{}", url.host.to_ascii_lowercase(), url.port))
}

fn endpoint_key_path(kind: &str, base_url: &str) -> Result<PathBuf, String> {
    let scope = endpoint_scope(base_url).ok_or("Invalid API endpoint")?;
    let hash = Sha256::digest(scope.as_bytes());
    Ok(app_config_dir()?.join(format!("{kind}_api_key_{hash:x}.dpapi")))
}

fn is_masked_or_empty_secret(secret: &str) -> bool {
    let trimmed = secret.trim();
    trimmed.is_empty() || trimmed.chars().all(|c| matches!(c, '•' | '*' | '·'))
}

fn tts_provider_key_filename(provider: &str) -> &'static str {
    match provider.trim().to_ascii_lowercase().as_str() {
        "fish-tts" => "tts_api_key_fish.dpapi",
        "bailian-tts" => "tts_api_key_bailian.dpapi",
        "mimo-tts" => "tts_api_key_mimo.dpapi",
        "minimax-tts" => "tts_api_key_minimax.dpapi",
        "openai-tts" => "tts_api_key_openai.dpapi",
        _ => "tts_api_key.dpapi",
    }
}

fn uses_legacy_tts_key(provider: &str) -> bool {
    !provider.trim().eq_ignore_ascii_case("fish-tts")
        && !provider.trim().eq_ignore_ascii_case("bailian-tts")
}

fn llm_provider_key_filename(base_url: &str) -> &'static str {
    if crate::brain::http::is_siliconflow_api_url(base_url) {
        return "api_key_siliconflow.dpapi";
    }
    let lower = base_url.trim().to_ascii_lowercase();
    if lower.contains("generativelanguage.googleapis.com") {
        "api_key_gemini.dpapi"
    } else if lower.contains("api.deepseek.com") {
        "api_key_deepseek.dpapi"
    } else if lower.contains("api.openai.com") {
        "api_key_openai.dpapi"
    } else {
        "api_key_custom.dpapi"
    }
}

fn llm_provider_key_file_path(base_url: &str) -> Result<PathBuf, String> {
    Ok(app_config_dir()?.join(llm_provider_key_filename(base_url)))
}

fn legacy_key_matches_base_url(base_url: &str, key: &str) -> bool {
    let trimmed = key.trim();
    if is_masked_or_empty_secret(trimmed) || crate::brain::http::is_siliconflow_api_url(base_url) {
        return false;
    }
    let is_gemini_key = trimmed.starts_with("AIza");
    let is_gemini_url = base_url
        .trim()
        .to_ascii_lowercase()
        .contains("generativelanguage.googleapis.com");
    if is_gemini_url {
        is_gemini_key
    } else {
        !is_gemini_key
    }
}

fn tts_provider_key_file_path(provider: &str) -> Result<PathBuf, String> {
    Ok(app_config_dir()?.join(tts_provider_key_filename(provider)))
}

fn read_config() -> PersistedConfig {
    config_file_path()
        .ok()
        .map(|path| read_config_at(&path))
        .unwrap_or_default()
}

fn read_config_at(path: &Path) -> PersistedConfig {
    let mut cfg = fs::read_to_string(path).ok()
        .and_then(|raw| serde_json::from_str::<PersistedConfig>(&raw).ok())
        .unwrap_or_default();
    if let Some(secret) = cfg.mcp_auth_dpapi.as_ref()
        .and_then(|cipher| dpapi_decrypt_bytes(cipher).ok())
        .and_then(|plain| serde_json::from_slice::<crate::tools::mcp::McpConfig>(&plain).ok()) {
        cfg.advanced_settings.mcp = cfg.advanced_settings.mcp.preserving_auth(&secret);
    }
    if let Some(token) = cfg.announcer_webhook_token_dpapi.as_ref()
        .and_then(|cipher| dpapi_decrypt_bytes(cipher).ok())
        .and_then(|plain| String::from_utf8(plain).ok()) {
        cfg.announcer.webhook_token = token;
    }
    cfg.announcer.ensure_default_sources();
    cfg
}

/// 严格读取配置文件用于写前读改写：文件损坏或密文无法解密时直接报错，绝不静默用默认值覆盖原档。
fn read_config_strict_at(path: &Path) -> Result<PersistedConfig, String> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(PersistedConfig::default()),
        Err(e) => return Err(format!("read config.json failed: {e}")),
    };
    let mut cfg: PersistedConfig =
        serde_json::from_str(&raw).map_err(|e| format!("parse config.json failed: {e}"))?;
    if let Some(cipher) = cfg.mcp_auth_dpapi.as_ref() {
        let plain = dpapi_decrypt_bytes(cipher).map_err(|_| "mcp_auth_read_failed".to_string())?;
        let secret: crate::tools::mcp::McpConfig =
            serde_json::from_slice(&plain).map_err(|_| "mcp_auth_read_failed".to_string())?;
        cfg.advanced_settings.mcp = cfg.advanced_settings.mcp.preserving_auth(&secret);
    }
    if let Some(cipher) = cfg.announcer_webhook_token_dpapi.as_ref() {
        let plain =
            dpapi_decrypt_bytes(cipher).map_err(|_| "announcer_token_read_failed".to_string())?;
        let token =
            String::from_utf8(plain).map_err(|_| "announcer_token_read_failed".to_string())?;
        cfg.announcer.webhook_token = token;
    }
    cfg.announcer.ensure_default_sources();
    Ok(cfg)
}

/// 统一脱敏 + DPAPI 加密后原子落盘：MCP 凭据与播报官 webhook_token 均严禁以明文写入 config.json。
fn write_persisted_config_at(path: &Path, mut payload: PersistedConfig) -> Result<(), String> {
    payload.advanced_settings.mcp.validate().map_err(str::to_owned)?;
    payload.mcp_auth_dpapi = if payload.advanced_settings.mcp.sensitive_values().is_empty() {
        None
    } else {
        let plain =
            serde_json::to_vec(&payload.advanced_settings.mcp).map_err(|_| "mcp_auth_encode_failed")?;
        Some(dpapi_encrypt_bytes(&plain).map_err(|_| "mcp_auth_write_failed")?)
    };
    payload.advanced_settings.mcp = payload.advanced_settings.mcp.redacted();

    payload.announcer.validate().map_err(str::to_owned)?;
    let webhook_token = payload.announcer.webhook_token.trim().to_string();
    payload.announcer.webhook_token.clear();
    payload.announcer_webhook_token_dpapi = if webhook_token.is_empty() {
        None
    } else {
        Some(
            dpapi_encrypt_bytes(webhook_token.as_bytes())
                .map_err(|_| "announcer_token_write_failed")?,
        )
    };

    let json =
        serde_json::to_string_pretty(&payload).map_err(|e| format!("serialize config failed: {e}"))?;
    replace_file(path, json.as_bytes()).map_err(|e| format!("write config.json failed: {e}"))
}

fn legacy_asr_endpoint(config: &PersistedConfig) -> &str {
    config.legacy_asr_endpoint.as_deref().unwrap_or(&config.advanced_settings.api.asr_base_url)
}

fn legacy_openai_tts_endpoint(config: &PersistedConfig) -> Option<&str> {
    config.legacy_openai_tts_endpoint.as_deref().or_else(|| {
        let api = &config.advanced_settings.api;
        (api.tts_provider == "openai-tts").then(|| openai_tts_endpoint(api))
    })
}

fn openai_tts_endpoint(api: &ApiProviderConfig) -> &str {
    if api.tts_base_url.trim().is_empty() {
        &api.base_url
    } else {
        &api.tts_base_url
    }
}

pub(crate) fn refresh_api_key_status(api: &mut ApiProviderConfig) {
    api.api_key_configured = has_api_key_for_base_url(&api.base_url);
    api.tts_api_key_configured = match api.tts_provider.as_str() {
        "edge-tts" | "local-sapi" => false,
        "openai-tts" => load_openai_tts_key(openai_tts_endpoint(api), &api.base_url).is_some(),
        provider => has_tts_api_key_for_provider(provider),
    };
    api.asr_api_key_configured = load_cloud_asr_key(&api.asr_base_url, &api.base_url).is_some();
    api.siliconflow_key_configured = has_api_key_for_base_url(SILICONFLOW_API_URL);
    api.deepseek_key_configured = matches!(load_registered_api_key(DEEPSEEK_API_URL), Ok(Some(key)) if !is_masked_or_empty_secret(&key));
}

pub fn load_persisted_state() -> PersistedConfig {
    let mut cfg = read_config();
    cfg.persona_config.normalize_selection();
    cfg.advanced_settings.api.migrate_deprecated_cosyvoice2_tts();
    refresh_api_key_status(&mut cfg.advanced_settings.api);
    cfg
}

mod settings_commit;
pub(crate) use settings_commit::commit_settings;

fn save_config_at(
    path: &Path,
    audio: &AudioConfig,
    persona: &PersonaConfig,
    advanced: &AdvancedSettings,
) -> Result<(), String> {
    let _guard = CONFIG_FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut sanitized_advanced = advanced.clone();
    sanitized_advanced.api.migrate_deprecated_cosyvoice2_tts();
    refresh_api_key_status(&mut sanitized_advanced.api);

    let previous = read_config_strict_at(path)?;
    sanitized_advanced.mcp = sanitized_advanced.mcp.preserving_auth(&previous.advanced_settings.mcp);
    let payload = PersistedConfig {
        audio_config: audio.clone(),
        persona_config: persona.clone(),
        advanced_settings: sanitized_advanced,
        mcp_auth_dpapi: None,
        announcer_webhook_token_dpapi: None,
        legacy_asr_endpoint: Some(legacy_asr_endpoint(&previous).to_string()),
        legacy_openai_tts_endpoint: Some(legacy_openai_tts_endpoint(&previous).unwrap_or("").to_string()),
        announcer: previous.announcer,
    };
    write_persisted_config_at(path, payload)
}

pub fn save_config(
    audio: &AudioConfig,
    persona: &PersonaConfig,
    advanced: &AdvancedSettings,
) -> Result<(), String> {
    save_config_at(&config_file_path()?, audio, persona, advanced)
}

fn save_announcer_config_at(
    path: &Path,
    cfg: &crate::protocol::AnnouncerConfig,
) -> Result<(), String> {
    cfg.validate().map_err(str::to_owned)?;
    let _guard = CONFIG_FILE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut payload = read_config_strict_at(path)?;
    payload.announcer = cfg.clone();
    write_persisted_config_at(path, payload)
}

/// 原子保存播报官配置到主配置档（保留其余字段与 MCP 密文；坏档报错拒写，零明文落盘）。
pub(crate) fn save_announcer_config(cfg: &crate::protocol::AnnouncerConfig) -> Result<(), String> {
    save_announcer_config_at(&config_file_path()?, cfg)
}

pub(crate) fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(0);

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let nonce = NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_extension(format!("{}-{nonce}.tmp", std::process::id()));
    let result = (|| {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

pub fn has_api_key() -> bool {
    matches!(load_api_key_dpapi(), Ok(Some(k)) if !k.trim().is_empty())
}

/// Read existing credential stores for desktop result masking; never persist or log values.
pub(crate) fn desktop_output_secrets(api: &ApiProviderConfig) -> Vec<String> {
    let mut values = Vec::new();
    for url in [&*api.base_url, SILICONFLOW_API_URL, DEEPSEEK_API_URL, "https://api.openai.com/v1", "https://generativelanguage.googleapis.com/v1beta"] {
        if let Ok(Some(value)) = load_api_key_for_base_url_dpapi(url) { values.push(value); }
    }
    for provider in ["fish-tts", "bailian-tts", "mimo-tts", "minimax-tts", "openai-tts"] {
        if let Ok(Some(value)) = load_tts_api_key_for_provider_dpapi(provider) { values.push(value); }
    }
    values.extend(load_cloud_asr_key(&api.asr_base_url, &api.base_url));
    values.extend(load_openai_tts_key(&api.tts_base_url, &api.base_url));
    values
}

pub fn has_api_key_for_base_url(base_url: &str) -> bool {
    matches!(
        load_api_key_for_base_url_dpapi(base_url),
        Ok(Some(k)) if !is_masked_or_empty_secret(&k)
    )
}

pub fn has_tts_api_key() -> bool {
    matches!(load_tts_api_key_dpapi(), Ok(Some(k)) if !is_masked_or_empty_secret(&k))
}

pub fn has_tts_api_key_for_provider(provider: &str) -> bool {
    matches!(
        load_tts_api_key_for_provider_dpapi(provider),
        Ok(Some(k)) if !is_masked_or_empty_secret(&k)
    )
}

pub fn save_api_key_dpapi(secret: &str) -> Result<(), String> {
    let trimmed = secret.trim();
    if is_masked_or_empty_secret(trimmed) {
        return Err("API Key cannot be empty or masked placeholder".to_string());
    }
    let dir = app_config_dir()?;
    fs::create_dir_all(&dir).map_err(|e| format!("create config dir failed: {e}"))?;
    let encrypted = dpapi_encrypt_bytes(trimmed.as_bytes())?;
    fs::write(api_key_file_path()?, encrypted).map_err(|e| format!("write api_key.dpapi failed: {e}"))?;
    Ok(())
}

pub fn load_api_key_dpapi() -> Result<Option<String>, String> {
    let path = api_key_file_path()?;
    if !path.exists() {
        return Ok(None);
    }
    let cipher = fs::read(&path).map_err(|e| format!("read api_key.dpapi failed: {e}"))?;
    if cipher.is_empty() {
        return Ok(None);
    }
    let plain = dpapi_decrypt_bytes(&cipher)?;
    let key = String::from_utf8(plain).map_err(|e| format!("UTF-8 decode failed: {e}"))?;
    Ok(Some(key))
}

pub fn save_api_key_for_base_url_dpapi(base_url: &str, secret: &str) -> Result<(), String> {
    let trimmed = secret.trim();
    if is_masked_or_empty_secret(trimmed) {
        return Err("API Key cannot be empty or masked placeholder".to_string());
    }
    let dir = app_config_dir()?;
    fs::create_dir_all(&dir).map_err(|e| format!("create config dir failed: {e}"))?;
    let encrypted = dpapi_encrypt_bytes(trimmed.as_bytes())?;
    let path = llm_provider_key_file_path(base_url)?;
    replace_file(&path, &encrypted).map_err(|e| format!("write {} failed: {e}", path.display()))?;
    Ok(())
}

pub fn load_api_key_for_base_url_dpapi(base_url: &str) -> Result<Option<String>, String> {
    if let Some(key) = load_registered_api_key(base_url)? {
        return Ok(Some(key));
    }
    if let Some(legacy) = load_api_key_dpapi()? {
        if legacy_key_matches_base_url(base_url, &legacy) {
            return Ok(Some(legacy));
        }
    }
    Ok(None)
}

pub(crate) fn load_registered_api_key(base_url: &str) -> Result<Option<String>, String> {
    let path = llm_provider_key_file_path(base_url)?;
    if path.exists() {
        let cipher = fs::read(&path).map_err(|e| format!("read {} failed: {e}", path.display()))?;
        if !cipher.is_empty() {
            let plain = dpapi_decrypt_bytes(&cipher)?;
            let key = String::from_utf8(plain).map_err(|e| format!("UTF-8 decode failed: {e}"))?;
            return Ok(Some(key));
        }
    }
    Ok(None)
}

pub fn save_asr_api_key_dpapi(base_url: &str, secret: &str) -> Result<(), String> {
    save_endpoint_key("asr", base_url, secret)
}

pub(crate) fn save_openai_tts_key(api: &ApiProviderConfig, secret: &str) -> Result<(), String> {
    save_endpoint_key("tts", openai_tts_endpoint(api), secret)
}

fn save_endpoint_key(kind: &str, base_url: &str, secret: &str) -> Result<(), String> {
    let trimmed = secret.trim();
    if is_masked_or_empty_secret(trimmed) {
        return Err("API Key cannot be empty or masked placeholder".to_string());
    }
    let dir = app_config_dir()?;
    fs::create_dir_all(&dir).map_err(|e| format!("create config dir failed: {e}"))?;
    let encrypted = dpapi_encrypt_bytes(trimmed.as_bytes())?;
    replace_file(&endpoint_key_path(kind, base_url)?, &encrypted)
        .map_err(|e| format!("write voice API Key failed: {e}"))?;
    Ok(())
}

fn load_voice_api_key_file(path: &Path) -> Result<Option<String>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let cipher = fs::read(path).map_err(|e| format!("read ASR key failed: {e}"))?;
    if cipher.is_empty() {
        return Ok(None);
    }
    let plain = dpapi_decrypt_bytes(&cipher)?;
    let key = String::from_utf8(plain).map_err(|e| format!("UTF-8 decode failed: {e}"))?;
    Ok(Some(key))
}

pub(crate) fn load_cloud_asr_key(asr_url: &str, llm_url: &str) -> Option<String> {
    let scope = endpoint_scope(asr_url)?;
    let read_asr_key = |path: PathBuf| {
        load_voice_api_key_file(&path).ok().flatten().filter(|key| !is_masked_or_empty_secret(key))
    };
    if let Some(key) = endpoint_key_path("asr", asr_url).ok().and_then(read_asr_key) {
        return Some(key);
    }
    if endpoint_scope(legacy_asr_endpoint(&read_config())).as_deref() == Some(&scope) {
        if let Some(key) = app_config_dir().ok().and_then(|dir| read_asr_key(dir.join("asr_api_key.dpapi"))) {
            return Some(key);
        }
    }
    load_shared_voice_key(asr_url, llm_url, &scope)
}

pub(crate) fn load_openai_tts_key(tts_url: &str, llm_url: &str) -> Option<String> {
    let scope = endpoint_scope(tts_url)?;
    if let Some(key) = endpoint_key_path("tts", tts_url).ok()
        .and_then(|path| load_voice_api_key_file(&path).ok().flatten())
        .filter(|key| !is_masked_or_empty_secret(key))
    {
        return Some(key);
    }
    if legacy_openai_tts_endpoint(&read_config()).and_then(endpoint_scope).as_deref() == Some(&scope) {
        if let Ok(Some(key)) = load_tts_api_key_for_provider_dpapi("openai-tts") {
            if !is_masked_or_empty_secret(&key) {
                return Some(key);
            }
        }
    }
    load_shared_voice_key(tts_url, llm_url, &scope)
}

fn shared_voice_key_url<'a>(voice_url: &str, llm_url: &'a str, scope: &str) -> Option<&'a str> {
    if is_siliconflow_api_url(voice_url) {
        Some(SILICONFLOW_API_URL)
    } else {
        (endpoint_scope(llm_url).as_deref() == Some(scope)).then_some(llm_url)
    }
}

fn load_shared_voice_key(voice_url: &str, llm_url: &str, scope: &str) -> Option<String> {
    let shared_url = shared_voice_key_url(voice_url, llm_url, scope)?;
    load_api_key_for_base_url_dpapi(shared_url)
        .ok()
        .flatten()
        .filter(|key| !is_masked_or_empty_secret(key))
}

pub fn save_tts_api_key_dpapi(secret: &str) -> Result<(), String> {
    let trimmed = secret.trim();
    if is_masked_or_empty_secret(trimmed) {
        return Err("TTS API Key cannot be empty or masked placeholder".to_string());
    }
    let dir = app_config_dir()?;
    fs::create_dir_all(&dir).map_err(|e| format!("create config dir failed: {e}"))?;
    let encrypted = dpapi_encrypt_bytes(trimmed.as_bytes())?;
    fs::write(tts_api_key_file_path()?, encrypted)
        .map_err(|e| format!("write tts_api_key.dpapi failed: {e}"))?;
    Ok(())
}

pub fn load_tts_api_key_dpapi() -> Result<Option<String>, String> {
    let path = tts_api_key_file_path()?;
    if !path.exists() {
        return Ok(None);
    }
    let cipher = fs::read(&path).map_err(|e| format!("read tts_api_key.dpapi failed: {e}"))?;
    if cipher.is_empty() {
        return Ok(None);
    }
    let plain = dpapi_decrypt_bytes(&cipher)?;
    let key = String::from_utf8(plain).map_err(|e| format!("UTF-8 decode failed: {e}"))?;
    Ok(Some(key))
}

pub fn save_tts_api_key_for_provider_dpapi(provider: &str, secret: &str) -> Result<(), String> {
    let trimmed = secret.trim();
    if is_masked_or_empty_secret(trimmed) {
        return Err("TTS API Key cannot be empty or masked placeholder".to_string());
    }
    let dir = app_config_dir()?;
    fs::create_dir_all(&dir).map_err(|e| format!("create config dir failed: {e}"))?;
    let encrypted = dpapi_encrypt_bytes(trimmed.as_bytes())?;
    let path = tts_provider_key_file_path(provider)?;
    replace_file(&path, &encrypted)
        .map_err(|e| format!("write {} failed: {e}", path.display()))?;
    if uses_legacy_tts_key(provider) {
        if let Ok(legacy) = tts_api_key_file_path() {
            if !legacy.exists() {
                let _ = save_tts_api_key_dpapi(trimmed);
            }
        }
    }
    Ok(())
}

pub fn load_tts_api_key_for_provider_dpapi(provider: &str) -> Result<Option<String>, String> {
    let path = tts_provider_key_file_path(provider)?;
    if path.exists() {
        let cipher = fs::read(&path).map_err(|e| format!("read {} failed: {e}", path.display()))?;
        if !cipher.is_empty() {
            let plain = dpapi_decrypt_bytes(&cipher)?;
            let key = String::from_utf8(plain).map_err(|e| format!("UTF-8 decode failed: {e}"))?;
            if !is_masked_or_empty_secret(&key) {
                return Ok(Some(key));
            }
        }
    }
    // Fish and Bailian only authenticate with the key explicitly configured for that provider.
    if !uses_legacy_tts_key(provider) {
        return Ok(None);
    }
    load_tts_api_key_dpapi()
}

#[cfg(windows)]
pub fn dpapi_encrypt_bytes(plain: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    if plain.is_empty() {
        return Ok(Vec::new());
    }

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: plain.len() as u32,
        pbData: plain.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pbData.is_null() {
        return Err("Windows DPAPI CryptProtectData failed".to_string());
    }

    let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    let result = slice.to_vec();
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    Ok(result)
}

#[cfg(windows)]
pub fn dpapi_decrypt_bytes(cipher: &[u8]) -> Result<Vec<u8>, String> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    if cipher.is_empty() {
        return Ok(Vec::new());
    }

    let in_blob = CRYPT_INTEGER_BLOB {
        cbData: cipher.len() as u32,
        pbData: cipher.as_ptr() as *mut u8,
    };
    let mut out_blob = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pbData.is_null() {
        return Err("Windows DPAPI CryptUnprotectData failed".to_string());
    }

    let slice = unsafe { std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize) };
    let result = slice.to_vec();
    unsafe {
        LocalFree(out_blob.pbData as _);
    }
    Ok(result)
}

#[cfg(not(windows))]
pub fn dpapi_encrypt_bytes(plain: &[u8]) -> Result<Vec<u8>, String> {
    Ok(plain.to_vec())
}

#[cfg(not(windows))]
pub fn dpapi_decrypt_bytes(cipher: &[u8]) -> Result<Vec<u8>, String> {
    Ok(cipher.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_credentials_atomic_dpapi_roundtrip_redacted_edit_and_target_change() {
        let mut settings=AdvancedSettings::default();
        settings.mcp=crate::tools::mcp::tests::config();
        settings.mcp.servers[0].transport=crate::tools::mcp::McpTransport::StreamableHttp {url:"https://fixture.invalid/mcp".into(),headers:std::collections::BTreeMap::from([("X-Token".into(),"mcp-persisted-fixture-secret".into())])};
        save_config(&AudioConfig::default(),&PersonaConfig::default(),&settings).unwrap();
        let path=config_file_path().unwrap();let raw=fs::read_to_string(&path).unwrap();
        #[cfg(windows)] assert!(!raw.contains("mcp-persisted-fixture-secret"));
        assert_eq!(read_config().advanced_settings.mcp,settings.mcp);
        let mut redacted=settings.clone();redacted.mcp=redacted.mcp.redacted();redacted.mcp.servers[0].name="renamed".into();
        save_config(&AudioConfig::default(),&PersonaConfig::default(),&redacted).unwrap();assert_eq!(read_config().advanced_settings.mcp.sensitive_values(),["mcp-persisted-fixture-secret"]);
        if let crate::tools::mcp::McpTransport::StreamableHttp {url,..}=&mut redacted.mcp.servers[0].transport {*url="https://other.invalid/mcp".into();}
        save_config(&AudioConfig::default(),&PersonaConfig::default(),&redacted).unwrap();assert!(read_config().advanced_settings.mcp.sensitive_values().is_empty());
        fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn announcer_save_preserves_mcp_dpapi_encrypts_webhook_token_and_rejects_corrupt_config() {
        let dir = std::env::temp_dir().join(format!(
            "gamemate-announcer-secrets-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");

        // 1) 写入 MCP 假凭据，再保存播报配置（含 webhook_token）。
        let mut settings = AdvancedSettings::default();
        settings.mcp = crate::tools::mcp::tests::config();
        settings.mcp.servers[0].transport = crate::tools::mcp::McpTransport::StreamableHttp {
            url: "https://fixture.invalid/mcp".into(),
            headers: std::collections::BTreeMap::from([(
                "X-Token".into(),
                "mcp-secret-must-never-be-plaintext".into(),
            )]),
        };
        save_config_at(&path, &AudioConfig::default(), &PersonaConfig::default(), &settings).unwrap();

        let mut ann = crate::protocol::AnnouncerConfig::default();
        ann.enabled = true;
        ann.webhook_enabled = true;
        ann.webhook_token = "wh-secret-token-must-be-dpapi-012345".into();
        save_announcer_config_at(&path, &ann).unwrap();

        let raw = fs::read_to_string(&path).unwrap();
        #[cfg(windows)]
        {
            assert!(!raw.contains("mcp-secret-must-never-be-plaintext"), "MCP 凭据严禁明文回写磁盘");
            assert!(!raw.contains("wh-secret-token-must-be-dpapi-012345"), "webhook_token 严禁明文写入磁盘");
        }
        let loaded = read_config_at(&path);
        assert_eq!(loaded.advanced_settings.mcp.sensitive_values(), ["mcp-secret-must-never-be-plaintext"]);
        assert_eq!(loaded.announcer.webhook_token, "wh-secret-token-must-be-dpapi-012345");

        // 2) 普通改设置不破坏播报官 webhook_token 密文且不写明文。
        let mut redacted = settings.clone();
        redacted.mcp = redacted.mcp.redacted();
        redacted.player_preferences = "更新偏好".into();
        save_config_at(&path, &AudioConfig::default(), &PersonaConfig::default(), &redacted).unwrap();
        let raw2 = fs::read_to_string(&path).unwrap();
        #[cfg(windows)]
        {
            assert!(!raw2.contains("mcp-secret-must-never-be-plaintext"));
            assert!(!raw2.contains("wh-secret-token-must-be-dpapi-012345"));
        }
        let loaded2 = read_config_at(&path);
        assert_eq!(loaded2.announcer.webhook_token, "wh-secret-token-must-be-dpapi-012345");
        assert_eq!(loaded2.advanced_settings.mcp.sensitive_values(), ["mcp-secret-must-never-be-plaintext"]);

        // 3) 兼容旧明文 webhook_token 迁移：读入后再次保存，磁盘不再留明文。
        let mut legacy = PersistedConfig::default();
        legacy.announcer.webhook_token = "legacy-plaintext-webhook-token-9999".into();
        fs::write(&path, serde_json::to_string_pretty(&legacy).unwrap()).unwrap();
        let migrated = read_config_at(&path);
        assert_eq!(migrated.announcer.webhook_token, "legacy-plaintext-webhook-token-9999");
        save_announcer_config_at(&path, &migrated.announcer).unwrap();
        let raw3 = fs::read_to_string(&path).unwrap();
        #[cfg(windows)]
        assert!(!raw3.contains("legacy-plaintext-webhook-token-9999"));
        assert_eq!(read_config_at(&path).announcer.webhook_token, "legacy-plaintext-webhook-token-9999");

        // 4) 并发保存常规设置与播报设置：双边凭据完整保留、零明文、无文件损坏。
        save_config_at(&path, &AudioConfig::default(), &PersonaConfig::default(), &settings).unwrap();
        save_announcer_config_at(&path, &ann).unwrap();
        let p1 = path.clone();
        let p2 = path.clone();
        let s1 = redacted.clone();
        let a1 = ann.clone();
        let t1 = std::thread::spawn(move || {
            for i in 0..8 {
                let mut s = s1.clone();
                s.player_preferences = format!("pref-{i}");
                save_config_at(&p1, &AudioConfig::default(), &PersonaConfig::default(), &s).unwrap();
            }
        });
        let t2 = std::thread::spawn(move || {
            for i in 0..8 {
                let mut a = a1.clone();
                a.cooldown_secs = 10 + i;
                save_announcer_config_at(&p2, &a).unwrap();
            }
        });
        t1.join().unwrap();
        t2.join().unwrap();
        let after_conc = read_config_at(&path);
        assert_eq!(after_conc.advanced_settings.mcp.sensitive_values(), ["mcp-secret-must-never-be-plaintext"]);
        assert_eq!(after_conc.announcer.webhook_token, "wh-secret-token-must-be-dpapi-012345");
        let raw_conc = fs::read_to_string(&path).unwrap();
        #[cfg(windows)]
        {
            assert!(!raw_conc.contains("mcp-secret-must-never-be-plaintext"));
            assert!(!raw_conc.contains("wh-secret-token-must-be-dpapi-012345"));
        }

        // 5) 坏档直接报错拒写，绝不静默覆盖原文件。
        fs::write(&path, "{ corrupt json !!!").unwrap();
        assert!(save_announcer_config_at(&path, &ann).is_err());
        assert!(save_config_at(&path, &AudioConfig::default(), &PersonaConfig::default(), &redacted).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ corrupt json !!!");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn onboarding_missing_config_uses_siliconflow_without_creating_files() {
        let root = std::env::temp_dir().join(format!("gamemate-new-config-{}", std::process::id()));
        let path = root.join("missing-config.json");
        assert!(!path.exists());
        let loaded = read_config_at(&path);
        assert_eq!(loaded.advanced_settings.api.base_url, SILICONFLOW_API_URL);
        assert_eq!(loaded.advanced_settings.api.vision_model, "deepseek-ai/DeepSeek-V4.1-Flash");
        assert!(!loaded.advanced_settings.api.api_key_configured);
        assert!(!path.exists());
    }

    #[test]
    fn onboarding_saved_provider_and_keys_are_not_overwritten() {
        let root = std::env::temp_dir().join(format!("gamemate-saved-config-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("config.json");
        let key_path = root.join("api_key.dpapi");
        let key_bytes = b"opaque-test-key-do-not-rewrite";
        fs::write(&key_path, key_bytes).unwrap();
        for (url, model) in [(DEEPSEEK_API_URL, "saved-deepseek-model"),
            ("https://example.invalid/v1", "saved-custom-model"),
            (SILICONFLOW_API_URL, "saved-siliconflow-model")] {
            let mut previous = PersistedConfig::default();
            previous.advanced_settings.api.base_url = url.into();
            previous.advanced_settings.api.vision_model = model.into();
            previous.advanced_settings.api.tts_provider = "fish-tts".into();
            previous.advanced_settings.player_preferences = "保留我的偏好".into();
            let bytes = serde_json::to_vec(&previous).unwrap();
            fs::write(&path, &bytes).unwrap();
            let loaded = read_config_at(&path);
            assert_eq!(serde_json::to_value(&loaded).unwrap(), serde_json::to_value(&previous).unwrap());
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert_eq!(fs::read(&key_path).unwrap(), key_bytes);
        }
        fs::remove_file(path).unwrap();
        fs::remove_file(key_path).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn shares_siliconflow_by_service_and_keeps_other_origins_isolated() {
        let shared = |voice_url, chat_url| {
            let scope = endpoint_scope(voice_url).unwrap();
            shared_voice_key_url(voice_url, chat_url, &scope)
        };
        let openai = "https://api.openai.com/v1";
        assert_eq!(shared(SILICONFLOW_API_URL, DEEPSEEK_API_URL), Some(SILICONFLOW_API_URL));
        assert_eq!(shared("https://api.siliconflow.cn:443/alternate", openai), Some(SILICONFLOW_API_URL));
        assert_eq!(shared("http://api.siliconflow.cn/v1", SILICONFLOW_API_URL), None);
        assert_eq!(shared("https://api.siliconflow.cn:8443/v1", SILICONFLOW_API_URL), None);
        assert_eq!(shared("https://api.siliconflow.cn.example.com/v1", SILICONFLOW_API_URL), None);
        assert_eq!(shared(openai, SILICONFLOW_API_URL), None);
        assert_eq!(shared(openai, "https://api.openai.com:443/v1"), Some("https://api.openai.com:443/v1"));
    }

    #[test]
    fn binds_legacy_voice_keys_to_the_saved_endpoints() {
        let mut config = PersistedConfig::default();
        config.advanced_settings.api.asr_base_url = "https://api.groq.com/openai/v1".into();
        config.advanced_settings.api.tts_provider = "openai-tts".into();
        config.advanced_settings.api.tts_base_url = "https://api.openai.com/v1".into();
        assert_eq!(legacy_asr_endpoint(&config), "https://api.groq.com/openai/v1");
        assert_eq!(legacy_openai_tts_endpoint(&config), Some("https://api.openai.com/v1"));

        config.legacy_asr_endpoint = Some(legacy_asr_endpoint(&config).into());
        config.legacy_openai_tts_endpoint = legacy_openai_tts_endpoint(&config).map(str::to_string);
        config.advanced_settings.api.asr_base_url = SILICONFLOW_API_URL.into();
        config.advanced_settings.api.tts_base_url = SILICONFLOW_API_URL.into();
        let restored: PersistedConfig = serde_json::from_value(serde_json::to_value(config).unwrap()).unwrap();
        assert_eq!(legacy_asr_endpoint(&restored), "https://api.groq.com/openai/v1");
        assert_eq!(legacy_openai_tts_endpoint(&restored), Some("https://api.openai.com/v1"));
    }

    #[test]
    fn dpapi_encrypt_decrypt_roundtrip() {
        let secret = b"sk-test-game-jarvis-dpapi-roundtrip-12345";
        let encrypted = dpapi_encrypt_bytes(secret).expect("DPAPI encrypt should succeed");
        assert_ne!(encrypted, secret);
        let decrypted = dpapi_decrypt_bytes(&encrypted).expect("DPAPI decrypt should succeed");
        assert_eq!(decrypted.as_slice(), secret);
    }

    #[test]
    fn rejects_masked_or_empty_secrets_and_scopes_tts_filenames() {
        assert!(is_masked_or_empty_secret(""));
        assert!(is_masked_or_empty_secret("   "));
        assert!(is_masked_or_empty_secret("••••••••"));
        assert!(is_masked_or_empty_secret("******"));
        assert!(!is_masked_or_empty_secret("fa-real-fish-key-123"));

        assert_eq!(tts_provider_key_filename("fish-tts"), "tts_api_key_fish.dpapi");
        assert_eq!(tts_provider_key_filename("bailian-tts"), "tts_api_key_bailian.dpapi");
        assert!(!uses_legacy_tts_key("bailian-tts"));
        assert_eq!(tts_provider_key_filename("mimo-tts"), "tts_api_key_mimo.dpapi");
        assert_eq!(
            tts_provider_key_filename("minimax-tts"),
            "tts_api_key_minimax.dpapi"
        );
    }

    #[test]
    fn scopes_llm_key_filenames_and_guards_legacy_gemini_key() {
        assert_eq!(
            llm_provider_key_filename("https://generativelanguage.googleapis.com/v1beta/openai"),
            "api_key_gemini.dpapi"
        );
        assert_eq!(
            llm_provider_key_filename("https://api.deepseek.com/v1"),
            "api_key_deepseek.dpapi"
        );
        assert_eq!(
            llm_provider_key_filename("https://api.siliconflow.cn/v1"),
            "api_key_siliconflow.dpapi"
        );
        assert_eq!(
            llm_provider_key_filename("https://api.siliconflow.cn.example.com/v1"),
            "api_key_custom.dpapi"
        );
        assert!(!legacy_key_matches_base_url(
            "https://api.siliconflow.cn/v1",
            "sk-deepseek-key"
        ));
        assert_eq!(
            llm_provider_key_filename("https://api.openai.com/v1"),
            "api_key_openai.dpapi"
        );
        assert_eq!(
            llm_provider_key_filename("http://127.0.0.1:11434/v1"),
            "api_key_custom.dpapi"
        );

        assert!(legacy_key_matches_base_url(
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "AIzaSyDummyGeminiKey"
        ));
        assert!(!legacy_key_matches_base_url(
            "https://api.deepseek.com/v1",
            "AIzaSyDummyGeminiKey"
        ));
        assert!(legacy_key_matches_base_url(
            "https://api.deepseek.com/v1",
            "sk-deepseek-key"
        ));
        assert!(!legacy_key_matches_base_url(
            "https://generativelanguage.googleapis.com/v1beta/openai",
            "sk-deepseek-key"
        ));
    }
}
