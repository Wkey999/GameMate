//! GameMate 续玩（gm-continuity）QA 验收测试。
//!
//! 接入方式见 qa/gm-continuity/README.md：在 `crates/jarvis-core/src/pipeline/mod.rs`
//! 以 `#[cfg(test)]` + `#[path]` 引入本文件。
//!
//! 约定：
//! - 只用临时目录里的合成记忆库（`Qa::new` 显式覆写 `memory_store`），不读写真实用户记忆、密钥、存档或桌面状态。
//! - 游戏 ID 均为合成值（`elden_ring` / `minecraft_java` / `steam:42` 等），不启动真实游戏进程。
//! - 这些测试通过真实核心命令与存储代码运行；脚本或静态检查不计为产品通过。

use super::*;
use crate::memory_store::MemoryStore;
use crate::protocol::{GameNote, ProactivePreset};
use crate::telemetry::LiveTelemetrySnapshot;
use serde_json::json;
use std::path::PathBuf;

struct Qa {
    rt: JarvisRuntime,
    dir: PathBuf,
}

impl Qa {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "gamemate-continuity-qa-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|v| v.as_millis())
                .unwrap_or(0),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut rt = JarvisRuntime::new_synthetic();
        rt.memory_store = MemoryStore::at(dir.join("memory.db"));
        Self { rt, dir }
    }

    /// 模拟进程重启：同一记忆库路径，全新 runtime 与内存状态。
    fn reopen(&self) -> JarvisRuntime {
        let mut rt = JarvisRuntime::new_synthetic();
        rt.memory_store = self.rt.memory_store.clone();
        rt
    }
}

impl Drop for Qa {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn attach(rt: &JarvisRuntime, id: &str) {
    let mut s = rt.state.write().await;
    s.game_status = GameAttachStatus::Attached {
        game_id: id.into(),
        display_name: format!("QA {id}"),
        save_tier: "qa".into(),
    };
    s.running = true;
    s.persona_config.proactive_radar_enabled = true;
    s.persona_config.proactive.proactive_companion_preset = ProactivePreset::Natural;
    s.persona_config.proactive.quiet_hours_enabled = false;
    s.continuity = None;
}

async fn cmd_rev(
    rt: &JarvisRuntime,
    revision: u64,
    id: &str,
    action: &str,
    progress: Option<&str>,
    goal: Option<&str>,
) -> Result<SnapshotStatus, &'static str> {
    rt.handle_command(CoreCommand::Continuity {
        revision,
        game_id: id.into(),
        action: action.into(),
        progress: progress.map(str::to_owned),
        goal: goal.map(str::to_owned),
    })
    .await
}

async fn cmd(
    rt: &JarvisRuntime,
    id: &str,
    action: &str,
    progress: Option<&str>,
    goal: Option<&str>,
) -> Result<SnapshotStatus, &'static str> {
    let revision = rt
        .state
        .read()
        .await
        .continuity
        .as_ref()
        .map_or(0, |n| n.revision);
    cmd_rev(rt, revision, id, action, progress, goal).await
}

fn drain(rx: &mut broadcast::Receiver<CoreEvent>) -> Vec<CoreEvent> {
    let mut out = Vec::new();
    while let Ok(ev) = rx.try_recv() {
        out.push(ev);
    }
    out
}

fn notices(events: Vec<CoreEvent>) -> Vec<(String, String)> {
    events
        .into_iter()
        .filter_map(|ev| match ev {
            CoreEvent::ContinuityNotice { game_id, text } => Some((game_id, text)),
            _ => None,
        })
        .collect()
}

fn blank_note(id: &str) -> GameNote {
    GameNote {
        revision: 0,
        game_id: id.into(),
        progress: String::new(),
        goal: String::new(),
        source: String::new(),
        updated_ms: 0,
        muted: false,
        completed: false,
        diagnostic: None,
    }
}

