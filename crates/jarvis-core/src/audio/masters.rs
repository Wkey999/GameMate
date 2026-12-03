//! Voice master archive loader for stateless MiMo-V2.5-TTS voice cloning & hot-overridable persona prompts/teases.
//!
//! Search priority:
//! 1. `GAMEMATE_VOICE_MASTERS` env (开发机 / 自定义素材库，唯一允许的外部指向方式)
//! 2. `%LOCALAPPDATA%\GameJarvis\voice_masters` (user overrides)
//! 3. `<exe_dir>\voice_masters` (portable release bundle)
//! 4. `<exe_dir>\resources\voice_masters` (NSIS 安装包资源目录)

use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use crate::protocol::{FishVoiceOption, PersonaTone};

#[derive(Debug, Clone, Deserialize, Default)]
pub struct VoiceMasterManifest {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub voices: HashMap<String, VoiceMasterEntry>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct VoiceMasterEntry {
    #[serde(default)]
    pub persona_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub transcript: String,
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default)]
    pub sample_line: String,
    #[serde(default)]
    pub thinking_fillers: Vec<String>,
    #[serde(default)]
    pub tease_early: Vec<String>,
    #[serde(default)]
    pub tease_mid: Vec<String>,
    #[serde(default)]
    pub tease_backoff: Vec<String>,
    #[serde(default)]
    pub fish_reference_id: String,
    #[serde(default)]
    pub fish_reference_options: Vec<FishVoiceOption>,
}

impl VoiceMasterEntry {
    pub(crate) fn first_fish_reference_id(&self) -> Option<&str> {
        self.fish_reference_options
            .iter()
            .map(|option| option.id.trim())
            .find(|id| !id.is_empty())
            .or_else(|| {
                let id = self.fish_reference_id.trim();
                (!id.is_empty()).then_some(id)
            })
    }

