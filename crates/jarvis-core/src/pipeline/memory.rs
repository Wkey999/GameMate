use super::*;

pub(super) enum MemoryAction {
    List,
    Add {
        text: String,
        kind: String,
        source: &'static str,
        turn: Option<String>,
    },
    Update {
        id: String,
        text: String,
        kind: String,
    },
    Delete(String),
    Purge,
    Legacy(String),
    Undo,
}

impl JarvisRuntime {
    pub(super) async fn ensure_memories(&self) {
        if !self.memory_loaded.load(Ordering::Acquire) {
            // Failure leaves sanitized legacy fallback available. Never break QA.
            let _ = self.memory_command(MemoryAction::List).await;
        }
    }

    pub(super) async fn memory_command(&self, action: MemoryAction) -> Result<bool, &'static str> {
        self.memory_command_with_save(action, save_config).await
    }

    pub(super) async fn memory_command_with_save(
        &self,
        action: MemoryAction,
        save: impl FnOnce(&AudioConfig, &PersonaConfig, &AdvancedSettings) -> Result<(), String>
        + Send
        + 'static,
    ) -> Result<bool, &'static str> {
        let _gate = self.memory_gate.lock().await;
        let legacy = {
            let state = self.state.read().await;
            if matches!(
                &action,
                MemoryAction::Add { source: "auto", .. } | MemoryAction::Undo
            ) && !state.advanced_settings.auto_memory_enabled
            {
                return Ok(false);
            }
            state.advanced_settings.player_preferences.clone()
        };
        let store = self.memory_store.clone();
        let (items, migrated) = tokio::task::spawn_blocking(move || store.load(&legacy))
            .await
            .map_err(|_| "memory_storage_failed")??;
        {
            let mut state = self.state.write().await;
            state.memories = items;
            state.memories_migrated = migrated;
        }

        // Cross-file clear ordering: config failure leaves DB intact; DB failure after config
        // success leaves DB intact and legacy cleared, reports failure, and permits safe retries.
        if matches!(&action, MemoryAction::Purge | MemoryAction::Legacy(_)) {
            // Serialize only the short atomic config write with other config commands.
            // SQLite never holds the shared runtime state lock.
            let mut state = self.state.write().await;
            let mut settings = state.advanced_settings.clone();
            settings.player_preferences = match &action {
                MemoryAction::Legacy(text) => crate::memory_store::legacy_items(text)
                    .iter()
                    .map(|v| v.text.as_str())
                    .collect::<Vec<_>>()
                    .join("；"),
                _ => String::new(),
            };
            let audio = state.audio_config.clone();
            let persona = state.persona_config.clone();
            let saved = settings.clone();
            tokio::task::spawn_blocking(move || save(&audio, &persona, &saved))
                .await
                .map_err(|_| "settings_write_failed")?
                .map_err(|_| "settings_write_failed")?;
            state.advanced_settings = settings;
        }
        let store = self.memory_store.clone();
        let legacy = self
            .state
            .read()
            .await
            .advanced_settings
            .player_preferences
            .clone();
        let purge = matches!(&action, MemoryAction::Purge);
        if purge {
            self.stop_reminder(None, None).await;
        }
        let is_list = matches!(&action, MemoryAction::List);
        let refresh = is_list || purge || !self.memory_loaded.load(Ordering::Acquire);
        let (changed, items, migrated, reminders) = tokio::task::spawn_blocking(move || {
            let changed = match action {
                MemoryAction::List => false,
                MemoryAction::Add {
                    text,
                    kind,
                    source,
                    turn,
                } => store.add(&text, &kind, source, turn.as_deref())?,
                MemoryAction::Update { id, text, kind } => {
                    if !store.update(&id, &text, &kind)? {
                        return Err("memory_not_found");
                    }
                    true
                }
                MemoryAction::Delete(id) => store.delete(&id)?,
                MemoryAction::Undo => store.undo_auto()?,
                MemoryAction::Purge => {
                    store.purge()?;
                    true
                }
                MemoryAction::Legacy(_) => {
                    store.replace_legacy(&legacy)?;
                    true
                }
            };
            let (items, migrated) = store.load("")?;
            let reminders = refresh.then(|| store.reminders(chrono::Local::now().timestamp_millis())).transpose()?;
            Ok::<_, &'static str>((changed, items, migrated, reminders))
        })
        .await
        .map_err(|_| "memory_storage_failed")??;
        let mut state = self.state.write().await;
        state.memories = items;
        state.memories_migrated = migrated;
        if purge {
            state.continuity = None;
            let _ = self.events_tx.send(CoreEvent::ContinuityChanged(None));
        }
        if let Some(list) = reminders {
            self.publish_reminders(&mut state, list);
            self.memory_loaded.store(true, Ordering::Release);
        }
        if changed || is_list {
            let _ = self
                .events_tx
                .send(CoreEvent::MemoriesChanged(state.memories.clone()));
        }
        Ok(changed)
    }

    /// Silent, conservative extraction. No assistant success claim is generated from intent alone.
    pub(super) async fn auto_memory(&self, question: &str, turn: &str) {
        if !self
            .state
            .read()
            .await
            .advanced_settings
            .auto_memory_enabled
        {
            return;
        }
        let action = if memory_suggestion::decision(question) == Some(false) {
            MemoryAction::Undo
        } else if let Some(text) = memory_suggestion::candidate(question) {
            MemoryAction::Add {
                text: text.into(),
                kind: "profile".into(),
                source: "auto",
                turn: Some(turn.into()),
            }
        } else {
            return;
        };
        // No user text or SQLite error is logged, including filtered candidates.
        let _ = self.memory_command(action).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory_store::MemoryStore;
    use std::path::PathBuf;

    struct Fixture {
        runtime: JarvisRuntime,
        dir: PathBuf,
    }
    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let dir = std::env::temp_dir().join(format!(
                "gamemate-memory-runtime-{}-{}-{}",
                std::process::id(),
                now_epoch_ms(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut runtime = JarvisRuntime::new();
            runtime.memory_store = MemoryStore::at(dir.join("memory.db"));
            Self { runtime, dir }
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    #[tokio::test]
    async fn auto_memory_deduplicates_undo_preserves_manual_and_migration_and_emits_changes() {
        let f = Fixture::new();
        let runtime = &f.runtime;
        runtime
            .state
            .write()
            .await
            .advanced_settings
            .player_preferences = "我平时使用手柄".into();
        runtime
            .handle_command(CoreCommand::AddMemory {
                text: "回答尽量先给结论".into(),
                kind: "profile".into(),
            })
            .await
            .unwrap();
        let mut events = runtime.subscribe();
        runtime.auto_memory("记住我喜欢安静探索", "a").await;
        runtime.auto_memory("记住我喜欢安静探索", "b").await;
        let state = runtime.state.read().await;
        assert_eq!(state.memories.len(), 3);
        assert_eq!(
            state
                .memories
                .iter()
                .find(|v| v.source == "auto")
                .unwrap()
                .source_turn_id
                .as_deref(),
            Some("b")
        );
        drop(state);
        assert!(matches!(
            events.try_recv(),
            Ok(CoreEvent::MemoriesChanged(_))
        ));
        runtime.auto_memory("忘了刚才那条", "c").await;
        let state = runtime.state.read().await;
        assert_eq!(state.memories.len(), 2);
        assert!(state.memories.iter().all(|v| v.source != "auto"));
        drop(state);
        runtime
            .state
            .write()
            .await
            .advanced_settings
            .auto_memory_enabled = false;
        runtime.auto_memory("记住我喜欢快速回答", "d").await;
        runtime.auto_memory("别记", "e").await;
        assert_eq!(runtime.state.read().await.memories.len(), 2);
    }

    #[tokio::test]
    async fn disabled_auto_never_extracts_or_undoes_and_manual_commands_still_work() {
        let f = Fixture::new();
        let runtime = &f.runtime;
        runtime.auto_memory("我喜欢安静探索", "a").await;
        runtime
            .state
            .write()
            .await
            .advanced_settings
            .auto_memory_enabled = false;
        runtime.auto_memory("别记", "b").await;
        runtime.auto_memory("我习惯使用键盘", "c").await;
        assert_eq!(runtime.state.read().await.memories.len(), 1);
        runtime
            .handle_command(CoreCommand::AddMemory {
                text: "手动记忆始终可用".into(),
                kind: "fact".into(),
            })
            .await
            .unwrap();
        assert_eq!(runtime.state.read().await.memories.len(), 2);
    }

    #[tokio::test]
    async fn storage_failure_and_sensitive_auto_do_not_intercept_qa_or_broadcast_success() {
        let f = Fixture::new();
        let mut events = f.runtime.subscribe();
        fs::create_dir_all(&f.dir).unwrap();
        fs::write(f.dir.join("memory.db"), b"broken sqlite fixture").unwrap();
        f.runtime.auto_memory("记住我的邮箱是 a@b.cn", "a").await;
        f.runtime.auto_memory("记住我喜欢安静探索", "b").await;
        assert!(events.try_recv().is_err());
        assert!(!f.runtime.memory_loaded.load(Ordering::Acquire));
        assert!(f.runtime.state.read().await.memories.is_empty());
        assert!(
            f.runtime
                .handle_command(CoreCommand::GetSnapshotStatus)
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn purge_clears_legacy_atomically_keeps_other_config_and_archives_and_survives_restart() {
        let f = Fixture::new();
        let runtime = &f.runtime;
        runtime
            .state
            .write()
            .await
            .advanced_settings
            .player_preferences = "我平时使用手柄".into();
        runtime.ensure_memories().await;
        let archives = f.dir.join("conversation-topics.json");
        fs::write(&archives, b"archives canary").unwrap();
        let config = f.dir.join("config.json");
        let path = config.clone();
        let before = runtime
            .state
            .read()
            .await
            .advanced_settings
            .save
            .elden_ring_mod_launcher_path
            .clone();
        runtime
            .memory_command_with_save(MemoryAction::Purge, move |audio, persona, settings| {
                let bytes = serde_json::to_vec(
                    &serde_json::json!({"audio":audio,"persona":persona,"advanced":settings}),
                )
                .unwrap();
                crate::secrets::replace_file(&path, &bytes)
                    .map_err(|_| "fixture write failed".into())
            })
            .await
            .unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&fs::read(config).unwrap()).unwrap();
        assert_eq!(saved["advanced"]["player_preferences"], "");
        assert_eq!(
            saved["advanced"]["save"]["elden_ring_mod_launcher_path"],
            before
        );
        assert_eq!(fs::read(archives).unwrap(), b"archives canary");
        assert!(
            MemoryStore::at(f.dir.join("memory.db"))
                .load("我平时使用手柄")
                .unwrap()
                .0
                .is_empty()
        );
        assert!(runtime.state.read().await.memories.is_empty());
    }

    #[tokio::test]
    async fn config_failure_prevents_purge_and_never_broadcasts_success() {
        let f = Fixture::new();
        let runtime = &f.runtime;
        runtime.auto_memory("记住我喜欢安静探索", "a").await;
        let mut events = runtime.subscribe();
        assert_eq!(
            runtime
                .memory_command_with_save(MemoryAction::Purge, |_, _, _| Err(
                    "fixture failure".into()
                ))
                .await,
            Err("settings_write_failed")
        );
        assert_eq!(runtime.memory_store.load("").unwrap().0.len(), 1);
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn db_failure_after_config_clear_retains_db_and_retry_is_safe() {
        let f = Fixture::new();
        let runtime = &f.runtime;
        runtime
            .state
            .write()
            .await
            .advanced_settings
            .player_preferences = "我平时使用手柄".into();
        runtime.ensure_memories().await;
        let conn = rusqlite::Connection::open(f.dir.join("memory.db")).unwrap();
        conn.execute_batch("CREATE TRIGGER block_clear BEFORE DELETE ON memories BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        let mut events = runtime.subscribe();
        assert_eq!(
            runtime
                .memory_command_with_save(MemoryAction::Purge, |_, _, settings| {
                    assert!(settings.player_preferences.is_empty());
                    Ok(())
                })
                .await,
            Err("memory_storage_failed")
        );
        assert!(
            runtime
                .state
                .read()
                .await
                .advanced_settings
                .player_preferences
                .is_empty()
        );
        assert_eq!(runtime.memory_store.load("").unwrap().0.len(), 1);
        assert!(events.try_recv().is_err());
        conn.execute_batch("DROP TRIGGER block_clear").unwrap();
        runtime
            .memory_command_with_save(MemoryAction::Purge, |_, _, _| Ok(()))
            .await
            .unwrap();
        assert!(
            runtime
                .memory_store
                .load("我平时使用手柄")
                .unwrap()
                .0
                .is_empty()
        );
    }

    #[tokio::test]
    async fn concurrent_purge_retry_and_manual_add_are_serialized() {
        let f = Fixture::new();
        let runtime = &f.runtime;
        runtime.auto_memory("记住我喜欢安静探索", "a").await;
        let (one, two) = tokio::join!(
            runtime.memory_command_with_save(MemoryAction::Purge, |_, _, _| Ok(())),
            runtime.memory_command_with_save(MemoryAction::Purge, |_, _, _| Ok(()))
        );
        assert!(one.is_ok() && two.is_ok());
        runtime
            .handle_command(CoreCommand::AddMemory {
                text: "清空之后手动新增".into(),
                kind: "event".into(),
            })
            .await
            .unwrap();
        assert_eq!(
            runtime
                .memory_store
                .load("过时偏好不能复活")
                .unwrap()
                .0
                .len(),
            1
        );
    }

    #[tokio::test]
    async fn compatibility_suggestion_commits_manual_db_record_and_keeps_pending_on_failure() {
        let f = Fixture::new();
        let runtime = &f.runtime;
        runtime.state.write().await.memory_suggestion = Some(MemorySuggestion {
            id: "a".into(),
            text: "我的私钥不该保存".into(),
        });
        assert_eq!(
            runtime.resolve_memory_suggestion("a", true).await,
            Err("memory_filtered")
        );
        assert!(runtime.state.read().await.memory_suggestion.is_some());
        runtime
            .state
            .write()
            .await
            .memory_suggestion
            .as_mut()
            .unwrap()
            .text = "以后叫我大肥鱼".into();
        runtime.resolve_memory_suggestion("a", true).await.unwrap();
        let state = runtime.state.read().await;
        assert!(state.memory_suggestion.is_none());
        assert_eq!(state.memories[0].source, "manual");
    }

    #[test]
    fn old_config_defaults_auto_memory_to_true() {
        let mut json = serde_json::to_value(AdvancedSettings::default()).unwrap();
        json.as_object_mut().unwrap().remove("auto_memory_enabled");
        assert!(
            serde_json::from_value::<AdvancedSettings>(json)
                .unwrap()
                .auto_memory_enabled
        );
        assert!(AdvancedSettings::default().auto_memory_enabled);
    }

    #[tokio::test]
    async fn locked_sqlite_never_holds_the_runtime_state_lock() {
        let f = Fixture::new();
        f.runtime.ensure_memories().await;
        let conn = rusqlite::Connection::open(f.dir.join("memory.db")).unwrap();
        conn.execute_batch("BEGIN IMMEDIATE").unwrap();
        let runtime = f.runtime.clone();
        let pending = tokio::spawn(async move { runtime.memory_command(MemoryAction::List).await });
        while f.runtime.memory_gate.try_lock().is_ok() {
            tokio::task::yield_now().await;
        }
        let read = tokio::time::timeout(Duration::from_millis(25), f.runtime.state.read()).await;
        assert!(
            read.is_ok(),
            "SQLite work must release the shared state lock"
        );
        drop(read);
        conn.execute_batch("ROLLBACK").unwrap();
        let _ = pending.await.unwrap();
    }

    #[test]
    fn memory_protocol_roundtrips_match_the_desktop_command_envelope() {
        for json in [
            serde_json::json!({"cmd":"list_memories"}),
            serde_json::json!({"cmd":"add_memory","payload":{"text":"我喜欢安静探索","kind":"profile"}}),
            serde_json::json!({"cmd":"update_memory","payload":{"id":"test","text":"我喜欢安静探索","kind":"fact"}}),
            serde_json::json!({"cmd":"delete_memory","payload":{"id":"test"}}),
            serde_json::json!({"cmd":"purge_memories"}),
        ] {
            let command: CoreCommand = serde_json::from_value(json.clone()).unwrap();
            assert_eq!(serde_json::to_value(command).unwrap(), json);
        }
        assert_eq!(
            serde_json::to_value(CoreEvent::MemoriesChanged(Vec::new())).unwrap(),
            serde_json::json!({"event":"memories_changed","payload":[]})
        );
    }
}
