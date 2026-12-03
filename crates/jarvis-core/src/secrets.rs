use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::protocol::{AdvancedSettings, AudioConfig, PersonaConfig};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PersistedConfig {
    pub audio_config: AudioConfig,
    pub persona_config: PersonaConfig,
    pub advanced_settings: AdvancedSettings,
}

fn app_config_dir() -> Result<PathBuf, String> {
    let base = dirs::config_dir().ok_or_else(|| "Unable to resolve OS config directory".to_string())?;
    Ok(base.join("GameJarvis"))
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

fn asr_api_key_file_path() -> Result<PathBuf, String> {
    Ok(app_config_dir()?.join("asr_api_key.dpapi"))
}

fn is_masked_or_empty_secret(secret: &str) -> bool {
    let trimmed = secret.trim();
    trimmed.is_empty() || trimmed.chars().all(|c| matches!(c, '•' | '*' | '·'))
}

fn tts_provider_key_filename(provider: &str) -> &'static str {
    match provider.trim().to_ascii_lowercase().as_str() {
        "fish-tts" => "tts_api_key_fish.dpapi",
        "mimo-tts" => "tts_api_key_mimo.dpapi",
        "minimax-tts" => "tts_api_key_minimax.dpapi",
        "openai-tts" => "tts_api_key_openai.dpapi",
        _ => "tts_api_key.dpapi",
    }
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

pub fn load_persisted_state() -> PersistedConfig {
    let mut cfg = config_file_path()
        .ok()
        .and_then(|p| fs::read_to_string(p).ok())
        .and_then(|raw| serde_json::from_str::<PersistedConfig>(&raw).ok())
        .unwrap_or_default();

    cfg.persona_config.normalize_selection();
    cfg.advanced_settings.api.api_key_configured =
        has_api_key_for_base_url(&cfg.advanced_settings.api.base_url);
    cfg.advanced_settings.api.tts_api_key_configured =
        has_tts_api_key_for_provider(&cfg.advanced_settings.api.tts_provider);
    cfg.advanced_settings.api.asr_api_key_configured = has_asr_api_key();
    cfg
}

pub fn save_config(
    audio: &AudioConfig,
    persona: &PersonaConfig,
    advanced: &AdvancedSettings,
) -> Result<(), String> {
    let mut sanitized_advanced = advanced.clone();
    sanitized_advanced.api.api_key_configured =
        has_api_key_for_base_url(&sanitized_advanced.api.base_url);
    sanitized_advanced.api.tts_api_key_configured =
        has_tts_api_key_for_provider(&sanitized_advanced.api.tts_provider);
    sanitized_advanced.api.asr_api_key_configured = has_asr_api_key();

    let payload = PersistedConfig {
        audio_config: audio.clone(),
        persona_config: persona.clone(),
        advanced_settings: sanitized_advanced,
    };

    let json = serde_json::to_string_pretty(&payload).map_err(|e| format!("serialize config failed: {e}"))?;
    replace_file(&config_file_path()?, json.as_bytes()).map_err(|e| format!("write config.json failed: {e}"))?;
    Ok(())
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

pub fn has_asr_api_key() -> bool {
    matches!(load_asr_api_key_dpapi(), Ok(Some(k)) if !is_masked_or_empty_secret(&k))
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
    fs::write(&path, encrypted).map_err(|e| format!("write {} failed: {e}", path.display()))?;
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

pub fn save_asr_api_key_dpapi(secret: &str) -> Result<(), String> {
    let trimmed = secret.trim();
    if is_masked_or_empty_secret(trimmed) {
        return Err("ASR API Key cannot be empty or masked placeholder".to_string());
    }
    let dir = app_config_dir()?;
    fs::create_dir_all(&dir).map_err(|e| format!("create config dir failed: {e}"))?;
    let encrypted = dpapi_encrypt_bytes(trimmed.as_bytes())?;
    fs::write(asr_api_key_file_path()?, encrypted)
        .map_err(|e| format!("write asr_api_key.dpapi failed: {e}"))?;
    Ok(())
}

pub fn load_asr_api_key_dpapi() -> Result<Option<String>, String> {
    let path = asr_api_key_file_path()?;
    if !path.exists() {
        return Ok(None);
    }
    let cipher = fs::read(&path).map_err(|e| format!("read asr_api_key.dpapi failed: {e}"))?;
    if cipher.is_empty() {
        return Ok(None);
    }
    let plain = dpapi_decrypt_bytes(&cipher)?;
    let key = String::from_utf8(plain).map_err(|e| format!("UTF-8 decode failed: {e}"))?;
    Ok(Some(key))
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
    fs::write(&path, encrypted)
        .map_err(|e| format!("write {} failed: {e}", path.display()))?;
    // Also mirror non-Fish legacy file if no shared file exists yet.
    if !provider.trim().eq_ignore_ascii_case("fish-tts") {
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
    // Never fall back to legacy shared `tts_api_key.dpapi` for Fish Audio so a MiMo `sk-`/`tp-`
    // key cannot accidentally authenticate against Fish Audio.
    if provider.trim().eq_ignore_ascii_case("fish-tts") {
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
