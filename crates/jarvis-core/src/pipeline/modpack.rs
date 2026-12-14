use super::*;
use crate::minecraft::{modpack, mods, shader};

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
pub(super) struct ShaderTopic {
    at: Instant,
    scope: String,
    directory: String,
    pending: Option<(String, String)>,
    failed: Option<(String, &'static str)>,
}
pub(super) fn mc_context(s: &SnapshotStatus) -> bool {
    matches!(&s.game_status,GameAttachStatus::Attached{game_id,..} if game_id=="minecraft_java")
        || (matches!(s.game_status, GameAttachStatus::NoGame)
            && s.advanced_settings.minecraft_instance_dir.is_some())
}
fn requested_shader(text: &str) -> Option<&str> {
    static INSTALL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(?:请)?(?:你能不能|你能|你可以|你)?(?:再)?(?:帮我|给我)?(?:再)?(?:安装|下载|装|换上?|加|弄)(?:一下|一个|个|一套|套)?\s*(?:mc|我的世界)?\s*([a-z0-9 +_.-]{0,60}|轻量化?|低配|不卡|好看|适合我)?\s*(?:的)?(?:光影(?:包|杯)?|shaders?)(?:吧|呗|啊|呀|吗)?$").unwrap()
    });
    let caps = INSTALL.captures(text)?;
    match caps.get(1).map_or("", |m| m.as_str().trim()) {
        "" | "好看" | "适合我" => Some("推荐"),
        "轻量化" | "低配" | "不卡" => Some("轻量"),
        q if [
            "not", "don't", "cancel", "ignore", "secret", "token", "password",
        ]
        .iter()
        .any(|v| q.to_ascii_lowercase().contains(v)) =>
        {
            None
        }
        q => Some(q),
    }
}
fn normalize(text: &str) -> &str {
    text.trim()
        .trim_end_matches(['。', '！', '!', '？', '?'])
        .trim()
}
impl JarvisRuntime {
    pub(super) fn clear_shader_topic(&self) {
        self.shader_topic.lock().unwrap().take();
    }
    pub(super) fn shader_intent<'a>(&self, text: &'a str, s: &SnapshotStatus) -> Option<&'a str> {
        if !mc_context(s) {
            return None;
        }
        let t = normalize(text);
        if let Some(q) = requested_shader(t) {
            return Some(q);
        }
        let guard = self.shader_topic.lock().unwrap();
        let topic = guard.as_ref()?;
        let info = s.minecraft_pack.as_ref()?;
        if topic.at.elapsed() > Duration::from_secs(90)
            || topic.directory.is_empty()
            || topic.directory != info.directory
            || topic.scope != fc::FcFence::new(s, 0).approval_identity(0)
        {
            return None;
        }
        match t {
            "帮我中光阴" | "帮我装光阴" | "给我装个光阴" => Some("推荐"),
            "你装个轻量化的呗"
            | "你装个轻量化的"
            | "帮我装个轻量的"
            | "装个轻量的"
            | "帮我装个轻量化的" => Some("轻量"),
            _ => None,
        }
    }
    // Only an immediately related turn may reuse the user's own failed request.
    // Never recover tool arguments from generated text or conversation archives.
    fn failed_shader(&self, s: &SnapshotStatus) -> Option<(String, &'static str)> {
        let topic = self.shader_topic.lock().unwrap();
        let topic = topic.as_ref()?;
        let directory = s
            .minecraft_pack
            .as_ref()
            .map_or("", |i| i.directory.as_str());
        if topic.at.elapsed() > Duration::from_secs(300)
            || topic.directory != directory
            || topic.scope != fc::FcFence::new(s, 0).approval_identity(0)
        {
            return None;
        }
        topic.failed.clone()
    }

    async fn shader_receipt(&self, text: &str, answer: &str, fence: &fc::FcFence) {
        let mut state = self.state.write().await;
        if !self.fc_state_valid(&state, fence) {
            return;
        }
        let tone = state.persona_config.tone.clone();
        let timing = ReplyTiming::new(Instant::now(), None);
        self.insert_qa_record(
            &mut state,
            QaEvidenceRecord {
                id: timing.id.clone(),
                timestamp_ms: now_epoch_ms(),
                question: text.into(),
                answer: answer.into(),
                screenshot_thumb_path: None,
                evidence_sources: vec!["本机光影检查".into()],
                first_token_ms: 0,
                refused: false,
                failure: None,
                news_references: Vec::new(),
                persona_tone: Some(tone),
                latency: None,
            },
        );
    }

    pub(super) async fn shader_utterance(
        &self,
        text: &str,
        s: &SnapshotStatus,
        generation: u64,
    ) -> bool {
        let t = normalize(text);
        let fence = fc::FcFence::new(s, generation);
        let prior = self.failed_shader(s);
        let retry = matches!(
            t,
            "再试"
                | "再试试"
                | "再试一下"
                | "重试"
                | "再来一次"
                | "你再试试"
                | "你再帮我试试"
                | "再帮我试试"
                | "帮我再试试"
                | "你再试一次"
                | "重新试一下"
                | "再帮我试一下"
        );
        let why = matches!(
            t,
            "为什么不可用"
                | "为什么不可用啊"
                | "为什么不行"
                | "怎么不行"
                | "为什么"
                | "还是没法"
                | "还是不行"
                | "什么原因"
                | "为什么装不了"
                | "什么权限"
                | "权限不够吗"
        );
        let explicit = self.shader_intent(t, s);
        if mc_context(s)
            && why
            && let Some((_, reason)) = prior.as_ref()
        {
            if self.fc_fence_valid(&fence).await {
                self.shader_receipt(t, reason, &fence).await;
                self.queue_desktop_notice((*reason).into(), None);
                self.reset_to_listening().await;
            }
            return true;
        }
        let retry_query = prior.as_ref().filter(|_| retry).map(|(q, _)| q.as_str());
        let q = explicit.or(retry_query);
        self.clear_shader_topic();
        if !mc_context(s) {
            if matches!(s.game_status, GameAttachStatus::NoGame) && requested_shader(t).is_some() {
                let tip = "请先启动我的世界 Java 版，或在游戏启动台手选实例目录。";
                self.shader_receipt(t, tip, &fence).await;
                self.queue_desktop_notice(tip.into(), None);
                self.reset_to_listening().await;
                return true;
            }
            return false;
        }
        let clarify = matches!(
            t,
            "你能帮我装一个" | "帮我装一个" | "帮我中光阴" | "帮我装光阴" | "你装个轻量化的呗"
        );
        let discussion = t.contains("光影")
            && [
                "能加",
                "能装",
                "支持",
                "前置",
                "装不了",
                "不可用",
                "装不上",
                "没法装",
                "能用吗",
            ]
            .iter()
            .any(|w| t.contains(w))
            && !["别", "不要", "取消", "不用"].iter().any(|w| t.contains(w));
        if q.is_none() && !clarify && !discussion {
            return false;
        }
        if !self.fc_fence_valid(&fence).await {
            return false;
        }
        if let Some(query) = q {
            match self.propose_shader(query, &fence).await {
                fc::FcDispatch::Handled(receipt) | fc::FcDispatch::Blocked(receipt) => {
                    self.shader_receipt(t, &receipt, &fence).await;
                }
                _ => {}
            }
        } else {
            let pack = self.refresh_pack().await;
            let tip = match pack.as_ref() {
                Err(e) => *e,
                Ok(pack) if pack.info.directory.is_empty() => &pack.info.notice,
                Ok(pack) => match shader::loaders(&pack.info) {
                    Err(reason) => reason,
                    Ok(_) if clarify => {
                        "是要找光影包吗？说「帮我装个光影」或指定名称，确认前不会下载。"
                    }
                    Ok(_) => {
                        "检测到光影引擎。可以说「帮我装个轻量光影」，我会先查兼容版本，再等你确认。"
                    }
                },
            };
            if !self.fc_fence_valid(&fence).await {
                return true;
            }
            if let Ok(pack) = &pack {
                *self.shader_topic.lock().unwrap() = Some(ShaderTopic {
                    at: Instant::now(),
                    scope: fence.approval_identity(0),
                    directory: pack.info.directory.clone(),
                    pending: None,
                    failed: None,
                });
            }
            self.shader_receipt(t, tip, &fence).await;
            self.queue_desktop_notice(tip.into(), None);
        }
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
        let active = matches!(&state.game_status,GameAttachStatus::Attached{game_id,..} if game_id=="minecraft_java");
        if matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
            || self.synthetic && dir.is_none()
        {
            return Err("整合包读取已暂停。");
        }
        drop(state);
        let pid = if active && dir.is_none() {
            Some((*self.attached_pid.read().await).ok_or("正在核对 MC 窗口，请稍后重试。")?)
        } else {
            None
        };
        let path = dir.clone();
        let pack = Arc::new(
            tokio::task::spawn_blocking(move || modpack::scan(path.as_deref(), pid))
                .await
                .map_err(|_| "整合包读取失败。")?,
        );
        if pid.is_some() && pid != *self.attached_pid.read().await {
            return Err("MC 窗口已切换，请重新询问。");
        }
        let mut state = self.state.write().await;
        if epoch != self.mcp_interrupt_epoch.load(Ordering::SeqCst)
            || dir != state.advanced_settings.minecraft_instance_dir
            || matches!(state.game_status, GameAttachStatus::PausedForPvp { .. })
        {
            return Err("实例或会话已变化。");
        }
        if state
            .minecraft_pack
            .as_ref()
            .is_some_and(|old| old.directory != pack.info.directory)
        {
            self.clear_shader_topic();
            self.mcp_interrupt_epoch.fetch_add(1, Ordering::SeqCst);
        }
        state.minecraft_pack = Some(pack.info.clone());
        state.minecraft_cache = Some(pack.clone());
        let _ = self
            .events_tx
            .send(CoreEvent::MinecraftPackChanged(pack.info.clone()));
        Ok(pack)
    }
    pub(super) async fn inspect_pack(&self, query: &str) -> String {
        let snapshot = self.state.read().await;
        if matches!(snapshot.game_status, GameAttachStatus::PausedForPvp { .. }) {
            return "整合包读取已暂停。".into();
        }
        let cached = snapshot.minecraft_cache.clone();
        drop(snapshot);
        let pack = match cached {
            Some(p) => Ok(p),
            None => tokio::time::timeout(Duration::from_secs(3), self.refresh_pack())
                .await
                .unwrap_or(Err("实例仍在扫描，请稍后重试。")),
        };
        match pack {
            Ok(p) => p.query_modpack_guide(query),
            Err(e) => e.into(),
        }
    }
    pub(super) async fn propose_shader(&self, q: &str, fence: &fc::FcFence) -> fc::FcDispatch {
        let identity = fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst));
        let result = async {
            let before = {
                let state = self.state.read().await;
                if !fence.same_minecraft(&state) || !mc_context(&state) {
                    return Err("实例已变化，请重新申请。");
                }
                state.minecraft_pack.clone()
            };
            let p = self.refresh_pack().await?;
            if before
                .as_ref()
                .is_some_and(|i| i.directory != p.info.directory)
            {
                return Err("实例已变化，请核对后重新申请。");
            }
            if p.info.directory.is_empty() {
                return Err("未能唯一识别 MC 实例，请在游戏启动台手选具体版本目录。");
            }
            if identity != fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst))
            {
                return Err("请求已失效。");
            }
            if let Err(err) = shader::loaders(&p.info) {
                if let Some(hint) = shader::missing_engine_hint(&p.info) {
                    self.push_system_activity(SystemActivityKind::Extension, hint.clone(), None, None)
                        .await;
                    self.queue_desktop_notice(hint, None);
                    return Err("未检测到光影引擎。需要我先帮你装好对应的 Oculus/Iris 吗？直接说「帮我装 Oculus」或「帮我装 Iris」即可（装完重启游戏再装光影）。");
                }
                return Err(err);
            }
            let proposal = if self.synthetic {
                #[cfg(test)]
                {
                    if p.info.version != "1.21.1" || !p.info.engine.contains("iris") {
                        return Err("模拟环境禁止联网。");
                    }
                    shader::tests::fake(&p.info)
                }
                #[cfg(not(test))]
                return Err("模拟环境禁止联网。");
            } else {
                tokio::time::timeout(Duration::from_secs(15), shader::search(&p.info, q))
                    .await
                    .map_err(|_| "Modrinth 检索超时。")??
            };
            proposal.check(&p.info)?;
            let mut gate = self.agent_gate.lock().await;
            if !self.fc_fence_valid(fence).await
                || identity
                    != fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst))
            {
                return Err("请求已失效。");
            }
            let candidate = proposal.name.clone();
            gate.register_shader(proposal, identity, now_epoch_ms())
                .map(|id| (id, candidate))
                .map_err(|_| "已有操作等待确认。")
        }
        .await;
        if !self.fc_fence_valid(fence).await {
            return fc::FcDispatch::Cancelled;
        }
        {
            let current = self.state.read().await;
            if fence.same_minecraft(&current) && mc_context(&current) {
                *self.shader_topic.lock().unwrap() = Some(ShaderTopic {
                    at: Instant::now(),
                    scope: fence.approval_identity(0),
                    directory: current
                        .minecraft_pack
                        .as_ref()
                        .map(|i| i.directory.clone())
                        .unwrap_or_default(),
                    pending: result
                        .as_ref()
                        .ok()
                        .map(|(id, _)| (id.clone(), q.to_owned())),
                    failed: result.as_ref().err().map(|e| (q.to_owned(), *e)),
                });
            }
        }
        match result {
            Ok((id, candidate)) => {
                self.publish_agent_state().await;
                self.start_agent_ticks();
                self.queue_desktop_notice(
                    format!("候选光影包「{candidate}」，请核对实例、前置和文件名，120 秒内说确认执行或取消。确认前不会下载。"),
                    Some(id),
                );
                fc::FcDispatch::Handled("光影包等待本机确认，尚未下载。".into())
            }
            Err("已有操作等待确认。") => {
                let msg = self.pending_approval_blocked_msg().await;
                self.push_system_activity(SystemActivityKind::Extension, msg.clone(), None, None)
                    .await;
                self.queue_desktop_notice(msg.clone(), None);
                fc::FcDispatch::Blocked(msg)
            }
            Err(e) => {
                self.push_system_activity(SystemActivityKind::Extension, e.into(), None, None)
                    .await;
                self.queue_desktop_notice(e.into(), None);
                fc::FcDispatch::Blocked(e.into())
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
            if let Some(topic) = self.shader_topic.lock().unwrap().as_mut()
                && topic
                    .pending
                    .as_ref()
                    .is_some_and(|(pending, _)| pending == id)
            {
                topic.pending = None;
            }
            self.queue_desktop_notice("已取消光影安装。".into(), None);
            return Ok(());
        };
        if self.synthetic || !self.fc_fence_valid(&fence).await {
            return Err("shader_expired");
        }
        let rt = self.clone();
        let approval = id.to_owned();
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
            if rt.mcp_interrupt_epoch.load(Ordering::SeqCst) != epoch {
                return;
            }
            // A late download result must never replace the player's next request.
            if let Some(topic) = rt.shader_topic.lock().unwrap().as_mut()
                && topic
                    .pending
                    .as_ref()
                    .is_some_and(|(id, _)| id == &approval)
                && let Some((_, query)) = topic.pending.take()
                && let Err(reason) = result
            {
                topic.at = Instant::now();
                topic.failed = Some((query, reason));
            }
            let msg = result.err().unwrap_or("光影包已保存，请在游戏内手动启用。");
            rt.push_system_activity(SystemActivityKind::Extension, msg.into(), None, None)
                .await;
            if rt.mcp_interrupt_epoch.load(Ordering::SeqCst) == epoch {
                rt.queue_desktop_notice(msg.into(), None);
            }
        });
        Ok(())
    }

    pub(super) async fn toggle_minecraft_mod_direct(
        &self,
        file_name: &str,
        enable: bool,
    ) -> Result<(), &'static str> {
        let dir = {
            let state = self.state.read().await;
            if matches!(state.game_status, GameAttachStatus::PausedForPvp { .. }) {
                return Err("pvp_paused");
            }
            state
                .minecraft_pack
                .as_ref()
                .map(|p| p.directory.clone())
                .filter(|d| !d.is_empty())
                .or_else(|| state.advanced_settings.minecraft_instance_dir.clone())
                .ok_or("未绑定有效的 MC 实例目录。")?
        };
        let fname = file_name.to_owned();
        let renamed = tokio::task::spawn_blocking(move || modpack::toggle_mod(&dir, &fname, enable))
            .await
            .map_err(|_| "切换 Mod 状态失败。")??;
        let _ = self.refresh_pack().await;
        let action = if enable { "已恢复启用" } else { "已停用" };
        self.push_system_activity(
            SystemActivityKind::Extension,
            format!("{action} Mod：{renamed}（重启游戏生效）"),
            None,
            None,
        )
        .await;
        Ok(())
    }

    pub(super) async fn propose_mod_install(&self, q: &str, fence: &fc::FcFence) -> fc::FcDispatch {
        let identity = fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst));
        let result = async {
            let before = {
                let s = self.state.read().await;
                if !self.fc_state_valid(&s, fence) {
                    return Err("请求已取消。");
                }
                if !mc_context(&s) {
                    return Err("仅在 Minecraft Java 实例上下文中可安装 Mod。");
                }
                s.minecraft_pack.as_ref().map(|i| i.directory.clone())
            };
            let pack = self.refresh_pack().await?;
            if before
                .as_deref()
                .filter(|d| !d.is_empty())
                .is_some_and(|d| d != pack.info.directory)
            {
                return Err("实例已变化，请核对后重新申请。");
            }
            if pack.info.directory.is_empty() {
                return Err("未能唯一识别 MC 实例，请在游戏启动台手选具体版本目录。");
            }
            if identity != fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst)) {
                return Err("请求已失效。");
            }
            mods::modrinth_loader(&pack.info)?;
            let proposal = if self.synthetic {
                #[cfg(test)]
                {
                    if pack.info.version != "1.20.1" && pack.info.version != "1.21.1" {
                        return Err("模拟环境禁止联网。");
                    }
                    mods::tests::fake_proposal(&pack.info)
                }
                #[cfg(not(test))]
                return Err("模拟环境禁止联网。");
            } else {
                tokio::time::timeout(Duration::from_secs(20), mods::search(&pack.info, q))
                    .await
                    .map_err(|_| "Modrinth 检索超时。")??
            };
            proposal.check(&pack.info)?;
            let mut gate = self.agent_gate.lock().await;
            if !self.fc_fence_valid(fence).await
                || identity != fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst))
            {
                return Err("请求已失效。");
            }
            let summary = format!(
                "候选 Mod「{}」（共 {} 个文件），请核对实例、依赖和文件名，120 秒内说确认执行或取消。确认前不会下载。",
                proposal.primary_name,
                proposal.files.len()
            );
            gate.register_mcmod(mods::McModAction::Install(proposal), identity, now_epoch_ms())
                .map(|id| (id, summary))
                .map_err(|_| "已有操作等待确认。")
        }
        .await;
        if !self.fc_fence_valid(fence).await {
            return fc::FcDispatch::Cancelled;
        }
        match result {
            Ok((id, summary)) => {
                self.publish_agent_state().await;
                self.start_agent_ticks();
                self.queue_desktop_notice(summary, Some(id));
                fc::FcDispatch::Handled("候选 Mod 等待本机确认，尚未下载。".into())
            }
            Err("已有操作等待确认。") => {
                let msg = self.pending_approval_blocked_msg().await;
                self.push_system_activity(SystemActivityKind::Extension, msg.clone(), None, None)
                    .await;
                self.queue_desktop_notice(msg.clone(), None);
                fc::FcDispatch::Blocked(msg)
            }
            Err(e) => {
                self.push_system_activity(SystemActivityKind::Extension, e.into(), None, None)
                    .await;
                self.queue_desktop_notice(e.into(), None);
                fc::FcDispatch::Blocked(e.into())
            }
        }
    }

    pub(super) async fn propose_mod_toggle(
        &self,
        name: &str,
        enable: bool,
        fence: &fc::FcFence,
    ) -> fc::FcDispatch {
        let identity = fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst));
        let result = async {
            {
                let s = self.state.read().await;
                if !self.fc_state_valid(&s, fence) {
                    return Err("请求已取消。");
                }
                if !mc_context(&s) {
                    return Err("仅在 Minecraft Java 实例上下文中可切换 Mod。");
                }
            }
            let pack = self.refresh_pack().await?;
            let file_name = mods::resolve_installed_mod_file(&pack.info, name, enable)?;
            let proposal = mods::ModToggleProposal {
                instance: pack.info.clone(),
                file_name: file_name.clone(),
                enable,
            };
            let mut gate = self.agent_gate.lock().await;
            if !self.fc_fence_valid(fence).await
                || identity != fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst))
            {
                return Err("请求已失效。");
            }
            let verb = if enable { "恢复启用" } else { "停用" };
            let summary = format!(
                "准备{verb} mods/{file_name}（仅重命名不删除），120 秒内说确认执行或取消。"
            );
            gate.register_mcmod(mods::McModAction::Toggle(proposal), identity, now_epoch_ms())
                .map(|id| (id, summary))
                .map_err(|_| "已有操作等待确认。")
        }
        .await;
        if !self.fc_fence_valid(fence).await {
            return fc::FcDispatch::Cancelled;
        }
        match result {
            Ok((id, summary)) => {
                self.publish_agent_state().await;
                self.start_agent_ticks();
                self.queue_desktop_notice(summary, Some(id));
                fc::FcDispatch::Handled("Mod 切换操作等待本机确认。".into())
            }
            Err("已有操作等待确认。") => {
                let msg = self.pending_approval_blocked_msg().await;
                self.push_system_activity(SystemActivityKind::Extension, msg.clone(), None, None)
                    .await;
                self.queue_desktop_notice(msg.clone(), None);
                fc::FcDispatch::Blocked(msg)
            }
            Err(e) => {
                self.push_system_activity(SystemActivityKind::Extension, e.into(), None, None)
                    .await;
                self.queue_desktop_notice(e.into(), None);
                fc::FcDispatch::Blocked(e.into())
            }
        }
    }

    pub(super) async fn resolve_mcmod(&self, id: &str, accept: bool) -> Result<(), &'static str> {
        let mut gate = self.agent_gate.lock().await;
        let state = self.state.read().await;
        let fence = fc::FcFence::new(&state, self.speech_generation.load(Ordering::SeqCst));
        let epoch = self.mcp_interrupt_epoch.load(Ordering::SeqCst);
        let result = gate.take_mcmod(id, accept, &fence.approval_identity(epoch), now_epoch_ms());
        drop(state);
        drop(gate);
        self.publish_agent_state().await;
        let Some(action) = result? else {
            self.queue_desktop_notice("已取消 Mod 操作。".into(), None);
            return Ok(());
        };
        if self.synthetic || !self.fc_fence_valid(&fence).await {
            return Err("mcmod_expired");
        }
        match action {
            mods::McModAction::Toggle(proposal) => {
                let pack = self.refresh_pack().await?;
                let renamed = tokio::task::spawn_blocking(move || proposal.execute(&pack.info))
                    .await
                    .map_err(|_| "Mod 切换中断。")??;
                let _ = self.refresh_pack().await;
                let msg = format!("已完成 Mod 重命名：{renamed}（重启游戏生效）。");
                self.push_system_activity(SystemActivityKind::Extension, msg.clone(), None, None)
                    .await;
                self.queue_desktop_notice(msg, None);
                Ok(())
            }
            mods::McModAction::Install(proposal) => {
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
                        let downloaded = proposal.download().await?;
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
                            proposal.save(&current.info, &downloaded, || {
                                let state = runtime.state.blocking_read();
                                runtime.fc_state_valid(&state, &fence)
                                    && runtime.mcp_interrupt_epoch.load(Ordering::SeqCst) == epoch
                            })
                        })
                        .await
                        .map_err(|_| "Mod 安装任务中断。")?
                    }
                    .await;
                    if rt.mcp_interrupt_epoch.load(Ordering::SeqCst) != epoch {
                        return;
                    }
                    let msg = match result {
                        Ok(()) => {
                            let _ = rt.refresh_pack().await;
                            "Mod 及必需前置已保存到 mods/，请重启游戏生效。"
                        }
                        Err(e) => e,
                    };
                    rt.push_system_activity(SystemActivityKind::Extension, msg.into(), None, None)
                        .await;
                    if rt.mcp_interrupt_epoch.load(Ordering::SeqCst) == epoch {
                        rt.queue_desktop_notice(msg.into(), None);
                    }
                });
                Ok(())
            }
        }
    }
}

