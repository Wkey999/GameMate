//! Read-only parser for 《艾尔登法环》 PC `ER0000.sl2` / `.co2` BND4 containers.
//! Never writes back to original save files; operates strictly on copied snapshots.

use std::fs;
use std::path::Path;

use super::{SaveAdapter, SaveProgressSummary};

const BND4_MAGIC: &[u8; 4] = b"BND4";
const BND4_HEADER_LEN: usize = 0x40;
const BND4_ENTRY_SIZE: usize = 32;
const BND4_CHECKSUM_LEN: usize = 0x10;
const PROFILE_SLOT_COUNT: usize = 10;
const PROFILE_ACTIVE_FLAGS_REL: usize = 0x1954;
const PROFILE_SUMMARIES_REL: usize = 0x195E;
const PROFILE_SLOT_STRIDE: usize = 0x24C;
const REAL_SL2_USERDATA10_OFFSET: usize = 0x190_03B0;
const PGD_NAME_REL: usize = 0x9C;
const PGD_MIN_LEN: usize = 0xFE;

pub struct EldenRingAdapter;

#[derive(Debug, Clone)]
struct SlotSummary {
    slot_index: usize,
    name: String,
    level: u32,
    seconds_played: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeepSlotData {
    region_name: Option<String>,
    map_code: Option<String>,
    stats: Option<[u32; 8]>,
    held_runes: Option<u32>,
    scadutree_blessing: Option<u8>,
    spirit_ash_blessing: Option<u8>,
}

fn read_u32_le(buf: &[u8], offset: usize) -> Option<u32> {
    let slice = buf.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn decode_utf16le_name(bytes: &[u8]) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let code = u16::from_le_bytes([pair[0], pair[1]]);
        if code == 0 {
            break;
        }
        units.push(code);
    }
    String::from_utf16_lossy(&units).trim().to_string()
}

