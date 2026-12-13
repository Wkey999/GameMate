//! PBZ's file-only companion. Never share these samples with Elden Ring or long-term memory.
use super::*;
use serde::Deserialize;
use std::io::Read;

const AGE: u64 = 2700;
#[path = "pbz_names.rs"]
mod names;
#[cfg(test)]
#[path = "pbz_tests.rs"]
mod tests;

pub(super) const SOURCE: &str = "影之刃零 · 单机实况";
#[derive(Debug, Deserialize, Clone)]
struct Unit {
    label: Option<String>,
    id: u64,
    hp: u32,
    max: u32,
    shachi: Option<[u32; 2]>,
    shield: Option<[u32; 2]>,
}
impl Unit {
    fn valid(&self) -> bool {
        let ok = |[v, m]: [u32; 2]| m > 0 && m <= 100_000_000 && v <= m;
        ok([self.hp, self.max]) && self.shachi.is_none_or(ok) && self.shield.is_none_or(ok)
    }
    fn pct(&self) -> u32 {
        ((self.hp as u64 * 100 + self.max as u64 / 2) / self.max as u64) as u32
    }
}
#[derive(Debug, Deserialize, Clone)]
struct Frame {
    level: Option<String>,
    bridge: Option<u8>,
    gear: Option<Gear>,
    session: String,
    seq: u64,
    epoch: u64,
    at: u64,
    player: Unit,
    xyz: [i32; 3],
    bosses: Vec<Unit>,
}
#[derive(Debug, Deserialize, Clone)]
struct Gear {
    nonce: u64,
    main: Option<String>,
    shadow: Option<String>,
}
impl Frame {
    fn rows(&self) -> Option<Vec<(String, u8)>> {
        if self.bosses.is_empty() {
            return None;
        }
        self.bosses
            .iter()
            .map(|b| {
                let s = b.label.as_deref()?.trim();
                if !(2..=32).contains(&s.chars().count())
                    || !s
                        .chars()
                        .all(|c| matches!(c,'一'..='鿿'|'·'|'：'|':'|'“'|'”'|' '|'0'..='9'))
                    || !s.chars().any(|c| matches!(c, '一'..='鿿'))
                {
                    return None;
                }
                Some((s.into(), b.pct() as u8))
            })
            .collect()
    }
    fn context(&self, nonce: u64) -> String {
        let p = &self.player;
        let mut text = format!("影之刃零 区域 {} 血量 {}/{}。菜单预览不能作为当前装备证据。",
            self.level.as_deref().and_then(names::area).unwrap_or("未知"),p.hp,p.max);
        for (label, pair) in [("杀气",p.shachi),("护盾",p.shield)] {
            if let Some([v,m])=pair { text.push_str(&format!("{label} {v}/{m}。")); }
        }
        for boss in &self.bosses {
            let name = boss.label.as_deref().filter(|_| self.rows().is_some()).unwrap_or("未知");
            text.push_str(&format!("可见首领 {name} {}%。",boss.pct()));
        }
        for slot in ["main","shadow"] {
            if let Some(s)=self.slot_answer(nonce,slot) {text.push_str(&s);}
        }
        text
    }
    fn slot_answer(&self, nonce: u64, slot: &str) -> Option<String> {
        let g = self.gear.as_ref().filter(|g| g.nonce == nonce)?;
        // A colloquial "这什么枪" may refer to a menu preview or another
        // actor. Report only the matching selected slot, never claim a pickup.
        if slot == "spear" {
            let weapon = names::weapon("shadow", g.shadow.as_deref()?)?;
            return weapon
                .ends_with('枪')
                .then(|| format!("当前影之武装槽选中的是{weapon}。"));
        }
        let (name, id) = match slot {
            "main" => ("主武器", g.main.as_deref()?),
            "shadow" => ("影之武装", g.shadow.as_deref()?),
            _ => return None,
        };
        Some(format!(
            "当前{name}槽选中的是{}。",
            names::weapon(slot, id)?
        ))
    }
    fn parse(bytes: &[u8], session: &str, now: u64) -> Option<Self> {
        if bytes.len() > 2048 {
            return None;
        }
        let f: Self = serde_json::from_slice(bytes).ok()?;
        (f.session == session
            && f.seq > 0
            && f.epoch > 0
            && f.player.valid()
            && f.player.id == 0
            && f.bosses.len() <= 3
            && f.bosses
                .iter()
                .enumerate()
                .all(|(i, b)| b.valid() && b.id != 0 && f.bosses[..i].iter().all(|a| a.id != b.id))
            && f.xyz.iter().all(|v| v.unsigned_abs() < 100_000_000)
            && f.fresh(now))
        .then_some(f)
    }
    fn fresh(&self, now: u64) -> bool {
        self.at
            .checked_mul(1000)
            .is_some_and(|at| at <= now && now - at <= AGE)
    }
}

