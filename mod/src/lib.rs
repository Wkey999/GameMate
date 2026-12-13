//! GameMate Offline Read-Only Telemetry & Proximity Radar Sidecar DLL for Elden Ring.
//!
//! Strictly read-only: uses version-agnostic Dantelion2 DLRF singleton reflection
//! (`WorldChrMan`, `CSFeManImp`, `CSCamera`) without hardcoded RVA tables so it works
//! across Elden Ring patches (including 2.7.2.0) and writes atomic JSON frames to
//! `%LOCALAPPDATA%\GameJarvis\telemetry\elden_ring.json` every 500ms.

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use eldenring::cs::{
    BonfireWarpParam, CSEventFlagMan, CSFeManImp, ChrIns, ChrSet, NpcParam, PlayerGameData,
    SoloParam, SoloParamRepository, WorldChrMan, WorldMapPointParam,
};
use fromsoftware_shared::FromStatic;
use windows_sys::Win32::Foundation::{BOOL, HINSTANCE, TRUE};
use windows_sys::Win32::System::LibraryLoader::DisableThreadLibraryCalls;
use windows_sys::Win32::System::Threading::{CreateThread, Sleep};

const DLL_PROCESS_ATTACH: u32 = 1;
const DLL_PROCESS_DETACH: u32 = 0;
const INITIAL_WARMUP_TICKS: usize = 8; // 8 * 500ms = 4s before touching DLRF reflection
const POLL_INTERVAL_MS: u32 = 500;
const MAX_SANE_SET_CAPACITY: u32 = 4096;
const MIN_THREAT_DISTANCE_M: f32 = 1.5;
const MAX_THREAT_DISTANCE_M: f32 = 180.0;
const MAX_MAP_MARKER_DISTANCE_M: f32 = 260.0;
const HIGH_HP_THREAT_THRESHOLD: i32 = 3500;
const MAX_REPORTED_THREATS: usize = 5;
const MAX_REPORTED_MARKERS: usize = 5;

static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);
static RADAR_DIAG_ONCE: AtomicU8 = AtomicU8::new(0);

struct NearbyThreatSample {
    chr_id: u32,
    npc_param_id: i32,
    npc_name_id: Option<i32>,
    distance_m: f32,
    bearing: &'static str,
    dy_m: f32,
    hp: i32,
    max_hp: i32,
    entity_key: String,
}

struct NearbyGraceSample {
    text_id: i32,
    distance_m: f32,
    bearing: &'static str,
    dy_m: f32,
    discovered: bool,
}

struct NearbyLandmarkSample {
    text_id: i32,
    distance_m: f32,
    bearing: &'static str,
    dy_m: f32,
    discovered: bool,
    cleared: bool,
}

#[derive(Default)]
struct WorldMilestonesSample {
    godrick_defeated: bool,
    rennala_defeated: bool,
    radahn_defeated: bool,
    rykard_defeated: bool,
    morgott_defeated: bool,
    mohg_defeated: bool,
    malenia_defeated: bool,
    draconic_tree_sentinel_defeated: bool,
    limgrave_tree_sentinel_defeated: bool,
    altus_tree_sentinels_defeated: bool,
    fire_giant_defeated: bool,
    maliketh_defeated: bool,
    messmer_defeated: bool,
    romina_defeated: bool,
    consort_radahn_defeated: bool,
    great_runes_defeated: u8,
}

struct TelemetrySample {
    timestamp_ms: u64,
    map_id: Option<[u8; 4]>,
    block_pos: Option<[f32; 3]>,
    world_pos: Option<[f32; 3]>,
    yaw: Option<f32>,
    hp: Option<i32>,
    max_hp: Option<i32>,
    fp: Option<i32>,
    max_fp: Option<i32>,
    runes: Option<u32>,
    rune_memory: Option<u32>,
    in_combat: bool,
    active_boss_name: Option<String>,
    active_boss_hp_ratio: Option<f32>,
    nearby_threats: Vec<NearbyThreatSample>,
    nearby_graces: Vec<NearbyGraceSample>,
    nearby_landmarks: Vec<NearbyLandmarkSample>,
    world_milestones: Option<WorldMilestonesSample>,
    new_equipment: Vec<EquipmentPickupSample>,
}

/// 新拾取的装备实例：id 为 EquipParam* 参数 ID，cat 为类别码（0 武器 / 1 护甲 / 2 护符 / 4 道具 / 8 战灰）。
#[derive(Clone, Copy)]
struct EquipmentPickupSample {
    id: u32,
    cat: u8,
    t: u64,
}

/// 拾取事件在负载里保留的时长：应用每 2 秒轮询一次，留 6 秒足够兜住丢帧。
const EQUIP_ANNOUNCE_WINDOW_MS: u64 = 6000;
const EQUIP_ANNOUNCE_MAX: usize = 8;

