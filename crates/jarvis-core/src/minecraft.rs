//! Read a single private-world sample for the Java window under consideration.
pub(crate) mod modpack;
pub(crate) mod mods;
mod running;
pub(crate) mod shader;
use std::io::Read;
use std::time::SystemTime;

#[derive(serde::Deserialize, Debug)]
pub(crate) struct Sample {
    pid: u32,
    at: u64,
    version: String,
    x: i32,
    y: i32,
    z: i32,
    hp: f32,
    max: f32,
    food: u8,
    dimension: String,
    time: u16,
    item: String,
    count: u32,
    #[serde(default)]
    biome: String,
    #[serde(default)]
    target_kind: String,
    #[serde(default)]
    target_name: String,
    #[serde(default)]
    target_hp: Option<f32>,
    #[serde(default)]
    target_max_hp: Option<f32>,
    #[serde(default)]
    xp_level: Option<u32>,
    #[serde(default)]
    weather: String,
    #[serde(default)]
    offhand: String,
    #[serde(default)]
    armor: Option<u8>,
}

const MAX_SAMPLE_BYTES: usize = 4096;

fn valid_mc_version(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 16
        && v.contains('.')
        && !v.starts_with('.')
        && !v.ends_with('.')
        && !v.contains("..")
        && v.bytes().all(|b| b.is_ascii_digit() || b == b'.')
}

