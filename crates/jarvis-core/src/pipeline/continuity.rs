use super::*;
use crate::protocol::GameNote;
use crate::watcher::universal::persistent_id;

fn identity(s: &SnapshotStatus) -> Option<&str> {
    let GameAttachStatus::Attached { game_id, .. } = &s.game_status else {
        return None;
    };
    Some(game_id)
}

fn parse(q: &str) -> Option<(&'static str, Option<String>, Option<String>)> {
    let q = q
        .trim()
        .trim_end_matches(['。', '！', '!'])
        .trim_start_matches("请")
        .trim_start_matches("帮我");
    let action = match q.trim_end_matches(['？', '?']) {
        "上次玩到哪了"
        | "上次玩到哪里了"
        | "我的游戏进度"
        | "下次目标是什么"
        | "继续上次目标"
        | "我接下来该干嘛"
        | "接下来该干嘛"
        | "上次玩到哪儿了"
        | "查询游戏进度" => "load",
        "诊断本地工具" | "检查本地助手" | "诊断游戏工具" => "diagnose",
        _ if q.ends_with(['？', '?', '吗']) => return None,
        "完成目标" | "目标完成了" | "完成下次目标" | "这个目标完成了" => {
            "complete"
        }
        "忘掉游戏进度" | "忘记游戏进度" | "忘掉续玩记录" | "忘掉这个游戏的进度" => {
            "forget"
        }
        "静默续玩提醒" => "mute",
        "恢复续玩提醒" => "unmute",
        _ => {
            for (prefix, progress) in [
                ("记住游戏进度", true),
                ("记住进度", true),
                ("更正进度", true),
                ("进度改为", true),
                ("记住下次目标", false),
                ("记住目标", false),
                ("更正目标", false),
                ("目标改为", false),
                ("下次目标是", false),
            ] {
                if let Some(tail) = q.strip_prefix(prefix) {
                    let clean = |v: &str| {
                        v.trim_start_matches(['：', ':', '，', ',', ' ', '为', '是'])
                            .trim()
                            .to_owned()
                    };
                    let v = clean(tail);
                    if v.is_empty() || !crate::memory_suggestion::safe_for_quote(q) {
                        return Some(("invalid", None, None));
                    }
                    if progress {
                        if let Some((p, g)) = v.split_once("下次目标") {
                            return Some((
                                "save",
                                Some(p.trim_end_matches(['，', ',', ' ']).into()),
                                Some(clean(g)),
                            ));
                        }
                        return Some(("save", Some(v), None));
                    }
                    return Some(("save", None, Some(v)));
                }
            }
            return None;
        }
    };
    Some((action, None, None))
}

fn diagnostic(registry: &crate::tools::ToolRegistry) -> String {
    let names = registry
        .statuses()
        .into_iter()
        .filter(|s| s.available)
        .map(|s| s.agent.display_name())
        .collect::<Vec<_>>();
    if names.is_empty() {
        "检测失败 · PATH 和常用安装目录均未找到支持的助手。请检查安装及 PATH，重启后重试。".into()
    } else {
        format!(
            "检测成功 · PATH 或常用安装目录发现 {}。仅核对本机程序，未启动或验证登录。",
            names.join("、")
        )
    }
}