#[derive(PartialEq, Debug, Clone, Copy)]
enum Notice {
    Low,
    Dead,
    LastBar,
    Double,
    Empty,
}
impl Notice {
    fn speech(self) -> (&'static str, &'static str) {
        match self {
            Self::Low => ("lowhp", "血量只有四分之一左右或更低了，先拉开一点。"),
            Self::Dead => ("tease", "这次血量归零了，缓口气再来。"),
            Self::LastBar => ("boss", "这条首领血量快空了，别急着贪刀。"),
            Self::Double => ("boss", "现在有两条首领血条，尽量让两个目标都留在视野里。"),
            Self::Empty => ("boss", "这条血打空了，留意有没有下一阶段。"),
        }
    }
}
#[derive(Default)]
pub(super) struct Tracker {
    pid: u32,
    session: String,
    frame: Option<Frame>,
    last_seq: u64,
    empty_at: Option<u64>,
    last_spoken: Option<u64>,
    last_death: Option<u64>,
    gear_request: Option<u64>,
}
impl Tracker {
    pub(super) fn boss_active(&self) -> bool {
        self.current(self.pid, now_epoch_ms()).is_some_and(|frame| frame.bosses.iter().any(|b| b.hp > 0))
    }
    pub(super) fn boss_rows(&self, pid: u32, now: u64) -> Option<Vec<(String, u8)>> {
        self.current(pid, now)?.rows()
    }
    fn start(&mut self, pid: u32, now: u64) {
        if self.pid != pid {
            *self = Self {
                pid,
                session: format!("{pid}-{now}"),
                ..Self::default()
            }
        }
    }
    fn current(&self, pid: u32, now: u64) -> Option<&Frame> {
        self.frame
            .as_ref()
            .filter(|f| self.pid == pid && pid != 0 && f.fresh(now))
    }
    fn ingest(&mut self, f: Frame, now: u64) -> Option<Notice> {
        if f.session != self.session || f.seq <= self.last_seq || !f.fresh(now) {
            return None;
        }
        self.last_seq = f.seq;
        let old = self.frame.replace(f);
        let next = self.frame.as_ref()?;
        let prev = old
            .as_ref()
            .filter(|p| p.epoch == next.epoch && p.at <= next.at && p.fresh(now));
        let Some(prev) = prev else {
            self.empty_at = None;
            return None;
        };

        if next.player.hp == 0 {
            self.empty_at = None;
            return (prev.player.hp > 0).then_some(Notice::Dead);
        }
        if prev.player.hp == 0 {
            return None;
        }
        if next.bosses.iter().any(|b| b.hp > 0) {
            self.empty_at = None;
        }
        if prev.player.pct() > 25 && next.player.pct() <= 25 {
            return Some(Notice::Low);
        }
        if next.bosses.len() == 1 && prev.bosses.len() == 1 {
            let b = &next.bosses[0];
            let a = &prev.bosses[0];
            if a.id == b.id && a.max == b.max && a.hp > 0 {
                if b.hp == 0 {
                    self.empty_at = Some(now);
                    return Some(Notice::Empty);
                }
                if a.pct() > 15 && b.pct() <= 15 {
                    return Some(Notice::LastBar);
                }
            }
        }
        if prev.bosses.len() < 2 && next.bosses.iter().filter(|b| b.hp > 0).count() == 2 {
            return Some(Notice::Double);
        }
        None
    }
    fn admit(&mut self, n: Notice, now: u64, cooldown: u32) -> bool {
        let (last, secs) = match n {
            Notice::Dead => (&mut self.last_death, cooldown.max(10)),
            _ => (
                &mut self.last_spoken,
                if n == Notice::Low { 12 } else { 35 },
            ),
        };
        if last.is_some_and(|t| now.saturating_sub(t) < secs as u64 * 1000) {
            return false;
        }
        *last = Some(now);
        true
    }
    pub(super) fn answer(&self, pid: u32, q: &str, now: u64) -> Option<String> {
        let normalized = normalize(q);
        let q = normalized.as_str();
        let cur = self.current(pid, now);
        if matches!(
            q,
            "实况连上了"
                | "模组连上了"
                | "mod连上了"
                | "你能读到我的血量"
                | "你能读到我的数据"
                | "影之刃零实况连上了"
                | "游戏数据连上了"
                | "遥测状态"
                | "能读到我的血量"
                | "能读到我的数据"
        ) {
            return Some(
                if cur.is_some() {
                    "影之刃零实况已连接，正在读取当前角色状态。"
                } else {
                    "还没有收到新的单机实况。进入存档后再试，现在可以用看屏问答。"
                }
                .into(),
            );
        }
        if asks_clear(q) {
            return Some(
                if cur.is_some_and(|f| f.bosses.iter().any(|b| b.hp > 0)) {
                    "当前还有首领血量，不能判作已经击败。"
                } else if cur.is_some()
                    && self.empty_at.is_some_and(|t| now.saturating_sub(t) < 12000)
                {
                    "刚才那条血量确实归零了，是否还有下一阶段得看结算。"
                } else {
                    "没拿到明确的击败证据，不能凭血条消失判断输赢。"
                }
                .into(),
            );
        }
        if matches!(
            q,
            "我坐标多少"
                | "我现在的坐标"
                | "我的坐标"
                | "我的坐标是多少"
                | "坐标"
                | "报坐标"
                | "我现在的坐标是多少"
        ) {
            return Some(match cur {
                Some(f) => format!(
                    "游戏世界坐标 X {}，Y {}，高度 Z {}。",
                    f.xyz[0], f.xyz[1], f.xyz[2]
                ),
                None => "暂时没有新的世界坐标。".into(),
            });
        }
        if cur.is_none()
            && (q.contains("杀气") || q.contains("护盾"))
            && (q.starts_with("我") || q.starts_with("杀气"))
            && q.contains("多少")
            && !q.contains("怎么")
        {
            return Some("暂时没收到新的实况数值，不能准确报点数。".into());
        }
        let f = cur?;
        if location(q) {
            let area = names::area(f.level.as_deref()?)?;
            return Some(format!("实况地图显示，你在{area}。"));
        }
        if identity(q) {
            let rows = f.rows()?;
            if q.contains("两个") && rows.len() != 2 {
                return None;
            }
            return Some(hud_answer(&rows, q));
        }
        let p = &f.player;
        if player_hp(q) {
            return Some(format!(
                "你还有 {} 点血，上限 {}，约百分之{}。",
                p.hp,
                p.max,
                p.pct()
            ));
        }
        if matches!(
            q,
            "我还有多少杀气"
                | "我的杀气"
                | "我杀气还有多少"
                | "杀气还有多少"
                | "杀气多少"
                | "我还剩多少杀气"
                | "杀气值"
        ) {
            return Some(
                p.shachi
                    .map(|[v, m]| format!("杀气还剩 {v} 点，上限 {m}。"))
                    .unwrap_or_else(|| "没有读到当前杀气值。".into()),
            );
        }
        if matches!(q, "我的护盾" | "我有多少护盾" | "我的护盾还有多少") {
            return Some(
                p.shield
                    .map(|[v, m]| format!("护盾还剩 {v} 点，上限 {m}。"))
                    .unwrap_or_else(|| "没有读到当前护盾值。".into()),
            );
        }
        if boss_hp(q) {
            return match &f.bosses[..] {
                [b] if b.hp > 0 => {
                    Some(format!("当前首领还有 {} 点血，约百分之{}。", b.hp, b.pct()))
                }
                [b] if b.hp == 0 => Some("当前这条血量归零了，还不能确定战斗结束。".into()),
                [_, _, ..] => Some(format!(
                    "现在有 {} 条首领血量，分别约为{}。",
                    f.bosses.len(),
                    f.bosses
                        .iter()
                        .map(|b| format!("百分之{}", b.pct()))
                        .collect::<Vec<_>>()
                        .join("、")
                )),
                _ => None,
            };
        }
        if matches!(
            q,
            "我状态怎么样"
                | "我的状态"
                | "报一下状态"
                | "我现在状态怎么样"
                | "现在什么情况"
                | "我现在的状态"
        ) {
            let mut ans = format!("你的血量约百分之{}。", p.pct());
            if let Some([v, m]) = p.shachi {
                ans.push_str(&format!("杀气 {v}，上限 {m}。"));
            }
            if !f.bosses.is_empty() {
                ans.push_str(&format!("当前显示 {} 条首领血量。", f.bosses.len()))
            }
            return Some(ans);
        }
        None
    }
}
fn clean(q: &str) -> &str {
    q.trim_matches([
        ' ', '。', '？', '?', '！', '!', '啊', '呀', '呢', '吗', '吧',
    ])
}
fn normalize(q: &str) -> String {
    clean(q).replace([' ', '　'], "").to_ascii_lowercase()
}
fn player_hp(q: &str) -> bool {
    matches!(
        clean(q),
        "我还剩多少血"
            | "我还有多少血"
            | "我多少血"
            | "我现在多少血"
            | "我现在还有多少血"
            | "血量"
            | "我血量多少"
            | "我血量还有多少"
            | "我的血量"
            | "我现在的血量"
            | "我的血量是多少"
            | "我现在还剩多少血"
            | "我剩多少血"
            | "我还有多少血量"
    )
}
fn boss_hp(q: &str) -> bool {
    matches!(
        normalize(q).as_str(),
        "boss还有多少血"
            | "这个boss还有多少血"
            | "boss还有多少血量"
            | "boss的血量"
            | "boss还剩多少血"
            | "这个boss还剩多少血"
            | "他还剩多少血"
            | "他还有多少血"
            | "它还有多少血"
            | "首领还有多少血"
            | "boss血量"
            | "这只boss多少血"
            | "这两个boss还有多少血"
    )
}
fn asks_clear(q: &str) -> bool {
    matches!(
        clean(q).to_ascii_lowercase().as_str(),
        "打死了"
            | "我打死它了"
            | "他死了"
            | "它死了"
            | "boss死了"
            | "boss打死了"
            | "这个boss死了"
            | "我打赢了"
            | "我把它打死了"
            | "boss还活着"
            | "打过了"
    )
}
pub(super) fn identity(q: &str) -> bool {
    matches!(
        normalize(q).as_str(),
        "这个boss是谁"
            | "这是哪个boss"
            | "这是什么boss"
            | "这个boss叫什么"
            | "boss叫什么"
            | "这是谁"
            | "这两个是谁"
            | "这两个boss是谁"
            | "这是什么首领"
            | "这是什么波斯"
            | "这个首领是谁"
    )
}
pub(super) fn wants_hud(q: &str) -> bool {
    identity(q) || boss_hp(q)
}
fn location(raw: &str) -> bool {
    let q = normalize(raw);
    matches!(
        q.strip_prefix("你知道").unwrap_or(&q),
        "我现在在哪里"
            | "我现在在哪"
            | "我在哪"
            | "我在哪儿"
            | "我现在在哪儿"
            | "我在哪里"
            | "我现在在什么地方"
            | "我现在在哪张地图"
            | "这是哪张地图"
            | "我现在在哪个区域"
            | "我现在在哪个地图"
            | "我到哪了"
    )
}
fn slot_query(raw: &str) -> Option<&'static str> {
    let q = normalize(raw);
    let part = q.rsplit(['，', ',', '。']).next()?;
    match part.strip_prefix("你知道").unwrap_or(part) {
        "这什么枪"
        | "这是什么枪"
        | "这把是什么枪"
        | "这把枪叫什么"
        | "我这是什么枪"
        | "我这把枪叫什么" => Some("spear"),
        "我现在用的是什么武器"
        | "我现在拿的什么武器"
        | "我手上是什么武器"
        | "我拿的是什么武器"
        | "我现在拿的是什么武器"
        | "我现在用的什么武器"
        | "我现在的主武器是什么"
        | "我的主武器是什么"
        | "当前主武器"
        | "我的主武器"
        | "这把刀叫什么"
        | "这是什么刀" => Some("main"),
        "我现在用的影之武装是什么"
        | "我现在的影之武装是什么"
        | "我的影之武装是什么"
        | "当前影之武装"
        | "我的影之武装"
        | "我带的什么影之武装"
        | "我装的是什么影之武装" => Some("shadow"),
        _ => None,
    }
}
pub(super) fn wants_frame(q: &str) -> bool {
    wants_hud(q)
        || location(q)
        || slot_query(q).is_some()
        || player_hp(q)
        || matches!(
            clean(q),
            "当前任务是什么"
                | "我的任务是什么"
                | "我现在第几章"
                | "下一步去哪"
                | "现在打谁"
                | "这两个先打谁"
                | "先打哪个"
                | "怎么打这个boss"
        )
}