fn encode_utf16le_with_nul(name: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((name.len() + 1) * 2);
    for unit in name.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn candidate_userdata10_offsets(data: &[u8]) -> Vec<(usize, bool)> {
    let mut offsets = Vec::new();
    let file_count = read_u32_le(data, 0x0C).unwrap_or(0) as usize;
    if file_count > 10 && data.len() >= BND4_HEADER_LEN + 11 * BND4_ENTRY_SIZE {
        let entry10_base = BND4_HEADER_LEN + 10 * BND4_ENTRY_SIZE;
        if let Some(off) = read_u32_le(data, entry10_base + 16) {
            let off_usize = off as usize;
            // Real Steam `ER0000.sl2` BND4 entries lead with a 16-byte MD5 checksum.
            if off_usize + BND4_CHECKSUM_LEN + PROFILE_SUMMARIES_REL + PROFILE_SLOT_STRIDE
                <= data.len()
            {
                offsets.push((off_usize + BND4_CHECKSUM_LEN, true));
            }
            if off_usize + PROFILE_SUMMARIES_REL + PROFILE_SLOT_STRIDE <= data.len() {
                offsets.push((off_usize, false));
            }
        }
    }
    if REAL_SL2_USERDATA10_OFFSET + PROFILE_SUMMARIES_REL + PROFILE_SLOT_STRIDE <= data.len() {
        offsets.push((REAL_SL2_USERDATA10_OFFSET, true));
    }
    offsets
}

fn extract_best_slot(data: &[u8], ud10_offset: usize) -> Option<SlotSummary> {
    let flags_start = ud10_offset + PROFILE_ACTIVE_FLAGS_REL;
    let summaries_start = ud10_offset + PROFILE_SUMMARIES_REL;
    let flags = data.get(flags_start..flags_start + PROFILE_SLOT_COUNT)?;

    let mut candidates = Vec::new();
    for (slot, &active) in flags.iter().enumerate() {
        if active == 0 {
            continue;
        }
        let base = summaries_start + slot * PROFILE_SLOT_STRIDE;
        let Some(block) = data.get(base..base + PROFILE_SLOT_STRIDE) else {
            continue;
        };
        let name = decode_utf16le_name(&block[0..34]);
        let level = read_u32_le(block, 0x22).unwrap_or(0);
        let seconds_played = read_u32_le(block, 0x26).unwrap_or(0);
        if (1..=713).contains(&level) && !name.is_empty() {
            candidates.push(SlotSummary {
                slot_index: slot,
                name,
                level,
                seconds_played,
            });
        }
    }
    candidates
        .into_iter()
        .max_by_key(|c| (c.seconds_played, c.level))
}

/// Map Elden Ring `MapId` `[a, b, c, d]` (`m{a}_{b}_{c}_{d}`) to a readable Chinese zone name.
pub fn map_id_to_region_name(a: u8, b: u8, c: u8, _d: u8) -> Option<&'static str> {
    match a {
        10 => Some("史东薇尔城 / 交界地城堡地牢"),
        11 => match b {
            0 => Some("王城罗德尔"),
            5 => Some("灰烬王城罗德尔"),
            10 => Some("圆桌厅堂"),
            _ => Some("王城罗德尔区域"),
        },
        12 => match b {
            1 => Some("希芙拉河（地下世界）"),
            2 => Some("安瑟尔河 / 腐败湖（地下世界）"),
            3 => Some("深根底层（地下世界）"),
            5 => Some("蒙格温王朝（鲜血圣地）"),
            _ => Some("地下永恒之城区域"),
        },
        13 => Some("逐渐崩毁的法姆·亚兹拉（天空城）"),
        14 => Some("魔法学院雷亚卢卡利亚"),
        15 => Some("米凯拉的圣树 / 圣树分支艾布雷菲尔"),
        16 => Some("火山官邸"),
        18 | 19 => Some("黄金树内部 / 艾尔登王座"),
        20 => match b {
            0 => Some("幽影地 · 塔之镇贝瑞特 / 恩希斯城"),
            1 => Some("幽影地 · 艾尼尔·伊利姆"),
            _ => Some("幽影地 · 角人塔城区域"),
        },
        21 => Some("幽影地 · 幽影城（物种保藏库）"),
        22 | 25 | 28 => Some("幽影地 · 地下遗迹与墓地"),
        30..=35 => Some("地下墓地 / 坑道 / 洞窟"),
        // m39 属于本体（交界地）上亚坛高原入口的「古遗迹断崖」，不是幽影地小型地牢。
        39 => Some("古遗迹断崖 / 交界地山体地牢"),
        40..=43 => Some("幽影地 · 地下锻造遗迹 / 墓地 / 小型地牢"),
        60 => match (b, c) {
            (42..=46, 30..=33) => Some("啜泣半岛 · 摩恩城方向"),
            (40..=48, 0..=35) => Some("啜泣半岛"),
            (42..=43, 36..=38) => Some("宁姆格福西部（艾雷教堂 / 引导之始）"),
            (44..=46, 36..=37) => Some("宁姆格福东部（雾林 / 海德要塞）"),
            (42..=43, 39..=41) => Some("宁姆格福 · 风暴山丘（史东薇尔前）"),
            // Both broad region rules cover these tiles. Do not pick a
            // particular landmark based on match order alone.
            (47..=48, 39..=42) => Some("宁姆格福或盖利德（具体区域待确认）"),
            (38..=48, 36..=42) => Some("宁姆格福 / 风暴山丘"),
            (47..=50, 39..=42) => Some("盖利德 · 艾奥尼亚沼泽"),
            (50..=52, 36..=38) => Some("盖利德南部（红狮子城 / 碎星战场方向）"),
            (48..=53, 43..=46) => Some("桂奥尔龙墓"),
            (47..=60, 34..=46) => Some("盖利德 / 桂奥尔龙墓"),
            (35..=37, 41..=44) => Some("利耶尼亚东岸（湖旁结晶洞窟 / 学院门前镇）"),
            (32..=34, 42..=46) => Some("利耶尼亚西岸（白金村 / 卡利亚城寨方向）"),
            (35..=37, 45..=48) => Some("利耶尼亚北部（魔法学院周边 / 彼鲁姆大道）"),
            (32..=37, 40..=48) => Some("利耶尼亚湖区"),
            (32..=37, 49..=51) => Some("利耶尼亚北部 / 格密尔火山交界"),
            (32..=37, 52..=60) => Some("格密尔火山"),
            (38, 52..=58) => Some("格密尔火山 / 亚坛高原交界"),
            (39, 51) => Some("亚坛高原 · 亚坛大道的三岔口"),
            (40, 51) => Some("亚坛高原 · 王城外围正门台阶（双大树守卫）"),
            (41, 51) => Some("王城外围内侧 · 幻影树与城墙大道"),
            (42..=45, 51..=54) => Some("王城外围深处 · 王城北侧城墙外"),
            (38..=39, 49..=50) => Some("亚坛高原（弃置棺材 / 迪可达斯大升降机）"),
            (39..=41, 54..=56) => Some("亚坛高原北部（风车村 / 日荫城方向）"),
            (38..=41, 49..=56) => Some("亚坛高原"),
            (42..=46, 47..=54) => Some("亚坛高原 / 王城外围"),
            (46..=50, 55..=59) => Some("化圣雪原（通往圣树仪典镇）"),
            (46..=50, 55..=63) => Some("化圣雪原"),
            (51..=54, 51..=54) => Some("巨人山顶 · 火焰大锅 / 巨人墓碑"),
            (51..=54, 55..=59) => Some("巨人山顶北部（索尔城 / 结冰湖）"),
            (47..=60, 48..=63) => Some("巨人山顶 / 禁域"),
            _ => Some("交界地野外"),
        },
        61 => match (b, c) {
            (44..=45, 45..=47) => Some("幽影地 · 塔之镇贝瑞特外围"),
            (44..=47, 43..=48) => Some("幽影地 · 墓地平原"),
            (49..=51, 48..=51) => Some("幽影地 · 幽影亚坛（幽影城外围）"),
            (48..=51, 45..=52) => Some("幽影地 · 幽影亚坛 / 教区"),
            (52..=56, 38..=42) => Some("幽影地 · 谷底森林（癫火区）"),
            (52..=58, 40..=48) => Some("幽影地 · 尖刺山 / 谷底"),
            (44..=51, 36..=42) => Some("幽影地 · 青蓝海岸 / 南岸"),
            (42..=47, 49..=55) => Some("幽影地 · 劳弗古遗迹"),
            _ => Some("黄金树幽影之地"),
        },
        _ => None,
    }
}