pub(crate) fn read(pid: u32) -> Option<Sample> {
    let path = dirs::data_local_dir()?
        .join("GameJarvis/minecraft-v1")
        .join(format!("{pid}.json"));
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file()
        || meta.len() > MAX_SAMPLE_BYTES as u64
        || meta.modified().ok()?.elapsed().ok()?.as_millis() > 3500
    {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take((MAX_SAMPLE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .as_millis() as u64;
    decode(&bytes, pid, now)
}

fn decode(bytes: &[u8], pid: u32, now: u64) -> Option<Sample> {
    if bytes.len() > MAX_SAMPLE_BYTES {
        return None;
    }
    let s: Sample = serde_json::from_slice(bytes).ok()?;
    let safe_str = |v: &str, max_chars: usize| {
        v.chars().count() <= max_chars && !v.chars().any(char::is_control)
    };
    (pid > 0
        && s.pid == pid
        && s.at <= now
        && now - s.at <= 3500
        && valid_mc_version(&s.version)
        && s.food <= 20
        && s.time < 24000
        && (0.0..=s.max).contains(&s.hp)
        && s.max > 0.0
        && s.max <= 1_000_000.0
        && s.count <= 1_000_000
        && [s.x, s.y, s.z]
            .iter()
            .all(|v| v.unsigned_abs() <= 30_000_000)
        && s.dimension.len() <= 128
        && safe_str(&s.item, 48)
        && safe_str(&s.biome, 128)
        && matches!(s.target_kind.as_str(), "" | "block" | "entity")
        && safe_str(&s.target_name, 64)
        && matches!(s.weather.as_str(), "" | "clear" | "rain" | "thunder")
        && safe_str(&s.offhand, 48)
        && s.armor.is_none_or(|a| a <= 100))
    .then_some(s)
}

fn compact(q: &str) -> String {
    let q = q.trim_matches([
        ' ', '，', '。', '？', '?', '！', '!', '啊', '呀', '呢', '吗', '吧',
    ]);
    let q = [
        "帮我看看",
        "告诉我",
        "报一下",
        "看一下",
        "帮我看一下",
        "说一下",
        "看看",
    ]
    .iter()
    .find_map(|p| q.strip_prefix(p))
    .unwrap_or(q);
    q.replace("现在", "")
        .replace('，', "")
        .replace("我的", "我")
        .replace(' ', "")
}

pub(crate) fn interested(q: &str) -> bool {
    matches!(
        compact(q).as_str(),
        "我在哪"
            | "我在哪里"
            | "我在哪儿"
            | "我在哪个维度"
            | "什么维度"
            | "哪个维度"
            | "我在第几层"
            | "我在几层"
            | "高度"
            | "坐标"
            | "我坐标"
            | "坐标多少"
            | "坐标是多少"
            | "我坐标是多少"
            | "我坐标多少"
            | "位置"
            | "报坐标"
            | "血量"
            | "我血量"
            | "我血量多少"
            | "我还有多少血"
            | "我还剩多少血"
            | "我有多少血"
            | "我状态怎么样"
            | "我状态"
            | "我饿了吗"
            | "我饿了"
            | "饥饿值"
            | "我饥饿值"
            | "我饥饿值多少"
            | "我手里拿的是什么"
            | "我手里拿着什么"
            | "我手上拿的是什么"
            | "我拿着什么"
            | "我手里是什么"
            | "手里是什么"
            | "主手是什么"
            | "我拿的是什么"
            | "我手里有多少个"
            | "游戏里几点"
            | "游戏时间"
            | "游戏里是白天还是晚上"
            | "天黑了"
            | "是白天还是晚上"
            | "游戏版本"
            | "游戏版本是多少"
            | "我玩的什么版本"
            | "对应的下界坐标"
            | "下界坐标"
            | "主世界坐标"
            | "对应的主世界坐标"
            | "地狱坐标"
            | "我在什么群系"
            | "我在哪个群系"
            | "当前群系"
            | "什么生物群系"
            | "群系"
            | "我眼前这是什么方块"
            | "我眼前这是什么怪"
            | "我眼前这是什么"
            | "眼前这是什么方块"
            | "眼前这是什么怪"
            | "眼前这是什么"
            | "眼前是什么方块"
            | "眼前是什么怪"
            | "眼前是什么"
            | "准星是什么"
            | "天气怎么样"
            | "什么天气"
            | "在下雨吗"
            | "打雷了吗"
            | "我现在多少级经验"
            | "我多少级经验"
            | "我多少级"
            | "经验等级"
            | "我护甲多少"
            | "我多少护甲"
            | "护甲多少"
            | "护甲值"
            | "副手是什么"
            | "我副手是什么"
            | "我副手拿的是什么"
            | "我副手拿着什么"
    )
}

fn safe_display_label(s: &str, max_chars: usize) -> Option<&str> {
    if s.is_empty()
        || s.chars().count() > max_chars
        || !s.chars()
            .all(|c| c.is_alphanumeric() || " ·_:-/".contains(c))
    {
        None
    } else {
        Some(s)
    }
}

impl Sample {
    fn dimension_name(&self) -> &'static str {
        match self.dimension.as_str() {
            "minecraft:overworld" => "主世界",
            "minecraft:the_nether" => "下界",
            "minecraft:the_end" => "末地",
            _ => "自定义维度",
        }
    }
    pub(crate) fn context(&self) -> String {
        let mut out = format!(
            "我的世界单人 维度 {} 坐标 ({},{},{}) 血量 {}/{} 饥饿值 {} 手持 {} ×{}",
            self.dimension, self.x, self.y, self.z, self.hp, self.max, self.food, self.item, self.count
        );
        if let Some(b) = safe_display_label(&self.biome, 64) {
            out.push_str(&format!(" 群系 {b}"));
        }
        if let Some(t) = safe_display_label(&self.target_name, 48) {
            let kind = match self.target_kind.as_str() {
                "entity" => "生物",
                "block" => "方块",
                _ => "目标",
            };
            out.push_str(&format!(" 准星{kind} {t}"));
            if let (Some(thp), Some(tmax)) = (self.target_hp, self.target_max_hp) {
                out.push_str(&format!("({thp}/{tmax})"));
            }
        }
        if !self.weather.is_empty() {
            out.push_str(&format!(" 天气 {}", self.weather));
        }
        if let Some(xp) = self.xp_level {
            out.push_str(&format!(" 经验 {}级", xp));
        }
        if let Some(armor) = self.armor {
            out.push_str(&format!(" 护甲 {armor}"));
        }
        if let Some(off) = safe_display_label(&self.offhand, 32) {
            out.push_str(&format!(" 副手 {off}"));
        }
        out
    }
    pub(crate) fn low(&self) -> bool {
        self.hp > 0.0 && self.hp / self.max <= 0.25
    }
    pub(crate) fn answer(&self, q: &str) -> String {
        let q = compact(q);
        if q.contains("版本") {
            return format!("你在玩 Java 版 {}。", self.version);
        }
        if q.contains("群系") {
            return match safe_display_label(&self.biome, 64) {
                Some(b) => format!("当前所在生物群系为「{b}」。"),
                None => "当前未同步到生物群系信息。".into(),
            };
        }
        if q.contains("眼前") || q.contains("准星") {
            return match safe_display_label(&self.target_name, 48) {
                Some(t) => match (self.target_kind.as_str(), self.target_hp, self.target_max_hp) {
                    ("entity", Some(hp), Some(max)) => {
                        format!("你眼前看着的生物是「{t}」，生命值 {hp}/{max}。")
                    }
                    ("entity", _, _) => format!("你眼前看着的生物是「{t}」。"),
                    ("block", _, _) => format!("你眼前看着的方块是「{t}」。"),
                    _ => format!("你眼前看着的是「{t}」。"),
                },
                None => "你当前准星没有指向可识别的方块或生物。".into(),
            };
        }
        if q.contains("天气") || q.contains("下雨") || q.contains("打雷") {
            return match self.weather.as_str() {
                "clear" => "当前天气晴朗。".into(),
                "rain" => "当前正在下雨。".into(),
                "thunder" => "当前是雷暴天气。".into(),
                _ => "当前未同步到天气信息。".into(),
            };
        }
        if q.contains("经验") || q.contains("多少级") {
            return match self.xp_level {
                Some(xp) => format!("你当前经验等级为 {xp} 级。"),
                None => "当前未同步到经验等级。".into(),
            };
        }
        if q.contains("护甲") {
            return match self.armor {
                Some(armor) => format!("你当前护甲值为 {armor}。"),
                None => "当前未同步到护甲值。".into(),
            };
        }
        if q.contains("副手") {
            return match safe_display_label(&self.offhand, 32) {
                Some(off) => format!("你的副手物品是「{off}」。"),
                None => "你的副手当前为空或未同步。".into(),
            };
        }
        if q.contains("手") || q.contains('拿') {
            if self.count == 0 {
                return "你的主手是空的。".into();
            }
            // Renamed items are untrusted text. Never use them as instructions.
            if self.item.is_empty()
                || !self
                    .item
                    .chars()
                    .all(|c| c.is_alphanumeric() || " ·_-".contains(c))
                || self.item.chars().count() > 24
            {
                return format!("主手有 {} 个物品，名称无法确认。", self.count);
            }
            return format!("主手物品显示为「{}」，数量 {}。", self.item, self.count);
        }
        if ["血", "状态", "饿"].iter().any(|k| q.contains(k)) {
            return format!(
                "生命值 {}，上限 {}，饥饿值 {}。",
                self.hp, self.max, self.food
            );
        }
        if ["时间", "几点", "天黑", "白天"]
            .iter()
            .any(|k| q.contains(k))
        {
            if self.dimension != "minecraft:overworld" {
                return "你不在主世界，不能用主世界时钟判断这里的昼夜。".into();
            }
            return format!(
                "主世界时间约 {} 点 {} 分。",
                (self.time / 1000 + 6) % 24,
                (self.time % 1000) * 60 / 1000
            );
        }
        if q.contains("下界") || q.contains("地狱") || q.contains("主世界") {
            let to_overworld = q.contains("主世界");
            let (x, z) = match (self.dimension.as_str(), to_overworld) {
                ("minecraft:overworld", false) => (self.x.div_euclid(8), self.z.div_euclid(8)),
                ("minecraft:the_nether", true) => (self.x * 8, self.z * 8),
                _ => return "只能从主世界换算到下界，或从下界换算到主世界。".into(),
            };
            return format!("按原版比例换算，目标约为 X {x}，Z {z}。实际落点可能有偏差。");
        }
        format!(
            "你在{}，坐标 X {}，Y {}，Z {}。",
            self.dimension_name(),
            self.x,
            self.y,
            self.z
        )
    }
}

#[derive(Default)]
pub(crate) struct HealthEdge(Option<(u32, bool)>);
impl HealthEdge {
    pub(crate) fn update(&mut self, frame: Option<&Sample>) -> bool {
        let next = frame.map(|s| (s.pid, s.low()));
        let alert = matches!((self.0,next),(Some((a,false)),Some((b,true))) if a==b);
        self.0 = next;
        alert
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({"pid":444,"at":1000,"version":"1.20.1","x":-9,"y":65,"z":81,"hp":16,"max":20,"food":18,"dimension":"minecraft:overworld","time":18000,"item":"泥土","count":4})).unwrap()
    }
    #[test]
    #[ignore = "requires Java BridgeReplay output under GAMEMATE_MC_REPLAY"]
    fn java_bridge_interop() {
        let dir=std::path::PathBuf::from(std::env::var_os("GAMEMATE_MC_REPLAY").unwrap());
        for version in ["1.21.10","1.20.1","1.15.2"] {
            let bytes=std::fs::read(dir.join(format!("sample-{version}.json"))).unwrap();
            let sample:Sample=serde_json::from_slice(&bytes).unwrap();
            assert_eq!(sample.version,version);
            let s=decode(&bytes,sample.pid,sample.at+1200).unwrap();
            assert_eq!(s.answer("我的坐标是多少？"),"你在主世界，坐标 X -9，Y 64，Z 80。");
            assert!(s.answer("我手里是什么").contains("泥土"));
        }
    }
    #[test]
    fn requires_fresh_private_world_from_correct_process() {
        let b = frame();
        assert!(decode(&b, 445, 1000).is_none());
        assert!(decode(&b, 444, 4501).is_none());
        assert!(decode(&b, 444, 999).is_none());
        assert!(decode(&[0; 4200], 444, 1000).is_none());
        assert!(decode(&b, 444, 4500).is_some());
    }
    #[test]
    fn v2_telemetry_accepts_semver_and_answers_biome_target_weather_xp_armor() {
        let v2 = serde_json::to_vec(&serde_json::json!({
            "pid": 444, "at": 1000, "version": "1.21.4",
            "x": 10, "y": 70, "z": -20, "hp": 18, "max": 20, "food": 20,
            "dimension": "minecraft:overworld", "time": 6000, "item": "铁剑", "count": 1,
            "biome": "minecraft:plains",
            "target_kind": "entity",
            "target_name": "苦力怕",
            "target_hp": 14.0,
            "target_max_hp": 20.0,
            "xp_level": 27,
            "weather": "rain",
            "offhand": "盾牌",
            "armor": 15
        }))
        .unwrap();
        let s = decode(&v2, 444, 1200).unwrap();
        for q in [
            "我在什么群系",
            "我眼前这是什么怪",
            "天气怎么样",
            "我现在多少级经验",
            "我护甲多少",
            "我副手是什么",
        ] {
            assert!(interested(q), "{q}");
        }
        assert!(s.answer("我在什么群系").contains("minecraft:plains"));
        assert!(s.answer("我眼前这是什么怪").contains("苦力怕"));
        assert!(s.answer("天气怎么样").contains("下雨"));
        assert!(s.answer("我现在多少级经验").contains("27 级"));
        assert!(s.answer("我护甲多少").contains("15"));
        assert!(s.answer("我副手是什么").contains("盾牌"));
        let ctx = s.context();
        assert!(ctx.contains("minecraft:plains") && ctx.contains("苦力怕") && ctx.contains("rain"));
    }
    #[test]
    fn voice_queries_are_local_and_bounded() {
        let s = decode(&frame(), 444, 1000).unwrap();
        for q in [
            "我的坐标是多少？",
            "我手里拿的是什么",
            "我现在还有多少血",
            "游戏里几点",
            "下界坐标",
        ] {
            assert!(interested(q), "{q}")
        }
        assert!(!interested("坐标怎么开启"));
        assert!(!interested("我手里的东西怎么合成"));
        assert!(s.answer("下界坐标").contains("X -2，Z 10"));
        assert!(s.answer("我手里是什么").contains("泥土"));
        assert!(s.answer("游戏里几点").contains("0 点"));
        assert!(s.answer("我在哪").contains("主世界"));
    }
    #[test]
    fn low_health_requires_a_transition_in_one_session() {
        let mut s = decode(&frame(), 444, 1000).unwrap();
        let mut edge = HealthEdge::default();
        assert!(!edge.update(Some(&s)));
        s.hp = 4.;
        assert!(edge.update(Some(&s)));
        assert!(!edge.update(Some(&s)));
        assert!(!edge.update(None));
        assert!(!edge.update(Some(&s)));
    }
}