#[cfg(windows)]
pub(super) fn foreground(pid: u32) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowThreadProcessId,
    };
    let mut current = 0;
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), &mut current);
    }
    pid != 0 && current == pid
}
#[cfg(not(windows))]
pub(super) fn foreground(_: u32) -> bool {
    false
}

fn exchange(session: &str, now: u64, send: bool, gear: Option<u64>) -> Option<Frame> {
    let root = dirs::data_local_dir()?.join("GameJarvis");
    if send {
        let req = root.join("pbz-v1.request");
        if fs::symlink_metadata(&req).is_ok_and(|m| !m.is_file()) {
            return None;
        }
        let mut line = format!("{session} {}", now / 1000);
        if let Some(n) = gear {
            line.push_str(&format!(" {n}"));
        }
        fs::write(req, line).ok()?;
    }
    let path = root.join("pbz-v1.json");
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.is_file()
        || meta.len() > 2048
        || meta.modified().ok()?.elapsed().ok()?.as_millis() > AGE as u128
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    fs::File::open(path)
        .ok()?
        .take(2049)
        .read_to_end(&mut bytes)
        .ok()?;
    Frame::parse(&bytes, session, now)
}

impl JarvisRuntime {
    // Piggyback a one-shot request on the existing foreground worker. No new
    // game thread timer, slot polling, or cached cross-question equipment.
    pub(super) async fn pbz_context(&self, pid: u32, refresh_gear: bool) -> Option<String> {
        self.pbz_context_with(pid, refresh_gear, foreground).await
    }