fn slot_payload_slice<'a>(
    data: &'a [u8],
    slot_index: usize,
    has_checksum_header: bool,
) -> Option<&'a [u8]> {
    let file_count = read_u32_le(data, 0x0C)? as usize;
    if slot_index >= file_count || data.len() < BND4_HEADER_LEN + (slot_index + 1) * BND4_ENTRY_SIZE
    {
        return None;
    }
    let entry_base = BND4_HEADER_LEN + slot_index * BND4_ENTRY_SIZE;
    let raw_size = read_u32_le(data, entry_base + 8)? as usize;
    let raw_off = read_u32_le(data, entry_base + 16)? as usize;
    let skip = if has_checksum_header {
        BND4_CHECKSUM_LEN
    } else {
        0
    };
    let start = raw_off.checked_add(skip)?;
    let end = raw_off.saturating_add(raw_size).min(data.len());
    if start >= end {
        return None;
    }
    data.get(start..end)
}

fn find_pgd_offset(payload: &[u8], expected_name: &str, expected_level: u32) -> Option<usize> {
    let needle = encode_utf16le_with_nul(expected_name);
    if needle.is_empty() || payload.len() < PGD_NAME_REL + needle.len() {
        return None;
    }
    let mut cursor = 0usize;
    while cursor + needle.len() <= payload.len() {
        let Some(rel) = payload[cursor..]
            .windows(needle.len())
            .position(|w| w == needle.as_slice())
        else {
            break;
        };
        let match_pos = cursor + rel;
        if let Some(pgd) = match_pos.checked_sub(PGD_NAME_REL) {
            if pgd + PGD_MIN_LEN <= payload.len()
                && read_u32_le(payload, pgd + 0x68) == Some(expected_level)
            {
                let mut stats = [0u32; 8];
                let mut ok = true;
                let mut sum = 0u32;
                for (idx, dst) in stats.iter_mut().enumerate() {
                    let val = read_u32_le(payload, pgd + 0x3C + idx * 4).unwrap_or(0);
                    if !(1..=99).contains(&val) {
                        ok = false;
                        break;
                    }
                    *dst = val;
                    sum += val;
                }
                if ok && sum.saturating_sub(79) == expected_level {
                    return Some(pgd);
                }
            }
        }
        cursor = match_pos + 2;
    }
    None
}

