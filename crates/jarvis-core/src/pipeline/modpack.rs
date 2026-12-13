use super::*;
use crate::minecraft::{modpack, shader};

#[cfg(test)]
#[tokio::test]
async fn shader_approval_obeys_interrupt_pvp_and_voice_cancel() {
    for action in ["interrupt", "pvp", "cancel"] {
        let rt = JarvisRuntime::new_synthetic();
        let info = modpack::Overview {
            directory: "fixture".into(),
            version: "1.21.1".into(),
            engine: "iris".into(),
            ..Default::default()
        };
        let fence = fc::FcFence::new(&*rt.state.read().await, 0);
        let id = rt
            .agent_gate
            .lock()
            .await
            .register_shader(
                shader::tests::fake(&info),
                fence.approval_identity(0),
                now_epoch_ms(),
            )
            .unwrap();
        rt.publish_agent_state().await;
        match action {
            "interrupt" => {
                rt.cancel_for_input();
            }
            "pvp" => {
                rt.state.write().await.game_status = GameAttachStatus::PausedForPvp {
                    process_name: "fixture".into(),
                };
            }
            _ => assert!(rt.handle_agent_utterance("取消").await),
        }
        rt.expire_mcp_approval().await;
        assert!(rt.agent_gate.lock().await.pending().is_none());
        assert!(rt.resolve_tool_approval(&id, true).await.is_err());
    }
}
#[cfg(test)]
#[test]
fn voice_install_requires_an_explicit_request() {
    assert_eq!(requested_shader("帮我装个轻量光影"), Some("轻量"));
    assert_eq!(requested_shader("请帮我安装 BSL 光影包"), Some("BSL"));
    for text in [
        "别装光影",
        "怎么安装 BSL 光影",
        "他说帮我装个轻量光影",
        "取消安装光影",
    ] {
        assert!(requested_shader(text).is_none())
    }
}
fn requested_shader(text: &str) -> Option<&str> {
    static INSTALL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^(?:请)?(?:帮我|给我)?(?:安装|下载|装)(?:一个|个)?\s*([\p{L}\p{N} +_.-]{1,60}?)\s*(?:的)?光影(?:包)?[。！!]*$").unwrap()
    });
    let query = INSTALL.captures(text.trim())?.get(1)?.as_str().trim();
    (!query.is_empty() && !query.contains("不要") && !query.contains("取消")).then_some(query)
}
impl JarvisRuntime {
    pub(super) async fn shader_utterance(
        &self,
        text: &str,
        s: &SnapshotStatus,
        generation: u64,
    ) -> bool {
        let Some(q) = requested_shader(text) else {
            return false;
        };
        let fence = fc::FcFence::new(s, generation);
        if !self.fc_fence_valid(&fence).await {
            return false;
        }
        self.propose_shader(q, &fence).await;
        self.reset_to_listening().await;
        true
    }
    pub(super) fn spawn_modpack_refresh(&self) {
        if self.synthetic {
            return;
        }
        let rt = self.clone();
        tokio::spawn(async move {
            let mut last = None;
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                let state = rt.state.read().await;
                if matches!(state.game_status, GameAttachStatus::PausedForPvp { .. }) {
                    continue;
                }
                let active = matches!(&state.game_status,GameAttachStatus::Attached{game_id,..} if game_id=="minecraft_java");
                if state.minecraft_cache.is_some()
                    && last.is_some_and(|t: Instant| {
                        t.elapsed() < Duration::from_secs(if active { 30 } else { 300 })
                    })
                {
                    continue;
                }
                drop(state);
                let _ = rt.refresh_pack().await;
                last = Some(Instant::now());
            }
        });
    }
    async fn refresh_pack(&self) -> Result<Arc<modpack::Pack>, &'static str> {
        let _scan = self.modpack_scan.lock().await;
        let epoch = self.mcp_interrupt_epoch.load(Ordering::SeqCst);
        let state = self.state.read().await;
        let dir = state.advanced_settings.minecraft_instance_dir.clone();
        if matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
            || self.synthetic && dir.is_none()
        {
            return Err("整合包读取已暂停。");
        }
        drop(state);
        let path = dir.clone();
        let pack = Arc::new(
            tokio::task::spawn_blocking(move || modpack::scan(path.as_deref()))
                .await
                .map_err(|_| "整合包读取失败。")?,
        );
        let mut state = self.state.write().await;
        if epoch != self.mcp_interrupt_epoch.load(Ordering::SeqCst)
            || dir != state.advanced_settings.minecraft_instance_dir
            || matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
        {
            return Err("实例或会话已变化。");
        }
        state.minecraft_pack = Some(pack.info.clone());
        state.minecraft_cache = Some(pack.clone());
        let _ = self
            .events_tx
            .send(CoreEvent::MinecraftPackChanged(pack.info.clone()));
        Ok(pack)
    }
    pub(super) async fn inspect_pack(&self, query: &str) -> String {
        match self.refresh_pack().await {
            Ok(p) => p.query_modpack_guide(query),
            Err(e) => e.into(),
        }
    }
    pub(super) async fn propose_shader(&self, q: &str, fence: &fc::FcFence) -> fc::FcDispatch {
        let identity = fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst));
        let result = async {
            let p = self.refresh_pack().await?;
            if self.synthetic {
                return Err("模拟环境禁止联网。");
            }
            let proposal =
                tokio::time::timeout(Duration::from_secs(15), shader::search(&p.info, q))
                    .await
                    .map_err(|_| "Modrinth 检索超时。")??;
            proposal.check(&p.info)?;
            let mut gate = self.agent_gate.lock().await;
            if !self.fc_fence_valid(fence).await
                || identity
                    != fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst))
            {
                return Err("请求已失效。");
            }
            gate.register_shader(proposal, identity, now_epoch_ms())
                .map_err(|_| "已有操作等待确认。")
        }
        .await;
        if !self.fc_fence_valid(fence).await {
            return fc::FcDispatch::Cancelled;
        }
        match result {
            Ok(id) => {
                self.publish_agent_state().await;
                self.start_agent_ticks();
                self.queue_agent_notice(
                    "光影包等待确认，请核对实例、前置和文件名，120 秒内说确认执行或取消。".into(),
                    Some((id, crate::tools::TaskState::PendingApproval)),
                )
                .await;
                fc::FcDispatch::Handled("光影包等待本机确认，尚未下载。")
            }
            Err(e) => {
                self.push_system_activity(SystemActivityKind::Extension, e.into(), None, None)
                    .await;
                self.queue_agent_notice(e.into(), None).await;
                fc::FcDispatch::Handled(e)
            }
        }
    }
    pub(super) async fn resolve_shader(&self, id: &str, accept: bool) -> Result<(), &'static str> {
        let mut gate = self.agent_gate.lock().await;
        let state = self.state.read().await;
        let fence = fc::FcFence::new(&state, self.speech_generation.load(Ordering::SeqCst));
        let epoch = self.mcp_interrupt_epoch.load(Ordering::SeqCst);
        let result = gate.take_shader(id, accept, &fence.approval_identity(epoch), now_epoch_ms());
        drop(state);
        drop(gate);
        self.publish_agent_state().await;
        let Some(proposal) = result? else {
            self.queue_agent_notice("已取消光影安装。".into(), None)
                .await;
            return Ok(());
        };
        if self.synthetic || !self.fc_fence_valid(&fence).await {
            return Err("shader_expired");
        }
        let rt = self.clone();
        tokio::spawn(async move {
            let result = async {
                let pack = rt.refresh_pack().await?;
                proposal.check(&pack.info)?;
                if !rt.fc_fence_valid(&fence).await
                    || rt.mcp_interrupt_epoch.load(Ordering::SeqCst) != epoch
                {
                    return Err("会话变化，已取消下载。");
                }
                let bytes = proposal.download().await?;
                let current = rt.refresh_pack().await?;
                let runtime = rt.clone();
                tokio::task::spawn_blocking(move || {
                    let state = runtime.state.blocking_read();
                    if !runtime.fc_state_valid(&state, &fence)
                        || runtime.mcp_interrupt_epoch.load(Ordering::SeqCst) != epoch
                    {
                        return Err("会话变化，已取消安装。");
                    }
                    drop(state);
                    proposal.save(&current.info, &bytes, || {
                        let state = runtime.state.blocking_read();
                        runtime.fc_state_valid(&state, &fence)
                            && runtime.mcp_interrupt_epoch.load(Ordering::SeqCst) == epoch
                    })
                })
                .await
                .map_err(|_| "安装任务中断。")?
            }
            .await;
            let msg = result.err().unwrap_or("光影包已保存，请在游戏内手动启用。");
            rt.push_system_activity(SystemActivityKind::Extension, msg.into(), None, None)
                .await;
            if rt.mcp_interrupt_epoch.load(Ordering::SeqCst) == epoch {
                rt.queue_agent_notice(msg.into(), None).await;
            }
        });
        Ok(())
    }
}
