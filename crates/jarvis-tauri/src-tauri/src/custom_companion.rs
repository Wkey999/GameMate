use jarvis_core::protocol::CustomCompanion;
use jarvis_core::{CoreCommand, JarvisRuntime, SnapshotStatus};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use tauri::{AppHandle, Manager, State};

const FISH_VOICE_LIBRARY: &str = "https://fish.audio/zh-CN/app/voice-library/";
static SAVE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Deserialize, Serialize)]
pub struct CompanionArtwork {
    portrait: String,
    avatar: String,
}

fn valid_image(data: &str, prefix: &str, limit: usize) -> bool {
    data.strip_prefix(prefix).is_some_and(|encoded| {
        !encoded.is_empty()
            && encoded.len() <= limit
            && encoded
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
    })
}

fn artwork_path(app: &AppHandle, id: &str) -> Result<PathBuf, String> {
    if id.len() != 32 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("图片编号无效。".to_string());
    }
    let root = app.path().app_config_dir().map_err(|err| err.to_string())?;
    Ok(root.join("companion-artwork").join(format!("{id}.json")))
}

#[tauri::command]
pub async fn save_custom_companion(
    app: AppHandle,
    state: State<'_, JarvisRuntime>,
    name: String,
    fish_voice_id: String,
    artwork: CompanionArtwork,
) -> Result<SnapshotStatus, String> {
    if !valid_image(&artwork.portrait, "data:image/webp;base64,", 3_000_000)
        || !valid_image(&artwork.avatar, "data:image/png;base64,", 400_000)
    {
        return Err("图片格式或大小不符合要求，请重新选择图片。".to_string());
    }

    let _lock = SAVE_LOCK.lock().await;
    let status = state.handle_command(CoreCommand::GetSnapshotStatus).await?;
    let previous = status.persona_config.custom_companion;
    let id = uuid::Uuid::new_v4().simple().to_string();
    let path = artwork_path(&app, &id)?;
    let bytes = serde_json::to_vec(&artwork).map_err(|err| err.to_string())?;
    let artwork_dir = path.parent().ok_or("无法定位图片目录。")?;
    tokio::fs::create_dir_all(artwork_dir)
        .await
        .map_err(|_| "无法创建搭档图片目录。")?;
    if tokio::fs::write(&path, bytes).await.is_err() {
        let _ = tokio::fs::remove_file(&path).await;
        return Err("无法保存搭档图片。".to_string());
    }
    let result = state
        .handle_command(CoreCommand::SaveCustomCompanion(CustomCompanion {
            name,
            fish_voice_id,
            artwork_id: id,
        }))
        .await;
    match result {
        Ok(updated) => {
            if let Some(old_path) =
                previous.and_then(|old| artwork_path(&app, &old.artwork_id).ok())
            {
                let _ = tokio::fs::remove_file(old_path).await;
            }
            Ok(updated)
        }
        Err(code) => {
            let _ = tokio::fs::remove_file(&path).await;
            Err(if code == "invalid_custom_companion" {
                "检查搭档名字和 Fish 音色 ID。".to_string()
            } else {
                "无法保存自定义搭档。".to_string()
            })
        }
    }
}

#[tauri::command]
pub async fn load_companion_artwork(
    app: AppHandle,
    id: String,
) -> Result<CompanionArtwork, String> {
    let raw = tokio::fs::read(artwork_path(&app, &id)?)
        .await
        .map_err(|_| "无法读取自定义图片，请重新选择。")?;
    serde_json::from_slice(&raw).map_err(|_| "自定义图片已损坏，请重新选择。".to_string())
}

#[tauri::command]
pub fn open_fish_voice_library() -> Result<(), String> {
    if crate::open_external_link(FISH_VOICE_LIBRARY) {
        return Ok(());
    }
    Err("无法打开 Fish Audio 音色库。".to_string())
}
