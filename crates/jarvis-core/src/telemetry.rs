//! Optional zero-injection real-time telemetry receiver for offline / Seamless Co-op mods.
//! Reads atomic JSON frames written by an external read-only mod DLL into
//! `%LOCALAPPDATA%\GameJarvis\telemetry\<game_id>.json` and gracefully degrades to `None`
//! when no mod is installed or the frame is older than `TELEMETRY_MAX_AGE_MS`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use crate::save::elden_ring::map_id_to_region_name;

/// Only trust telemetry frames written within the last 6 seconds.
pub const TELEMETRY_MAX_AGE_MS: u64 = 6_000;

fn default_schema_version() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RawNearbyThreat {
    pub chr_id: u32,
    #[serde(default)]
    pub npc_param_id: i32,
    #[serde(default)]
    pub npc_name_id: Option<i32>,
    pub distance_m: f32,
    pub bearing: String,
    #[serde(default)]
    pub dy_m: f32,
    pub hp: i32,
    pub max_hp: i32,
    #[serde(default)]
    pub entity_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RawNearbyGrace {
    pub text_id: i32,
    pub distance_m: f32,
    pub bearing: String,
    #[serde(default)]
    pub dy_m: f32,
    #[serde(default)]
    pub discovered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NearbyGraceInfo {
    pub text_id: i32,
    pub name: String,
    pub distance_m: f32,
    pub bearing: String,
    pub vertical_hint: Option<String>,
    pub discovered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RawNearbyLandmark {
    pub text_id: i32,
    pub distance_m: f32,
    pub bearing: String,
    #[serde(default)]
    pub dy_m: f32,
    #[serde(default)]
    pub discovered: bool,
    #[serde(default)]
    pub cleared: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NearbyLandmarkInfo {
    pub text_id: i32,
    pub name: String,
    pub distance_m: f32,
    pub bearing: String,
    pub vertical_hint: Option<String>,
    pub discovered: bool,
    pub cleared: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct NearbyThreatInfo {
    pub chr_id: u32,
    pub name: String,
    pub distance_m: f32,
    pub bearing: String,
    pub vertical_hint: Option<String>,
    pub hp: i32,
    pub max_hp: i32,
    pub is_boss: bool,
    pub entity_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CuratedPoi {
    pub name: String,
    #[serde(default)]
    pub kind: String,
    pub map_id: [u8; 4],
    pub block_pos: [f32; 3],
    #[serde(default)]
    pub tip: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RawTelemetryPayload {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub game_id: String,
    #[serde(default)]
    pub source: String,
    pub timestamp_ms: u64,
    #[serde(default)]
    pub map_id: Option<[u8; 4]>,
    #[serde(default)]
    pub block_pos: Option<[f32; 3]>,
    #[serde(default)]
    pub world_pos: Option<[f32; 3]>,
    #[serde(default)]
    pub yaw: Option<f32>,
    #[serde(default)]
    pub hp: Option<i32>,
    #[serde(default)]
    pub max_hp: Option<i32>,
    #[serde(default)]
    pub fp: Option<i32>,
    #[serde(default)]
    pub max_fp: Option<i32>,
    #[serde(default)]
    pub runes: Option<u32>,
    #[serde(default)]
    pub rune_memory: Option<u32>,
    #[serde(default)]
    pub in_combat: Option<bool>,
    #[serde(default)]
    pub last_grace_id: Option<u32>,
    #[serde(default)]
    pub last_grace_name: Option<String>,
    #[serde(default)]
    pub active_boss_name: Option<String>,
    #[serde(default)]
    pub active_boss_hp_ratio: Option<f32>,
    #[serde(default)]
    pub nearby_threats: Vec<RawNearbyThreat>,
    #[serde(default)]
    pub nearby_graces: Vec<RawNearbyGrace>,
    #[serde(default)]
    pub nearby_landmarks: Vec<RawNearbyLandmark>,
    #[serde(default)]
    pub world_milestones: Option<WorldMilestonesSnapshot>,
    /// Mod 侧检测到的新拾取装备（武器/护甲/护符/战灰），按采集窗口内去重后上报。
    #[serde(default)]
    pub new_equipment: Vec<RawEquipmentPickup>,
}

/// Mod 上报的拾取装备：`id` 为游戏内 param ID（同 EquipParam* 表），`cat` 为
/// EquipParam 类别（0=武器 1=护甲 2=护符 4=道具 8=战灰）。
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct RawEquipmentPickup {
    pub id: u32,
    #[serde(default)]
    pub cat: u8,
    #[serde(default)]
    pub t: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorldMilestonesSnapshot {
    #[serde(default)]
    pub godrick_defeated: bool,
    #[serde(default)]
    pub rennala_defeated: bool,
    #[serde(default)]
    pub radahn_defeated: bool,
    #[serde(default)]
    pub rykard_defeated: bool,
    #[serde(default)]
    pub morgott_defeated: bool,
    #[serde(default)]
    pub mohg_defeated: bool,
    #[serde(default)]
    pub malenia_defeated: bool,
    #[serde(default)]
    pub draconic_tree_sentinel_defeated: bool,
    #[serde(default)]
    pub limgrave_tree_sentinel_defeated: bool,
    #[serde(default)]
    pub altus_tree_sentinels_defeated: bool,
    #[serde(default)]
    pub fire_giant_defeated: bool,
    #[serde(default)]
    pub maliketh_defeated: bool,
    #[serde(default)]
    pub messmer_defeated: bool,
    #[serde(default)]
    pub romina_defeated: bool,
    #[serde(default)]
    pub consort_radahn_defeated: bool,
    #[serde(default)]
    pub great_runes_defeated: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct LiveTelemetrySnapshot {
    pub game_id: String,
    pub source: String,
    pub timestamp_ms: u64,
    pub map_id_str: Option<String>,
    pub region_name: Option<String>,
    pub block_pos: Option<[f32; 3]>,
    pub world_pos: Option<[f32; 3]>,
    #[serde(default)]
    pub yaw: Option<f32>,
    pub hp: Option<i32>,
    pub max_hp: Option<i32>,
    pub fp: Option<i32>,
    pub max_fp: Option<i32>,
    #[serde(default)]
    pub runes: Option<u32>,
    #[serde(default)]
    pub rune_memory: Option<u32>,
    pub in_combat: bool,
    pub last_grace_name: Option<String>,
    pub active_boss_name: Option<String>,
    pub active_boss_hp_ratio: Option<f32>,
    #[serde(default)]
    pub nearby_threats: Vec<NearbyThreatInfo>,
    #[serde(default)]
    pub nearby_graces: Vec<NearbyGraceInfo>,
    #[serde(default)]
    pub nearby_landmarks: Vec<NearbyLandmarkInfo>,
    #[serde(default)]
    pub world_milestones: Option<WorldMilestonesSnapshot>,
    /// 本帧 Mod 上报的新拾取装备（应用侧按 session 去重后再播报）。
    /// 仅在应用内部消费，不进前端快照，故跳过序列化。
    #[serde(skip, default)]
    pub new_equipment: Vec<EquipmentPickup>,
    pub summary_line: String,
}

/// 应用侧拾取装备：类别已归一为可读标签。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquipmentPickup {
    pub item_id: u32,
    /// 武器 / 护甲 / 护符 / 战灰 / 道具
    pub category: &'static str,
    pub observed_at_ms: u64,
}

impl EquipmentPickup {
    fn from_raw(raw: RawEquipmentPickup) -> Option<Self> {
        let category = match raw.cat {
            0 => "武器",
            1 => "护甲",
            2 => "护符",
            8 => "战灰",
            4 => "道具",
            _ => return None,
        };
        Some(Self {
            item_id: raw.id,
            category,
            observed_at_ms: raw.t,
        })
    }
}

/// 拾取播报用的归一键：武器 ID 带 +等级 后缀（如 1000025 = 匕首+25），
/// 升级不应当成新装备反复播报，这里折算回基础 ID。
pub(crate) fn equipment_announce_key(category: &str, item_id: u32) -> u32 {
    if category == "武器" && item_id >= 1_000_000 {
        item_id - item_id % 100
    } else {
        item_id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LeyndellPhase {
    RoyalCapital,
    AshenCapital,
    Unconfirmed,
}

impl LeyndellPhase {
    fn from_live_map(map_id: &str, milestones: Option<&WorldMilestonesSnapshot>) -> Option<Self> {
        let (map_phase, maliketh_defeated) = if map_id.starts_with("m11_00_") {
            (Self::RoyalCapital, false)
        } else if map_id.starts_with("m11_05_") {
            (Self::AshenCapital, true)
        } else {
            return None;
        };
        if milestones.is_some_and(|progress| progress.maliketh_defeated != maliketh_defeated) {
            return Some(Self::Unconfirmed);
        }
        Some(map_phase)
    }
}

impl LiveTelemetrySnapshot {
    pub(crate) fn leyndell_phase(&self) -> Option<LeyndellPhase> {
        LeyndellPhase::from_live_map(self.map_id_str.as_deref()?, self.world_milestones.as_ref())
    }
}

pub fn telemetry_file_path(game_id: &str) -> Option<PathBuf> {
    let base = dirs::data_local_dir()?;
    Some(
        base.join("GameJarvis")
            .join("telemetry")
            .join(format!("{game_id}.json")),
    )
}

pub fn curated_pois_file_path(game_id: &str) -> Option<PathBuf> {
    let base = dirs::data_local_dir()?;
    Some(
        base.join("GameJarvis")
            .join("telemetry")
            .join(format!("pois_{game_id}.json")),
    )
}

/// Optional user/community POI coordinate pack reader (returns items within 180m in same block).
pub fn find_nearby_curated_pois(
    game_id: &str,
    map_id: [u8; 4],
    block_pos: [f32; 3],
) -> Vec<(CuratedPoi, f32)> {
    let Some(path) = curated_pois_file_path(game_id) else {
        return Vec::new();
    };
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(pois) = serde_json::from_str::<Vec<CuratedPoi>>(&raw) else {
        return Vec::new();
    };
    let mut nearby: Vec<(CuratedPoi, f32)> = pois
        .into_iter()
        .filter(|p| p.map_id[0] == map_id[0] && p.map_id[1] == map_id[1] && p.map_id[2] == map_id[2])
        .filter_map(|p| {
            let dx = p.block_pos[0] - block_pos[0];
            let dy = p.block_pos[1] - block_pos[1];
            let dz = p.block_pos[2] - block_pos[2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            if dist <= 180.0 {
                Some((p, dist))
            } else {
                None
            }
        })
        .collect();
    nearby.sort_by(|a, b| a.1.total_cmp(&b.1));
    nearby.truncate(5);
    nearby
}

/// Map Elden Ring character model ID (`ChrIns::character_id`) to Chinese Boss / elite name.
pub fn elden_ring_chr_name(chr_id: u32) -> Option<&'static str> {
    match chr_id {
        3150 => Some("黑夜骑兵"),
        3250 => Some("龙装大树守卫"),
        3251 => Some("大树守卫"),
        3252 => Some("禁卫骑士罗蕾塔"),
        4500 => Some("飞龙"),
        4510 => Some("古龙（如兰斯桑克斯）"),
        4600 => Some("卢恩熊"),
        4640 => Some("腐烂树灵"),
        4660 => Some("魔像守卫"),
        4670 => Some("祖灵"),
        4680 => Some("坠星兽物"),
        4690 => Some("接肢贵族后裔"),
        4720 => Some("最初之王葛孚雷"),
        4730 => Some("碎星拉塔恩"),
        4750 => Some("玛莲妮亚"),
        4770 => Some("英雄石像鬼 / 黑剑眷属"),
        4800 => Some("火焰巨人"),
        4810 => Some("黄金树化身"),
        4811 => Some("腐败化身"),
        4910 | 4911 => Some("熔岩土龙"),
        4950 => Some("提比亚的唤声船"),
        4960 => Some("死亡仪式鸟 / 死之鸟"),
        _ => None,
    }
}

/// Curated grace ID -> Chinese name lookup for common Elden Ring + SOTE sites of grace.
pub fn elden_ring_grace_name(grace_id: u32) -> Option<&'static str> {
    match grace_id {
        // 宁姆格福 / 啜泣半岛
        10002950 | 61000 => Some("引导之始"),
        10002951 | 61001 => Some("艾雷教堂"),
        10002952 | 61002 => Some("关卡前方"),
        10002953 => Some("风暴山丘的破屋"),
        10012950 => Some("恶兆妖鬼玛尔基特（史东薇尔）"),
        10022950 => Some("“接肢”葛瑞克（史东薇尔）"),
        61030 => Some("献祭大桥"),
        61035 => Some("摩恩城（城墙前方）"),
        // 湖之利耶尼亚
        62000 => Some("傍湖断崖"),
        62004 => Some("拉斯卡废墟"),
        62010 => Some("学院门前镇"),
        14002950 => Some("魔法学院讨论室"),
        14002951 => Some("大书库（满月女王）"),
        62040 => Some("卡利亚城寨（正门）"),
        // 盖利德
        64000 => Some("奇列姆废墟"),
        64010 => Some("熏火教堂"),
        64030 => Some("红狮子城（广场前）"),
        64031 => Some("“碎星”拉塔恩"),
        64040 => Some("法罗斯要塞"),
        // 亚坛高原 / 古遗迹断崖 / 王城
        39202950 => Some("古遗迹断崖（对岸）"),
        63000 => Some("弃置棺材"),
        63001 => Some("亚坛大道的三岔口"),
        63005 => Some("黄金树山丘"),
        63010 => Some("城墙旁小径"),
        63020 => Some("王城外围幻影树"),
        11002950 => Some("王城东边城墙"),
        11002952 => Some("王城大道旁露台"),
        11002954 => Some("黄金树大教堂"),
        11002955 => Some("女王闺阁"),
        11002956 => Some("艾尔登王座"),
        11102950 => Some("圆桌厅堂"),
        // 火山 / 巨人山顶 / 圣树 / 天空城
        16002950 => Some("火山官邸"),
        65000 => Some("萨米尔废墟"),
        15002950 => Some("圣树树冠"),
        15002955 => Some("圣树底层"),
        13002950 => Some("逐渐崩毁的法姆·亚兹拉（龙教堂）"),
        // 黄金树幽影 DLC
        68000 => Some("墓地平原"),
        68002 => Some("三叉口的十字记号"),
        68010 => Some("正门前方的十字记号"),
        68020 => Some("城塞前方"),
        20002950 => Some("恩希斯城（城主房间）"),
        21002950 => Some("幽影城（物种保藏库一楼）"),
        21002955 => Some("暗室前"),
        20012950 => Some("艾尼尔·伊利姆（神之门前方）"),
        _ => None,
    }
}

#[derive(Deserialize)]
struct RawZhNameTables {
    #[serde(default)]
    place_names: HashMap<String, String>,
    #[serde(default)]
    npc_names: HashMap<String, String>,
}

struct ZhNameTables {
    place_names: HashMap<i32, String>,
    npc_names: HashMap<i32, String>,
}

static ZH_NAME_TABLES: OnceLock<ZhNameTables> = OnceLock::new();

fn zh_name_tables() -> &'static ZhNameTables {
    ZH_NAME_TABLES.get_or_init(|| {
        const RAW: &str = include_str!("../assets/elden_ring_zh_names.json");
        let parsed: RawZhNameTables = serde_json::from_str(RAW).unwrap_or(RawZhNameTables {
            place_names: HashMap::new(),
            npc_names: HashMap::new(),
        });
        let parse_map = |src: HashMap<String, String>| -> HashMap<i32, String> {
            src.into_iter()
                .filter_map(|(k, v)| k.parse::<i32>().ok().map(|id| (id, v)))
                .collect()
        };
        ZhNameTables {
            place_names: parse_map(parsed.place_names),
            npc_names: parse_map(parsed.npc_names),
        }
    })
}

/// Look up an official Simplified Chinese Elden Ring place/grace name by `PlaceName` FMG ID.
pub fn elden_ring_place_name(text_id: i32) -> Option<&'static str> {
    zh_name_tables().place_names.get(&text_id).map(String::as_str)
}

/// Look up an official Simplified Chinese Elden Ring NPC/Boss name by `NpcName` FMG ID.
pub fn elden_ring_npc_name(name_id: i32) -> Option<&'static str> {
    zh_name_tables().npc_names.get(&name_id).map(String::as_str)
}

pub(crate) fn elden_ring_named_npc_in(text: &str) -> Option<&'static str> {
    zh_name_tables()
        .npc_names
        .iter()
        // These are the localized character names; hostile enemy/boss display IDs
        // are in the larger 9-digit range.
        .filter(|(id, name)| (100_000..200_000).contains(*id)
            && name.chars().count() >= 2 && text.contains(name.as_str()))
        .map(|(_, name)| name.as_str())
        .max_by_key(|name| (name.chars().count(), *name))
}

fn vertical_hint_from_dy(dy_m: f32) -> Option<String> {
    if dy_m > 7.0 {
        Some("上方高处".to_string())
    } else if dy_m < -7.0 {
        Some("下方坑/崖底".to_string())
    } else {
        None
    }
}

// The player may be one tile away from the encounter. Never apply these
// defeat flags to a different map family (DLC, Farum Azula etc.).
impl LiveTelemetrySnapshot {
    pub(crate) fn local_sentinel(&self) -> Option<(&'static str, fn(&WorldMilestonesSnapshot) -> bool)> {
        let mut parts = self.map_id_str.as_deref()?.strip_prefix("m60_")?.split('_');
        match (parts.next()?.parse::<u8>().ok()?, parts.next()?.parse::<u8>().ok()?) {
            (41..=43, 35..=37) => Some(("艾雷教堂附近的大树守卫", |flags| flags.limgrave_tree_sentinel_defeated)),
            (39..=42, 50..=52) => Some(("王城正门的双大树守卫", |flags| flags.altus_tree_sentinels_defeated)),
            (43..=46, 51..=54) => Some(("王城入口的龙装大树守卫", |flags| flags.draconic_tree_sentinel_defeated)),
            _ => None,
        }
    }

    pub(crate) fn local_defeated_sentinel(&self) -> Option<&'static str> {
        let (name, defeated) = self.local_sentinel()?;
        defeated(self.world_milestones.as_ref()?).then_some(name)
    }

    fn remove_defeated_sentinels(&mut self) {
        if self.local_defeated_sentinel().is_none() { return; }
        self.nearby_threats.retain(|t| !matches!(t.chr_id, 3250 | 3251) && !t.name.contains("大树守卫"));
        if self.active_boss_name.as_deref().is_some_and(|n|
            n.contains("大树守卫") || n.to_ascii_lowercase().contains("tree sentinel")) {
            self.active_boss_name = None;
            self.active_boss_hp_ratio = None;
            self.in_combat = false;
        }
    }
}

pub fn parse_telemetry_json(raw: &str, now_ms: u64) -> Option<LiveTelemetrySnapshot> {
    let payload: RawTelemetryPayload = serde_json::from_str(raw.trim()).ok()?;
    if payload.timestamp_ms == 0 || now_ms.saturating_sub(payload.timestamp_ms) > TELEMETRY_MAX_AGE_MS
    {
        return None;
    }

    let (map_id_str, region_name) = match payload.map_id {
        Some([a, b, c, d]) if a > 0 => {
            let map_id = format!("m{a:02}_{b:02}_{c:02}_{d:02}");
            let phase = LeyndellPhase::from_live_map(&map_id, payload.world_milestones.as_ref());
            let region = if phase == Some(LeyndellPhase::Unconfirmed) {
                Some("罗德尔（王城状态待确认）")
            } else {
                // Discrete dungeons and towers have a PlaceName entry for their map group.
                // Open-world map tiles use a different namespace.
                let named_dungeon = matches!(a, 30..=35 | 39..=43)
                    .then(|| elden_ring_place_name(i32::from(a) * 1_000 + i32::from(b) * 10))
                    .flatten();
                named_dungeon.or_else(|| map_id_to_region_name(a, b, c, d))
            };
            (Some(map_id), region.map(str::to_string))
        }
        _ => (None, None),
    };

    let last_grace_name = payload
        .last_grace_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| {
            payload
                .last_grace_id
                .and_then(elden_ring_grace_name)
                .map(|s| s.to_string())
        });

    let active_boss_name = payload
        .active_boss_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    let mut nearby_threats: Vec<NearbyThreatInfo> = payload
        .nearby_threats
        .into_iter()
        .filter_map(|t| {
            // Skip player-model / human NPCs (`chr_id < 1000`, e.g., c0120) so passive
            // tarnished NPCs never pose as nearby boss threats.
            if t.chr_id < 1000 || t.hp <= 0 {
                return None;
            }
            // Skip cross-floor entities far above or below the player in multi-level
            // legacy dungeons (e.g., Leyndell Gargoyles 60-115m below) so they are not
            // reported as lurking right on top of the current fog gate.
            if t.dy_m.abs() > 25.0 {
                return None;
            }
            let chr_boss_name = elden_ring_chr_name(t.chr_id);
            let official_name = t.npc_name_id.and_then(elden_ring_npc_name);
            let is_boss = chr_boss_name.is_some();
            // Filter out NG+ regular elite mobs (typically 3,500–8,000 HP like c3100/c3200/c3210);
            // keep all cataloged Bosses regardless of HP, plus unknown mega-bosses >= 9,500 HP.
            if !is_boss && t.max_hp < 9500 {
                return None;
            }
            let name = official_name
                .or(chr_boss_name)
                .unwrap_or("身份未确认的强敌")
                .to_string();
            let vertical_hint = vertical_hint_from_dy(t.dy_m);
            let entity_key = if t.entity_key.trim().is_empty() {
                format!("c{}:{}", t.chr_id, t.npc_param_id)
            } else {
                t.entity_key
            };
            Some(NearbyThreatInfo {
                chr_id: t.chr_id,
                name,
                distance_m: t.distance_m,
                bearing: t.bearing,
                vertical_hint,
                hp: t.hp,
                max_hp: t.max_hp,
                is_boss,
                entity_key,
            })
        })
        .collect();
    nearby_threats.sort_by(|a, b| a.distance_m.total_cmp(&b.distance_m));

    let mut nearby_graces: Vec<NearbyGraceInfo> = payload
        .nearby_graces
        .into_iter()
        .filter_map(|g| {
            let name = elden_ring_place_name(g.text_id)?.to_string();
            Some(NearbyGraceInfo {
                text_id: g.text_id,
                name,
                distance_m: g.distance_m,
                bearing: g.bearing,
                vertical_hint: vertical_hint_from_dy(g.dy_m),
                discovered: g.discovered,
            })
        })
        .collect();
    nearby_graces.sort_by(|a, b| a.distance_m.total_cmp(&b.distance_m));

    let mut nearby_landmarks: Vec<NearbyLandmarkInfo> = payload
        .nearby_landmarks
        .into_iter()
        .filter_map(|l| {
            let name = elden_ring_place_name(l.text_id)?.to_string();
            Some(NearbyLandmarkInfo {
                text_id: l.text_id,
                name,
                distance_m: l.distance_m,
                bearing: l.bearing,
                vertical_hint: vertical_hint_from_dy(l.dy_m),
                discovered: l.discovered,
                cleared: l.cleared,
            })
        })
        .collect();
    nearby_landmarks.sort_by(|a, b| a.distance_m.total_cmp(&b.distance_m));

    let summary_line = match (&region_name, &map_id_str) {
        (Some(region), Some(mid)) => format!("实时定位：{region}（{mid}）"),
        (Some(region), None) => format!("实时定位：{region}"),
        (None, Some(mid)) => format!("实时定位：区块 {mid}"),
        (None, None) => "实时遥测在线（等待读图坐标）".to_string(),
    };

    let mut snapshot = LiveTelemetrySnapshot {
        game_id: payload.game_id,
        source: if payload.source.trim().is_empty() {
            "gamemate_er_telemetry".to_string()
        } else {
            payload.source
        },
        timestamp_ms: payload.timestamp_ms,
        map_id_str,
        region_name,
        block_pos: payload.block_pos,
        world_pos: payload.world_pos,
        yaw: payload.yaw,
        hp: payload.hp,
        max_hp: payload.max_hp,
        fp: payload.fp,
        max_fp: payload.max_fp,
        runes: payload.runes,
        rune_memory: payload.rune_memory,
        in_combat: payload.in_combat.unwrap_or(false),
        last_grace_name,
        active_boss_name,
        active_boss_hp_ratio: payload.active_boss_hp_ratio,
        nearby_threats,
        nearby_graces,
        nearby_landmarks,
        world_milestones: payload.world_milestones,
        new_equipment: payload
            .new_equipment
            .iter()
            .filter(|p| p.id != 0 && p.t != 0 && p.t <= payload.timestamp_ms
                && now_ms.saturating_sub(p.t) <= TELEMETRY_MAX_AGE_MS)
            .filter_map(|p| EquipmentPickup::from_raw(*p))
            .take(8)
            .collect(),
        summary_line,
    };
    snapshot.remove_defeated_sentinels();
    Some(snapshot)
}

pub fn read_fresh_telemetry(game_id: &str, now_ms: u64) -> Option<LiveTelemetrySnapshot> {
    let path = telemetry_file_path(game_id)?;
    let raw = fs::read_to_string(path).ok()?;
    parse_telemetry_json(&raw, now_ms).filter(|frame| frame.game_id == game_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_new_equipment_into_labeled_pickups() {
        let now = 1_795_800_000_000u64;
        let raw = r#"{
            "schema_version": 2,
            "game_id": "elden_ring",
            "timestamp_ms": 1795799998500,
            "new_equipment": [
                {"id": 2180000, "cat": 0, "t": 1795799998000},
                {"id": 3020000, "cat": 2, "t": 1795799998001},
                {"id": 4000000, "cat": 8, "t": 1795799998002},
                {"id": 123, "cat": 4, "t": 1795799993000},
                {"id": 124, "cat": 4, "t": 1795799999000},
                {"id": 125, "cat": 7, "t": 1795799998003}
            ]
        }"#;
        let snap = parse_telemetry_json(raw, now).expect("payload should parse");
        let eq = &snap.new_equipment;
        assert_eq!(eq.len(), 3);
        assert_eq!(eq[0].category, "武器");
        assert_eq!(eq[0].item_id, 2180000);
        assert_eq!(eq[1].category, "护符");
        assert_eq!(eq[2].category, "战灰");
        // 旧版负载（无该字段）也要能解析。
        let legacy = format!(
            r#"{{"schema_version":1,"game_id":"elden_ring","timestamp_ms":{}}}"#,
            now - 500
        );
        let snap = parse_telemetry_json(&legacy, now).expect("legacy payload should parse");
        assert!(snap.new_equipment.is_empty());
    }

    #[test]
    fn weapon_upgrade_levels_collapse_into_base_id() {
        assert_eq!(equipment_announce_key("武器", 1_000_025), 1_000_000);
        assert_eq!(equipment_announce_key("护符", 3_020_000), 3_020_000);
        assert_eq!(equipment_announce_key("战灰", 4_000_000), 4_000_000);
    }

    #[test]
    fn parses_fresh_telemetry_and_resolves_m39_and_m60_regions() {
        let now = 1_795_800_000_000u64;
        let raw_m39 = r#"{
            "schema_version": 1,
            "game_id": "elden_ring",
            "source": "gamemate_er_telemetry_dll",
            "timestamp_ms": 1795799998500,
            "map_id": [39, 20, 0, 0],
            "block_pos": [12.34, -4.5, 88.9],
            "hp": 1450,
            "max_hp": 1800,
            "fp": 180,
            "max_fp": 200,
            "in_combat": true,
            "last_grace_id": 63000
        }"#;
        let snap = parse_telemetry_json(raw_m39, now).expect("fresh payload should parse");
        assert_eq!(snap.map_id_str.as_deref(), Some("m39_20_00_00"));
        assert_eq!(
            snap.region_name.as_deref(),
            Some("古遗迹断崖")
        );
        assert_eq!(snap.last_grace_name.as_deref(), Some("弃置棺材"));
        assert!(snap.in_combat);
        assert!(snap.summary_line.contains("古遗迹断崖"));

        let raw_m60 = r#"{
            "game_id": "elden_ring",
            "timestamp_ms": 1795799999900,
            "map_id": [60, 42, 50, 0],
            "block_pos": [-110.2, 18.0, 240.6]
        }"#;
        let snap2 = parse_telemetry_json(raw_m60, now).expect("fresh m60 payload should parse");
        assert_eq!(snap2.region_name.as_deref(), Some("亚坛高原 / 王城外围"));
        assert_eq!(snap2.map_id_str.as_deref(), Some("m60_42_50_00"));
    }

    #[test]
    fn defeated_sentinels_are_local_to_their_own_encounter() {
        for (map, flag, id, name) in [
            ([60,42,36,0], "limgrave_tree_sentinel_defeated", 3251, "大树守卫"),
            ([60,41,51,0], "altus_tree_sentinels_defeated", 3251, "大树守卫"),
            ([60,45,52,0], "draconic_tree_sentinel_defeated", 3250, "龙装大树守卫"),
        ] {
            let mut raw = serde_json::json!({
                "game_id":"elden_ring","timestamp_ms":10000,"map_id":map,
                "active_boss_name":name,"active_boss_hp_ratio":0.3,"in_combat":true,
                "world_milestones":{},
                "nearby_threats":[
                    {"chr_id":id,"npc_param_id":1,"distance_m":35.0,"bearing":"正西","hp":1000,"max_hp":5000},
                    {"chr_id":4680,"npc_param_id":2,"distance_m":45.0,"bearing":"正东","hp":5000,"max_hp":9000}
                ]
            });
            let parse = |data: &serde_json::Value| parse_telemetry_json(&data.to_string(), 10000).unwrap();
            assert_eq!(parse(&raw).nearby_threats.len(), 2);
            raw["world_milestones"][flag] = true.into();
            let frame = parse(&raw);
            assert!(!frame.in_combat && frame.active_boss_name.is_none() && frame.active_boss_hp_ratio.is_none());
            assert_eq!(frame.nearby_threats.len(), 1);
            assert_eq!(frame.nearby_threats[0].chr_id, 4680);
            assert!(crate::brain::elden_ring_guide::answer("大树守卫我不早杀了吗？", None, Some(&frame))
                .unwrap().contains("已经击败"));
            raw["map_id"] = serde_json::json!([61,50,47,0]);
            assert_eq!(parse(&raw).nearby_threats.len(), 2);
        }
    }

    #[test]
    fn parses_nearby_threats_with_boss_names_and_vertical_hints() {
        let now = 1_795_800_000_000u64;
        let raw = r#"{
            "game_id": "elden_ring",
            "timestamp_ms": 1795799999000,
            "map_id": [60, 39, 51, 0],
            "nearby_threats": [
                {
                    "chr_id": 4680,
                    "npc_param_id": 46800010,
                    "distance_m": 52.4,
                    "bearing": "右前方",
                    "dy_m": -12.0,
                    "hp": 9200,
                    "max_hp": 9200,
                    "entity_key": "m60_39_51:c4680:46800010"
                },
                {
                    "chr_id": 3251,
                    "npc_param_id": 32510000,
                    "distance_m": 38.0,
                    "bearing": "正前方",
                    "dy_m": 2.0,
                    "hp": 6000,
                    "max_hp": 6000,
                    "entity_key": "m60_40_51:c3251:32510000"
                }
            ]
        }"#;
        let snap = parse_telemetry_json(raw, now).expect("should parse threats");
        assert_eq!(snap.nearby_threats.len(), 2);
        // Sorted closest-first
        assert_eq!(snap.nearby_threats[0].name, "大树守卫");
        assert_eq!(snap.nearby_threats[0].vertical_hint, None);
        assert_eq!(snap.nearby_threats[1].name, "坠星兽物");
        assert_eq!(
            snap.nearby_threats[1].vertical_hint.as_deref(),
            Some("下方坑/崖底")
        );
    }

    #[test]
    fn leyndell_uses_current_map_and_progress_without_carrying_over_a_journey() {
        let now = 1_795_800_000_000u64;
        for (map, progress, expected, name) in [
            (0, Some(false), LeyndellPhase::RoyalCapital, "王城罗德尔"),
            (5, Some(true), LeyndellPhase::AshenCapital, "灰烬王城罗德尔"),
            (0, Some(false), LeyndellPhase::RoyalCapital, "王城罗德尔"),
            (0, Some(true), LeyndellPhase::Unconfirmed, "罗德尔（王城状态待确认）"),
            (5, Some(false), LeyndellPhase::Unconfirmed, "罗德尔（王城状态待确认）"),
            (5, None, LeyndellPhase::AshenCapital, "灰烬王城罗德尔"),
        ] {
            let json = serde_json::json!({
                "game_id": "elden_ring",
                "timestamp_ms": now,
                "map_id": [11, map, 0, 0],
                "world_milestones": progress.map(|flag| serde_json::json!({"maliketh_defeated": flag}))
            });
            let snapshot = parse_telemetry_json(&json.to_string(), now).unwrap();
            assert_eq!(snapshot.leyndell_phase(), Some(expected));
            assert_eq!(snapshot.region_name.as_deref(), Some(name));
        }
    }

    #[test]
    fn rejects_stale_or_malformed_telemetry() {
        let now = 1_795_800_000_000u64;
        let stale = format!(
            r#"{{"game_id":"elden_ring","timestamp_ms":{},"map_id":[60,42,50,0]}}"#,
            now - TELEMETRY_MAX_AGE_MS - 1
        );
        assert!(parse_telemetry_json(&stale, now).is_none());
        assert!(parse_telemetry_json("not valid json", now).is_none());
        assert!(
            parse_telemetry_json(r#"{"game_id":"elden_ring","timestamp_ms":0}"#, now).is_none()
        );
    }

    #[test]
    fn filters_out_npcs_and_ng_plus_regular_elites() {
        let now = 1_795_800_000_000u64;
        let raw = r#"{
            "game_id": "elden_ring",
            "timestamp_ms": 1795799999000,
            "map_id": [60, 43, 53, 0],
            "nearby_threats": [
                {
                    "chr_id": 120,
                    "npc_param_id": 1200030,
                    "distance_m": 153.5,
                    "bearing": "右手边",
                    "dy_m": -28.7,
                    "hp": 7708,
                    "max_hp": 7708,
                    "entity_key": "m60_43_53:c120:1200030"
                },
                {
                    "chr_id": 3200,
                    "npc_param_id": 32001933,
                    "distance_m": 20.6,
                    "bearing": "右前方",
                    "dy_m": 0.3,
                    "hp": 6087,
                    "max_hp": 6087,
                    "entity_key": "m60_43_53:c3200:32001933"
                },
                {
                    "chr_id": 3250,
                    "npc_param_id": 32500000,
                    "distance_m": 85.0,
                    "bearing": "正前方",
                    "dy_m": 4.0,
                    "hp": 11000,
                    "max_hp": 11000,
                    "entity_key": "m60_45_53:c3250:32500000"
                },
                {
                    "chr_id": 4999,
                    "npc_param_id": 49990000,
                    "distance_m": 95.0,
                    "bearing": "左前方",
                    "dy_m": 0.0,
                    "hp": 12000,
                    "max_hp": 12000,
                    "entity_key": "m60_45_53:c4999:49990000"
                }
            ]
        }"#;
        let snap = parse_telemetry_json(raw, now).expect("should parse filtered threats");
        assert_eq!(snap.nearby_threats.len(), 2);
        assert_eq!(snap.nearby_threats[0].name, "龙装大树守卫");
        assert!(snap.nearby_threats[0].is_boss);
        assert_eq!(snap.nearby_threats[1].name, "身份未确认的强敌");
        assert_eq!(snap.nearby_threats[1].chr_id, 4999);
        assert!(!snap.nearby_threats[1].is_boss);
    }

    #[test]
    fn resolves_official_zh_place_and_npc_names_and_nearby_markers() {
        assert_eq!(elden_ring_place_name(630011), Some("城外幻影树"));
        assert_eq!(elden_ring_place_name(630014), Some("王城城墙前方"));
        assert_eq!(elden_ring_place_name(68000), Some("墓地平原"));
        assert_eq!(elden_ring_npc_name(903250600), Some("龙装大树守卫"));

        let now = 1_795_800_000_000u64;
        let raw = r#"{
            "game_id": "elden_ring",
            "timestamp_ms": 1795799999500,
            "map_id": [60, 43, 53, 0],
            "nearby_threats": [
                {
                    "chr_id": 4999,
                    "npc_param_id": 32500000,
                    "npc_name_id": 903250600,
                    "distance_m": 60.0,
                    "bearing": "正前方",
                    "dy_m": 1.0,
                    "hp": 11000,
                    "max_hp": 11000,
                    "entity_key": "m60_45_53:c4999:32500000"
                }
            ],
            "nearby_graces": [
                {
                    "text_id": 630014,
                    "distance_m": 95.0,
                    "bearing": "正前方",
                    "dy_m": 8.5,
                    "discovered": false
                },
                {
                    "text_id": 611006,
                    "distance_m": 48.0,
                    "bearing": "左前方",
                    "dy_m": 0.0,
                    "discovered": true
                }
            ],
            "nearby_landmarks": [
                {
                    "text_id": 630014,
                    "distance_m": 110.0,
                    "bearing": "正前方",
                    "dy_m": 0.0,
                    "discovered": true,
                    "cleared": false
                }
            ]
        }"#;
        let snap = parse_telemetry_json(raw, now).expect("should parse markers");
        assert_eq!(snap.nearby_threats[0].name, "龙装大树守卫");
        assert_eq!(snap.nearby_graces.len(), 2);
        assert_eq!(snap.nearby_graces[0].name, "隐居商人的破屋");
        assert!(snap.nearby_graces[0].discovered);
        assert_eq!(snap.nearby_graces[1].name, "王城城墙前方");
        assert_eq!(snap.nearby_graces[1].vertical_hint.as_deref(), Some("上方高处"));
        assert!(!snap.nearby_graces[1].discovered);
        assert_eq!(snap.nearby_landmarks.len(), 1);
        assert_eq!(snap.nearby_landmarks[0].name, "王城城墙前方");
        assert!(!snap.nearby_landmarks[0].cleared);
    }

    #[test]
    fn filters_out_cross_floor_distant_threats_beyond_vertical_threshold() {
        let now = 1_795_800_000_000u64;
        let raw = r#"{
            "game_id": "elden_ring",
            "timestamp_ms": 1795799999500,
            "map_id": [11, 0, 0, 0],
            "nearby_threats": [
                {
                    "chr_id": 4770,
                    "npc_param_id": 47702034,
                    "distance_m": 41.5,
                    "bearing": "右后方",
                    "dy_m": -84.1,
                    "hp": 1247,
                    "max_hp": 1247,
                    "entity_key": "m11_0_0:c4770:47702034"
                },
                {
                    "chr_id": 4810,
                    "npc_param_id": 48100000,
                    "distance_m": 32.0,
                    "bearing": "正前方",
                    "dy_m": -12.0,
                    "hp": 8000,
                    "max_hp": 8000,
                    "entity_key": "m11_0_0:c4810:48100000"
                }
            ]
        }"#;
        let snap = parse_telemetry_json(raw, now).expect("should parse vertical-filtered threats");
        assert_eq!(snap.nearby_threats.len(), 1);
        assert_eq!(snap.nearby_threats[0].chr_id, 4810);
    }
}
