//! 离线《艾尔登法环》（本体 + 黄金树幽影 DLC）全 Boss 弱点、抗性与战术要点速查表。
//! 数据源自开源社区 `bossdata.json` 与原版官方简中 `NpcName` FMG 对齐映射（共 141 项），
//! 并支持 `%APPDATA%\GameJarvis\packs\boss_counters.json` 外部热更新扩展。

use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

#[derive(Debug, Clone, Deserialize)]
pub struct BossCounterEntry {
    pub name_zh: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub deals: Vec<String>,
    #[serde(default)]
    pub weak: Vec<String>,
    #[serde(default)]
    pub resist: Vec<String>,
    #[serde(default)]
    pub tip: String,
}

static BOSS_COUNTERS: OnceLock<RwLock<Vec<BossCounterEntry>>> = OnceLock::new();

fn external_pack_path() -> Option<PathBuf> {
    Some(
        dirs::config_dir()?
            .join("GameJarvis")
            .join("packs")
            .join("boss_counters.json"),
    )
}

fn load_all_boss_counters() -> Vec<BossCounterEntry> {
    const RAW: &str = include_str!("../../assets/elden_ring_boss_counters.json");
    let mut base = serde_json::from_str::<Vec<BossCounterEntry>>(RAW).unwrap_or_default();
    if let Some(ext_path) = external_pack_path() {
        if let Ok(raw) = fs::read_to_string(ext_path) {
            if let Ok(extra) = serde_json::from_str::<Vec<BossCounterEntry>>(&raw) {
                let mut pos: HashMap<String, usize> = base
                    .iter()
                    .enumerate()
                    .map(|(i, e)| (e.name_zh.clone(), i))
                    .collect();
                for item in extra {
                    if let Some(&idx) = pos.get(&item.name_zh) {
                        base[idx] = item;
                    } else {
                        pos.insert(item.name_zh.clone(), base.len());
                        base.push(item);
                    }
                }
            }
        }
    }
    base
}

fn store() -> &'static RwLock<Vec<BossCounterEntry>> {
    BOSS_COUNTERS.get_or_init(|| RwLock::new(load_all_boss_counters()))
}

pub fn boss_counter_count() -> usize {
    store().read().map(|g| g.len()).unwrap_or(0)
}

pub fn reload_from_disk() -> usize {
    let fresh = load_all_boss_counters();
    let count = fresh.len();
    if let Ok(mut g) = store().write() {
        *g = fresh;
    }
    count
}

fn normalize_name(input: &str) -> String {
    input
        .trim()
        .replace(['“', '”', '「', '」', '（', '）', '(', ')', '·', ' '], "")
}

/// 根据准确的 Boss 名（例如遥测读出的官方名字）查找最佳匹配。
/// 优先全名精确匹配，其次最长别名命中，避免 `"大树守卫"` 抢走 `"龙装大树守卫"`。
pub fn find_boss_counter_by_name(boss_name: &str) -> Option<BossCounterEntry> {
    let trimmed = boss_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let norm_query = normalize_name(trimmed);
    if norm_query.chars().count() < 2 {
        return None;
    }

    let Ok(list) = store().read() else {
        return None;
    };
    if let Some(exact) = list
        .iter()
        .find(|e| e.name_zh == trimmed || normalize_name(&e.name_zh) == norm_query)
    {
        return Some(exact.clone());
    }

    if let Some(exact_alias) = list.iter().find(|e| {
        e.aliases
            .iter()
            .any(|a| a == trimmed || normalize_name(a) == norm_query)
    }) {
        return Some(exact_alias.clone());
    }

    let mut best: Option<(usize, usize, &BossCounterEntry)> = None;
    for entry in list.iter() {
        for alias in &entry.aliases {
            let norm_alias = normalize_name(alias);
            let char_len = norm_alias.chars().count();
            if char_len < 2 {
                continue;
            }
            if norm_query.contains(&norm_alias) || norm_alias.contains(&norm_query) {
                let name_len = normalize_name(&entry.name_zh).chars().count();
                let better = match best {
                    None => true,
                    Some((best_len, best_name_len, _)) => {
                        char_len > best_len || (char_len == best_len && name_len < best_name_len)
                    }
                };
                if better {
                    best = Some((char_len, name_len, entry));
                }
            }
        }
    }
    best.map(|(_, _, e)| e.clone())
}

