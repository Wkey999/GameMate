//! The only authority for a promise is the current utterance. Do not expose
//! this per-turn tool to the general agent, history, screenshots or MCP.
use super::*;
use crate::protocol::PendingReminder;
use crate::telemetry::{LiveTelemetrySnapshot, WorldMilestonesSnapshot};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use rig_agent::tool::ToolSet;
use rig_core::{
    message::ToolName,
    tool::{DynamicTool, ToolContext, ToolOutput},
};
use serde_json::{Value, json};

const NAME: &str = "schedule_companion_reminder";
const INVALID: &str =
    "没有设置提醒。请指定未来30秒到7天内的本地时间和80字内的事项，不要包含敏感信息。";
const FAILED: &str = "这次没有确认提醒，请在记忆设置里查看。";

fn parse_cn_or_digits(raw: &str) -> Option<i64> {
    match raw.trim() {
        "一" => Some(1),
        "两" | "二" => Some(2),
        "三" => Some(3),
        "四" => Some(4),
        "五" => Some(5),
        "六" => Some(6),
        "七" => Some(7),
        "八" => Some(8),
        "九" => Some(9),
        "十" => Some(10),
        "十五" => Some(15),
        "二十" => Some(20),
        "三十" => Some(30),
        "四十" => Some(40),
        "四十五" => Some(45),
        "五十" => Some(50),
        "六十" => Some(60),
        "九十" => Some(90),
        n => n.parse::<i64>().ok(),
    }
}

fn parse_duration_spec(when: &str) -> Option<(&'static str, i64)> {
    let w = when
        .trim()
        .trim_end_matches("之后")
        .trim_end_matches("以后")
        .trim_end_matches('后')
        .trim();
    if w == "半分钟" {
        return Some(("delay_seconds", 30));
    }
    if let Some(n) = w.strip_suffix("秒钟").or_else(|| w.strip_suffix('秒')) {
        if let Some(sec) = parse_cn_or_digits(n) {
            return Some(("delay_seconds", sec));
        }
    }
    if let Some(n) = w.strip_suffix("分钟").or_else(|| w.strip_suffix('分')) {
        if let Some(min) = parse_cn_or_digits(n) {
            return Some(("delay_minutes", min));
        }
    }
    None
}

fn strip_reminder_lead(mut s: &str) -> &str {
    loop {
        let trimmed = s.trim_start();
        let next = ["我说", "让你", "请你", "帮我", "给我", "麻烦", "请", "你"]
            .iter()
            .find_map(|p| trimmed.strip_prefix(p));
        match next {
            Some(rest) => s = rest,
            None => return trimmed,
        }
    }
}

fn parse(q: &str, now: NaiveDateTime) -> Option<Value> {
    if q.trim().ends_with(['?', '？', '吗']) {
        return None;
    }
    if [
        "他说", "她说", "我说过", "比如", "例如", "举例",
        "别提醒", "不要提醒", "别计时", "不要定", "取消",
    ]
    .iter()
    .any(|bad| q.contains(bad))
        || q.chars().any(|c| matches!(c, '"' | '“' | '”' | '「' | '」'))
    {
        return None;
    }
    let q = q.trim().trim_end_matches(['。', '！', '!']);
    let q = strip_reminder_lead(q);

    // 1. Direct "<when>提醒我<text>"
    if let Some((when, text)) = q.split_once("提醒我") {
        let when = when
            .trim_end_matches(['，', ',', ' '])
            .trim_start_matches("倒计时")
            .trim_start_matches("计时")
            .trim();
        let text: String = text.trim().chars().filter(|c| !c.is_control()).collect();
        if let Some((key, val)) = parse_duration_spec(when) {
            return Some(json!({"text": text, key: val}));
        }
        let (date, time) = if let Some(t) = when.strip_prefix("明天") {
            (
                now.date().succ_opt()?,
                if t.is_empty() { "10:00" } else { t },
            )
        } else if when == "今晚" {
            (now.date(), "20:00")
        } else if let Some(t) = when.strip_prefix("今天") {
            (now.date(), t)
        } else {
            let t = NaiveDateTime::parse_from_str(when, "%Y-%m-%d %H:%M").ok()?;
            return Some(
                json!({"text":text,"target_local_time":t.format("%Y-%m-%d %H:%M").to_string()}),
            );
        };
        return Some(json!({"text":text,"target_local_time":format!("{date} {}",time.trim())}));
    }

    // 2. Natural spoken "<duration>(之后)叫我(一声)/通知我"
    for marker in ["叫我一声", "叫我", "通知我"] {
        if let Some((before, after)) = q.split_once(marker) {
            let dur = before
                .trim()
                .trim_start_matches("倒计时")
                .trim_start_matches("计时")
                .trim();
            if let Some((key, val)) = parse_duration_spec(dur) {
                let cleaned: String = after.trim().chars().filter(|c| !c.is_control()).collect();
                let text = if cleaned.is_empty() { "时间到了".to_owned() } else { cleaned };
                return Some(json!({"text": text, key: val}));
            }
        }
    }

    // 3. Direct "倒计时<duration>" / "计时<duration>" / "(定个)<duration>(的)倒计时"
    let countdown_q = ["定个", "设个", "来个", "开个", "定时"]
        .iter()
        .find_map(|p| q.strip_prefix(p))
        .unwrap_or(q)
        .trim();
    for prefix in ["倒计时", "计时"] {
        if let Some(rest) = countdown_q.strip_prefix(prefix) {
            if let Some((key, val)) = parse_duration_spec(rest.trim()) {
                return Some(json!({"text": "倒计时结束", key: val}));
            }
        }
    }
    for suffix in ["的倒计时", "倒计时", "的计时", "计时"] {
        if let Some(rest) = countdown_q.strip_suffix(suffix) {
            if let Some((key, val)) = parse_duration_spec(rest.trim()) {
                return Some(json!({"text": "倒计时结束", key: val}));
            }
        }
    }

    None
}