type InventoryCounts = HashMap<(u8, u32), u32>;

#[derive(Default)]
struct InventoryTracker {
    previous: Option<(usize, InventoryCounts)>,
    recent: Vec<EquipmentPickupSample>,
}

impl InventoryTracker {
    fn observe(&mut self, owner: usize, current: InventoryCounts, now: u64) -> Vec<EquipmentPickupSample> {
        self.recent.retain(|event| now.saturating_sub(event.t) <= EQUIP_ANNOUNCE_WINDOW_MS);
        if let Some((previous_owner, previous)) = self.previous.replace((owner, current)) {
            if previous_owner != owner {
                self.recent.clear();
                return Vec::new();
            }
            let (_, current) = self.previous.as_ref().expect("inventory snapshot just set");
            let mut additions: Vec<_> = current.iter()
                .filter(|(item, count)| **count > previous.get(item).copied().unwrap_or(0))
                .map(|(&(cat, id), _)| EquipmentPickupSample { id, cat, t: now })
                .collect();
            additions.sort_unstable_by_key(|event| (event.cat, event.id));
            self.recent.extend(additions.into_iter().take(EQUIP_ANNOUNCE_MAX));
            let old_count = self.recent.len().saturating_sub(EQUIP_ANNOUNCE_MAX);
            self.recent.drain(..old_count);
        }
        self.recent.clone()
    }
}

#[cfg(test)]
mod inventory_tests {
    use super::*;

    #[test]
    fn pickup_events_survive_polling_and_discard_a_prior_character() {
        let mut tracker = InventoryTracker::default();
        let original = InventoryCounts::from([((0, 1_000_000), 1)]);
        assert!(tracker.observe(1, original.clone(), 10_000).is_empty());
        assert!(tracker.observe(1, original.clone(), 10_500).is_empty());
        let added = InventoryCounts::from([((0, 1_000_000), 1), ((4, 123), 1)]);
        let first = tracker.observe(1, added.clone(), 11_000);
        assert_eq!(first.len(), 1);
        assert_eq!((first[0].cat, first[0].id), (4, 123));
        let repeated = tracker.observe(1, added.clone(), 13_000);
        assert_eq!(repeated.len(), 1);
        assert_eq!(repeated[0].t, 11_000);
        assert!(tracker.observe(1, added, 17_001).is_empty());
        assert!(tracker.observe(2, original, 17_500).is_empty());
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn telemetry_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("GameJarvis").join("telemetry"))
}

fn append_log(dir: &PathBuf, line: &str) {
    let path = dir.join("mod.log");
    let entry = format!("[{}] {line}\n", now_epoch_ms());
    if let Ok(existing) = fs::read_to_string(&path) {
        let mut lines: Vec<&str> = existing.lines().collect();
        if lines.len() > 80 {
            lines = lines.split_off(lines.len() - 80);
        }
        let mut out = lines.join("\n");
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&entry);
        let _ = fs::write(path, out);
    } else {
        let _ = fs::write(path, entry);
    }
}

fn format_panic(payload: Box<dyn Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&'static str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "unknown panic payload".to_string()
    }
}

fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

fn is_known_boss_chr_id(chr_id: u32) -> bool {
    matches!(
        chr_id,
        3150 | 3250 | 3251 | 3252 | 4500 | 4510 | 4600 | 4640 | 4660 | 4670 | 4680 | 4690 | 4720
            | 4730 | 4750 | 4770 | 4800 | 4810 | 4811 | 4910 | 4911 | 4950 | 4960
    )
}

fn compass_bearing_from_delta(dx: f32, dz: f32) -> &'static str {
    // Elden Ring world coordinates: +X is East, +Z is North.
    let angle = dx.atan2(dz).to_degrees();
    if (-22.5..22.5).contains(&angle) {
        "正北"
    } else if (22.5..67.5).contains(&angle) {
        "东北"
    } else if (67.5..112.5).contains(&angle) {
        "正东"
    } else if (112.5..157.5).contains(&angle) {
        "东南"
    } else if (-67.5..-22.5).contains(&angle) {
        "西北"
    } else if (-112.5..-67.5).contains(&angle) {
        "正西"
    } else if (-157.5..-112.5).contains(&angle) {
        "西南"
    } else {
        "正南"
    }
}