    async fn pbz_context_with(
        &self, pid: u32, refresh_gear: bool, is_foreground: impl Fn(u32) -> bool,
    ) -> Option<String> {
        let nonce = now_epoch_ms();
        {
            let mut tracker = self.pbz.lock().await;
            let frame = tracker.current(pid, nonce)?;
            if !refresh_gear || frame.bridge != Some(2) || !is_foreground(pid) {
                // A slot sample can predate its enclosing frame. Check both ages.
                let selected = frame.gear.as_ref()
                    .filter(|g| nonce.checked_sub(g.nonce).is_some_and(|age| age <= AGE))
                    .map_or(nonce, |g| g.nonce);
                return Some(frame.context(selected));
            }
            tracker.gear_request = Some(nonce);
        }
        for attempt in 1..=12 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            if !is_foreground(pid) { return None; }
            let tracker = self.pbz.lock().await;
            let frame = tracker.current(pid, now_epoch_ms())?;
            if attempt == 12 || frame.gear.as_ref().is_some_and(|g| g.nonce == nonce) {
                return Some(frame.context(nonce));
            }
        }
        None
    }

    pub(super) async fn pbz_slot(&self, pid: u32, q: &str) -> Option<String> {
        let slot = slot_query(q)?;
        let nonce = now_epoch_ms();
        {
            let mut t = self.pbz.lock().await;
            if t.current(pid, nonce)?.bridge != Some(2) || !foreground(pid) {
                return None;
            }
            t.gear_request = Some(nonce);
        }
        for _ in 0..20 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let t = self.pbz.lock().await;
            let f = t.current(pid, now_epoch_ms())?;
            if f.gear.as_ref().is_some_and(|g| g.nonce == nonce) {
                return if foreground(pid) {
                    f.slot_answer(nonce, slot)
                } else {
                    None
                };
            }
        }
        None
    }
    pub(super) fn spawn_pbz_companion(&self) {
        let rt = self.clone();
        tokio::spawn(async move {
            let mut last_request = 0;
            loop {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let enabled = {
                    let s = rt.state.read().await;
                    s.running
                        && matches!(&s.game_status,GameAttachStatus::Attached{game_id,..} if game_id=="phantom_blade_zero")
                };
                let pid = if enabled {
                    rt.attached_pid.read().await.unwrap_or(0)
                } else {
                    0
                };
                if pid == 0 || !foreground(pid) {
                    if last_request != 0 {
                        *rt.pbz.lock().await = Tracker::default();
                        last_request = 0;
                    }
                    continue;
                }
                let now = now_epoch_ms();
                let mut tracker = rt.pbz.lock().await;
                if tracker.pid != pid {
                    last_request = 0
                }
                tracker.start(pid, now);
                let session = tracker.session.clone();
                let gear = tracker
                    .gear_request
                    .take()
                    .filter(|n| now.saturating_sub(*n) < 1500);
                drop(tracker);
                let send = gear.is_some() || now.saturating_sub(last_request) >= 1800;
                if send {
                    last_request = now
                }
                let Ok(Some(frame)) =
                    tokio::task::spawn_blocking(move || exchange(&session, now, send, gear)).await
                else {
                    continue;
                };
                let Some(notice) = rt.pbz.lock().await.ingest(frame, now_epoch_ms()) else {
                    continue;
                };
                if !foreground(pid) || *rt.attached_pid.read().await != Some(pid) {
                    continue;
                }
                let s = rt.state.read().await;
                let enabled = if notice == Notice::Dead {
                    s.persona_config.death_tease_enabled
                } else {
                    s.persona_config.proactive_radar_enabled
                };
                if !enabled
                    || !matches!(&s.game_status,GameAttachStatus::Attached{game_id,..} if game_id=="phantom_blade_zero")
                    || !proactive_voice_ready(
                        &s,
                        &rt.mic_flags,
                        rt.qa_in_flight.load(Ordering::Acquire),
                    )
                {
                    continue;
                }
                let tone = s.persona_config.tone.clone();
                let cooldown = s.persona_config.death_tease_cooldown_secs;
                drop(s);
                if !rt.pbz.lock().await.admit(notice, now, cooldown) {
                    continue;
                }
                let (tag, line) = notice.speech();
                let speaker = rt.clone();
                tokio::spawn(async move {
                    let s = speaker.state.read().await;
                    if !matches!(&s.game_status,GameAttachStatus::Attached{game_id,..} if game_id=="phantom_blade_zero")
                        || !foreground(pid)
                        || !proactive_voice_ready(
                            &s,
                            &speaker.mic_flags,
                            speaker.qa_in_flight.load(Ordering::Acquire),
                        )
                    {
                        return;
                    }
                    drop(s);
                    speaker
                        .speak_telemetry_event_line(
                            tag,
                            "（影之刃零战况）".into(),
                            SOURCE,
                            line.to_owned(),
                            tone,
                        )
                        .await;
                });
            }
        });
    }
}

