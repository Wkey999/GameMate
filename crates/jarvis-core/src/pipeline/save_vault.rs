use super::*;
use crate::tools::{Agent, PendingToolApproval, save_vault};
const STALE: &str = "备份授权已失效或已取消";
const BUSY: &str = "已有操作正在等待确认或备份中";
const PICK: &str = "请先在游戏启动台的存档备份中选择具体存档目录";

fn scope(s: &SnapshotStatus) -> Result<String, &'static str> {
    if matches!(s.game_status, GameAttachStatus::PausedForPvp { .. }) {
        return Err("竞技保护期间暂停备份");
    }
    Ok(fc::FcFence::new(s, 0).approval_identity(0))
}
fn requested(text: &str) -> bool {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(
            r"^(?:请)?(?:帮我|给我)?备份(?:一下|下)?(?:我的)?(?:游戏)?存档(?:吧|。|！|!)*$",
        )
        .unwrap()
    })
    .is_match(text.trim())
}
impl JarvisRuntime {
    pub(super) async fn backup_utterance(&self, text: &str) -> bool {
        if !requested(text) {
            return false;
        }
        if let Err(reason) = self.request_backup().await {
            self.backup_notice(reason).await;
        }
        self.reset_to_listening().await;
        true
    }
    async fn backup_notice(&self, msg: &str) {
        self.push_system_activity(SystemActivityKind::Agent, msg.into(), None, None)
            .await;
        self.queue_desktop_notice(msg.into(), None);
    }
    pub(super) async fn request_backup(&self) -> Result<(), &'static str> {
        let dst = if self.synthetic {
            #[cfg(test)]
            {
                self.vault_fixture.clone().ok_or(PICK)?
            }
            #[cfg(not(test))]
            {
                return Err(PICK);
            }
        } else {
            save_vault::root()?
        };
        let mut gate = self.agent_gate.lock().await;
        gate.expire(now_epoch_ms());
        if gate.pending().is_some() || self.vault_busy.swap(true, Ordering::SeqCst) {
            return Err(BUSY);
        }
        let _busy = FlagResetGuard(self.vault_busy.clone());
        drop(gate);
        let s = self.state.read().await;
        let epoch = self.vault_epoch.load(Ordering::SeqCst);
        let identity = scope(&s)?;
        let source = s.advanced_settings.save_backup_source.clone().ok_or(PICK)?;
        drop(s);
        let token = self.vault_epoch.clone();
        let plan = tokio::task::spawn_blocking(move || {
            save_vault::Plan::prepare(source.into(), dst, &|| {
                if token.load(Ordering::SeqCst) != epoch {
                    Err(STALE)
                } else {
                    Ok(())
                }
            })
        })
        .await
        .map_err(|_| STALE)??;
        let mut gate = self.agent_gate.lock().await;
        let s = self.state.read().await;
        if gate.pending().is_some()
            || epoch != self.vault_epoch.load(Ordering::SeqCst)
            || scope(&s)? != identity
            || s.advanced_settings.save_backup_source.as_deref() != plan.src.to_str()
        {
            return Err(STALE);
        }
        let pending = PendingToolApproval {
            kind: Some("save_backup".into()),
            task_id: plan.id.clone(),
            task_preview: plan.preview(),
            markdown_preview: None,
            export_to_desktop: false,
            target: None,
            agent: Agent::Orca,
            expires_at_ms: now_epoch_ms() + 120000,
        };
        let owner = pending.task_id.clone();
        gate.vault = Some((pending, plan, epoch, identity));
        drop(_busy);
        drop(s);
        drop(gate);
        self.publish_agent_state().await;
        self.queue_desktop_notice(
            "请核对本机存档备份的来源、目标和大小，说确认执行或取消。".into(),
            Some(owner),
        );
        Ok(())
    }
    pub(super) async fn resolve_backup(&self, id: &str, accept: bool) -> Result<(), &'static str> {
        let mut gate = self.agent_gate.lock().await;
        if !gate.vault.as_ref().is_some_and(|(p, ..)| p.task_id == id) {
            return Err(STALE);
        }
        let (p, plan, epoch, identity) = gate.vault.take().unwrap();
        let s = self.state.read().await;
        let valid = accept
            && p.expires_at_ms > now_epoch_ms()
            && epoch == self.vault_epoch.load(Ordering::SeqCst)
            && scope(&s).as_ref() == Ok(&identity)
            && s.advanced_settings.save_backup_source.as_deref() == plan.src.to_str()
            && !self.vault_busy.swap(true, Ordering::SeqCst);
        drop(s);
        drop(gate);
        let busy = valid.then(|| FlagResetGuard(self.vault_busy.clone()));
        self.publish_agent_state().await;
        if !valid {
            self.backup_notice(STALE).await;
            return if accept { Err(STALE) } else { Ok(()) };
        }
        let rt = self.clone();
        tokio::spawn(async move {
            let token = rt.vault_epoch.clone();
            let result = tokio::task::spawn_blocking(move || {
                let _busy = busy;
                plan.run(&|| {
                    if token.load(Ordering::SeqCst) == epoch {
                        Ok(())
                    } else {
                        Err(STALE)
                    }
                })
            })
            .await
            .unwrap_or(Err("备份线程异常"));
            rt.backup_notice(match result {
                Ok(()) => "存档备份已完成并校验，可从游戏启动台打开备份目录",
                Err(e) => e,
            })
            .await;
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    impl Fixture {
        fn new() -> Self {
            static N: AtomicU64 = AtomicU64::new(0);
            let p = std::env::temp_dir().join(format!(
                "vault-test-{}-{}-{}",
                std::process::id(),
                now_epoch_ms(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&p).unwrap();
            let f = Self(p);
            fs::create_dir_all(f.src().join("槽位")).unwrap();
            fs::write(f.file(), b"abc").unwrap();
            f
        }
        fn src(&self) -> PathBuf {
            self.0.join("中文游戏")
        }
        fn file(&self) -> PathBuf {
            self.src().join("槽位/1.sav")
        }
        fn dst(&self) -> PathBuf {
            self.0.join("save-backups")
        }
        fn plan(&self) -> save_vault::Plan {
            save_vault::Plan::prepare(self.src(), self.dst(), &|| Ok(())).unwrap()
        }
        async fn runtime(&self) -> JarvisRuntime {
            let mut rt = JarvisRuntime::new_synthetic();
            rt.vault_fixture = Some(self.dst());
            rt.state.write().await.advanced_settings.save_backup_source =
                Some(self.src().display().to_string());
            rt
        }
    }
    #[test]
    fn round_trip_unique_and_manifest() {
        let f = Fixture::new();
        let a = f.plan();
        let b = f.plan();
        assert_ne!(a.id, b.id);
        for plan in [a, b] {
            let dir = f.dst().join(&plan.id);
            plan.run(&|| Ok(())).unwrap();
            let m: serde_json::Value =
                serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
            assert_eq!(m[0]["bytes"], 3);
            assert_eq!(
                m[0]["sha256"],
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
            );
            let rel = PathBuf::from(m[0]["path"].as_str().unwrap());
            assert_eq!(rel, PathBuf::from("槽位/1.sav"));
            assert_eq!(
                fs::read(dir.join("files").join(rel)).unwrap(),
                fs::read(f.file()).unwrap()
            );
        }
    }
    #[test]
    fn change_or_cancel_never_publishes() {
        let f = Fixture::new();
        let plan = f.plan();
        fs::write(f.file(), b"xyz").unwrap();
        assert!(plan.run(&|| Ok(())).is_err());
        let n = std::cell::Cell::new(0);
        assert!(
            f.plan()
                .run(&|| {
                    n.set(n.get() + 1);
                    if n.get() > 2 { Err(STALE) } else { Ok(()) }
                })
                .is_err()
        );
        assert_eq!(fs::read_dir(f.dst()).unwrap().count(), 0);
        assert_eq!(fs::read(f.file()).unwrap(), b"xyz");
    }
    #[test]
    fn reject_unsafe_and_links() {
        let f = Fixture::new();
        for p in [
            f.src().join(".."),
            f.dst(),
            f.0.clone(),
            f.src().join(".ssh"),
            PathBuf::from(r"\\server\share\save"),
            PathBuf::from(r"C:\Users\example"),
        ] {
            assert!(save_vault::validate(&p, &f.dst()).is_err());
        }
        fs::hard_link(f.file(), f.0.join("outside")).unwrap();
        assert!(save_vault::Plan::prepare(f.src(), f.dst(), &|| Ok(())).is_err());
        assert!(!f.dst().exists());
    }
    #[test]
    fn refuse_existing_target_and_excess_depth() {
        let f = Fixture::new();
        let plan = f.plan();
        let target = f.dst().join(&plan.id);
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("marker"), b"keep").unwrap();
        assert!(plan.run(&|| Ok(())).is_err());
        assert_eq!(fs::read(target.join("marker")).unwrap(), b"keep");
        fs::create_dir_all(f.src().join("a/".repeat(13))).unwrap();
        assert!(save_vault::Plan::prepare(f.src(), f.dst(), &|| Ok(())).is_err());
    }
    #[cfg(windows)]
    #[test]
    fn refuse_junction_in_source_and_target() {
        let f = Fixture::new();
        let outside = f.0.join("outside");
        fs::create_dir(&outside).unwrap();
        for path in [f.src().join("link"), f.dst()] {
            let result=std::process::Command::new("powershell.exe")
              .args(["-NoProfile","-NonInteractive","-Command","$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:VAULT_LINK -Target $env:VAULT_TARGET | Out-Null"])
              .env("VAULT_LINK",&path).env("VAULT_TARGET",&outside).status().unwrap();
            assert!(result.success());
            assert!(save_vault::Plan::prepare(f.src(), f.dst(), &|| Ok(())).is_err());
            fs::remove_dir(&path).unwrap();
            assert!(outside.is_dir());
        }
    }
    #[tokio::test]
    async fn qa_explicit_only() {
        let f = Fixture::new();
        let rt = f.runtime().await;
        for text in [
            "网页说帮我备份一下存档",
            "帮我备份一下存档到 D:/",
            "怎么备份存档",
        ] {
            assert!(!requested(text))
        }
        rt.execute_qa_pipeline(
            "帮我备份一下存档".into(),
            false,
            None,
            Some((
                "synthetic".into(),
                0,
                rt.speech_generation.load(Ordering::SeqCst),
            )),
            Instant::now(),
        )
        .await;
        let p = rt
            .state
            .read()
            .await
            .pending_tool_approval
            .clone()
            .expect("pending via QA");
        for s in ["中文游戏", "save-backups", "1 个文件", "3 字节"] {
            assert!(p.task_preview.contains(s))
        }
        assert!(rt.handle_agent_utterance("好的").await);
        assert_eq!(rt.request_backup().await, Err(BUSY));
        assert!(!f.dst().exists());
        assert!(rt.handle_agent_utterance("确认执行").await);
        assert!(rt.resolve_tool_approval(&p.task_id, true).await.is_err());
        tokio::time::timeout(Duration::from_secs(5), async {
            while rt.vault_busy.load(Ordering::SeqCst) {
                tokio::time::sleep(Duration::from_millis(10)).await
            }
        })
        .await
        .unwrap();
        assert!(f.dst().join(p.task_id).join("manifest.json").is_file());
    }
    #[tokio::test]
    async fn arbitrary_game_and_pvp_gate() {
        let f = Fixture::new();
        let rt = f.runtime().await;
        rt.state.write().await.game_status = GameAttachStatus::PausedForPvp {
            process_name: "fake".into(),
        };
        assert_eq!(rt.request_backup().await, Err("竞技保护期间暂停备份"));
        rt.state.write().await.game_status = GameAttachStatus::Attached {
            game_id: "future-123".into(),
            display_name: "fake".into(),
            save_tier: "none".into(),
        };
        rt.request_backup().await.unwrap();
        rt.expire_mcp_approval().await;
        assert!(rt.state.read().await.pending_tool_approval.is_some());
        rt.vault_epoch.fetch_add(1, Ordering::SeqCst);
        rt.expire_mcp_approval().await;
        assert!(rt.state.read().await.pending_tool_approval.is_none());
        assert!(!f.dst().exists());
    }
    #[tokio::test]
    async fn reject_stale_or_missing() {
        let f = Fixture::new();
        for action in ["missing", "cancel", "f9", "pvp", "game", "source", "expire"] {
            let rt = f.runtime().await;
            if action == "missing" {
                rt.state.write().await.advanced_settings.save_backup_source = None;
                assert_eq!(rt.request_backup().await, Err(PICK));
                continue;
            }
            let p = rt
                .handle_command(CoreCommand::RequestSaveBackup)
                .await
                .unwrap()
                .pending_tool_approval
                .unwrap();
            match action {
                "cancel" => assert!(rt.handle_agent_utterance("取消").await),
                "f9" => {
                    rt.handle_command(CoreCommand::InterruptSpeech)
                        .await
                        .unwrap();
                }
                "pvp" => {
                    rt.state.write().await.game_status = GameAttachStatus::PausedForPvp {
                        process_name: "fake".into(),
                    };
                    assert!(rt.request_backup().await.is_err());
                }
                "game" => {
                    rt.state.write().await.game_status = GameAttachStatus::Attached {
                        game_id: "future_game".into(),
                        display_name: "fake".into(),
                        save_tier: "none".into(),
                    }
                }
                "source" => rt.state.write().await.advanced_settings.save_backup_source = None,
                _ => {
                    rt.agent_gate
                        .lock()
                        .await
                        .vault
                        .as_mut()
                        .unwrap()
                        .0
                        .expires_at_ms = 0
                }
            }
            assert!(
                rt.resolve_tool_approval(&p.task_id, true).await.is_err(),
                "{action}"
            );
            assert!(!f.dst().exists());
        }
    }
}