fn format_sample_json(s: &TelemetrySample) -> String {
    let map_id_json = match s.map_id {
        Some([a, b, c, d]) => format!("[{a},{b},{c},{d}]"),
        None => "null".to_string(),
    };
    let block_pos_json = match s.block_pos {
        Some([x, y, z]) if x.is_finite() && y.is_finite() && z.is_finite() => {
            format!("[{x:.2},{y:.2},{z:.2}]")
        }
        _ => "null".to_string(),
    };
    let world_pos_json = match s.world_pos {
        Some([x, y, z]) if x.is_finite() && y.is_finite() && z.is_finite() => {
            format!("[{x:.2},{y:.2},{z:.2}]")
        }
        _ => "null".to_string(),
    };
    let yaw_json = match s.yaw {
        Some(y) if y.is_finite() => format!("{y:.4}"),
        _ => "null".to_string(),
    };
    let opt_i32 = |v: Option<i32>| v.map(|n| n.to_string()).unwrap_or_else(|| "null".to_string());
    let opt_u32 = |v: Option<u32>| v.map(|n| n.to_string()).unwrap_or_else(|| "null".to_string());
    let boss_name_json = match &s.active_boss_name {
        Some(name) if !name.trim().is_empty() => format!("\"{}\"", json_escape(name.trim())),
        _ => "null".to_string(),
    };
    let boss_ratio_json = match s.active_boss_hp_ratio {
        Some(r) if r.is_finite() => format!("{:.4}", r.clamp(0.0, 1.0)),
        _ => "null".to_string(),
    };

    let threats_json: Vec<String> = s
        .nearby_threats
        .iter()
        .map(|t| {
            let name_id_json = opt_i32(t.npc_name_id);
            format!(
                "{{\"chr_id\":{},\"npc_param_id\":{},\"npc_name_id\":{},\"distance_m\":{:.1},\"bearing\":\"{}\",\
                 \"dy_m\":{:.1},\"hp\":{},\"max_hp\":{},\"entity_key\":\"{}\"}}",
                t.chr_id,
                t.npc_param_id,
                name_id_json,
                t.distance_m,
                json_escape(t.bearing),
                t.dy_m,
                t.hp,
                t.max_hp,
                json_escape(&t.entity_key),
            )
        })
        .collect();

    let graces_json: Vec<String> = s
        .nearby_graces
        .iter()
        .map(|g| {
            format!(
                "{{\"text_id\":{},\"distance_m\":{:.1},\"bearing\":\"{}\",\"dy_m\":{:.1},\"discovered\":{}}}",
                g.text_id,
                g.distance_m,
                json_escape(g.bearing),
                g.dy_m,
                g.discovered,
            )
        })
        .collect();

    let landmarks_json: Vec<String> = s
        .nearby_landmarks
        .iter()
        .map(|l| {
            format!(
                "{{\"text_id\":{},\"distance_m\":{:.1},\"bearing\":\"{}\",\"dy_m\":{:.1},\"discovered\":{},\"cleared\":{}}}",
                l.text_id,
                l.distance_m,
                json_escape(l.bearing),
                l.dy_m,
                l.discovered,
                l.cleared,
            )
        })
        .collect();

    let milestones_json = match &s.world_milestones {
        Some(m) => format!(
            "{{\"godrick_defeated\":{},\"rennala_defeated\":{},\"radahn_defeated\":{},\
             \"rykard_defeated\":{},\"morgott_defeated\":{},\"mohg_defeated\":{},\
             \"malenia_defeated\":{},\"draconic_tree_sentinel_defeated\":{},\
             \"limgrave_tree_sentinel_defeated\":{},\"altus_tree_sentinels_defeated\":{},\
             \"fire_giant_defeated\":{},\"maliketh_defeated\":{},\
             \"messmer_defeated\":{},\"romina_defeated\":{},\
             \"consort_radahn_defeated\":{},\"great_runes_defeated\":{}}}",
            m.godrick_defeated,
            m.rennala_defeated,
            m.radahn_defeated,
            m.rykard_defeated,
            m.morgott_defeated,
            m.mohg_defeated,
            m.malenia_defeated,
            m.draconic_tree_sentinel_defeated,
            m.limgrave_tree_sentinel_defeated,
            m.altus_tree_sentinels_defeated,
            m.fire_giant_defeated,
            m.maliketh_defeated,
            m.messmer_defeated,
            m.romina_defeated,
            m.consort_radahn_defeated,
            m.great_runes_defeated,
        ),
        None => "null".to_string(),
    };

    let new_equipment_json: Vec<String> = s
        .new_equipment
        .iter()
        .map(|p| format!("{{\"id\":{},\"cat\":{},\"t\":{}}}", p.id, p.cat, p.t))
        .collect();

    format!(
        "{{\"schema_version\":2,\"game_id\":\"elden_ring\",\"source\":\"gamemate_er_telemetry_dll\",\
         \"timestamp_ms\":{},\"map_id\":{},\"block_pos\":{},\"world_pos\":{},\"yaw\":{},\
         \"hp\":{},\"max_hp\":{},\"fp\":{},\"max_fp\":{},\"runes\":{},\"rune_memory\":{},\
         \"in_combat\":{},\"active_boss_name\":{},\"active_boss_hp_ratio\":{},\
         \"nearby_threats\":[{}],\"nearby_graces\":[{}],\"nearby_landmarks\":[{}],\
         \"world_milestones\":{},\"new_equipment\":[{}]}}\n",
        s.timestamp_ms,
        map_id_json,
        block_pos_json,
        world_pos_json,
        yaw_json,
        opt_i32(s.hp),
        opt_i32(s.max_hp),
        opt_i32(s.fp),
        opt_i32(s.max_fp),
        opt_u32(s.runes),
        opt_u32(s.rune_memory),
        s.in_combat,
        boss_name_json,
        boss_ratio_json,
        threats_json.join(","),
        graces_json.join(","),
        landmarks_json.join(","),
        milestones_json,
        new_equipment_json.join(","),
    )
}