pub(super) fn tactics(q: &str) -> bool {
    matches!(
        normalize(q).as_str(),
        "这个boss怎么打"
            | "这两个boss怎么打"
            | "这个首领怎么打"
            | "这两个先打谁"
            | "先打哪个"
            | "怎么打这个boss"
            | "这两个怎么打"
            | "这只boss怎么打"
    )
}
pub(super) fn guide(rows: &[(String, u8)], q: &str) -> Option<(&'static str, NewsReference)> {
    if !tactics(q) {
        return None;
    }
    let has = |name: &str| rows.iter().any(|(n, _)| n == name);
    let (tip, title, site, url) = if has("少主护卫：铁鬼") && has("少主护卫：玉妖") {
        (
            "把两人都留在镜头里。往后拉，让铁鬼先追上来，抓他收招时的空当。",
            "铁鬼、玉妖 · 双人战",
            "522GG",
            "https://m.522gg.com/photo_raiders/1028082.html",
        )
    } else if has("三张脸的诡异魔偶") {
        (
            "魔偶换脸会变招，它消失时先停手，留意传送突袭和杀气消耗。",
            "三张脸的诡异魔偶打法",
            "游民星空",
            "https://www.gamersky.com/handbook/202611/2243971.shtml",
        )
    } else if has("鬼差高手：斩骑") {
        (
            "斩骑下马后，地上拖出长烟时准备闪避。烟里会冲出黑光，硬挡会耗空杀气。",
            "斩骑 · 庞镇路线与招式",
            "游民星空攻略地图",
            "https://www-sky.gamehub.wiki/tools/guide-map/roadbooks/53/map?areaId=25879012&nodeId=2109016377",
        )
    } else {
        return None;
    };
    Some((
        tip,
        NewsReference {
            title: title.into(),
            source: site.into(),
            url: url.into(),
            official: false,
            cached: true,
            published_date: String::new(),
            fetched_at: 0,
        },
    ))
}
pub(super) fn hud_answer(rows: &[(String, u8)], q: &str) -> String {
    rows.iter()
        .map(|(name, hp)| {
            if boss_hp(q) || rows.len() > 1 {
                format!("{name}，血量约百分之{hp}。")
            } else {
                format!("血条上写的是{name}。")
            }
        })
        .collect()
}