fn parse_deep_slot_data(
    data: &[u8],
    slot: &SlotSummary,
    has_checksum_header: bool,
) -> DeepSlotData {
    let payload = slot_payload_slice(data, slot.slot_index, has_checksum_header)
        .or_else(|| slot_payload_slice(data, slot.slot_index, !has_checksum_header));
    let Some(payload) = payload else {
        return DeepSlotData {
            region_name: None,
            map_code: None,
            stats: None,
            held_runes: None,
            scadutree_blessing: None,
            spirit_ash_blessing: None,
        };
    };

    let (region_name, map_code) = if let Some(map_bytes) = payload.get(0x04..0x08) {
        let (d, c, b, a) = (map_bytes[0], map_bytes[1], map_bytes[2], map_bytes[3]);
        if a > 0 {
            let code = format!("m{a:02}_{b:02}_{c:02}_{d:02}");
            let region = map_id_to_region_name(a, b, c, d).map(|s| s.to_string());
            (region, Some(code))
        } else {
            (None, None)
        }
    } else {
        (None, None)
    };

    let pgd = find_pgd_offset(payload, &slot.name, slot.level);
    let (stats, held_runes, scadutree_blessing, spirit_ash_blessing) = if let Some(pgd) = pgd {
        let mut parsed_stats = [0u32; 8];
        for (idx, dst) in parsed_stats.iter_mut().enumerate() {
            *dst = read_u32_le(payload, pgd + 0x3C + idx * 4).unwrap_or(0);
        }
        let runes = read_u32_le(payload, pgd + 0x6C);
        let scadu = payload.get(pgd + 0xFC).copied();
        let ash = payload.get(pgd + 0xFD).copied();
        (Some(parsed_stats), runes, scadu, ash)
    } else {
        (None, None, None, None)
    };

    DeepSlotData {
        region_name,
        map_code,
        stats,
        held_runes,
        scadutree_blessing,
        spirit_ash_blessing,
    }
}

fn infer_build_archetype(stats: [u32; 8]) -> &'static str {
    let [_vig, _mnd, _end, strg, dex, intg, fai, arc] = stats;
    let high_count = [strg, dex, intg, fai, arc]
        .into_iter()
        .filter(|&v| v >= 38)
        .count();
    if high_count >= 3 {
        return "全能水桶混合流";
    }
    let mut ranked = [
        ("力量", strg),
        ("灵巧", dex),
        ("智力", intg),
        ("信仰", fai),
        ("感应", arc),
    ];
    ranked.sort_by(|a, b| b.1.cmp(&a.1));
    match (ranked[0].0, ranked[1].0, ranked[1].1 >= 35) {
        ("力量", "信仰", true) | ("信仰", "力量", true) => "力信祷告重武流",
        ("力量", "智力", true) | ("智力", "力量", true) => "智力学识重剑流",
        ("灵巧", "智力", true) | ("智力", "灵巧", true) => "智敏魔剑士（月隐/名刀流）",
        ("灵巧", "感应", true) | ("感应", "灵巧", true) => "敏输出血神秘流",
        ("力量", "感应", true) | ("感应", "力量", true) => "力感出血重击流",
        ("力量", "灵巧", true) | ("灵巧", "力量", true) => "优质力敏双修流",
        ("智力", "信仰", true) | ("信仰", "智力", true) => "智信双修施法流",
        ("力量", _, _) => "纯力量重武流",
        ("灵巧", _, _) => "纯灵巧居合流",
        ("智力", _, _) => "纯智辉石法师流",
        ("信仰", _, _) => "信仰圣印祷告流",
        ("感应", _, _) => "神秘感应出血流",
        _ => "均衡开荒流",
    }
}