fn boss_frame(index: u64, hp: i32, ratio: f32) -> LiveTelemetrySnapshot {
    let ts = (index + 1) * 1000;
    let raw = json!({
        "schema_version": 2,
        "game_id": "elden_ring",
        "timestamp_ms": ts,
        "in_combat": ratio > 0.0,
        "hp": hp,
        "max_hp": 100,
        "active_boss_name": (ratio > 0.0).then_some("“米凯拉的锋刃”玛莲妮亚"),
        "active_boss_hp_ratio": (ratio > 0.0).then_some(ratio),
        "world_milestones": {"malenia_defeated": false}
    });
    crate::telemetry::parse_telemetry_json(&raw.to_string(), ts).unwrap()
}

// ── 1. 跨天目标跟进 ──────────────────────────────────────────────────────────

#[tokio::test]
async fn qa_cross_day_goal_persists_and_followup_is_gated() {
    let qa = Qa::new();
    let rt = &qa.rt;
    attach(rt, "elden_ring").await;

    let saved = cmd(rt, "elden_ring", "save", Some("到达王城"), Some("击败恶兆"))
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert_eq!(
        (saved.progress.as_str(), saved.goal.as_str(), saved.source.as_str()),
        ("到达王城", "击败恶兆", "玩家确认")
    );

    // 模拟「前一天」写入的记录：次日重启后仍应读到同一目标与时间。
    let day1 = 1_767_225_600_000i64;
    let old = rt
        .memory_store
        .note(
            "elden_ring",
            blank_note("elden_ring"),
            "save",
            Some("到达王城".into()),
            Some("击败恶兆".into()),
            day1,
        )
        .unwrap();
    assert_eq!(old.updated_ms, day1);

    let next = qa.reopen();
    attach(&next, "elden_ring").await;
    let loaded = cmd(&next, "elden_ring", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert_eq!(
        (loaded.progress.as_str(), loaded.goal.as_str(), loaded.updated_ms),
        ("到达王城", "击败恶兆", day1)
    );

    // 次日跟进提醒：同首领 7 天内不重复建单，超过 48 小时过期不补播。
    let due = day1 + 18 * 3_600_000;
    rt.memory_store
        .schedule_reminder(
            1,
            "上次遇到的玛莲妮亚，今天想再试试吗？",
            due,
            day1,
            Some("elden_ring/玛莲妮亚"),
        )
        .unwrap();
    assert_eq!(
        rt.memory_store.schedule_reminder(
            1,
            "重复信号",
            due,
            day1 + 1_000,
            Some("elden_ring/玛莲妮亚")
        ),
        Err("boss_duplicate")
    );
    let listed = rt.memory_store.reminders(day1 + 3_600_000).unwrap();
    assert!(listed
        .iter()
        .any(|r| r.kind == "boss_followup" && r.due_at_ms == due));
    let expired = rt.memory_store.reminders(due + 2 * 86_400_000 + 1).unwrap();
    assert!(expired.iter().all(|r| r.due_at_ms != due));

    // 主动跟进门控：正常开启；静默/已完成/非艾尔登法环时不跟进。
    let now = chrono::Local::now().naive_local();
    let state = next.state.read().await.clone();
    assert!(next.continuity_ready(&state, now));

    cmd(&next, "elden_ring", "mute", None, None).await.unwrap();
    let state = next.state.read().await.clone();
    assert!(!next.continuity_ready(&state, now));

    cmd(&next, "elden_ring", "unmute", None, None).await.unwrap();
    cmd(&next, "elden_ring", "complete", None, None).await.unwrap();
    let state = next.state.read().await.clone();
    assert!(!next.continuity_ready(&state, now));
}

#[tokio::test]
async fn qa_telemetry_streak_suggests_goal_once_and_never_writes_note() {
    use super::reminders::BossAttempts;

    let qa = Qa::new();
    let rt = &qa.rt;
    attach(rt, "elden_ring").await;
    let now = chrono::Local::now();
    let mut tracker = BossAttempts::default();
    let mut rx = rt.subscribe();

    for i in 0..3u64 {
        tracker.tick(rt, Some(&boss_frame(i * 2, 100, 0.7)), now).await;
        for _ in 0..4 {
            tracker
                .tick(rt, Some(&boss_frame(i * 2 + 1, 0, 0.7)), now)
                .await;
        }
    }

    let got = notices(drain(&mut rx));
    assert_eq!(got.len(), 1, "{got:?}");
    assert_eq!(got[0].0, "elden_ring");
    assert!(got[0].1.contains("多次挑战玛莲妮亚"), "{}", got[0].1);
    assert_eq!(rt.state.read().await.pending_reminders.len(), 1);

    // 自动识别只给建议，不替玩家写笔记；需玩家手动确认「记住目标 …」。
    let note = cmd(rt, "elden_ring", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert!(note.progress.is_empty() && note.goal.is_empty());

    // 连续继续阵亡：不重复建提醒、不重复播报建议。
    for i in 3..5u64 {
        tracker.tick(rt, Some(&boss_frame(i * 2, 100, 0.7)), now).await;
        for _ in 0..4 {
            tracker
                .tick(rt, Some(&boss_frame(i * 2 + 1, 0, 0.7)), now)
                .await;
        }
    }
    assert_eq!(rt.state.read().await.pending_reminders.len(), 1);
    assert!(notices(drain(&mut rx)).is_empty());

    // 静默后不再产生遥测建议。
    cmd(rt, "elden_ring", "mute", None, None).await.unwrap();
    let mut tracker2 = BossAttempts::default();
    for i in 10..13u64 {
        tracker2
            .tick(rt, Some(&boss_frame(i * 2, 100, 0.7)), now)
            .await;
        for _ in 0..4 {
            tracker2
                .tick(rt, Some(&boss_frame(i * 2 + 1, 0, 0.7)), now)
                .await;
        }
    }
    assert!(notices(drain(&mut rx)).is_empty());
}

// ── 2. 连续信号去重 ──────────────────────────────────────────────────────────

#[tokio::test]
async fn qa_repeated_signals_dedup_and_do_not_duplicate_followups() {
    let qa = Qa::new();
    let rt = &qa.rt;
    attach(rt, "elden_ring").await;

    for _ in 0..3 {
        let note = cmd(rt, "elden_ring", "save", Some("到达王城"), Some("击败恶兆"))
            .await
            .unwrap()
            .continuity
            .unwrap();
        assert_eq!(
            (note.progress.as_str(), note.goal.as_str()),
            ("到达王城", "击败恶兆")
        );
    }
    let l1 = cmd(rt, "elden_ring", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    let l2 = cmd(rt, "elden_ring", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert_eq!(
        (l1.progress, l1.goal, l1.source, l1.updated_ms),
        (l2.progress, l2.goal, l2.source, l2.updated_ms)
    );

    let now = chrono::Local::now().timestamp_millis();
    let due = now + 3_600_000;
    rt.memory_store
        .schedule_reminder(
            1,
            "上次遇到的玛莲妮亚，今天想再试试吗？",
            due,
            now,
            Some("elden_ring/玛莲妮亚"),
        )
        .unwrap();
    assert_eq!(
        rt.memory_store.schedule_reminder(
            1,
            "重复信号",
            due,
            now + 1_000,
            Some("elden_ring/玛莲妮亚")
        ),
        Err("boss_duplicate")
    );
    rt.refresh_reminders(now).await.unwrap();
    assert_eq!(rt.state.read().await.pending_reminders.len(), 1);
}

// ── 3. 不同游戏同名目标 ──────────────────────────────────────────────────────

#[tokio::test]
async fn qa_same_goal_name_isolated_between_games() {
    let qa = Qa::new();
    let rt = &qa.rt;

    attach(rt, "elden_ring").await;
    cmd(rt, "elden_ring", "save", Some("第一关"), Some("通关第一章"))
        .await
        .unwrap();
    attach(rt, "steam:42").await;
    cmd(rt, "steam:42", "save", Some("基地建造"), Some("通关第一章"))
        .await
        .unwrap();

    let b = cmd(rt, "steam:42", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert_eq!(
        (b.progress.as_str(), b.goal.as_str()),
        ("基地建造", "通关第一章")
    );

    cmd(rt, "steam:42", "forget", None, None).await.unwrap();
    let reboot = qa.reopen();
    attach(&reboot, "elden_ring").await;
    let e = cmd(&reboot, "elden_ring", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert_eq!(
        (e.progress.as_str(), e.goal.as_str()),
        ("第一关", "通关第一章")
    );
    attach(&reboot, "steam:42").await;
    let b2 = cmd(&reboot, "steam:42", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert!(b2.progress.is_empty() && b2.goal.is_empty() && !b2.completed && b2.updated_ms == 0);
}

// ── 4. 重启后忘记 ────────────────────────────────────────────────────────────

#[tokio::test]
async fn qa_forget_survives_restart_and_purge_clears_notes() {
    let qa = Qa::new();
    let rt = &qa.rt;
    attach(rt, "minecraft_java").await;
    cmd(rt, "minecraft_java", "save", Some("铁器时代"), Some("造下界传送门"))
        .await
        .unwrap();

    let after = cmd(rt, "minecraft_java", "forget", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert!(
        after.progress.is_empty()
            && after.goal.is_empty()
            && after.source.is_empty()
            && !after.completed
            && after.updated_ms == 0
    );

    let reboot = qa.reopen();
    attach(&reboot, "minecraft_java").await;
    let loaded = cmd(&reboot, "minecraft_java", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert!(loaded.progress.is_empty() && loaded.goal.is_empty());

    // 再次写入后清空记忆：状态与事件同步清空，重启后仍为空。
    cmd(&reboot, "minecraft_java", "save", Some("铁器时代"), Some("造下界传送门"))
        .await
        .unwrap();
    let mut rx = reboot.subscribe();
    reboot
        .memory_command_with_save(super::memory::MemoryAction::Purge, |_, _, _| Ok(()))
        .await
        .unwrap();
    let events = drain(&mut rx);
    assert!(events
        .iter()
        .any(|ev| matches!(ev, CoreEvent::ContinuityChanged(None))));
    assert!(reboot.state.read().await.continuity.is_none());

    let third = qa.reopen();
    attach(&third, "minecraft_java").await;
    let loaded = cmd(&third, "minecraft_java", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert!(loaded.progress.is_empty() && loaded.goal.is_empty());
}

// ── 5. 关闭提醒（静默）───────────────────────────────────────────────────────

#[tokio::test]
async fn qa_mute_cancels_elden_ring_boss_followup_only() {
    let qa = Qa::new();
    let rt = &qa.rt;
    attach(rt, "elden_ring").await;
    cmd(rt, "elden_ring", "save", Some("到达王城"), Some("击败恶兆"))
        .await
        .unwrap();

    let now = chrono::Local::now().timestamp_millis();
    rt.memory_store
        .schedule_reminder(
            1,
            "上次遇到的玛莲妮亚，今天想再试试吗？",
            now + 3_600_000,
            now,
            Some("elden_ring/玛莲妮亚"),
        )
        .unwrap();
    rt.memory_store
        .schedule_reminder(1, "喝水", now + 3_600_000, now, None)
        .unwrap();
    rt.refresh_reminders(now).await.unwrap();
    assert_eq!(rt.state.read().await.pending_reminders.len(), 2);

    let muted = cmd(rt, "elden_ring", "mute", None, None).await.unwrap();
    assert!(muted.continuity.as_ref().unwrap().muted);
    {
        let s = rt.state.read().await;
        assert!(s.pending_reminders.iter().all(|r| r.kind != "boss_followup"));
        assert!(s.pending_reminders.iter().any(|r| r.text == "喝水"));
    }

    // 重启后静默仍生效，已取消的首领跟进不会复活。
    let reboot = qa.reopen();
    attach(&reboot, "elden_ring").await;
    let loaded = cmd(&reboot, "elden_ring", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert!(loaded.muted);
    assert_eq!(loaded.goal, "击败恶兆");
    reboot
        .refresh_reminders(chrono::Local::now().timestamp_millis())
        .await
        .unwrap();
    assert!(reboot
        .state
        .read()
        .await
        .pending_reminders
        .iter()
        .all(|r| r.kind != "boss_followup"));

    // 恢复提醒不会复活旧跟进；7 天内同一首领也不重复建单。
    cmd(&reboot, "elden_ring", "unmute", None, None)
        .await
        .unwrap();
    assert!(reboot
        .state
        .read()
        .await
        .pending_reminders
        .iter()
        .all(|r| r.kind != "boss_followup"));
    let now2 = chrono::Local::now().timestamp_millis();
    assert_eq!(
        reboot.memory_store.schedule_reminder(
            1,
            "上次遇到的玛莲妮亚，今天想再试试吗？",
            now2 + 3_600_000,
            now2,
            Some("elden_ring/玛莲妮亚")
        ),
        Err("boss_duplicate")
    );

    // 其他游戏的静默不影响艾尔登法环的跟进提醒。
    reboot
        .memory_store
        .schedule_reminder(
            1,
            "上次遇到的葛瑞克，今天想再试试吗？",
            now2 + 3_600_000,
            now2,
            Some("elden_ring/葛瑞克"),
        )
        .unwrap();
    reboot.refresh_reminders(now2).await.unwrap();
    attach(&reboot, "minecraft_java").await;
    cmd(&reboot, "minecraft_java", "save", Some("铁器时代"), Some("造下界传送门"))
        .await
        .unwrap();
    cmd(&reboot, "minecraft_java", "mute", None, None)
        .await
        .unwrap();
    assert!(reboot
        .state
        .read()
        .await
        .pending_reminders
        .iter()
        .any(|r| r.kind == "boss_followup"));

    // 完成艾尔登法环目标同样会撤销待跟进提醒。
    attach(&reboot, "elden_ring").await;
    cmd(&reboot, "elden_ring", "complete", None, None)
        .await
        .unwrap();
    assert!(reboot
        .state
        .read()
        .await
        .pending_reminders
        .iter()
        .all(|r| r.kind != "boss_followup"));
}

// ── 6. 切游戏后迟到事件 ──────────────────────────────────────────────────────

#[tokio::test]
async fn qa_late_signal_after_game_switch_is_rejected() {
    let qa = Qa::new();
    let rt = &qa.rt;
    attach(rt, "elden_ring").await;
    let first = cmd(rt, "elden_ring", "save", Some("到达王城"), Some("击败恶兆"))
        .await
        .unwrap()
        .continuity
        .unwrap();
    let second = cmd(rt, "elden_ring", "save", Some("到达王城"), Some("击败恶兆"))
        .await
        .unwrap()
        .continuity
        .unwrap();

    // 旧 revision 的迟到 IPC 被拒绝，且不改写记录。
    assert_eq!(
        cmd_rev(
            rt,
            first.revision,
            "elden_ring",
            "save",
            None,
            Some("过时目标")
        )
        .await
        .unwrap_err(),
        "game_changed"
    );
    assert!(second.revision > first.revision);

    // 切换到另一款游戏后，旧游戏的迟到命令被拒绝。
    attach(rt, "steam:42").await;
    assert_eq!(
        cmd_rev(
            rt,
            second.revision,
            "elden_ring",
            "save",
            None,
            Some("迟到目标")
        )
        .await
        .unwrap_err(),
        "game_changed"
    );

    // 旧快照触发的语音命令：不写旧游戏记录，也不发通知。
    let old_snapshot = {
        let mut s = rt.state.read().await.clone();
        s.game_status = GameAttachStatus::Attached {
            game_id: "elden_ring".into(),
            display_name: "艾尔登法环".into(),
            save_tier: "qa".into(),
        };
        s.continuity = Some(second.clone());
        s
    };
    let mut rx = rt.subscribe();
    let generation = rt.speech_generation.load(Ordering::SeqCst);
    assert!(rt
        .continuity_input("记住目标 迟到目标", &old_snapshot, generation)
        .await);
    assert!(notices(drain(&mut rx)).is_empty());

    let steam = cmd(rt, "steam:42", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert!(steam.progress.is_empty() && steam.goal.is_empty());
    attach(rt, "elden_ring").await;
    let e = cmd(rt, "elden_ring", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert_eq!(
        (e.progress.as_str(), e.goal.as_str()),
        ("到达王城", "击败恶兆")
    );
}

// ── 7. 自动识别与手动绑定 ────────────────────────────────────────────────────

#[tokio::test]
async fn qa_game_identity_validation_auto_vs_manual() {
    use crate::watcher::universal::persistent_id;

    for id in [
        "steam:42",
        "epic:0123456789abcdef01234567",
        "xbox:0123456789abcdef01234567",
        "wegame:0123456789abcdef01234567",
    ] {
        assert!(persistent_id(id), "{id}");
    }
    for id in [
        "elden_ring",
        "steam:0",
        "steam:042",
        "steam:abc",
        "epic:short",
        "epic:zzzzzzzzzzzzzzzzzzzzzzzz",
        "manual:1",
        "unknown",
    ] {
        assert!(!persistent_id(id), "{id}");
    }

    let qa = Qa::new();
    let rt = &qa.rt;

    // 低置信/非法游戏标识不落库。
    for bad in ["unknown_game", "steam:042", "epic:short"] {
        attach(rt, bad).await;
        assert_eq!(
            cmd(rt, bad, "save", Some("合成进度"), Some("合成目标"))
                .await
                .unwrap_err(),
            "unknown_game",
            "{bad}"
        );
    }

    // 手动绑定但缺少已核验的窗口目标时拒绝写入。
    attach(rt, "manual:1").await;
    assert_eq!(
        cmd(rt, "manual:1", "save", Some("合成进度"), Some("合成目标"))
            .await
            .unwrap_err(),
        "game_changed"
    );

    // 合法自动识别 ID 正常持久化。
    attach(rt, "steam:42").await;
    let ok = cmd(rt, "steam:42", "save", Some("合成进度"), Some("合成目标"))
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert_eq!(ok.game_id, "steam:42");
}

// ── 8. 诊断失败/取消 ─────────────────────────────────────────────────────────

#[tokio::test]
async fn qa_diagnose_readonly_and_cancel_does_not_mutate() {
    let qa = Qa::new();
    let rt = &qa.rt;
    attach(rt, "elden_ring").await;
    let saved = cmd(rt, "elden_ring", "save", Some("到达王城"), Some("击败恶兆"))
        .await
        .unwrap()
        .continuity
        .unwrap();

    let diag = cmd(rt, "elden_ring", "diagnose", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    let text = diag.diagnostic.clone().expect("diagnostic text");
    assert!(text.contains("检测"), "{text}");
    assert_eq!(
        (
            diag.progress.as_str(),
            diag.goal.as_str(),
            diag.source.as_str(),
            diag.updated_ms
        ),
        ("到达王城", "击败恶兆", "玩家确认", saved.updated_ms)
    );

    // 过期的语音代次（取消/打断）不得改写记录或发通知。
    let snapshot = rt.state.read().await.clone();
    let mut rx = rt.subscribe();
    let stale_generation = rt.speech_generation.load(Ordering::SeqCst).wrapping_add(1);
    assert!(rt
        .continuity_input("忘掉游戏进度", &snapshot, stale_generation)
        .await);
    assert!(drain(&mut rx)
        .iter()
        .all(|ev| !matches!(ev, CoreEvent::ContinuityChanged(_) | CoreEvent::ContinuityNotice { .. })));

    // 诊断结果不持久化；重新载入后回到原记录。
    attach(rt, "elden_ring").await;
    let loaded = cmd(rt, "elden_ring", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert!(loaded.diagnostic.is_none());
    assert_eq!(
        (loaded.progress.as_str(), loaded.goal.as_str()),
        ("到达王城", "击败恶兆")
    );

    // 未识别游戏时诊断被拒绝。
    rt.state.write().await.game_status = GameAttachStatus::NoGame;
    assert_eq!(
        cmd(rt, "elden_ring", "diagnose", None, None)
            .await
            .unwrap_err(),
        "game_changed"
    );
}

// ── 9. 语音口令、隐私与长度边界 ──────────────────────────────────────────────

#[tokio::test]
async fn qa_voice_commands_privacy_and_length_limits() {
    let qa = Qa::new();
    let rt = &qa.rt;
    attach(rt, "elden_ring").await;
    let mut rx = rt.subscribe();
    let generation = rt.speech_generation.load(Ordering::SeqCst);

    // 严格按输入时间顺序断言：更正前查询仍是旧目标，更正后才切到新目标且旧目标不再出现。
    let spoken = [
        "记住进度到达王城，下次目标打恶兆",
        "上次玩到哪了？",
        "目标改为探索下水道",
        "上次玩到哪了？",
        "完成目标",
        "静默续玩提醒",
        "恢复续玩提醒",
    ];
    for q in spoken {
        let snapshot = rt.state.read().await.clone();
        assert!(rt.continuity_input(q, &snapshot, generation).await, "{q}");
    }
    let got = notices(drain(&mut rx));
    assert_eq!(got.len(), spoken.len(), "{got:?}");
    // [1] 更正前查询：必须仍是 打恶兆，且不能提前出现 探索下水道。
    assert!(got[1].1.contains("到达王城"), "{}", got[1].1);
    assert!(got[1].1.contains("打恶兆"), "{}", got[1].1);
    assert!(!got[1].1.contains("探索下水道"), "{}", got[1].1);
    // [3] 更正成功后查询：新目标生效，旧目标不再返回。
    assert!(got[3].1.contains("到达王城"), "{}", got[3].1);
    assert!(got[3].1.contains("探索下水道"), "{}", got[3].1);
    assert!(!got[3].1.contains("打恶兆"), "{}", got[3].1);
    assert!(got[4].1.contains("已完成"), "{}", got[4].1);
    assert!(got[5].1.contains("已静默"), "{}", got[5].1);
    assert!(got[6].1.contains("已恢复"), "{}", got[6].1);

    // 引述/否定句不是口令。
    for q in ["他说忘掉游戏进度", "不要完成目标", "今天天气不错"] {
        let snapshot = rt.state.read().await.clone();
        assert!(!rt.continuity_input(q, &snapshot, generation).await, "{q}");
    }

    // 隐私：敏感内容不落库，原记录保持不变。
    let before = cmd(rt, "elden_ring", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    let snapshot = rt.state.read().await.clone();
    assert!(rt
        .continuity_input("记住进度 密码123456", &snapshot, generation)
        .await);
    let got = notices(drain(&mut rx));
    assert_eq!(got.len(), 1);
    assert!(got[0].1.contains("未保存"), "{}", got[0].1);
    let after = cmd(rt, "elden_ring", "load", None, None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert_eq!(
        (after.progress.as_str(), after.goal.as_str()),
        (before.progress.as_str(), before.goal.as_str())
    );
    assert_eq!(
        cmd(rt, "elden_ring", "save", None, Some("sk-fake"))
            .await
            .unwrap_err(),
        "memory_filtered"
    );

    // 长度边界与面板上限一致（240 字）：240 通过，241 拒绝。
    let ok240 = "长".repeat(240);
    let ok = cmd(rt, "elden_ring", "save", Some(&ok240), None)
        .await
        .unwrap()
        .continuity
        .unwrap();
    assert_eq!(ok.progress.chars().count(), 240);
    let too_long = "长".repeat(241);
    assert_eq!(
        cmd(rt, "elden_ring", "save", Some(&too_long), None)
            .await
            .unwrap_err(),
        "memory_filtered"
    );
    // 两个字段都为空时拒绝保存。
    assert_eq!(
        cmd(rt, "elden_ring", "save", Some(""), Some(""))
            .await
            .unwrap_err(),
        "memory_filtered"
    );
}