struct RadarScanContext<'a> {
    player_chr_ptr: *const ChrIns,
    px: f32,
    py: f32,
    pz: f32,
    map_id: Option<[u8; 4]>,
    seen: &'a mut HashSet<usize>,
    threats: &'a mut Vec<NearbyThreatSample>,
    raw_closest: &'a mut Vec<(u32, u8, f32, i32)>,
    scanned_total: &'a mut usize,
}

unsafe fn scan_chr_set(set: &ChrSet<ChrIns>, ctx: &mut RadarScanContext<'_>) {
    let cap = set.capacity;
    if cap == 0 || cap > MAX_SANE_SET_CAPACITY {
        return;
    }
    let entries_ptr = set.entries.as_ptr();
    if entries_ptr.is_null() {
        return;
    }

    for i in 0..(cap as usize) {
        let entry = unsafe { &*entries_ptr.add(i) };
        let Some(chr_nn) = entry.chr_ins else {
            continue;
        };
        let chr_ptr = chr_nn.as_ptr() as *const ChrIns;
        if chr_ptr.is_null() || std::ptr::eq(chr_ptr, ctx.player_chr_ptr) {
            continue;
        }
        if !ctx.seen.insert(chr_ptr as usize) {
            continue;
        }
        let chr = unsafe { &*chr_ptr };
        if chr.character_id == 0 || chr.character_id == 8000 {
            continue;
        }
        // Skip friendly / passive NPC / summon / ghost team types.
        if matches!(chr.team_type, 0 | 1 | 2 | 3 | 4 | 5 | 8 | 10 | 14 | 27 | 28) {
            continue;
        }
        let chr_mods = chr.modules.as_ptr();
        if chr_mods.is_null() {
            continue;
        }
        let chr_data_ptr = unsafe { (*chr_mods).data.as_ptr() };
        let chr_phys_ptr = unsafe { (*chr_mods).physics.as_ptr() };
        if chr_data_ptr.is_null() || chr_phys_ptr.is_null() {
            continue;
        }
        let chr_data = unsafe { &*chr_data_ptr };
        let (e_hp, e_max_hp) = (chr_data.hp, chr_data.max_hp);
        if e_hp <= 0 || e_max_hp <= 0 || e_max_hp > 1_000_000 {
            continue;
        }
        let e_pos = unsafe { (*chr_phys_ptr).position };
        if !e_pos.0.is_finite() || !e_pos.1.is_finite() || !e_pos.2.is_finite() {
            continue;
        }

        let dx = e_pos.0 - ctx.px;
        let dy = e_pos.1 - ctx.py;
        let dz = e_pos.2 - ctx.pz;
        let dist_horiz = (dx * dx + dz * dz).sqrt();
        if dist_horiz < MIN_THREAT_DISTANCE_M || dist_horiz > MAX_THREAT_DISTANCE_M {
            continue;
        }

        *ctx.scanned_total += 1;
        ctx.raw_closest
            .push((chr.character_id, chr.team_type, dist_horiz, e_max_hp));

        if !is_known_boss_chr_id(chr.character_id) && e_max_hp < HIGH_HP_THREAT_THRESHOLD {
            continue;
        }

        let bearing = compass_bearing_from_delta(dx, dz);
        let entity_key = match ctx.map_id {
            Some([a, b, c, _]) => {
                format!("m{a}_{b}_{c}:c{}:{}", chr.character_id, chr.npc_param_id)
            }
            None => format!("c{}:{}", chr.character_id, chr.npc_param_id),
        };

        ctx.threats.push(NearbyThreatSample {
            chr_id: chr.character_id,
            npc_param_id: chr.npc_param_id,
            npc_name_id: None,
            distance_m: dist_horiz,
            bearing,
            dy_m: dy,
            hp: e_hp,
            max_hp: e_max_hp,
            entity_key,
        });
    }
}