impl JarvisRuntime {
    pub(super) async fn continuity_command(
        &self,
        id: String,
        action: &str,
        progress: Option<String>,
        goal: Option<String>,
        generation: Option<u64>,
        revision: Option<u64>,
    ) -> Result<SnapshotStatus, &'static str> {
        let epoch = self.vault_epoch.load(Ordering::SeqCst);
        let _gate = self.memory_gate.lock().await;
        let s = self.state.read().await;
        if identity(&s) != Some(&id) || id.is_empty() {
            return Err("game_changed");
        }
        let game = s.game_status.clone();
        drop(s);
        let db = self.memory_store.clone();
        let rt = self.clone();
        let action = action.to_owned();
        let ms = chrono::Local::now().timestamp_millis();
        let cancel =
            id == "elden_ring" && matches!(action.as_str(), "mute" | "complete" | "forget");
        let (mut result, note) = tokio::task::spawn_blocking(move || {
            let key = if id.starts_with("manual:") {
                let watcher = rt.game_watcher.lock().map_err(|_| "game_changed")?;
                let session = &watcher.universal;
                session.note_key(&game).ok_or("game_changed")?
            } else if matches!(
                id.as_str(),
                "elden_ring" | "minecraft_java" | "phantom_blade_zero" | "wuthering_waves"
            ) || persistent_id(&id)
            {
                id.clone()
            } else {
                return Err("unknown_game");
            };
            let report =
                (action == "diagnose").then(|| diagnostic(&crate::tools::ToolRegistry::detect()));
            let mut s = rt.state.blocking_write();
            if revision.is_some_and(|r| r != s.continuity.as_ref().map_or(0, |n| n.revision))
                || s.game_status != game
                || rt.vault_epoch.load(Ordering::SeqCst) != epoch
                || generation.is_some_and(|g| {
                    rt.speech_generation.load(Ordering::SeqCst) != g
                        || s.pending_tool_approval.is_some()
                })
            {
                return Err("game_changed");
            }
            let blank = GameNote {
                revision: 0,
                game_id: id,
                progress: String::new(),
                goal: String::new(),
                source: String::new(),
                updated_ms: 0,
                muted: false,
                completed: false,
                diagnostic: None,
            };
            let mut note = db.note(
                &key,
                blank,
                if report.is_some() { "load" } else { &action },
                progress,
                goal,
                ms,
            )?;
            static REVISION: AtomicU64 = AtomicU64::new(1);
            note.revision = s.continuity.as_ref().map_or(0, |n| n.revision);
            if matches!(action.as_str(), "load" | "diagnose")
                && s.continuity.as_ref() == Some(&note)
            {
                note.diagnostic = report;
                return Ok((s.clone(), note));
            }
            note.revision = REVISION.fetch_add(1, Ordering::Relaxed);
            s.continuity = Some(note.clone());
            let _ = rt
                .events_tx
                .send(CoreEvent::ContinuityChanged(s.continuity.clone()));
            note.diagnostic = report;
            Ok((s.clone(), note))
        })
        .await
        .map_err(|_| "memory_storage_failed")??;
        if cancel {
            let _ = self.refresh_reminders(ms).await;
            result.pending_reminders = self.state.read().await.pending_reminders.clone();
        }
        result.continuity = Some(note);
        Ok(result)
    }

    pub(super) async fn continuity_input(
        &self,
        q: &str,
        s: &SnapshotStatus,
        generation: u64,
    ) -> bool {
        let Some((action, p, g)) = parse(q) else {
            return false;
        };
        let id = identity(s).unwrap_or_default().to_string();
        if matches!(s.game_status, GameAttachStatus::PausedForPvp { .. }) {
            return true;
        }
        let reply = match self
            .continuity_command(
                id.clone(),
                action,
                p,
                g,
                Some(generation),
                Some(s.continuity.as_ref().map_or(0, |n| n.revision)),
            )
            .await
        {
            Ok(next) => {
                let n = next.continuity.unwrap();
                match action {
                    "load" => format!(
                        "进度：{} · 下次：{}",
                        if n.progress.is_empty() {
                            "未记录"
                        } else {
                            &n.progress
                        },
                        if n.completed {
                            "已完成"
                        } else if n.goal.is_empty() {
                            "未设置"
                        } else {
                            &n.goal
                        }
                    ),
                    "diagnose" => n.diagnostic.unwrap_or_default(),
                    "complete" => "已完成本游戏目标".into(),
                    "forget" => "已清除本游戏续玩记录".into(),
                    "mute" => "已静默续玩提醒".into(),
                    "unmute" => "已恢复续玩提醒".into(),
                    _ => "已更新本游戏续玩记录，可在记忆设置查看".into(),
                }
            }
            Err("memory_filtered" | "invalid_action") => "未保存，请删除敏感信息并检查长度".into(),
            Err("no_goal") => "还没有待完成目标".into(),
            Err(_) => "未完成，请确认已识别当前游戏且记忆库可用，再重试".into(),
        };
        if self.speech_generation.load(Ordering::SeqCst) == generation
            && self.state.read().await.game_status == s.game_status
        {
            let _ = self.events_tx.send(CoreEvent::ContinuityNotice {
                game_id: id,
                text: reply,
            });
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    async fn attach(rt: &JarvisRuntime, id: &str) {
        let mut s = rt.state.write().await;
        s.game_status = GameAttachStatus::Attached {
            game_id: id.into(),
            display_name: "同名游戏".into(),
            save_tier: "fixture".into(),
        };
        s.running = true;
        s.continuity = None;
        drop(s);
        rt.continuity_command(id.into(), "load", None, None, None, None)
            .await
            .unwrap();
    }
    async fn command(rt: &JarvisRuntime, id: &str, action: &str) -> Result<GameNote, &'static str> {
        let revision = rt
            .state
            .read()
            .await
            .continuity
            .as_ref()
            .map_or(0, |n| n.revision);
        let cmd=serde_json::from_value(json!({"cmd":"continuity","payload":{"game_id":id,"revision":revision,"action":action,"goal":"击败恶兆","progress":"抵达王城"}})).unwrap();
        Ok(rt.handle_command(cmd).await?.continuity.unwrap())
    }
    #[tokio::test]
    async fn reopen_same_title_other_game_forget_and_stale_ipc() {
        let rt = JarvisRuntime::new_synthetic();
        attach(&rt, "elden_ring").await;
        let first = command(&rt, "elden_ring", "save").await.unwrap();
        attach(&rt, "steam:42").await;
        assert!(
            command(&rt, "steam:42", "load")
                .await
                .unwrap()
                .goal
                .is_empty()
        );
        assert!(command(&rt, "elden_ring", "forget").await.is_err());
        let mut reboot = JarvisRuntime::new_synthetic();
        reboot.memory_store = rt.memory_store.clone();
        attach(&reboot, "elden_ring").await;
        assert_eq!(
            command(&reboot, "elden_ring", "load").await.unwrap().goal,
            first.goal
        );
        assert!(command(&reboot, "elden_ring", "mute").await.unwrap().muted);
        assert!(
            command(&reboot, "elden_ring", "complete")
                .await
                .unwrap()
                .completed
        );
        assert!(
            command(&reboot, "elden_ring", "forget")
                .await
                .unwrap()
                .progress
                .is_empty()
        );
        assert!(
            reboot
                .continuity_command(
                    "elden_ring".into(),
                    "save",
                    None,
                    Some("过时目标".into()),
                    None,
                    Some(first.revision)
                )
                .await
                .is_err()
        );
        attach(&rt, "elden_ring").await;
        assert!(
            command(&rt, "elden_ring", "load")
                .await
                .unwrap()
                .goal
                .is_empty()
        );
        rt.state.write().await.game_status = GameAttachStatus::PausedForPvp {
            process_name: "test".into(),
        };
        assert!(command(&rt, "elden_ring", "save").await.is_err());
    }
    #[tokio::test]
    async fn voice_local_privacy_and_cancel() {
        let rt = JarvisRuntime::new_synthetic();
        attach(&rt, "elden_ring").await;
        for q in [
            "记住进度到达王城，下次目标打恶兆",
            "目标改为探索下水道",
            "上次玩到哪了",
            "我接下来该干嘛",
            "记住进度密码123456",
        ] {
            rt.execute_qa_pipeline(
                q.into(),
                false,
                None,
                Some(("synthetic-asr".into(), 0, 0)),
                Instant::now(),
            )
            .await;
        }
        let n = command(&rt, "elden_ring", "load").await.unwrap();
        assert_eq!(
            (n.progress.as_str(), n.goal.as_str()),
            ("到达王城", "探索下水道")
        );
        assert!(rt.state.read().await.recent_qa.is_empty());
        assert!(
            rt.continuity_command(
                "elden_ring".into(),
                "forget",
                None,
                None,
                Some(u64::MAX),
                None
            )
            .await
            .is_err()
        );
        assert!(parse("他说忘掉游戏进度").is_none());
        assert!(parse("不要完成目标").is_none());
        assert!(
            rt.continuity_command(
                "elden_ring".into(),
                "save",
                None,
                Some("sk-fake".into()),
                None,
                None
            )
            .await
            .is_err()
        );
    }
    #[tokio::test]
    async fn read_and_diagnose_do_not_publish_or_mutate() {
        let rt = JarvisRuntime::new_synthetic();
        attach(&rt, "elden_ring").await;
        let n = command(&rt, "elden_ring", "save").await.unwrap();
        let mut rx = rt.subscribe();
        for a in ["load", "diagnose", "load"] {
            let after = command(&rt, "elden_ring", a).await.unwrap();
            assert_eq!(after.revision, n.revision);
            assert_eq!(after.diagnostic.is_some(), a == "diagnose");
        }
        assert!(rx.try_recv().is_err());
        let s = rt.state.read().await.clone();
        assert!(rt.continuity_input("我接下来该干嘛？", &s, 0).await);
        assert!(
            matches!(rx.try_recv(),Ok(CoreEvent::ContinuityNotice{text,..}) if text.contains("击败恶兆"))
        );
    }
    #[tokio::test]
    async fn failure_recovery_and_diagnostic() {
        let mut rt = JarvisRuntime::new_synthetic();
        attach(&rt, "elden_ring").await;
        let db = rt.memory_store.clone();
        rt.memory_store = crate::memory_store::MemoryStore::at(std::env::temp_dir());
        assert!(command(&rt, "elden_ring", "save").await.is_err());
        rt.memory_store = db;
        assert!(command(&rt, "elden_ring", "save").await.is_ok());
        assert!(
            diagnostic(&crate::tools::ToolRegistry::from_path(
                std::ffi::OsStr::new("")
            ))
            .contains("失败")
        );
        assert!(
            command(&rt, "elden_ring", "diagnose")
                .await
                .unwrap()
                .diagnostic
                .unwrap()
                .contains("检测")
        );
    }

    // Opt-in test transport for headless UI validation, never compiled into the product.
    #[tokio::test]
    #[ignore]
    async fn continuity_stdio() {
        use std::io::{BufRead, Write};
        let rt = JarvisRuntime::new_synthetic();
        attach(&rt, "elden_ring").await;
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let result = if let Some(id) = line.strip_prefix("attach ") {
                attach(&rt, id).await;
                Ok(rt.state.read().await.clone())
            } else {
                rt.handle_command(serde_json::from_str(&line).unwrap())
                    .await
            };
            println!("IPC:{}", serde_json::to_string(&result).unwrap());
            std::io::stdout().flush().unwrap();
        }
    }
}
