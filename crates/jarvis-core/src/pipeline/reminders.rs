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

fn parse(q: &str, now: NaiveDateTime) -> Option<Value> {
    if q.trim().ends_with(['?', '？', '吗']) {
        return None;
    }
    let q = q.trim().trim_end_matches(['。', '！', '!']);
    let q = q.strip_prefix("请").unwrap_or(q).trim();
    let (when, text) = q.split_once("提醒我")?;
    let when = when.trim_end_matches(['，', ',', ' ']);
    let text: String = text.trim().chars().filter(|c| !c.is_control()).collect();
    if when.trim() == "半分钟后" {
        return Some(json!({"text":text,"delay_seconds":30}));
    }
    if let Some(seconds) = when
        .strip_suffix("秒钟后")
        .or_else(|| when.strip_suffix("秒后"))
        .and_then(|n| match n.trim() {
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
        })
    {
        return Some(json!({"text":text,"delay_seconds":seconds}));
    }
    if let Some(minutes) = when.strip_suffix("分钟后").and_then(|n| match n.trim() {
        "一" => Some(1),
        "两" | "二" => Some(2),
        "三" => Some(3),
        "五" => Some(5),
        "十" => Some(10),
        "十五" => Some(15),
        "二十" => Some(20),
        "三十" => Some(30),
        n => n.parse::<i64>().ok(),
    }) {
        return Some(json!({"text":text,"delay_minutes":minutes}));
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
    Some(json!({"text":text,"target_local_time":format!("{date} {}",time.trim())}))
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

    pub(super) async fn reminder_request(
        &self,
        q: &str,
        fence: &fc::FcFence,
        now: DateTime<Local>,
    ) -> Option<String> {
        let Some(args) = parse(q, now.naive_local()) else {
            return q.contains("提醒我").then(|| INVALID.to_string());
        };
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
            return Some(FAILED.into());
        };
        Some(
            match value["Ok"]
                .as_i64()
                .and_then(|t| Local.timestamp_millis_opt(t).single())
            {
                Some(at) => {
                    let text = args["text"].as_str()?;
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
            },
        )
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
        let (name, won) = self.observe(s.conversation_revision, t)?;
        let source = rt.conversation.lock().await.active_topic_id();
        drop(s);
        let key = format!("elden_ring/{name}");
        let _gate = rt.memory_gate.lock().await;
        if !won && rt.conversation.lock().await.active_topic_id() != source {
            return None;
        }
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
}