fn compute_relative_delta(
    cur_map: [u8; 4],
    cur_pos: [f32; 3],
    area: u8,
    gx: u8,
    gz: u8,
    px: f32,
    py: f32,
    pz: f32,
) -> Option<(f32, f32, f32)> {
    if area != cur_map[0]
        || !px.is_finite()
        || !py.is_finite()
        || !pz.is_finite()
        || !cur_pos[0].is_finite()
        || !cur_pos[1].is_finite()
        || !cur_pos[2].is_finite()
    {
        return None;
    }
    if area == 60 || area == 61 {
        let dgx = gx as i32 - cur_map[1] as i32;
        let dgz = gz as i32 - cur_map[2] as i32;
        if dgx.abs() > 1 || dgz.abs() > 1 {
            return None;
        }
        Some((
            (dgx as f32) * 256.0 + (px - cur_pos[0]),
            py - cur_pos[1],
            (dgz as f32) * 256.0 + (pz - cur_pos[2]),
        ))
    } else if gx == cur_map[1] && gz == cur_map[2] {
        Some((px - cur_pos[0], py - cur_pos[1], pz - cur_pos[2]))
    } else {
        None
    }
}

fn has_solo_param<P: SoloParam>(repo: &SoloParamRepository) -> bool {
    repo.solo_param_holders
        .get(P::INDEX as usize)
        .and_then(|h| h.get_res_cap(0))
        .is_some()
}

unsafe fn enrich_params_and_markers(
    cur_map: Option<[u8; 4]>,
    cur_pos: Option<[f32; 3]>,
    threats: &mut [NearbyThreatSample],
    nearby_graces: &mut Vec<NearbyGraceSample>,
    nearby_landmarks: &mut Vec<NearbyLandmarkSample>,
    world_milestones: &mut Option<WorldMilestonesSample>,
) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let flag_man = CSEventFlagMan::instance_ptr()
            .ok()
            .filter(|p| !p.is_null())
            .map(|p| unsafe { &*p });

        if let Some(fm) = flag_man {
            let get = |fid: u32| fm.virtual_memory_flag.get_flag(fid);
            let godrick_defeated = get(10000800);
            let rennala_defeated = get(14000800);
            let radahn_defeated = get(1252380800);
            let rykard_defeated = get(16000800);
            let morgott_defeated = get(11000800);
            let mohg_defeated = get(12050800);
            let malenia_defeated = get(15000800);
            let great_runes_defeated = [
                godrick_defeated,
                rennala_defeated,
                radahn_defeated,
                rykard_defeated,
                morgott_defeated,
                mohg_defeated,
                malenia_defeated,
            ]
            .into_iter()
            .filter(|b| *b)
            .count() as u8;

            *world_milestones = Some(WorldMilestonesSample {
                godrick_defeated,
                rennala_defeated,
                radahn_defeated,
                rykard_defeated,
                morgott_defeated,
                mohg_defeated,
                malenia_defeated,
                draconic_tree_sentinel_defeated: get(1045520800),
                // Distinct boss defeat events, scoped to the current journey.
                // https://soulsmodding.com/doku.php?id=er-refmat:event-flag-list
                limgrave_tree_sentinel_defeated: get(1042360800),
                altus_tree_sentinels_defeated: get(1041510800),
                fire_giant_defeated: get(1052520800),
                maliketh_defeated: get(13000800),
                messmer_defeated: get(21010800),
                romina_defeated: get(2044450800),
                consort_radahn_defeated: get(20010800),
                great_runes_defeated,
            });
        }

        let Ok(repo_ptr) = SoloParamRepository::instance_ptr() else {
            return;
        };
        if repo_ptr.is_null() {
            return;
        }
        let repo = unsafe { &*repo_ptr };

        if has_solo_param::<NpcParam>(repo) {
            for threat in threats.iter_mut() {
                if threat.npc_param_id > 0 {
                    if let Some(row) = repo.get::<NpcParam>(threat.npc_param_id as u32) {
                        let nid = row.name_id();
                        if nid > 0 {
                            threat.npc_name_id = Some(nid);
                        }
                    }
                }
            }
        }

        let (Some(cmap), Some(cpos)) = (cur_map, cur_pos) else {
            return;
        };

        if has_solo_param::<BonfireWarpParam>(repo) {
            let mut best: HashMap<i32, NearbyGraceSample> = HashMap::new();
            for (_, row) in repo.rows::<BonfireWarpParam>() {
                let text_id = row.text_id1();
                if text_id <= 0 {
                    continue;
                }
                let Some((dx, dy, dz)) = compute_relative_delta(
                    cmap,
                    cpos,
                    row.area_no(),
                    row.grid_x_no(),
                    row.grid_z_no(),
                    row.pos_x(),
                    row.pos_y(),
                    row.pos_z(),
                ) else {
                    continue;
                };
                let dist = (dx * dx + dz * dz).sqrt();
                if dist > MAX_MAP_MARKER_DISTANCE_M {
                    continue;
                }
                let discovered = flag_man
                    .map(|fm| {
                        let fid = row.eventflag_id();
                        fid > 0 && fm.virtual_memory_flag.get_flag(fid)
                    })
                    .unwrap_or(false);
                let sample = NearbyGraceSample {
                    text_id,
                    distance_m: dist,
                    bearing: compass_bearing_from_delta(dx, dz),
                    dy_m: dy,
                    discovered,
                };
                match best.get(&text_id) {
                    Some(prev) if prev.distance_m <= dist => {}
                    _ => {
                        best.insert(text_id, sample);
                    }
                }
            }
            let mut list: Vec<NearbyGraceSample> = best.into_values().collect();
            list.sort_by(|a, b| a.distance_m.total_cmp(&b.distance_m));
            list.truncate(MAX_REPORTED_MARKERS);
            *nearby_graces = list;
        }

        if has_solo_param::<WorldMapPointParam>(repo) {
            let mut best: HashMap<i32, NearbyLandmarkSample> = HashMap::new();
            for (_, row) in repo.rows::<WorldMapPointParam>() {
                let text_id = row.text_id1();
                if text_id <= 0 {
                    continue;
                }
                let Some((dx, dy, dz)) = compute_relative_delta(
                    cmap,
                    cpos,
                    row.area_no(),
                    row.grid_x_no(),
                    row.grid_z_no(),
                    row.pos_x(),
                    row.pos_y(),
                    row.pos_z(),
                ) else {
                    continue;
                };
                let dist = (dx * dx + dz * dz).sqrt();
                if dist > MAX_MAP_MARKER_DISTANCE_M {
                    continue;
                }
                let discovered = flag_man
                    .map(|fm| {
                        let fid = row.event_flag_id();
                        fid > 0 && fm.virtual_memory_flag.get_flag(fid)
                    })
                    .unwrap_or(false);
                let cleared = flag_man
                    .map(|fm| {
                        let cid = row.cleared_event_flag_id();
                        cid > 0 && fm.virtual_memory_flag.get_flag(cid)
                    })
                    .unwrap_or(false);
                let sample = NearbyLandmarkSample {
                    text_id,
                    distance_m: dist,
                    bearing: compass_bearing_from_delta(dx, dz),
                    dy_m: dy,
                    discovered,
                    cleared,
                };
                match best.get(&text_id) {
                    Some(prev) if prev.distance_m <= dist => {}
                    _ => {
                        best.insert(text_id, sample);
                    }
                }
            }
            let mut list: Vec<NearbyLandmarkSample> = best.into_values().collect();
            list.sort_by(|a, b| a.distance_m.total_cmp(&b.distance_m));
            list.truncate(MAX_REPORTED_MARKERS);
            *nearby_landmarks = list;
        }
    }));
}