#[cfg(test)]
#[tokio::test]
async fn shader_failure_explain_retry_and_recheck_without_external_agent() {
    let dir = crate::tools::tests::fixture_dir();
    fs::create_dir_all(dir.join("mods")).unwrap();
    fs::write(
        dir.join("manifest.json"),
        r#"{"name":"Demo","minecraft":{"version":"1.21.1","modLoaders":[{"id":"forge-1"}]}}"#,
    )
    .unwrap();
    fs::write(dir.join("mods/embeddium-1.jar"), "").unwrap();
    let rt = JarvisRuntime::new_synthetic();
    {
        let mut s = rt.state.write().await;
        s.advanced_settings.minecraft_instance_dir = Some(dir.display().to_string());
        s.advanced_settings.external_agents.enabled = false;
    }
    rt.refresh_pack().await.unwrap();
    for q in [
        "帮我换个轻量光影。",
        "为什么不可用？",
        "你再帮我试试。",
        "还是没法。",
    ] {
        rt.execute_qa_pipeline(
            q.into(),
            false,
            None,
            Some(("synthetic-asr".into(), 0, 0)),
            Instant::now(),
        )
        .await;
        let s = rt.state.read().await;
        let reply = s.recent_qa.first().unwrap();
        assert!(
            reply.answer.contains("Oculus") && !reply.answer.contains(&dir.display().to_string()),
            "{q} {}",
            reply.answer
        );
        assert!(rt.agent_gate.lock().await.pending().is_none());
    }
    let mut changed = rt.state.read().await.clone();
    changed.minecraft_pack.as_mut().unwrap().directory = "another".into();
    assert!(rt.failed_shader(&changed).is_none());
    fs::write(dir.join("mods/iris-1.jar"), "").unwrap();
    fs::write(dir.join("mods/sodium-1.jar"), "").unwrap();
    rt.execute_qa_pipeline(
        "你再帮我试试。".into(),
        false,
        None,
        Some(("synthetic-asr".into(), 0, 0)),
        Instant::now(),
    )
    .await;
    assert!(rt.agent_gate.lock().await.pending().is_some());
    assert!(!dir.join("shaderpacks").exists());
    assert!(rt.handle_agent_utterance("取消").await);
    assert!(rt.failed_shader(&*rt.state.read().await).is_none());
}
#[cfg(test)]
#[tokio::test]
async fn mc_dispatch_replay() {
    let temp = crate::tools::tests::fixture_dir();
    let dir = temp.join("fixture");
    fs::create_dir_all(dir.join("mods")).unwrap();
    fs::create_dir_all(dir.join("config/ftbquests/quests/chapters")).unwrap();
    fs::write(
        dir.join("config/ftbquests/quests/chapters/start.snbt"),
        r#"{title:"新手引导",quests:[{id:"A",title:"采集木头"}]}"#,
    )
    .unwrap();
    fs::write(
        dir.join("manifest.json"),
        r#"{"name":"星海","minecraft":{"version":"1.21.1"}}"#,
    )
    .unwrap();
    fs::write(dir.join("mods/iris-1.jar"), "").unwrap();
    fs::write(dir.join("mods/sodium-1.jar"), "").unwrap();
    let rt = JarvisRuntime::new_synthetic();
    rt.state
        .write()
        .await
        .advanced_settings
        .minecraft_instance_dir = Some(dir.display().to_string());
    rt.refresh_pack().await.unwrap();
    for (q, want) in [
        ("你知道是哪个整合包吗？", "星海"),
        ("我现在第一章该干些什么呢？", "采集木头"),
        ("第一张不主线的新手引导吗？", "新手引导"),
    ] {
        rt.execute_qa_pipeline(
            q.into(),
            false,
            None,
            Some(("synthetic-asr".into(), 0, 0)),
            Instant::now(),
        )
        .await;
        let state = rt.state.read().await;
        let reply = state.recent_qa.first().expect("local QA");
        assert!(reply.answer.contains(want), "{q} {}", reply.answer);
        assert!(!reply.answer.contains("fixture"));
    }
    let state = rt.state.read().await.clone();
    let generation = rt.speech_generation.load(Ordering::SeqCst);
    for q in [
        "帮我装个光影",
        "给我装个光影杯",
        "你能帮我装一个",
        "帮我中光阴",
        "你装个轻量化的呗",
    ] {
        rt.execute_qa_pipeline(
            q.into(),
            false,
            None,
            Some(("synthetic-asr".into(), 0, generation)),
            Instant::now(),
        )
        .await;
        let gate = rt.agent_gate.lock().await;
        if q == "你能帮我装一个" {
            assert!(gate.pending().is_none());
            continue;
        }
        let pending = gate.pending().expect(q);
        assert!(
            pending.task_preview.contains("Demo.zip") && !pending.task_preview.contains("fixture")
        );
        assert!(!dir.join("shaderpacks").exists());
        drop(gate);
        assert!(rt.handle_agent_utterance("好的").await);
        assert!(rt.agent_gate.lock().await.pending().is_some());
        assert!(rt.handle_agent_utterance("取消").await);
    }
    let fence = fc::FcFence::new(&state, generation);
    let specs = crate::tools::fc::builtin_tool_specs(&state.advanced_settings, false);
    for (original, query) in [
        ("帮我装个光影", "BSL"),
        ("你装个轻量化的呗", "low-evil"),
        ("不要装光影", "推荐"),
        ("你能帮我装一个", "推荐"),
        ("帮我装个光影杯", "推荐"),
    ] {
        let call = crate::tools::fc::ToolCall {
            id: "test".into(),
            name: "install_minecraft_shader".into(),
            arguments: serde_json::json!({"query":query}).to_string(),
        };
        let result = rt.handle_fc_calls(&[call], &specs, original, &fence).await;
        if original == "不要装光影" {
            assert!(matches!(result, fc::FcDispatch::Blocked(_)));
        } else {
            assert!(matches!(result, fc::FcDispatch::Handled(_)));
            let pending = rt.agent_gate.lock().await.pending().unwrap();
            assert!(
                rt.resolve_tool_approval(&pending.task_id, false)
                    .await
                    .is_ok()
            );
        }
    }
    let mut other = state.clone();
    other.advanced_settings.minecraft_instance_dir = Some("different".into());
    assert!(!fence.same_minecraft(&other));
    other = state.clone();
    other.conversation_revision += 1;
    assert!(rt.shader_intent("你装个轻量化的呗", &other).is_none());
    other = state.clone();
    other.minecraft_pack.as_mut().unwrap().directory = "changed".into();
    assert!(rt.shader_intent("帮我中光阴", &other).is_none());
    rt.shader_topic.lock().unwrap().as_mut().unwrap().at -= Duration::from_secs(100);
    assert!(rt.shader_intent("帮我中光阴", &state).is_none());
    assert!(!dir.join("shaderpacks").exists());
    fs::remove_dir_all(temp).unwrap();
}