impl SaveAdapter for EldenRingAdapter {
    fn game_id(&self) -> &'static str {
        "elden_ring"
    }

    fn parse_snapshot(&self, snapshot_path: &Path) -> Result<SaveProgressSummary, String> {
        let data = fs::read(snapshot_path)
            .map_err(|e| format!("read elden ring save snapshot failed: {e}"))?;
        if data.len() < BND4_HEADER_LEN || &data[0..4] != BND4_MAGIC {
            return Err("Invalid ER0000.sl2 file: missing BND4 magic header".to_string());
        }

        let mut parsed: Option<(SlotSummary, bool)> = None;
        for (ud10_offset, has_checksum_header) in candidate_userdata10_offsets(&data) {
            if let Some(slot) = extract_best_slot(&data, ud10_offset) {
                parsed = Some((slot, has_checksum_header));
                break;
            }
        }

        let Some((slot, has_checksum_header)) = parsed else {
            return Ok(SaveProgressSummary {
                game_id: self.game_id().to_string(),
                character_name: None,
                character_level: None,
                playtime_minutes: None,
                region_name: None,
                recent_graces_or_checkpoints: Vec::new(),
                key_flags: vec!["已识别到有效的 BND4 存档容器，但未检测到已激活的角色槽位。".to_string()],
                source_file: Some(snapshot_path.to_string_lossy().to_string()),
                summary_line: "艾尔登法环存档容器已定位（暂无活跃角色摘要）".to_string(),
            });
        };

        let deep = parse_deep_slot_data(&data, &slot, has_checksum_header);
        let playtime_minutes = slot.seconds_played / 60;
        let hours = playtime_minutes / 60;
        let mins = playtime_minutes % 60;

        let mut key_flags = Vec::new();
        let mut archetype_note = String::new();
        if let Some(stats) = deep.stats {
            let archetype = infer_build_archetype(stats);
            archetype_note = format!(" · {archetype}");
            key_flags.push(format!("流派倾向: {archetype}"));
            key_flags.push(format!(
                "八维属性: 生命{} 集中{} 耐力{} 力量{} 灵巧{} 智力{} 信仰{} 感应{}",
                stats[0], stats[1], stats[2], stats[3], stats[4], stats[5], stats[6], stats[7]
            ));
            if stats[0] < 35 && slot.level >= 100 {
                key_flags.push("防御提示: 生命力低于 35（中后期高伤环境易被秒）".to_string());
            }
        }
        if let Some(runes) = deep.held_runes {
            key_flags.push(format!("当前持有卢恩: {runes}"));
        }
        match (deep.scadutree_blessing, deep.spirit_ash_blessing) {
            (Some(scadu), Some(ash)) if scadu > 0 || ash > 0 => {
                key_flags.push(format!("幽影树庇护 Lv.{scadu} / 灵灰庇护 Lv.{ash}"));
            }
            _ => {}
        }
        if let Some(code) = &deep.map_code {
            key_flags.push(format!("地图编号: {code}"));
        }

        let region_note = deep
            .region_name
            .as_ref()
            .map(|r| format!(" · 当前区域「{r}」"))
            .unwrap_or_default();
        let scadu_note = deep
            .scadutree_blessing
            .filter(|&v| v > 0)
            .map(|v| format!(" · 幽影树庇护Lv.{v}"))
            .unwrap_or_default();

        let summary_line = format!(
            "角色「{}」Lv.{} · 游玩 {}h{}m{}{}{}",
            slot.name, slot.level, hours, mins, archetype_note, region_note, scadu_note
        );

        Ok(SaveProgressSummary {
            game_id: self.game_id().to_string(),
            character_name: Some(slot.name),
            character_level: Some(slot.level),
            playtime_minutes: Some(playtime_minutes),
            region_name: deep.region_name,
            recent_graces_or_checkpoints: Vec::new(),
            key_flags,
            source_file: Some(snapshot_path.to_string_lossy().to_string()),
            summary_line,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_elden_ring_map_ids_to_chinese_regions() {
        assert_eq!(
            map_id_to_region_name(60, 37, 50, 0),
            Some("利耶尼亚北部 / 格密尔火山交界")
        );
        assert_eq!(
            map_id_to_region_name(60, 39, 51, 0),
            Some("亚坛高原 · 亚坛大道的三岔口")
        );
        assert_eq!(
            map_id_to_region_name(60, 40, 51, 0),
            Some("亚坛高原 · 王城外围正门台阶（双大树守卫）")
        );
        assert_eq!(
            map_id_to_region_name(60, 41, 51, 0),
            Some("王城外围内侧 · 幻影树与城墙大道")
        );
        assert_eq!(
            map_id_to_region_name(60, 43, 53, 0),
            Some("王城外围深处 · 王城北侧城墙外")
        );
        assert_eq!(map_id_to_region_name(60, 36, 54, 0), Some("格密尔火山"));
        assert_eq!(map_id_to_region_name(60, 37, 53, 0), Some("格密尔火山"));
        assert_eq!(map_id_to_region_name(60, 42, 50, 0), Some("亚坛高原 / 王城外围"));
        assert_eq!(map_id_to_region_name(60, 44, 38, 0), Some("宁姆格福 / 风暴山丘"));
        assert_eq!(map_id_to_region_name(60, 48, 39, 0), Some("宁姆格福或盖利德（具体区域待确认）"));
        assert_eq!(map_id_to_region_name(60, 49, 40, 0), Some("盖利德 · 艾奥尼亚沼泽"));
        assert_eq!(map_id_to_region_name(60, 40, 55, 0), Some("亚坛高原北部（风车村 / 日荫城方向）"));
        assert_eq!(map_id_to_region_name(60, 52, 52, 0), Some("巨人山顶 · 火焰大锅 / 巨人墓碑"));
        assert_eq!(map_id_to_region_name(11, 0, 0, 0), Some("王城罗德尔"));
        assert_eq!(map_id_to_region_name(11, 5, 0, 0), Some("灰烬王城罗德尔"));
        assert_eq!(map_id_to_region_name(61, 46, 45, 0), Some("幽影地 · 墓地平原"));
        assert_eq!(map_id_to_region_name(61, 50, 49, 0), Some("幽影地 · 幽影亚坛（幽影城外围）"));
        assert_eq!(map_id_to_region_name(61, 54, 40, 0), Some("幽影地 · 谷底森林（癫火区）"));

        // P0-2 方案 A：m39 是本体「古遗迹断崖」，不得再误判为幽影地小型地牢。
        assert_eq!(
            map_id_to_region_name(39, 20, 0, 0),
            Some("古遗迹断崖 / 交界地山体地牢")
        );
        assert!(!map_id_to_region_name(39, 20, 0, 0)
            .unwrap_or_default()
            .contains("幽影地"));
        // m40..=43 仍归幽影地地下锻造遗迹 / 墓地 / 小型地牢。
        assert!(map_id_to_region_name(41, 0, 0, 0)
            .unwrap_or_default()
            .contains("幽影地"));
    }

    #[test]
    fn parses_synthetic_bnd4_sl2_profile_and_deep_stats() {
        let entry0_off = 0x400usize;
        let entry0_size = 0x1_2000usize;
        let ud10_off = entry0_off + entry0_size;
        let ud10_size = 0x3000usize;
        let mut buf = vec![0u8; ud10_off + ud10_size];
        buf[0..4].copy_from_slice(BND4_MAGIC);
        buf[0x0C..0x10].copy_from_slice(&11u32.to_le_bytes());

        // Entry 0 (slot 0) with 16-byte MD5 header before payload
        let e0_base = BND4_HEADER_LEN;
        buf[e0_base + 8..e0_base + 12].copy_from_slice(&(entry0_size as u32).to_le_bytes());
        buf[e0_base + 16..e0_base + 20].copy_from_slice(&(entry0_off as u32).to_le_bytes());

        let slot0_payload = entry0_off + BND4_CHECKSUM_LEN;
        // MapId: m60_37_50_00 => [0, 50, 37, 60]
        buf[slot0_payload + 0x04..slot0_payload + 0x08].copy_from_slice(&[0, 50, 37, 60]);

        let pgd = slot0_payload + 0x2000;
        let stats: [u32; 8] = [45, 40, 53, 48, 48, 20, 35, 56]; // sum=345 -> lv 266
        for (i, &val) in stats.iter().enumerate() {
            buf[pgd + 0x3C + i * 4..pgd + 0x40 + i * 4].copy_from_slice(&val.to_le_bytes());
        }
        buf[pgd + 0x68..pgd + 0x6C].copy_from_slice(&266u32.to_le_bytes());
        buf[pgd + 0x6C..pgd + 0x70].copy_from_slice(&437_591u32.to_le_bytes());
        let name_utf16 = encode_utf16le_with_nul("褪色者");
        buf[pgd + PGD_NAME_REL..pgd + PGD_NAME_REL + name_utf16.len()]
            .copy_from_slice(&name_utf16);
        buf[pgd + 0xFC] = 16;
        buf[pgd + 0xFD] = 8;

        // Entry 10 (USER_DATA_10) with 16-byte MD5 header before payload
        let e10_base = BND4_HEADER_LEN + 10 * BND4_ENTRY_SIZE;
        buf[e10_base + 8..e10_base + 12].copy_from_slice(&(ud10_size as u32).to_le_bytes());
        buf[e10_base + 16..e10_base + 20].copy_from_slice(&(ud10_off as u32).to_le_bytes());

        let ud10_payload = ud10_off + BND4_CHECKSUM_LEN;
        buf[ud10_payload + PROFILE_ACTIVE_FLAGS_REL] = 1;
        let s0 = ud10_payload + PROFILE_SUMMARIES_REL;
        let name_units: Vec<u16> = "褪色者".encode_utf16().collect();
        for (i, u) in name_units.iter().enumerate() {
            buf[s0 + i * 2..s0 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        buf[s0 + 0x22..s0 + 0x26].copy_from_slice(&266u32.to_le_bytes());
        buf[s0 + 0x26..s0 + 0x2A].copy_from_slice(&348_052u32.to_le_bytes());

        let tmp = std::env::temp_dir().join("jarvis_test_er_deep.sl2");
        fs::write(&tmp, &buf).unwrap();
        let parsed = EldenRingAdapter.parse_snapshot(&tmp).unwrap();
        let _ = fs::remove_file(&tmp);

        assert_eq!(parsed.character_name.as_deref(), Some("褪色者"));
        assert_eq!(parsed.character_level, Some(266));
        assert_eq!(parsed.playtime_minutes, Some(5800));
        assert_eq!(
            parsed.region_name.as_deref(),
            Some("利耶尼亚北部 / 格密尔火山交界")
        );
        assert!(parsed.key_flags.iter().any(|f| f.contains("437591")));
        assert!(parsed.key_flags.iter().any(|f| f.contains("幽影树庇护 Lv.16")));
    }

    #[test]
    #[ignore = "reads an optional real user snapshot; excluded from isolated unit tests"]
    fn parses_real_local_snapshot_if_present() {
        let Some(local_data) = dirs::data_local_dir() else {
            return;
        };
        let path = local_data
            .join("GameJarvis")
            .join("save_snapshots")
            .join("elden_ring_snapshot.sl2");
        if !path.exists() {
            return;
        }
        let parsed = EldenRingAdapter.parse_snapshot(&path).expect("real snapshot should parse");
        println!("REAL_ER_SNAPSHOT => {parsed:#?}");
        assert!(parsed.character_name.is_some());
        assert!(parsed.character_level.unwrap_or(0) > 0);
        assert!(parsed.region_name.is_some());
    }
}
