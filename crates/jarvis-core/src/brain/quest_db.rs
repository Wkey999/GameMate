//! 离线《艾尔登法环》（本体 + 黄金树幽影 DLC）31 条 NPC 支线流程与不可逆断档防坑库。
//! 数据源自开源社区 `jw-ofs/elden-ring-map/questlines.json`（已内置中文支线名与检索别名），
//! 并支持 `%APPDATA%\GameJarvis\packs\questlines.json` 外部热更新扩展。

use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

#[derive(Debug, Clone, Deserialize)]
pub struct QuestlineEntry {
    pub id: String,
    pub name_zh: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub overview: String,
    #[serde(default)]
    pub prereq: String,
    #[serde(default)]
    pub steps: Vec<String>,
}

static QUESTLINES: OnceLock<RwLock<Vec<QuestlineEntry>>> = OnceLock::new();

fn external_pack_path() -> Option<PathBuf> {
    Some(
        dirs::config_dir()?
            .join("GameJarvis")
            .join("packs")
            .join("questlines.json"),
    )
}

fn load_all_questlines() -> Vec<QuestlineEntry> {
    const RAW: &str = include_str!("../../assets/elden_ring_questlines.json");
    let mut base = serde_json::from_str::<Vec<QuestlineEntry>>(RAW).unwrap_or_default();
    if let Some(ext_path) = external_pack_path() {
        if let Ok(raw) = fs::read_to_string(ext_path) {
            if let Ok(extra) = serde_json::from_str::<Vec<QuestlineEntry>>(&raw) {
                let mut pos: HashMap<String, usize> = base
                    .iter()
                    .enumerate()
                    .map(|(i, e)| (e.id.clone(), i))
                    .collect();
                for item in extra {
                    if let Some(&idx) = pos.get(&item.id) {
                        base[idx] = item;
                    } else {
                        pos.insert(item.id.clone(), base.len());
                        base.push(item);
                    }
                }
            }
        }
    }
    base
}

fn store() -> &'static RwLock<Vec<QuestlineEntry>> {
    QUESTLINES.get_or_init(|| RwLock::new(load_all_questlines()))
}

pub fn questline_count() -> usize {
    store().read().map(|g| g.len()).unwrap_or(0)
}

pub fn reload_from_disk() -> usize {
    let fresh = load_all_questlines();
    let count = fresh.len();
    if let Ok(mut g) = store().write() {
        *g = fresh;
    }
    count
}

/// 从玩家提问中匹配提到的 NPC 支线（最长别名优先，去重）。
pub fn find_questlines_in_text(text: &str, max_results: usize) -> Vec<QuestlineEntry> {
    let trimmed = text.trim();
    if max_results == 0 || trimmed.is_empty() {
        return Vec::new();
    }
    let Ok(guard) = store().read() else {
        return Vec::new();
    };

    let mut hits: Vec<(usize, usize, &QuestlineEntry)> = Vec::new();
    for entry in guard.iter() {
        let mut best_len = 0usize;
        if trimmed.contains(&entry.name_zh) {
            best_len = entry.name_zh.chars().count();
        }
        for alias in &entry.aliases {
            let clen = alias.chars().count();
            if clen >= 2 && trimmed.contains(alias.as_str()) && clen > best_len {
                best_len = clen;
            }
        }
        if best_len > 0 {
            hits.push((best_len, entry.steps.len(), entry));
        }
    }

    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (_, _, entry) in hits {
        if out.len() >= max_results {
            break;
        }
        if seen.insert(entry.id.clone()) {
            out.push(entry.clone());
        }
    }
    out
}

pub fn format_questline_reference(entry: &QuestlineEntry) -> String {
    let mut parts = vec![format!("支线「{}」", entry.name_zh)];
    if !entry.prereq.is_empty() {
        parts.push(format!("防坑/前置（请勿照念英文）：{}", entry.prereq));
    }
    if !entry.overview.is_empty() {
        parts.push(format!("概览：{}", entry.overview));
    }
    if !entry.steps.is_empty() {
        let step_preview: Vec<&str> = entry.steps.iter().take(12).map(String::as_str).collect();
        parts.push(format!("关键步骤：{}", step_preview.join(" | ")));
    }
    parts.join("\n  ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_31_questlines_and_matches_base_and_dlc_npcs() {
        assert_eq!(questline_count(), 31);

        let ranni = find_questlines_in_text("群星结局菈妮支线先推哪里", 2);
        assert_eq!(ranni.first().map(|e| e.id.as_str()), Some("ranni"));

        let millicent = find_questlines_in_text("米莉森支线下一步去哪", 2);
        assert_eq!(millicent.first().map(|e| e.id.as_str()), Some("millicent"));

        let volcano = find_questlines_in_text("火山官邸先打拉卡德会断吗", 2);
        assert_eq!(volcano.first().map(|e| e.id.as_str()), Some("volcano"));

        let ansbach = find_questlines_in_text("老兵安帕赫和蕾妲支线怎么不冲突", 2);
        assert!(ansbach.iter().any(|e| e.id == "ansbach"));

        let boc = find_questlines_in_text("柏克能给泪滴幼体吗", 2);
        assert_eq!(boc.first().map(|e| e.id.as_str()), Some("boc"));
    }
}