#[cfg(test)]
#[tokio::test]
async fn toggle_minecraft_mod_direct_renames_and_blocks_pvp() {
    let dir_path = std::env::temp_dir().join(format!("gamemate-toggle-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir_path);
    let mods_dir = dir_path.join("mods");
    fs::create_dir_all(&mods_dir).unwrap();
    fs::write(mods_dir.join("jei-1.20.1.jar"), b"PK\x03\x04").unwrap();
    fs::write(dir_path.join("options.txt"), b"lang:zh_cn\n").unwrap();

    let rt = JarvisRuntime::new_synthetic();
    {
        let mut s = rt.state.write().await;
        s.advanced_settings.minecraft_instance_dir =
            Some(dir_path.to_string_lossy().into_owned());
        s.game_status = GameAttachStatus::Attached {
            game_id: "minecraft_java".into(),
            display_name: "Minecraft".into(),
            save_tier: "live".into(),
        };
    }

    rt.toggle_minecraft_mod_direct("jei-1.20.1.jar", false)
        .await
        .unwrap();
    assert!(mods_dir.join("jei-1.20.1.jar.disabled").is_file());
    assert!(!mods_dir.join("jei-1.20.1.jar").exists());

    // PvP blocks toggle
    rt.state.write().await.game_status = GameAttachStatus::PausedForPvp {
        process_name: "valorant".into(),
    };
    assert_eq!(
        rt.toggle_minecraft_mod_direct("jei-1.20.1.jar.disabled", true)
            .await,
        Err("pvp_paused")
    );
    let _ = fs::remove_dir_all(&dir_path);
}