/// 从玩家提问或对话文本中提取明确提到的 Boss 对策条目，最长名优先并抑制子串重复命中。
pub fn find_boss_counters_in_text(text: &str, max_results: usize) -> Vec<BossCounterEntry> {
    if max_results == 0 || text.trim().is_empty() {
        return Vec::new();
    }
    let norm_text = normalize_name(text);
    if norm_text.chars().count() < 2 {
        return Vec::new();
    }

    let Ok(list) = store().read() else {
        return Vec::new();
    };
    let mut candidates: Vec<(usize, usize, String, &BossCounterEntry)> = Vec::new();
    for entry in list.iter() {
        let mut best_for_entry: Option<(usize, String)> = None;
        for alias in &entry.aliases {
            let norm_alias = normalize_name(alias);
            let char_len = norm_alias.chars().count();
            if char_len < 2 {
                continue;
            }
            if norm_text.contains(&norm_alias) {
                let take = best_for_entry
                    .as_ref()
                    .map(|(l, _)| char_len > *l)
                    .unwrap_or(true);
                if take {
                    best_for_entry = Some((char_len, norm_alias));
                }
            }
        }
        if let Some((hit_len, matched_alias)) = best_for_entry {
            let full_len = normalize_name(&entry.name_zh).chars().count();
            candidates.push((hit_len, full_len, matched_alias, entry));
        }
    }

    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let mut out = Vec::new();
    let mut seen_names: HashSet<String> = HashSet::new();
    let mut matched_spans: Vec<String> = Vec::new();
    for (_, _, matched_alias, entry) in candidates {
        if out.len() >= max_results {
            break;
        }
        if matched_spans
            .iter()
            .any(|longer| longer != &matched_alias && longer.contains(&matched_alias))
        {
            continue;
        }
        if seen_names.insert(entry.name_zh.clone()) {
            matched_spans.push(matched_alias);
            out.push(entry.clone());
        }
    }
    out
}

pub fn format_boss_counter_line(entry: &BossCounterEntry) -> String {
    let weak = if entry.weak.is_empty() {
        "无明显属性短板".to_string()
    } else {
        entry.weak.join("/")
    };
    let resist = if entry.resist.is_empty() {
        "无特殊高抗".to_string()
    } else {
        entry.resist.join("/")
    };
    let deals = if entry.deals.is_empty() {
        "常规物理".to_string()
    } else {
        entry.deals.join("/")
    };
    if entry.tip.is_empty() {
        format!(
            "{}｜弱点：{}｜抗性：{}｜主要伤害：{}",
            entry.name_zh, weak, resist, deals
        )
    } else {
        format!(
            "{}｜弱点：{}｜抗性：{}｜主要伤害：{}｜要点：{}",
            entry.name_zh, weak, resist, deals, entry.tip
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_full_boss_counter_table_and_resolves_variants_accurately() {
        assert!(boss_counter_count() >= 130);

        let dts = find_boss_counter_by_name("龙装大树守卫")
            .expect("should match Draconic Tree Sentinel");
        assert_eq!(dts.name_zh, "龙装大树守卫");
        assert!(dts.weak.iter().any(|w| w == "突刺" || w == "打击"));

        let hits = find_boss_counters_in_text("龙装大树守卫弱什么，怎么打？", 2);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name_zh, "龙装大树守卫");

        let messmer = find_boss_counters_in_text("梅瑟莫二阶段怎么打", 2)
            .into_iter()
            .next()
            .expect("should match Messmer");
        assert_eq!(messmer.name_zh, "“恶之蛇”梅瑟莫");
        assert!(messmer.resist.iter().any(|r| r == "火"));

        let malenia = find_boss_counters_in_text("玛莲妮亚怎么打", 2)
            .into_iter()
            .next()
            .expect("should match Malenia");
        assert_eq!(malenia.name_zh, "“米凯拉的锋刃”玛莲妮亚");
    }
}
