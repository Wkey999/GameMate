use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::Deserialize;

use super::masters::persona_to_master_key;
use crate::protocol::{ApiProviderConfig, CompanionVoiceProvider, PersonaTone};

pub(crate) const PROVIDER: &str = "bailian-tts";
pub(crate) const MODEL: &str = "cosyvoice-v3.5-plus";
pub(crate) const LABEL: &str = "阿里云百炼 CosyVoice Plus";
const MAX_MAP_BYTES: u64 = 64 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct VoiceMap {
    model: String,
    workspace_id: String,
    voices: HashMap<String, VoiceEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct VoiceEntry {
    voice_id: String,
    status: String,
}

fn valid_workspace(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 63
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id.as_bytes()[id.len() - 1].is_ascii_alphanumeric()
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub(crate) fn endpoint(workspace: &str) -> Result<String, String> {
    let workspace = workspace.trim();
    if !valid_workspace(workspace) {
        return Err("请填写有效的百炼北京业务空间 ID".to_string());
    }
    Ok(format!(
        "wss://{workspace}.cn-beijing.maas.aliyuncs.com/api-ws/v1/inference"
    ))
}

pub(crate) fn valid_voice_id(voice: &str) -> bool {
    voice
        .strip_prefix("cosyvoice-v3.5-plus-")
        .is_some_and(|id| {
            !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && voice.len() <= 128
}

fn parse_voice_map(bytes: &[u8]) -> Result<VoiceMap, String> {
    if bytes.len() as u64 > MAX_MAP_BYTES {
        return Err("百炼音色映射文件过大".to_string());
    }
    // Windows tools may write a UTF-8 BOM.
    let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
    let mut map: VoiceMap =
        serde_json::from_slice(bytes).map_err(|_| "百炼音色映射 JSON 格式不正确".to_string())?;
    map.workspace_id = map.workspace_id.trim().to_string();
    if map.model != MODEL || !valid_workspace(&map.workspace_id) {
        return Err("百炼音色映射的模型或北京业务空间 ID 不正确".to_string());
    }
    Ok(map)
}

fn voice_from_map(bytes: &[u8], workspace: &str, tone: &PersonaTone) -> Result<String, String> {
    let map = parse_voice_map(bytes)?;
    if !map.workspace_id.eq_ignore_ascii_case(workspace.trim()) {
        return Err("百炼音色映射与所选业务空间或 Plus 模型不匹配".to_string());
    }
    let voice = map
        .voices
        .get(persona_to_master_key(tone))
        .filter(|entry| entry.status == "OK" && valid_voice_id(&entry.voice_id))
        .ok_or_else(|| "当前搭档缺少已通过审核的百炼 Plus 音色".to_string())?;
    Ok(voice.voice_id.clone())
}

fn read_voice_map(path: &Path) -> Result<Vec<u8>, String> {
    if !path.is_absolute() {
        return Err("请填写百炼音色映射文件的绝对路径".to_string());
    }
    let file = File::open(path).map_err(|_| "打不开百炼音色映射文件".to_string())?;
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err("百炼音色映射路径须指向本地 JSON 文件".to_string());
    }
    let mut bytes = Vec::new();
    file.take(MAX_MAP_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "读取百炼音色映射文件失败".to_string())?;
    if bytes.len() as u64 > MAX_MAP_BYTES {
        return Err("百炼音色映射文件过大".to_string());
    }
    Ok(bytes)
}

pub(crate) fn voice_for_persona(
    api: &ApiProviderConfig,
    tone: &PersonaTone,
) -> Result<String, String> {
    if let Some(bound) = api
        .voice_override_for(PROVIDER, tone.as_id())
        .or_else(|| api.voice_override_for(PROVIDER, persona_to_master_key(tone)))
        .filter(|voice| valid_voice_id(voice))
    {
        return Ok(bound);
    }
    if !api.bailian_voice_ids.is_empty() {
        return api
            .bailian_voice_ids
            .get(persona_to_master_key(tone))
            .filter(|voice| valid_voice_id(voice))
            .cloned()
            .ok_or_else(|| "当前搭档缺少已通过审核的百炼 Plus 音色".to_string());
    }
    let bytes = read_voice_map(Path::new(api.bailian_voice_map_path.trim()))?;
    voice_from_map(&bytes, &api.bailian_workspace_id, tone)
}

pub(crate) fn ready_personas(api: &ApiProviderConfig) -> Vec<String> {
    if endpoint(&api.bailian_workspace_id).is_err()
        || !crate::secrets::has_tts_api_key_for_provider(PROVIDER)
    {
        return Vec::new();
    }
    if !api.bailian_voice_ids.is_empty() {
        return super::masters::ALL_PERSONA_TONES
            .iter()
            .filter(|tone| voice_for_persona(api, tone).is_ok())
            .map(|tone| tone.as_id().to_string())
            .collect();
    }
    let Ok(bytes) = read_voice_map(Path::new(api.bailian_voice_map_path.trim())) else {
        return Vec::new();
    };
    super::masters::ALL_PERSONA_TONES
        .iter()
        .filter(|tone| voice_from_map(&bytes, &api.bailian_workspace_id, tone).is_ok())
        .map(|tone| tone.as_id().to_string())
        .collect()
}

fn import_voice_map(api: &mut ApiProviderConfig, bytes: &[u8]) -> Result<(), String> {
    let map = parse_voice_map(bytes)?;
    let voices: HashMap<_, _> = map
        .voices
        .into_iter()
        .filter(|(alias, entry)| {
            super::masters::ALL_PERSONA_TONES
                .iter()
                .any(|tone| persona_to_master_key(tone) == alias)
                && entry.status == "OK"
                && valid_voice_id(&entry.voice_id)
        })
        .map(|(alias, entry)| (alias, entry.voice_id))
        .collect();
    if voices.is_empty() {
        return Err("映射里没有已审核的百炼 Plus 搭档音色".to_string());
    }
    api.bailian_workspace_id = map.workspace_id;
    api.bailian_voice_ids = voices;
    api.bailian_voice_map_path.clear();
    Ok(())
}

pub(crate) fn configure_map(
    api: &mut ApiProviderConfig,
    uploaded_json: Option<&str>,
) -> Result<(), String> {
    if let Some(json) = uploaded_json {
        import_voice_map(api, json.as_bytes())?;
    } else if api.bailian_voice_ids.is_empty() {
        let old_path = Path::new(api.bailian_voice_map_path.trim());
        let desktop = dirs::desktop_dir().map(|path| {
            path.join("GameMate")
                .join("Fish-批量母带")
                .join("bailian-plus-voices.json")
        });
        let bytes = read_voice_map(old_path).or_else(|_| {
            desktop
                .as_deref()
                .ok_or_else(|| "无法定位桌面音色映射".to_string())
                .and_then(read_voice_map)
        })?;
        import_voice_map(api, &bytes)?;
    } else {
        endpoint(&api.bailian_workspace_id)?;
    }
    Ok(())
}

pub(crate) fn use_globally(api: &mut ApiProviderConfig) {
    api.tts_provider = PROVIDER.to_string();
    api.tts_model = MODEL.to_string();
    api.tts_base_url.clear();
    api.tts_voice = "auto".to_string();
}

pub(crate) fn assign_companion(api: &mut ApiProviderConfig, tone: &PersonaTone) -> Result<(), String> {
    if !super::masters::ALL_PERSONA_TONES.contains(tone) {
        return Err("当前搭档不支持百炼 Plus 音色".to_string());
    }
    voice_for_persona(api, tone)?;
    api.character_voice_providers
        .insert(tone.as_id().to_string(), CompanionVoiceProvider::Bailian);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_is_only_constructed_for_a_workspace_id() {
        assert_eq!(
            endpoint(" ws-test ").unwrap(),
            "wss://ws-test.cn-beijing.maas.aliyuncs.com/api-ws/v1/inference"
        );
        for invalid in ["", "-ws", "ws-", "ws.test", "https://ws", "ws/test"] {
            assert!(endpoint(invalid).is_err());
        }
    }

    #[test]
    fn map_requires_workspace_model_approved_role_and_plus_id() {
        let map = br#"{"Model":"cosyvoice-v3.5-plus","WorkspaceId":"ws-test","Voices":{
            "gpt":{"VoiceId":"cosyvoice-v3.5-plus-sample-gpt","Status":"OK"},
            "qwen":{"VoiceId":"cosyvoice-v3.5-plus-sample-qwen","Status":"DEPLOYING"},
            "glm":{"VoiceId":"cosyvoice-v3.5-flash-sample-glm","Status":"OK"}
        }}"#;
        assert_eq!(
            voice_from_map(map, "WS-test", &PersonaTone::GentleBuddy).unwrap(),
            "cosyvoice-v3.5-plus-sample-gpt"
        );
        assert!(voice_from_map(map, "ws-other", &PersonaTone::GentleBuddy).is_err());
        for tone in [
            PersonaTone::QwenLively,
            PersonaTone::GlmFox,
            PersonaTone::KimiMoon,
        ] {
            assert!(voice_from_map(map, "ws-test", &tone).is_err());
        }
    }

    #[test]
    fn quick_setup_imports_workspace_and_approved_roles_without_touching_other_settings() {
        let json = r#"{"Model":"cosyvoice-v3.5-plus","WorkspaceId":"ws-test","Voices":{
            "gpt":{"VoiceId":"cosyvoice-v3.5-plus-sample-gpt","Status":"OK"},
            "grok":{"VoiceId":"cosyvoice-v3.5-plus-sample-grok","Status":"DEPLOYING"},
            "unknown":{"VoiceId":"cosyvoice-v3.5-plus-sample-other","Status":"OK"}
        }}"#;
        let mut api = ApiProviderConfig::default();
        api.character_voice_overrides
            .insert("gpt".to_string(), "keep-fish".to_string());
        let chat_url = api.base_url.clone();
        configure_map(&mut api, Some(json)).unwrap();
        use_globally(&mut api);
        assert_eq!(api.tts_provider, PROVIDER);
        assert_eq!(api.tts_model, MODEL);
        assert_eq!(api.bailian_workspace_id, "ws-test");
        assert_eq!(api.bailian_voice_ids.len(), 1);
        assert_eq!(
            voice_for_persona(&api, &PersonaTone::GentleBuddy).unwrap(),
            "cosyvoice-v3.5-plus-sample-gpt"
        );
        assert_eq!(api.character_voice_overrides["gpt"], "keep-fish");
        assert_eq!(api.base_url, chat_url);
        assert!(
            configure_map(
                &mut api,
                Some(&json.replace("cosyvoice-v3.5-plus", "cosyvoice-v3.5-flash"))
            )
            .is_err()
        );
        assert_eq!(api.bailian_voice_ids.len(), 1);
    }

    #[test]
    fn scoped_bailian_setup_replaces_only_the_requested_role_provider() {
        let tone = PersonaTone::TsundereTease;
        let other = PersonaTone::ThanosBro;
        let mut api = ApiProviderConfig {
            tts_provider: "fish-tts".into(),
            character_voice_providers: HashMap::from([
                (tone.as_id().into(), CompanionVoiceProvider::Fish),
                (other.as_id().into(), CompanionVoiceProvider::Fish),
            ]),
            character_voice_overrides: HashMap::from([(tone.as_id().into(), "keep-fish".into())]),
            ..ApiProviderConfig::default()
        };
        let json = r#"{"Model":"cosyvoice-v3.5-plus","WorkspaceId":"ws-test","Voices":{
            "deepseek":{"VoiceId":"cosyvoice-v3.5-plus-sample-deepseek","Status":"OK"}
        }}"#;
        configure_map(&mut api, Some(json)).unwrap();
        assign_companion(&mut api, &tone).unwrap();
        assert_eq!(
            api.character_voice_providers[tone.as_id()],
            CompanionVoiceProvider::Bailian
        );
        assert!(assign_companion(&mut api, &other).is_err());
        assert_eq!(
            api.character_voice_providers[other.as_id()],
            CompanionVoiceProvider::Fish
        );
        assert_eq!(api.character_voice_overrides[tone.as_id()], "keep-fish");
        assert_eq!(api.tts_provider, "fish-tts");
    }
}