fn read_inventory_counts(pgd: &PlayerGameData) -> Option<InventoryCounts> {
    let inventory = &pgd.equipment.equip_inventory_data.items_data;
    if !pgd.is_main_player || !(1..=713).contains(&pgd.level)
        || inventory.normal_items_len > inventory.normal_items_capacity
        || inventory.key_items_len > inventory.key_items_capacity
        || inventory.normal_items_capacity == 0
        || inventory.normal_items_capacity > MAX_SANE_SET_CAPACITY
        || inventory.key_items_capacity > MAX_SANE_SET_CAPACITY
    {
        return None;
    }

    let mut counts = InventoryCounts::new();
    let normal = &inventory.normal_entries()[..inventory.normal_items_len as usize];
    for (slots, key_items) in [(normal, false), (inventory.key_entries(), true)] {
        for entry in slots.iter().filter_map(|slot| slot.as_option()) {
            let category = entry.item_id.category() as u8;
            let param = entry.item_id.param_id();
            if param == 0 || entry.quantity == 0 || (category == 4 && !key_items) {
                continue;
            }
            let base_id = if category == 0 && param >= 1_000_000 { param - param % 100 } else { param };
            let count = counts.entry((category, base_id)).or_default();
            *count = count.saturating_add(entry.quantity);
        }
    }
    Some(counts)
}