fn due(args: &Value, now: i64) -> Option<i64> {
    let ms = match (
        args.get("delay_seconds"),
        args.get("delay_minutes"),
        args.get("target_local_time"),
    ) {
        (Some(v), None, None) => now.checked_add(v.as_i64()?.checked_mul(1_000)?)?,
        (None, Some(v), None) => now.checked_add(v.as_i64()?.checked_mul(60_000)?)?,
        (None, None, Some(v)) => NaiveDateTime::parse_from_str(v.as_str()?, "%Y-%m-%d %H:%M")
            .ok()?
            .and_local_timezone(Local)
            .single()?
            .timestamp_millis(),
        _ => return None,
    };
    (30_000..=604_800_000)
        .contains(&ms.checked_sub(now)?)
        .then_some(ms)
}

impl JarvisRuntime {
    pub(super) fn publish_reminders(&self, s: &mut SnapshotStatus, list: Vec<PendingReminder>) {
        if s.pending_reminders != list {
            s.pending_reminders = list;
            let _ = self
                .events_tx
                .send(CoreEvent::RemindersChanged(s.pending_reminders.clone()));
        }
    }

    // Called with memory_gate held. No SQLite reads on ordinary 3-second ticks.
    pub(super) async fn refresh_reminders(&self, now: i64) -> Result<(), &'static str> {
        let db = self.memory_store.clone();
        let list = tokio::task::spawn_blocking(move || db.reminders(now))
            .await
            .map_err(|_| "memory_storage_failed")??;
        self.publish_reminders(&mut *self.state.write().await, list);
        Ok(())
    }

    async fn promise(
        &self,
        fence: &fc::FcFence,
        args: &Value,
        now: i64,
    ) -> Result<i64, &'static str> {
        let due = due(args, now).ok_or("invalid_reminder")?;
        let text = args["text"].as_str().ok_or("invalid_reminder")?.to_owned();
        let _gate = self.memory_gate.lock().await;
        let state = self.state.read().await;
        if !self.fc_state_valid(&state, fence) || state.pending_tool_approval.is_some() {
            return Err("interrupted");
        }
        let source = self.conversation.lock().await.active_topic_id();
        drop(state);
        let db = self.memory_store.clone();
        let saved = tokio::task::spawn_blocking(move || {
            db.schedule_reminder(source, &text, due, now, None)
        })
        .await
        .map_err(|_| "memory_storage_failed")??;
        self.refresh_reminders(now).await?;
        Ok(saved)
    }

    pub(super) async fn execute_schedule_reminder(
        &self,
        fence: &fc::FcFence,
        args: &Value,
        now: DateTime<Local>,
    ) -> String {
        let expected = args.clone();
        let rt = self.clone();
        let fence = fence.clone();
        let mut set = ToolSet::default();
        let schema = json!({"type":"object","required":["text"],"properties":{
          "text":{"type":"string","minLength":1,"maxLength":80},
          "delay_seconds":{"type":"integer","minimum":30,"maximum":604800},
          "delay_minutes":{"type":"integer","minimum":1,"maximum":10080},
          "target_local_time":{"type":"string","description":"YYYY-MM-DD HH:MM 本地时间"}},
          "oneOf":[{"required":["delay_seconds"]},{"required":["delay_minutes"]},{"required":["target_local_time"]}],"additionalProperties":false});
        set.add_dynamic_tool(DynamicTool::new(
            ToolName::new(NAME).expect("static tool name"),
            "仅按本轮用户明确请求设置一次本地提醒。",
            schema.clone(),
            move |input| {
                let rt = rt.clone();
                let fence = fence.clone();
                let valid = input == expected && jsonschema::is_valid(&schema, &input);
                Box::pin(async move {
                    let result = if valid {
                        rt.promise(&fence, &input, now.timestamp_millis()).await
                    } else {
                        Err("invalid_reminder")
                    };
                    Ok(ToolOutput::json(json!(result)))
                })
            },
        ));
        let result = set
            .execute(NAME, args.to_string(), &mut ToolContext::new())
            .await;
        let Some(value) = result.output().as_json() else {
            return FAILED.into();
        };
        match value["Ok"]
            .as_i64()
            .and_then(|t| Local.timestamp_millis_opt(t).single())
        {
            Some(at) => {
                let text = args["text"].as_str().unwrap_or("到时间了");
                if let Some(sec) = args.get("delay_seconds").and_then(Value::as_i64) {
                    if sec < 60 {
                        format!(
                            "好，{sec}秒后（{}）提醒你：{text}。",
                            at.format("%H点%M分%S秒")
                        )
                    } else {
                        format!("好，{}提醒你：{text}。", at.format("%m月%d日%H点%M分%S秒"))
                    }
                } else {
                    format!("好，{}提醒你：{text}。", at.format("%m月%d日%H点%M分"))
                }
            }
            None => match value["Err"].as_str() {
                Some("invalid_reminder") => INVALID,
                Some("reminders_full") => "已有30条待提醒事项，请先取消一条。",
                _ => FAILED,
            }
            .into(),
        }
    }

    pub(super) async fn reminder_request(
        &self,
        q: &str,
        fence: &fc::FcFence,
        now: DateTime<Local>,
    ) -> Option<String> {
        let Some(args) = parse(q, now.naive_local()) else {
            let explicit_attempt = q.contains("提醒我")
                && !["他说", "她说", "我说过", "比如", "例如", "举例", "别提醒", "不要提醒", "别计时", "不要定", "取消"]
                    .iter()
                    .any(|b| q.contains(b))
                && !q.trim().ends_with(['?', '？', '吗']);
            return explicit_attempt.then(|| INVALID.to_string());
        };
        Some(self.execute_schedule_reminder(fence, &args, now).await)
    }

    pub(super) async fn cancel_pending(&self, id: String) -> Result<(), &'static str> {
        let _gate = self.memory_gate.lock().await;
        self.stop_reminder(Some(&id), None).await;
        let db = self.memory_store.clone();
        let now = Local::now().timestamp_millis();
        tokio::task::spawn_blocking(move || db.cancel_reminder(&id, now))
            .await
            .map_err(|_| "memory_storage_failed")??;
        self.refresh_reminders(now).await
    }

    pub(super) async fn delete_conversation_archive(
        &self,
        source: u64,
    ) -> Result<(), &'static str> {
        let _gate = self.memory_gate.lock().await;
        if self.conversation.lock().await.active_topic_id() == source {
            return Err("conversation_archive_unavailable");
        }
        self.stop_reminder(None, Some(source)).await;
        // Erase pending content first. A failed archive rewrite is safe to retry.
        let db = self.memory_store.clone();
        tokio::task::spawn_blocking(move || db.clear_source(source))
            .await
            .map_err(|_| "memory_storage_failed")??;
        self.refresh_reminders(Local::now().timestamp_millis())
            .await?;
        let mut state = self.state.write().await;
        let mut memory = self.conversation.lock().await;
        memory
            .delete_conversation_archive(source)
            .map_err(|_| "conversation_write_failed")?;
        state.conversation_archives = memory.archives();
        let _ = self.events_tx.send(CoreEvent::ConversationChanged {
            conversation_revision: state.conversation_revision,
            conversation_turns: state.conversation_turns,
            conversation_archives: state.conversation_archives.clone(),
            recent_qa: state.recent_qa.clone(),
        });
        Ok(())
    }
}

