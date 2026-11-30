//! 离线《艾尔登法环》（本体 + 黄金树幽影 DLC）全量武器、护符、战灰、战技、骨灰与道具图鉴。
//! 支持 `%APPDATA%\GameJarvis\packs\items_zh.json` 外部热更新扩展。

use serde::Deserialize;
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

#[derive(Debug, Clone, Deserialize)]
pub struct ItemEntry {
    pub name: String,
    pub kind: String,
    pub effect: String,
    /// 游戏内 param ID（同 EquipParam* 表）。基础图鉴不带 ID；
    /// 外部热更新包可用 `id` 字段把拾取事件接到具体条目上。
    #[serde(default)]
    pub id: Option<u32>,
}

static ITEMS: OnceLock<RwLock<Vec<ItemEntry>>> = OnceLock::new();

fn external_pack_path() -> Option<PathBuf> {
    Some(
        dirs::config_dir()?
            .join("GameJarvis")
            .join("packs")
            .join("items_zh.json"),
    )
}

fn load_all_items() -> Vec<ItemEntry> {
    const RAW: &str = include_str!("../../assets/elden_ring_items_zh.json");
    let mut base = serde_json::from_str::<Vec<ItemEntry>>(RAW).unwrap_or_default();
    if let Some(ext_path) = external_pack_path() {
        if let Ok(raw) = fs::read_to_string(ext_path) {
            if let Ok(extra) = serde_json::from_str::<Vec<ItemEntry>>(&raw) {
                let mut pos_by_name: std::collections::HashMap<String, usize> = base
                    .iter()
                    .enumerate()
                    .map(|(i, e)| (e.name.clone(), i))
                    .collect();
                for item in extra {
                    if let Some(&idx) = pos_by_name.get(&item.name) {
                        base[idx] = item;
                    } else {
                        pos_by_name.insert(item.name.clone(), base.len());
                        base.push(item);
                    }
                }
            }
        }
    }
    base
}

fn store() -> &'static RwLock<Vec<ItemEntry>> {
    ITEMS.get_or_init(|| RwLock::new(load_all_items()))
}

pub fn item_db_count() -> usize {
    store().read().map(|g| g.len()).unwrap_or(0)
}

pub(crate) fn resolve_localized_name(name: &str) -> Option<String> {
    let items = store().read().ok()?;
    if let Some(entry) = items.iter().find(|entry| entry.name == name) {
        return Some(entry.name.clone());
    }
    let chars: Vec<_> = name.chars().collect();
    if chars.len() < 4 {
        return None;
    }
    let mut matches = items
        .iter()
        .filter(|entry| {
            let candidate: Vec<_> = entry.name.chars().collect();
            if candidate.len() != chars.len() {
                return false;
            }
            let differences: Vec<_> = chars
                .iter()
                .zip(&candidate)
                .enumerate()
                .filter_map(|(index, (left, right))| (left != right).then_some(index))
                .collect();
            match differences.as_slice() {
                [_] => true,
                [left, right] => {
                    left + 1 == *right
                        && chars[*left] == candidate[*right]
                        && chars[*right] == candidate[*left]
                }
                _ => false,
            }
        })
        .map(|entry| entry.name.as_str());
    let matched = matches.next()?;
    matches
        .all(|name| name == matched)
        .then(|| matched.to_string())
}

pub fn reload_from_disk() -> usize {
    let fresh = load_all_items();
    let count = fresh.len();
    if let Ok(mut g) = store().write() {
        *g = fresh;
    }
    count
}

/// 按 param ID 查图鉴条目（武器升级的 +等级 ID 会先折算回基础 ID）。
/// 命中优先取「kind 类别一致」的条目，避免同名不同类混淆。
pub fn item_by_param_id(param_id: u32, category: &str) -> Option<ItemEntry> {
    let items = store().read().ok()?;
    items.iter().find(|e| e.id == Some(param_id) && kind_matches(&e.kind, category)).cloned()
}

fn kind_matches(entry_kind: &str, category: &str) -> bool {
    match category {
        "武器" => entry_kind.contains("武器") || entry_kind.contains("盾"),
        "护甲" => entry_kind.contains("甲") || entry_kind.contains("头盔"),
        "护符" => entry_kind.contains("护符"),
        "战灰" => entry_kind.contains("战灰") || entry_kind.contains("战技"),
        "道具" => entry_kind.contains("道具"),
        _ => false,
    }
}

fn item_match_span(entry: &ItemEntry, text: &str) -> Option<String> {
    if entry.name.chars().count() >= 2 && text.contains(entry.name.as_str()) {
        return Some(entry.name.clone());
    }
    if let Some(short) = entry.name.strip_suffix("的骨灰") {
        if short.chars().count() >= 2 && text.contains(short) {
            return Some(short.to_string());
        }
    }
    let alias = match entry.name.as_str() {
        "猎犬步法" => "狗步",
        "冻霜踏地" => "老寒腿",
        "名刀月隐" => "月隐",
        _ => return None,
    };
    text.contains(alias).then(|| alias.to_string())
}

/// 从玩家提问中检索提到的武器、护符、战灰、骨灰与道具，最长词优先并避免子串重复命中。
pub fn find_items_in_text(text: &str, max_results: usize) -> Vec<ItemEntry> {
    let trimmed = text.trim();
    if max_results == 0 || trimmed.chars().count() < 2 {
        return Vec::new();
    }
    let Ok(guard) = store().read() else {
        return Vec::new();
    };

    let mut candidates: Vec<(usize, String, &ItemEntry)> = Vec::new();
    for entry in guard.iter() {
        if let Some(matched) = item_match_span(entry, trimmed) {
            candidates.push((matched.chars().count(), matched, entry));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let mut out = Vec::new();
    let mut seen_names: HashSet<&str> = HashSet::new();
    let mut matched_spans: Vec<String> = Vec::new();
    for (_, span, entry) in candidates {
        if out.len() >= max_results {
            break;
        }
        if matched_spans
            .iter()
            .any(|longer| longer != &span && longer.contains(&span))
        {
            continue;
        }
        if seen_names.insert(entry.name.as_str()) {
            matched_spans.push(span);
            out.push(entry.clone());
        }
    }
    out
}

pub fn format_item_reference(entry: &ItemEntry) -> String {
    format!("{}（{}）：{}", entry.name, entry.kind, entry.effect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_player_slang_resolves_to_canonical_items() {
        let hits = find_items_in_text("老寒腿、狗步和月隐怎么选？", 3);
        for name in ["冻霜踏地", "猎犬步法", "名刀月隐"] {
            assert!(
                hits.iter().any(|entry| entry.name == name),
                "missing {name}"
            );
        }
    }

    #[test]
    fn loads_full_item_db_and_matches_equipment_and_ashes() {
        assert!(item_db_count() >= 2000);

        let hits = find_items_in_text("腐败翼剑徽章配尸山血海怎么样？", 3);
        assert!(hits.iter().any(|e| e.name == "腐败翼剑徽章"));
        assert!(hits.iter().any(|e| e.name == "尸山血海"));

        let mimic = find_items_in_text("仿身泪滴现在还强吗", 2);
        assert_eq!(
            mimic.first().map(|e| e.name.as_str()),
            Some("仿身泪滴的骨灰")
        );

        let bh_step = find_items_in_text("猎犬步法怎么用", 2);
        assert_eq!(bh_step.first().map(|e| e.name.as_str()), Some("猎犬步法"));
    }
}