unsafe fn sample_elden_ring_state(inventory: &mut InventoryTracker) -> Result<(Option<TelemetrySample>, Option<String>), &'static str> {
    let Ok(wcm_ptr) = WorldChrMan::instance_ptr() else {
        return Ok((None, None));
    };
    if wcm_ptr.is_null() {
        return Ok((None, None));
    }
    let wcm = unsafe { &*wcm_ptr };
    let Some(main_player_owned) = wcm.main_player.as_ref() else {
        return Ok((None, None));
    };
    let player_ptr = main_player_owned.as_ptr();
    if player_ptr.is_null() {
        return Ok((None, None));
    }
    let player = unsafe { &*player_ptr };
    let player_chr_ptr = &player.chr_ins as *const ChrIns;

    let blk = player.current_block_id;
    let block_raw: i32 = blk.into();
    let area = blk.area();
    let map_id = if block_raw != -1 && area > 0 && area < 100 {
        Some([area, blk.block(), blk.region(), blk.index()])
    } else {
        None
    };

    let bpos = player.block_position;
    let block_pos = Some([bpos.x, bpos.y, bpos.z]);
    let yaw = if bpos.yaw.is_finite() {
        Some(bpos.yaw)
    } else {
        None
    };
    let wpos = player.chr_ins.chunk_position;
    let world_pos = Some([wpos.0, wpos.1, wpos.2]);

    let (mut hp, mut max_hp, mut fp, mut max_fp) = (None, None, None, None);
    let mut player_havok: Option<(f32, f32, f32)> = None;
    let mut runes: Option<u32> = None;
    let mut rune_memory: Option<u32> = None;
    if (player.player_game_data.as_ptr() as usize) >= 0x10000 {
        if let Ok(Some((rc, rmem))) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let pgd = unsafe { player.player_game_data.as_ref() };
            if pgd.level > 0 && pgd.level <= 713 && pgd.rune_memory >= pgd.rune_count {
                Some((pgd.rune_count, pgd.rune_memory))
            } else {
                None
            }
        })) {
            runes = Some(rc);
            rune_memory = Some(rmem);
        }
    }
    let mods_ptr = player.chr_ins.modules.as_ptr();
    if !mods_ptr.is_null() {
        let data_ptr = unsafe { (*mods_ptr).data.as_ptr() };
        if !data_ptr.is_null() {
            let data = unsafe { &*data_ptr };
            if data.max_hp > 0 && data.max_hp < 100_000 && data.hp >= 0 && data.hp <= data.max_hp {
                hp = Some(data.hp);
                max_hp = Some(data.max_hp);
            }
            if data.max_fp >= 0 && data.max_fp < 20_000 && data.fp >= 0 && data.fp <= data.max_fp {
                fp = Some(data.fp);
                max_fp = Some(data.max_fp);
            }
        }
        let phys_ptr = unsafe { (*mods_ptr).physics.as_ptr() };
        if !phys_ptr.is_null() {
            let pos = unsafe { (*phys_ptr).position };
            if pos.0.is_finite() && pos.1.is_finite() && pos.2.is_finite() {
                player_havok = Some((pos.0, pos.1, pos.2));
            }
        }
    }

    let mut active_boss_name: Option<String> = None;
    let mut active_boss_hp_ratio: Option<f32> = None;
    if let Ok(fe_ptr) = CSFeManImp::instance_ptr() {
        if !fe_ptr.is_null() {
            let fe = unsafe { &*fe_ptr };
            for tag in &fe.frontend_values.boss_list_tag_data {
                if tag.is_visible && tag.hp > 0 && tag.hp_max_uncapped > 0 && tag.hp_max_uncapped < 1_000_000 {
                    let name = tag.chr_name.to_string();
                    if !name.trim().is_empty() {
                        active_boss_name = Some(name);
                        active_boss_hp_ratio =
                            Some(tag.hp as f32 / tag.hp_max_uncapped.max(1) as f32);
                        break;
                    }
                }
            }
        }
    }

    let mut nearby_threats = Vec::new();
    let mut nearby_graces = Vec::new();
    let mut nearby_landmarks = Vec::new();
    let mut world_milestones: Option<WorldMilestonesSample> = None;
    let mut diag_msg: Option<String> = None;
    if let Some((px, py, pz)) = player_havok {
        let mut seen = HashSet::new();
        let mut raw_closest = Vec::new();
        let mut scanned_total = 0usize;
        let open_field_cap = wcm.open_field_chr_set.base.capacity;
        let mut active_sets = 0usize;

        let mut ctx = RadarScanContext {
            player_chr_ptr,
            px,
            py,
            pz,
            map_id,
            seen: &mut seen,
            threats: &mut nearby_threats,
            raw_closest: &mut raw_closest,
            scanned_total: &mut scanned_total,
        };

        unsafe { scan_chr_set(&wcm.open_field_chr_set.base, &mut ctx) };
        for set_opt in &wcm.chr_sets {
            let Some(set_owned) = set_opt.as_ref() else {
                continue;
            };
            let set_ptr = set_owned.as_ptr();
            if set_ptr.is_null() {
                continue;
            }
            active_sets += 1;
            unsafe { scan_chr_set(&*set_ptr, &mut ctx) };
        }

        nearby_threats.sort_by(|a, b| a.distance_m.total_cmp(&b.distance_m));
        nearby_threats.truncate(MAX_REPORTED_THREATS);

        if scanned_total > 0 && RADAR_DIAG_ONCE.load(Ordering::Relaxed) == 0 {
            raw_closest.sort_by(|a, b| a.2.total_cmp(&b.2));
            let top3: Vec<String> = raw_closest
                .iter()
                .take(3)
                .map(|(cid, team, dist, mhp)| {
                    format!("(c{cid},team={team},dist={dist:.1}m,maxhp={mhp})")
                })
                .collect();
            RADAR_DIAG_ONCE.store(1, Ordering::Relaxed);
            diag_msg = Some(format!(
                "Radar diag: open_field_cap={open_field_cap} active_sets={active_sets} scanned={scanned_total} threats={} top3=[{}]",
                nearby_threats.len(),
                top3.join(", ")
            ));
        }
    }

    unsafe {
        enrich_params_and_markers(
            map_id,
            block_pos,
            &mut nearby_threats,
            &mut nearby_graces,
            &mut nearby_landmarks,
            &mut world_milestones,
        );
    }

    let inventory_owner = player.player_game_data.as_ptr();
    let counts = if map_id.is_some() && (inventory_owner as usize) >= 0x10000 {
        read_inventory_counts(unsafe { &*inventory_owner })
    } else {
        None
    };
    let new_equipment = match counts {
        Some(counts) => inventory.observe(inventory_owner as usize, counts, now_epoch_ms()),
        None => {
            *inventory = InventoryTracker::default();
            Vec::new()
        }
    };

    Ok((
        Some(TelemetrySample {
            timestamp_ms: now_epoch_ms(),
            map_id,
            block_pos,
            world_pos,
            yaw,
            hp,
            max_hp,
            fp,
            max_fp,
            runes,
            rune_memory,
            in_combat: active_boss_name.is_some(),
            active_boss_name,
            active_boss_hp_ratio,
            nearby_threats,
            nearby_graces,
            nearby_landmarks,
            world_milestones,
            new_equipment,
        }),
        diag_msg,
    ))
}