    fn normalize_fish_preset_override(&self, selected: &mut String) {
        if let Some(first) = self.first_fish_reference_id()
            && !first.eq_ignore_ascii_case(selected.trim())
            && self
                .fish_reference_options
                .iter()
                .any(|option| option.id.trim().eq_ignore_ascii_case(selected.trim()))
        {
            *selected = first.to_string();
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedMasterWav {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
    pub fingerprint: String,
    pub key: String,
    pub transcript: String,
}

/// Map `PersonaTone` to canonical master filename/manifest key.
pub fn persona_to_master_key(tone: &PersonaTone) -> &'static str {
    match tone {
        PersonaTone::SavageRoast => "grok",
        PersonaTone::ThanosBro => "thanos",
        PersonaTone::TsundereTease => "deepseek",
        PersonaTone::GentleBuddy => "gpt",
        PersonaTone::ClaudeGentle => "claude",
        PersonaTone::QwenLively => "qwen",
        PersonaTone::GeminiQuirky => "gemini",
        PersonaTone::GlmFox => "glm",
        PersonaTone::KimiMoon => "kimi",
        PersonaTone::LlamaSleepy => "llama",
        PersonaTone::PureTool => "pure_tool",
        PersonaTone::Custom => "custom",
    }
}

pub const ALL_PERSONA_TONES: &[PersonaTone] = &[
    PersonaTone::PureTool,
    PersonaTone::GentleBuddy,
    PersonaTone::TsundereTease,
    PersonaTone::SavageRoast,
    PersonaTone::ClaudeGentle,
    PersonaTone::QwenLively,
    PersonaTone::GeminiQuirky,
    PersonaTone::GlmFox,
    PersonaTone::KimiMoon,
    PersonaTone::LlamaSleepy,
    PersonaTone::ThanosBro,
];

fn candidate_master_dirs() -> Vec<PathBuf> {
    let mut dirs_list = Vec::new();
    // 开发机/自定义素材库走环境变量，避免把绝对路径写进代码。
    if let Some(custom) = std::env::var_os("GAMEMATE_VOICE_MASTERS") {
        if !custom.is_empty() {
            dirs_list.push(PathBuf::from(custom));
        }
    }
    if let Some(local_data) = dirs::data_local_dir() {
        dirs_list.push(local_data.join("GameJarvis").join("voice_masters"));
    }
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(parent) = exe_path.parent() {
            dirs_list.push(parent.join("voice_masters"));
            // NSIS 安装包把母带放在 resources\voice_masters。
            dirs_list.push(parent.join("resources").join("voice_masters"));
        }
    }
    dirs_list
}

fn read_manifest_in_dir(dir: &PathBuf) -> Option<VoiceMasterManifest> {
    let path = dir.join("manifest.json");
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<VoiceMasterManifest>(&raw).ok()
}

/// Load optional manifest entry metadata (`system_prompt`, `tease_early`, `thinking_fillers`, etc.).
pub fn load_master_entry(tone: &PersonaTone) -> Option<VoiceMasterEntry> {
    let key = persona_to_master_key(tone);
    let pid = tone.as_id();
    for dir in candidate_master_dirs() {
        if let Some(manifest) = read_manifest_in_dir(&dir) {
            if let Some(entry) = manifest.voices.get(key) {
                return Some(entry.clone());
            }
            if let Some((_, entry)) = manifest
                .voices
                .iter()
                .find(|(_, v)| v.persona_id.eq_ignore_ascii_case(pid))
            {
                return Some(entry.clone());
            }
        }
    }
    None
}

fn file_fingerprint(path: &PathBuf, len: usize) -> String {
    let mtime_secs = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{len}_{mtime_secs}")
}

/// Resolve master `.wav` bytes and fingerprint for a given persona tone, if present on disk.
pub fn resolve_master_wav(tone: &PersonaTone) -> Option<ResolvedMasterWav> {
    let key = persona_to_master_key(tone);
    let pid = tone.as_id();

    for dir in candidate_master_dirs() {
        if !dir.is_dir() {
            continue;
        }
        if let Some(manifest) = read_manifest_in_dir(&dir) {
            let entry_opt = manifest.voices.get(key).or_else(|| {
                manifest
                    .voices
                    .values()
                    .find(|v| v.persona_id.eq_ignore_ascii_case(pid))
            });
            if let Some(entry) = entry_opt {
                let rel = entry.file.trim();
                if !rel.is_empty() {
                    let candidate = dir.join(rel);
                    if candidate.is_file() {
                        if let Ok(bytes) = fs::read(&candidate) {
                            if bytes.len() > 128 {
                                let fp = file_fingerprint(&candidate, bytes.len());
                                return Some(ResolvedMasterWav {
                                    path: candidate,
                                    bytes,
                                    fingerprint: fp,
                                    key: key.to_string(),
                                    transcript: entry.transcript.trim().to_string(),
                                });
                            }
                        }
                    }
                }
            }
        }

        let fallback_wav = dir.join(format!("{key}.wav"));
        if fallback_wav.is_file() {
            if let Ok(bytes) = fs::read(&fallback_wav) {
                if bytes.len() > 128 {
                    let fp = file_fingerprint(&fallback_wav, bytes.len());
                    return Some(ResolvedMasterWav {
                        path: fallback_wav,
                        bytes,
                        fingerprint: fp,
                        key: key.to_string(),
                        transcript: String::new(),
                    });
                }
            }
        }
    }
    None
}

/// Return `persona_id` list (e.g. `["savage_roast", "thanos_bro"]`) whose master `.wav` files exist on disk.
pub fn list_available_master_persona_ids() -> Vec<String> {
    let mut ready = BTreeSet::new();
    for tone in ALL_PERSONA_TONES {
        if resolve_master_wav(tone).is_some() {
            ready.insert(tone.as_id().to_string());
        }
    }
    ready.into_iter().collect()
}

pub(crate) fn normalize_fish_preset_overrides(overrides: &mut HashMap<String, String>) {
    for (persona_id, selected) in overrides {
        if let Some(entry) = PersonaTone::from_id(persona_id).as_ref().and_then(load_master_entry) {
            entry.normalize_fish_preset_override(selected);
        }
    }
}

/// Expose the first Fish Audio preset per persona while retaining manifest alternates for migration.
pub fn list_fish_voice_options_by_persona() -> HashMap<String, Vec<FishVoiceOption>> {
    ALL_PERSONA_TONES
        .iter()
        .filter_map(|tone| {
            let entry = load_master_entry(tone)?;
            let id = entry.first_fish_reference_id()?;
            let option = FishVoiceOption {
                id: id.to_string(),
                label: "Fish Audio 来源（需要加速器）".to_string(),
                recommended: true,
            };
            Some((tone.as_id().to_string(), vec![option]))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_all_eleven_personas_to_expected_master_keys() {
        assert_eq!(persona_to_master_key(&PersonaTone::SavageRoast), "grok");
        assert_eq!(persona_to_master_key(&PersonaTone::ThanosBro), "thanos");
        assert_eq!(persona_to_master_key(&PersonaTone::TsundereTease), "deepseek");
        assert_eq!(persona_to_master_key(&PersonaTone::GentleBuddy), "gpt");
        assert_eq!(persona_to_master_key(&PersonaTone::ClaudeGentle), "claude");
        assert_eq!(persona_to_master_key(&PersonaTone::QwenLively), "qwen");
        assert_eq!(persona_to_master_key(&PersonaTone::GeminiQuirky), "gemini");
        assert_eq!(persona_to_master_key(&PersonaTone::GlmFox), "glm");
        assert_eq!(persona_to_master_key(&PersonaTone::KimiMoon), "kimi");
        assert_eq!(persona_to_master_key(&PersonaTone::LlamaSleepy), "llama");
        assert_eq!(persona_to_master_key(&PersonaTone::PureTool), "pure_tool");
    }

    #[test]
    fn parses_manifest_v1_with_optional_overrides() {
        let raw = r#"{
          "schema_version": 1,
          "voices": {
            "grok": {
              "persona_id": "savage_roast",
              "name": "Grok 娘",
              "file": "grok.wav",
              "transcript": "听好了小崽子。",
              "system_prompt": "custom grok prompt",
              "tease_early": ["短吐槽一"]
            },
            "thanos": {
              "persona_id": "thanos_bro",
              "name": "灭霸",
              "file": "thanos.wav",
              "fish_reference_id": "9918c7fe906844e1b76aa430dc02375d",
              "fish_reference_options": [
                { "id": "9918c7fe906844e1b76aa430dc02375d", "label": "社区精选灭霸", "recommended": true },
                { "id": "16e11e2ec37d4e028549a9c45671f168", "label": "自建母带灭霸", "recommended": false }
              ]
            }
          }
        }"#;
        let parsed: VoiceMasterManifest = serde_json::from_str(raw).unwrap();
        let g = &parsed.voices["grok"];
        assert_eq!(g.persona_id, "savage_roast");
        assert_eq!(g.transcript, "听好了小崽子。");
        assert_eq!(g.system_prompt, "custom grok prompt");
        assert_eq!(g.tease_early, vec!["短吐槽一"]);
        assert!(g.thinking_fillers.is_empty());

        let t = &parsed.voices["thanos"];
        assert_eq!(t.fish_reference_id, "9918c7fe906844e1b76aa430dc02375d");
        assert_eq!(t.fish_reference_options.len(), 2);
        assert!(t.fish_reference_options[0].recommended);
        assert!(!t.fish_reference_options[1].recommended);
    }

    #[test]
    fn keeps_first_preset_in_manifest_order_and_migrates_known_alternates_only() {
        let mut entry = VoiceMasterEntry {
            fish_reference_id: "second".into(),
            fish_reference_options: vec![
                FishVoiceOption {
                    id: "first".into(),
                    label: String::new(),
                    recommended: false,
                },
                FishVoiceOption {
                    id: "second".into(),
                    label: String::new(),
                    recommended: true,
                },
                FishVoiceOption {
                    id: "third".into(),
                    label: String::new(),
                    recommended: false,
                },
            ],
            ..VoiceMasterEntry::default()
        };
        assert_eq!(entry.first_fish_reference_id(), Some("first"));
        for (old, expected) in [
            ("first", "first"),
            ("SECOND", "first"),
            ("third", "first"),
            ("personal", "personal"),
            ("auto", "auto"),
        ] {
            let mut selected = old.to_string();
            entry.normalize_fish_preset_override(&mut selected);
            assert_eq!(selected, expected);
        }
        entry.fish_reference_options.clear();
        assert_eq!(entry.first_fish_reference_id(), Some("second"));
    }

}