// Only accept names that can be tied to a final encounter flag. The bridge
// emits positive HP bars only. Different phases may have different names.
type Encounter = (&'static str, fn(&WorldMilestonesSnapshot) -> bool);

fn encounter(t: &LiveTelemetrySnapshot) -> Option<Encounter> {
    if !t
        .active_boss_hp_ratio
        .is_some_and(|hp| hp > 0.0 && hp <= 1.0)
    {
        return None;
    }
    let name = t.active_boss_name.as_deref()?;
    let boss: Encounter = match name {
        "“接肢”葛瑞克" => ("葛瑞克", |f| f.godrick_defeated),
        "“满月女王”蕾娜菈" => ("蕾娜菈", |f| f.rennala_defeated),
        "“碎星”拉塔恩" => ("碎星拉塔恩", |f| f.radahn_defeated),
        "噬神大蛇" | "“亵渎君王”拉卡德" => ("拉卡德", |f| f.rykard_defeated),
        "“恶兆王”蒙葛特" => ("蒙葛特", |f| f.morgott_defeated),
        "“鲜血君王”蒙格" => ("鲜血君王蒙格", |f| f.mohg_defeated),
        "“米凯拉的锋刃”玛莲妮亚" | "“腐败女神”玛莲妮亚" | "玛莲妮亚" | "女武神" => {
            ("玛莲妮亚", |f| f.malenia_defeated)
        }
        "火焰巨人" => ("火焰巨人", |f| f.fire_giant_defeated),
        "野兽祭司" | "“黑剑”玛利喀斯" => ("玛利喀斯", |f| f.maliketh_defeated),
        "“穿刺者”梅瑟莫" | "“恶之蛇”梅瑟莫" => {
            ("梅瑟莫", |f| f.messmer_defeated)
        }
        "“花蕾圣女”萝蜜娜" => ("萝蜜娜", |f| f.romina_defeated),
        "“约定之王”拉塔恩" | "“米凯拉的王”拉塔恩" => {
            ("约定之王拉塔恩", |f| f.consort_radahn_defeated)
        }
        "大树守卫" | "龙装大树守卫" => {
            let (local, flag) = t.local_sentinel()?;
            if !local.ends_with(name) || local.contains("龙装") != name.starts_with("龙装") {
                return None;
            }
            (local, flag)
        }
        _ => return None,
    };
    Some(boss)
}

#[derive(Default)]
pub(super) struct BossAttempts {
    revision: u64,
    last: Option<(u64, Option<i32>, Option<&'static str>)>,
    // A flag may arrive several samples after the last visible bar.
    fighting: Option<Encounter>,
    counts: HashMap<&'static str, u8>,
}

impl BossAttempts {
    fn observe(
        &mut self,
        revision: u64,
        t: &LiveTelemetrySnapshot,
    ) -> Option<(&'static str, bool)> {
        if t.game_id != "elden_ring" {
            *self = Self::default();
            return None;
        }
        if self.revision != revision {
            self.revision = revision;
            self.counts.clear();
            self.last = None;
        }
        if self.last.is_some_and(|(at, ..)| at >= t.timestamp_ms) {
            return None;
        }
        let active = encounter(t);
        let prev = self
            .last
            .replace((t.timestamp_ms, t.hp, active.map(|(name, _)| name)));
        let flags = t.world_milestones.as_ref()?;
        if let Some((name, defeated)) = self.fighting
            && defeated(flags)
        {
            self.fighting = None;
            self.counts.remove(name);
            return Some((name, true));
        }
        if let Some((_, defeated)) = active {
            self.fighting = active.filter(|_| !defeated(flags));
        } else if t.active_boss_name.is_some() {
            self.fighting = None;
        }
        let (at, hp, Some(name)) = prev? else {
            return None;
        };
        if t.timestamp_ms - at > 6000
            || !detect_telemetry_death(hp, t.hp, t.max_hp)
            || !self.fighting.is_some_and(|(n, _)| n == name)
        {
            return None;
        }
        let count = self.counts.entry(name).or_default();
        *count = count.saturating_add(1);
        (*count == 3).then_some((name, false))
    }

    pub(super) async fn tick(
        &mut self,
        rt: &JarvisRuntime,
        t: Option<&LiveTelemetrySnapshot>,
        now: DateTime<Local>,
    ) -> Option<&'static str> {
        let s = rt.state.read().await;
        if !s.running
            || !matches!(&s.game_status,GameAttachStatus::Attached{game_id,..} if game_id=="elden_ring")
        {
            *self = Self::default();
            return None;
        }
        let Some(t) = t else {
            self.last = None;
            return None;
        };
        let revision=s.continuity.as_ref().map(|n|n.revision);
        let ready=rt.continuity_ready(&s,now.naive_local());
        if !ready { self.last=None; self.counts.clear(); }
        let (name, won) = self.observe(s.conversation_revision, t)?;
        if !won && !ready { return None; }
        let source = rt.conversation.lock().await.active_topic_id();
        drop(s);
        let key = format!("elden_ring/{name}");
        let _gate = rt.memory_gate.lock().await;
        let guard=rt.state.read().await;
        if !won && (revision!=guard.continuity.as_ref().map(|n|n.revision) || !rt.continuity_ready(&guard,now.naive_local()) || rt.conversation.lock().await.active_topic_id() != source) {
            return None;
        }
        drop(guard);
        let db = rt.memory_store.clone();
        let ms = now.timestamp_millis();
        let result = tokio::task::spawn_blocking(move || {
            if won {
                return db.boss_won(&key, ms);
            }
            let due = now
                .date_naive()
                .succ_opt()
                .and_then(|d| d.and_hms_opt(10, 0, 0))
                .and_then(|d| d.and_local_timezone(Local).single())
                .ok_or("invalid_reminder")?;
            db.schedule_reminder(
                source,
                &format!("上次遇到的{name}，今天想再试试吗？不急，按你的节奏来。"),
                due.timestamp_millis(),
                ms,
                Some(&key),
            )
            .map(|_| ())
        })
        .await;
        if matches!(result, Ok(Ok(()))) {
            let _ = rt.refresh_reminders(ms).await;
            let state=rt.state.read().await;
            if !won && rt.continuity_ready(&state,now.naive_local()) {
                let _=rt.events_tx.send(CoreEvent::ContinuityNotice{
                    game_id:"elden_ring".into(),
                    text:format!("离线遥测 · 多次挑战{name}。想留到下次？可以说「记住目标 再战{name}」。"),
                });
            }
        }
        won.then_some(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at() -> DateTime<Local> {
        Local
            .with_ymd_and_hms(2026, 12, 14, 12, 5, 0)
            .single()
            .unwrap()
    }
    fn frame(index: u64, hp: i32, ratio: f32) -> LiveTelemetrySnapshot {
        // Match the bridge: once HP is depleted the bar fields are null.
        let ts = (index + 1) * 1000;
        let raw = json!({"schema_version":2,"game_id":"elden_ring","timestamp_ms":ts,
            "in_combat":ratio>0.0,"hp":hp,"max_hp":100,
            "active_boss_name":(ratio>0.0).then_some("“米凯拉的锋刃”玛莲妮亚"),
            "active_boss_hp_ratio":(ratio>0.0).then_some(ratio),
            "world_milestones":{"malenia_defeated":false}});
        crate::telemetry::parse_telemetry_json(&raw.to_string(), ts).unwrap()
    }

    #[test]
    fn only_matching_final_flags_confirm_a_victory() {
        let mut tracker = BossAttempts::default();
        let mut first = frame(0, 100, 0.0001);
        first.active_boss_name = Some("龙装大树守卫".into());
        first.map_id_str = Some("m60_45_52_00".into());
        assert_eq!(tracker.observe(0, &first), None);
        let mut gone = frame(1, 100, 0.);
        gone.world_milestones
            .as_mut()
            .unwrap()
            .limgrave_tree_sentinel_defeated = true;
        assert_eq!(tracker.observe(0, &gone), None);
        gone.timestamp_ms += 1000;
        gone.world_milestones
            .as_mut()
            .unwrap()
            .draconic_tree_sentinel_defeated = true;
        assert_eq!(
            tracker.observe(0, &gone),
            Some(("王城入口的龙装大树守卫", true))
        );
        gone.timestamp_ms += 1000;
        assert_eq!(tracker.observe(0, &gone), None);
        for name in ["“恶兆之子”蒙格", "大树守卫", "未知首领"] {
            let mut t = frame(0, 100, 0.9);
            t.active_boss_name = Some(name.into());
            assert!(encounter(&t).is_none());
        }
    }

    async fn fixture() -> JarvisRuntime {
        let rt = JarvisRuntime::new_synthetic();
        {
            let mut s = rt.state.write().await;
            s.running = true;
            s.voice_phase = VoicePhase::Listening;
            s.persona_config.proactive.quiet_hours_enabled = false;
        }
        *rt.last_activity_at.lock().await = Instant::now() - Duration::from_secs(10);
        rt
    }
    #[tokio::test]
    async fn typed_and_voice_promises_are_data_and_purge_is_idempotent() {
        let rt = fixture().await;
        for (q, voice) in [
            ("明天提醒我继续打女武神", None),
            (
                "10分钟后提醒我让助手打开网页",
                Some(("synthetic-asr".into(), 0, 0)),
            ),
        ] {
            rt.execute_qa_pipeline(q.into(), false, None, voice, Instant::now())
                .await;
        }
        let s = rt.state.read().await.clone();
        assert_eq!(s.pending_reminders.len(), 2);
        assert!(s.pending_tool_approval.is_none());
        assert!(!tools::task_with_context("整理刚才的回答", &s.recent_qa).contains("打开网页"));
        assert!(rt.latest_substantive().await.is_none());
        assert!(!format!("{:?}", s.pending_reminders).contains("女武神"));
        for _ in 0..2 {
            rt.memory_command_with_save(memory::MemoryAction::Purge, |_, _, _| Ok(()))
                .await
                .unwrap();
            assert!(rt.state.read().await.pending_reminders.is_empty());
        }
    }

    #[test]
    fn local_time_defaults_negative_and_ambiguous() {
        let now = at().naive_local();
        assert_eq!(
            parse("明天提醒我继续打女武神", now).unwrap()["target_local_time"],
            "2026-12-15 10:00"
        );
        assert_eq!(
            parse("今晚提醒我做机械动力任务", now).unwrap()["target_local_time"],
            "2026-12-14 20:00"
        );
        assert!(parse("不要明天提醒我喝水", now).is_none());
        assert!(parse("举例：10分钟后提醒我喝水", now).is_none());
        assert_eq!(
            parse("十分钟后提醒我喝水", now).unwrap()["delay_minutes"],
            10
        );
        assert!(
            due(
                &json!({"delay_minutes":5,"target_local_time":"2026-12-14 13:00"}),
                at().timestamp_millis()
            )
            .is_none()
        );
        assert!(
            due(
                &json!({"target_local_time":"2026-12-14 09:00"}),
                at().timestamp_millis()
            )
            .is_none()
        );
    }

    #[tokio::test]
    async fn rig_promise_cancel_and_delete_real_source() {
        let rt = fixture().await;
        let path = crate::secrets::app_config_dir()
            .unwrap()
            .join("test-topics.json");
        *rt.conversation.lock().await = ConversationMemory::load(path.clone()).unwrap();
        let s = rt
            .handle_command(CoreCommand::ClearConversation)
            .await
            .unwrap();
        let generation = rt.speech_generation.load(Ordering::SeqCst);
        let fence = fc::FcFence::new(&s, generation);
        let q = "10分钟后提醒我喝水";
        for _ in 0..2 {
            let answer = rt.reminder_request(q, &fence, at()).await.unwrap();
            assert!(
                answer.contains("12点15分") && answer.contains("喝水"),
                "{answer}"
            );
        }
        let items = rt.state.read().await.pending_reminders.clone();
        assert_eq!(items.len(), 1);
        for _ in 0..2 {
            let cmd: CoreCommand =
                serde_json::from_value(json!({"cmd":"cancel_reminder","payload":items[0].id}))
                    .unwrap();
            assert!(
                rt.handle_command(cmd)
                    .await
                    .unwrap()
                    .pending_reminders
                    .is_empty()
            );
        }
        assert!(rt.handle_companion_input(q, None, &s, generation).await);
        let switched = rt
            .handle_command(CoreCommand::ClearConversation)
            .await
            .unwrap();
        assert_eq!(switched.pending_reminders.len(), 1);
        let id = switched.conversation_archives[0].id;
        assert_ne!(id, 0);
        assert_eq!(
            ConversationMemory::load(path.clone()).unwrap().archives()[0].id,
            id
        );
        assert!(!fs::read_to_string(&path).unwrap().contains("喝水"));
        assert!(!switched.conversation_archives[0].title.contains("喝水"));
        for _ in 0..2 {
            let after = rt
                .handle_command(CoreCommand::DeleteConversationArchive(id))
                .await
                .unwrap();
            assert!(after.pending_reminders.is_empty() && after.conversation_archives.is_empty());
        }
        assert!(
            ConversationMemory::load(path)
                .unwrap()
                .archives()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn boss_edges_win_and_restart() {
        let rt = fixture().await;
        rt.state.write().await.game_status = GameAttachStatus::Attached {
            game_id: "elden_ring".into(),
            display_name: "test".into(),
            save_tier: "test".into(),
        };
        let mut tracker = BossAttempts::default();
        for i in 0..3 {
            tracker.tick(&rt, Some(&frame(i * 2, 100, 0.7)), at()).await;
            for _ in 0..4 {
                tracker
                    .tick(&rt, Some(&frame(i * 2 + 1, 0, 0.7)), at())
                    .await;
            }
            assert_eq!(
                rt.state.read().await.pending_reminders.len(),
                usize::from(i == 2)
            );
        }
        let ms = at().timestamp_millis();
        let key = Some("elden_ring/玛莲妮亚");
        let due = rt.state.read().await.pending_reminders[0].due_at_ms;
        assert_eq!(due - ms, (21 * 60 + 55) * 60_000);
        tracker.tick(&rt, Some(&frame(7, 100, 0.01)), at()).await;
        assert_eq!(
            tracker.tick(&rt, Some(&frame(8, 100, 0.)), at()).await,
            None
        );
        assert_eq!(rt.state.read().await.pending_reminders.len(), 1);
        let mut phase = frame(9, 100, 0.9);
        phase.active_boss_name = Some("“腐败女神”玛莲妮亚".into());
        assert_eq!(tracker.tick(&rt, Some(&phase), at()).await, None);
        assert_eq!(rt.state.read().await.pending_reminders.len(), 1);
        let final_frame = crate::telemetry::parse_telemetry_json(
            r#"{"schema_version":2,"game_id":"elden_ring","timestamp_ms":11000,
                "hp":100,"max_hp":100,"active_boss_name":null,"active_boss_hp_ratio":null,
                "world_milestones":{"malenia_defeated":true}}"#,
            11000,
        )
        .unwrap();
        rt.qa_in_flight.store(true, Ordering::Release);
        assert_eq!(
            tracker.tick(&rt, Some(&final_frame), at()).await,
            Some("玛莲妮亚")
        );
        rt.qa_in_flight.store(false, Ordering::Release);
        assert!(rt.state.read().await.pending_reminders.is_empty());
        let db = rt.memory_store.clone();
        assert_eq!(
            db.schedule_reminder(42, "再试试", due, ms, key),
            Err("boss_duplicate")
        );
        assert!(
            db.schedule_reminder(42, "再试试", due, ms, Some("other/玛莲妮亚"))
                .is_ok()
        );
        assert!(
            db.schedule_reminder(42, "再试试", due + 604_800_000, ms + 604_800_000, key)
                .is_ok()
        );
    }

    #[tokio::test]
    async fn blocked_and_f9_rollback_then_fire_once() {
        let rt = fixture().await;
        let now = at().timestamp_millis();
        rt.memory_store
            .schedule_reminder(0, "喝水", now, now - 60_000, None)
            .unwrap();
        rt.refresh_reminders(now).await.unwrap();
        let clock = || at().naive_local();
        {
            let mut s = rt.state.write().await;
            let p = &mut s.persona_config.proactive;
            p.quiet_hours_enabled = true;
            p.quiet_start_hour = 11;
            p.quiet_end_hour = 14;
        }
        rt.tick_companion(clock).await;
        {
            let mut s = rt.state.write().await;
            s.persona_config.proactive.quiet_hours_enabled = false;
            s.live_telemetry = Some(frame(1, 100, 0.6));
        }
        rt.tick_companion(clock).await;
        rt.state.write().await.live_telemetry = None;
        let calls = AtomicUsize::new(0);
        rt.tick_companion(|| {
            if calls.fetch_add(1, Ordering::Relaxed) == 3 {
                rt.cancel_active_reply();
            }
            clock()
        })
        .await;
        assert!(calls.load(Ordering::Relaxed) >= 4);
        assert_eq!(rt.memory_store.reminders(now).unwrap().len(), 1);
        for _ in 0..2 {
            rt.tick_companion(clock).await;
        }
        let s = rt.state.read().await;
        assert!(s.pending_reminders.is_empty());
        assert_eq!(
            s.recent_qa
                .iter()
                .filter(|r| r.id.starts_with("reminder-"))
                .count(),
            1
        );
        assert!(rt.memory_store.reminders(now).unwrap().is_empty());
    }

    #[tokio::test]
    async fn thirty_second_floor_accepts_30s_and_half_minute_and_rejects_under_30s() {
        let rt = fixture().await;
        let state = rt.state.read().await.clone();
        let fence = fc::FcFence::new(&state, 0);
        let now_dt = at();
        let now_ms = now_dt.timestamp_millis();

        assert!(rt.memory_store.schedule_reminder(0, "太短", now_ms + 29_000, now_ms, None).is_err());
        assert!(rt.memory_store.schedule_reminder(0, "刚好30秒", now_ms + 30_000, now_ms, None).is_ok());

        let r1 = rt
            .reminder_request("30秒后提醒我看一眼电脑", &fence, now_dt)
            .await
            .unwrap();
        assert!(r1.contains("30秒后") && r1.contains("看一眼电脑"), "{r1}");

        let r2 = rt
            .reminder_request("半分钟后提醒我喝水", &fence, now_dt)
            .await
            .unwrap();
        assert!(r2.contains("30秒后") && r2.contains("喝水"), "{r2}");

        let r3 = rt
            .reminder_request("10秒后提醒我喝水", &fence, now_dt)
            .await
            .unwrap();
        assert!(r3.contains("30秒到7天"), "{r3}");
    }

    #[tokio::test]
    async fn natural_countdown_phrases_fc_followup_and_safety_boundaries() {
        let rt = fixture().await;
        let state = rt.state.read().await.clone();
        let fence = fc::FcFence::new(&state, 0);
        // The FC path uses Local::now; a historical fixture would expire the earlier timers.
        let now_dt = Local::now();
        let now_ms = now_dt.timestamp_millis();

        // (1) "两分钟后叫我一声"
        let r1 = rt
            .reminder_request("两分钟后叫我一声", &fence, now_dt)
            .await
            .unwrap();
        assert!(r1.contains("提醒你"), "{r1}");
        assert_eq!(rt.memory_store.reminders(now_ms).unwrap().len(), 1);

        // (2) "我说让你计时2分钟之后叫我一声" (idempotent with (1) since same source/text/due within 15s)
        let r2 = rt
            .reminder_request("我说让你计时2分钟之后叫我一声", &fence, now_dt)
            .await
            .unwrap();
        assert!(r2.contains("提醒你"), "{r2}");
        assert_eq!(rt.memory_store.reminders(now_ms).unwrap().len(), 1);

        // (3) "帮我定个2分钟的倒计时" succeeds; non-command chat about countdown is NOT intercepted
        let r_cd = rt
            .reminder_request("帮我定个2分钟的倒计时", &fence, now_dt)
            .await
            .unwrap();
        assert!(r_cd.contains("提醒你"), "{r_cd}");
        assert!(rt.reminder_request("你刚才的倒计时修好了吗", &fence, now_dt).await.is_none());
        assert!(rt.reminder_request("倒计时修好了", &fence, now_dt).await.is_none());
        let count_after_cd = rt.memory_store.reminders(now_ms).unwrap().len();
        assert_eq!(count_after_cd, 2);

        // (4) Follow-up "那30秒之后呢" via FC schedule_reminder when prior turn was a timer:
        // with pending_reminders active, clarify first instead of silently stacking!
        rt.state.write().await.recent_qa.insert(
            0,
            QaEvidenceRecord {
                id: "qa-timer".into(),
                timestamp_ms: now_ms as u64,
                question: "两分钟后叫我一声".into(),
                answer: r1,
                screenshot_thumb_path: None,
                evidence_sources: vec![],
                first_token_ms: 0,
                refused: false,
                failure: None,
                news_references: vec![],
                persona_tone: None,
                latency: None,
            },
        );
        let specs = crate::tools::fc::builtin_tool_specs(&state.advanced_settings, false);
        let fc_call = crate::tools::fc::ToolCall {
            id: "rem-followup".into(),
            name: "schedule_reminder".into(),
            arguments: serde_json::json!({ "text": "30秒到了", "delay_seconds": 30 }).to_string(),
        };
        let clarify = rt
            .handle_fc_calls(&[fc_call.clone()], &specs, "那30秒之后呢", &fence)
            .await;
        match clarify {
            fc::FcDispatch::Blocked(msg) => {
                assert!(msg.contains("是要改成30秒后，还是再多加一条30秒后的提醒"), "{msg}");
            }
            other => panic!("expected clarification, got {other:?}"),
        }
        assert_eq!(rt.memory_store.reminders(now_ms).unwrap().len(), 2);

        // Explicit "再加" proceeds even when pending_reminders is non-empty
        let add_res = rt
            .handle_fc_calls(&[fc_call.clone()], &specs, "再加一条30秒后的", &fence)
            .await;
        assert!(matches!(add_res, fc::FcDispatch::Handled(_)), "{add_res:?}");
        assert_eq!(rt.memory_store.reminders(now_ms).unwrap().len(), 3);

        // When no pending_reminders exist in state, "那30秒之后呢" in timer context writes directly
        let pending_ids: Vec<String> = rt
            .state
            .read()
            .await
            .pending_reminders
            .iter()
            .map(|r| r.id.clone())
            .collect();
        for id in pending_ids {
            rt.cancel_pending(id).await.unwrap();
        }
        assert!(rt.state.read().await.pending_reminders.is_empty());
        let direct_res = rt
            .handle_fc_calls(&[fc_call.clone()], &specs, "那30秒之后呢", &fence)
            .await;
        assert!(matches!(direct_res, fc::FcDispatch::Handled(_)), "{direct_res:?}");
        assert_eq!(rt.memory_store.reminders(now_ms).unwrap().len(), 1);

        // Quotes and vetoes must NEVER create reminders
        for blocked in ["举例两分钟后叫我", "他说“30秒后提醒我”", "别提醒我", "别计时"] {
            assert!(rt.reminder_request(blocked, &fence, now_dt).await.is_none(), "{blocked}");
            let b_res = rt.handle_fc_calls(&[fc_call.clone()], &specs, blocked, &fence).await;
            assert!(matches!(b_res, fc::FcDispatch::Blocked(_)), "{blocked}: {b_res:?}");
        }
        assert_eq!(rt.memory_store.reminders(now_ms).unwrap().len(), 1);
    }
}