fn write_atomic_json(dir: &PathBuf, json: &str) {
    let target = dir.join("elden_ring.json");
    let tmp = dir.join("elden_ring.json.tmp");
    if fs::write(&tmp, json.as_bytes()).is_ok() {
        if fs::rename(&tmp, &target).is_err() {
            let _ = fs::write(&target, json.as_bytes());
        }
    }
}

unsafe extern "system" fn telemetry_worker(_param: *mut c_void) -> u32 {
    let Some(dir) = telemetry_dir() else {
        return 0;
    };
    let _ = fs::create_dir_all(&dir);
    append_log(
        &dir,
        "GameMate read-only telemetry + proximity radar DLL attached (DLRF mode); waiting 4s warmup...",
    );

    for _ in 0..INITIAL_WARMUP_TICKS {
        if STOP_REQUESTED.load(Ordering::Relaxed) {
            return 0;
        }
        unsafe { Sleep(POLL_INTERVAL_MS) };
    }

    let mut logged_world_ready = false;
    let mut logged_first_sample = false;
    let mut logged_panic = false;
    let mut inventory = InventoryTracker::default();

    while !STOP_REQUESTED.load(Ordering::Relaxed) {
        if !logged_world_ready {
            if let Ok(Ok(ptr)) = std::panic::catch_unwind(|| WorldChrMan::instance_ptr()) {
                if !ptr.is_null() {
                    append_log(&dir, "DLRF WorldChrMan singleton resolved cleanly.");
                    logged_world_ready = true;
                }
            }
        }

        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { sample_elden_ring_state(&mut inventory) })) {
            Ok(Ok((maybe_sample, maybe_diag))) => {
                if let Some(diag) = maybe_diag {
                    append_log(&dir, &diag);
                }
                if let Some(s) = maybe_sample {
                    if !logged_first_sample {
                        append_log(
                            &dir,
                            &format!(
                                "First telemetry frame written: map_id={:?} block_pos={:?} threats={}",
                                s.map_id,
                                s.block_pos,
                                s.nearby_threats.len()
                            ),
                        );
                        logged_first_sample = true;
                    }
                    let json = format_sample_json(&s);
                    write_atomic_json(&dir, &json);
                } else {
                    inventory = InventoryTracker::default();
                }
            }
            Ok(Err(_)) => inventory = InventoryTracker::default(),
            Err(payload) => {
                inventory = InventoryTracker::default();
                if !logged_panic {
                    append_log(
                        &dir,
                        &format!(
                            "Caught panic while sampling state: {}",
                            format_panic(payload)
                        ),
                    );
                    logged_panic = true;
                }
            }
        }

        unsafe { Sleep(POLL_INTERVAL_MS) };
    }

    append_log(&dir, "GameMate telemetry DLL detached cleanly.");
    0
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hinst_dll: HINSTANCE,
    fdw_reason: u32,
    _lpv_reserved: *mut c_void,
) -> BOOL {
    match fdw_reason {
        DLL_PROCESS_ATTACH => {
            DisableThreadLibraryCalls(hinst_dll);
            let _handle = CreateThread(
                std::ptr::null(),
                0,
                Some(telemetry_worker),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
            );
        }
        DLL_PROCESS_DETACH => {
            STOP_REQUESTED.store(true, Ordering::Relaxed);
        }
        _ => {}
    }
    TRUE
}
