//! Pluggable read-only save adapters (T0: Elden Ring `ER0000.sl2`, UE4/5 `GVAS` `.sav`,
//! Steam `remotecache.vdf` discovery; T1: map/menu visual fallback).
//! Security invariant: ALWAYS copy save files to a temp snapshot before reading; NEVER write to game save dirs.

pub mod elden_ring;
pub mod steam;
pub mod ue5;

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::protocol::SaveIntegrationConfig;
use elden_ring::EldenRingAdapter;
use steam::{discover_elden_ring_save, discover_ue5_save_file};
use ue5::UnrealGvasAdapter;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SaveProgressSummary {
    pub game_id: String,
    pub character_name: Option<String>,
    pub character_level: Option<u32>,
    pub playtime_minutes: Option<u32>,
    pub region_name: Option<String>,
    pub recent_graces_or_checkpoints: Vec<String>,
    pub key_flags: Vec<String>,
    pub source_file: Option<String>,
    pub summary_line: String,
}

pub trait SaveAdapter: Send + Sync {
    fn game_id(&self) -> &'static str;
    fn parse_snapshot(&self, snapshot_path: &Path) -> Result<SaveProgressSummary, String>;
}

fn snapshot_cache_dir() -> Result<PathBuf, String> {
    let base = dirs::data_local_dir().ok_or_else(|| "Unable to resolve local data dir".to_string())?;
    Ok(base.join("GameJarvis").join("save_snapshots"))
}

/// Copy a game save file to our isolated local snapshot directory so we never hold a lock
/// or write near the game's original save folder.
pub fn copy_to_temp_snapshot(src: &Path, tag: &str) -> Result<PathBuf, String> {
    let dir = snapshot_cache_dir()?;
    fs::create_dir_all(&dir).map_err(|e| format!("create snapshot dir failed: {e}"))?;
    let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("bin");
    let dst = dir.join(format!("{tag}_snapshot.{ext}"));
    fs::copy(src, &dst).map_err(|e| format!("copy save snapshot failed: {e}"))?;
    Ok(dst)
}

pub fn active_save_mtime(game_id: &str, cfg: &SaveIntegrationConfig) -> Option<(PathBuf, SystemTime)> {
    let path = match game_id {
        "elden_ring" => discover_elden_ring_save(&cfg.elden_ring_save_path)?,
        "phantom_blade_zero" => discover_ue5_save_file(
            &cfg.phantom_blade_zero_save_dir,
            &["phantomblade", "pb0", "sgame"],
        )?,
        "black_myth_wukong" => discover_ue5_save_file("", &["b1"])?,
        _ => return None,
    };
    let mtime = fs::metadata(&path).and_then(|m| m.modified()).ok()?;
    Some((path, mtime))
}

pub fn sync_game_save(
    game_id: &str,
    cfg: &SaveIntegrationConfig,
) -> Result<Option<SaveProgressSummary>, String> {
    let resolved_id = if game_id == "auto" {
        if discover_elden_ring_save(&cfg.elden_ring_save_path).is_some() {
            "elden_ring"
        } else if discover_ue5_save_file(
            &cfg.phantom_blade_zero_save_dir,
            &["phantomblade", "pb0", "sgame"],
        )
        .is_some()
        {
            "phantom_blade_zero"
        } else if discover_ue5_save_file("", &["b1"]).is_some() {
            "black_myth_wukong"
        } else {
            return Ok(None);
        }
    } else {
        game_id
    };

    match resolved_id {
        "elden_ring" => {
            let Some(src) = discover_elden_ring_save(&cfg.elden_ring_save_path) else {
                return Ok(None);
            };
            let snap = copy_to_temp_snapshot(&src, "elden_ring")?;
            EldenRingAdapter.parse_snapshot(&snap).map(Some)
        }
        "phantom_blade_zero" => {
            let Some(src) = discover_ue5_save_file(
                &cfg.phantom_blade_zero_save_dir,
                &["phantomblade", "pb0", "sgame"],
            ) else {
                return Ok(None);
            };
            let snap = copy_to_temp_snapshot(&src, "phantom_blade_zero")?;
            UnrealGvasAdapter::new("phantom_blade_zero", "《影之刃零》")
                .parse_snapshot(&snap)
                .map(Some)
        }
        "black_myth_wukong" => {
            let Some(src) = discover_ue5_save_file("", &["b1"]) else {
                return Ok(None);
            };
            let snap = copy_to_temp_snapshot(&src, "black_myth_wukong")?;
            UnrealGvasAdapter::new("black_myth_wukong", "《黑神话：悟空》")
                .parse_snapshot(&snap)
                .map(Some)
        }
        _ => Ok(None),
    }
}
