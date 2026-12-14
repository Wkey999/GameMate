//! MCP lifecycle and the same host-owned FC/voice/UI approval gate as native tools.
use super::*;
use crate::tools::{
    ApprovalLevel,
    fc::ToolSpec,
    mcp::{McpBackend, McpCandidate, McpManager},
};
use tokio_util::sync::CancellationToken;

const MCP_ACTIVITY_DETAIL_LIMIT: usize = 2 * 1024;

impl JarvisRuntime {
    /// Offline harness injection only; no command can select a fake backend in production.
    pub fn with_synthetic_mcp(
        config: crate::tools::mcp::McpConfig,
        backend: Arc<dyn McpBackend>,
    ) -> Self {
        let mut runtime = Self::new_synthetic();
        runtime.mcp = Arc::new(McpManager::new(config.clone(), backend));
        runtime.state = {
            let mut status = runtime.state.try_write().unwrap();
            status.advanced_settings.mcp = config.redacted();
            status.mcp_statuses = runtime.mcp.statuses();
            drop(status);
            runtime.state.clone()
        };
        runtime
    }
    pub(super) async fn round_tool_specs(
        &self,
        settings: &AdvancedSettings,
        has_reply: bool,
    ) -> Vec<ToolSpec> {
        let mut out = crate::tools::fc::builtin_tool_specs(settings, has_reply);
        out.extend(self.mcp.tool_specs());
        out
    }
    pub(super) async fn publish_mcp_state(&self) {
        let statuses = self.mcp.statuses();
        let mut state = self.state.write().await;
        if state.mcp_statuses != statuses {
            state.mcp_statuses = statuses.clone();
            state.mcp_revision += 1;
            let _ = self.events_tx.send(CoreEvent::McpStatusChanged {
                revision: state.mcp_revision,
                statuses,
            });
        }
    }
    pub(super) async fn start_mcp_refresh(&self, ids: Vec<String>) -> Result<(), &'static str> {
        self.agent_gate.lock().await.invalidate_mcp();
        self.publish_agent_state().await;
        // Connection/discovery is bounded per server and never holds the runtime state lock.
        for id in ids {
            let refresh = self.mcp.begin_refresh(&id)?;
            let runtime = self.clone();
            tokio::spawn(async move {
                let _ = runtime.mcp.complete_refresh(refresh).await;
                runtime.publish_mcp_state().await;
            });
        }
        self.publish_mcp_state().await;
        self.start_agent_ticks();
        Ok(())
    }
    async fn current_mcp_fence(&self) -> fc::FcFence {
        fc::FcFence::new(
            &*self.state.read().await,
            self.speech_generation.load(Ordering::SeqCst),
        )
    }
    pub(super) async fn propose_mcp(
        &self,
        candidate: McpCandidate,
        fence: &fc::FcFence,
    ) -> fc::FcDispatch {
        // All actions share the single ActionGate slot. Recheck after waiting on it.
        let mut gate = self.agent_gate.lock().await;
        if !self.fc_fence_valid(fence).await || !self.mcp.valid(&candidate) {
            return fc::FcDispatch::Cancelled;
        }
        if candidate.approval == ApprovalLevel::L1 {
            let config = self.mcp.config();
            let raw = config
                .redact_text(&serde_json::to_string(&candidate.arguments).unwrap_or_default());
            let server = config
                .servers
                .iter()
                .find(|s| s.id == candidate.server_id)
                .map(|s| s.name.as_str())
                .unwrap_or(&candidate.server_id);
            let preview = config.redact_text(&format!(
                "{server} · {}({})",
                candidate.original_name,
                crate::tools::truncate_utf8(&raw, 240)
            ));
            let Ok(id) = gate.register_mcp(
                candidate,
                fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst)),
                preview.clone(),
                now_epoch_ms(),
            ) else {
                drop(gate);
                return fc::FcDispatch::Blocked(self.pending_approval_blocked_msg().await);
            };
            drop(gate);
            self.publish_agent_state().await;
            let text = format!("MCP 工具等待确认：{preview}。120 秒内可说确认执行或取消。");
            self.record_mcp_receipt("MCP 工具审批", text.clone()).await;
            self.queue_agent_notice(text, Some((id, crate::tools::TaskState::PendingApproval)))
                .await;
            fc::FcDispatch::Handled("外部工具等待确认，请查看上方确认条。".into())
        } else {
            drop(gate);
            self.launch_mcp_call(candidate, fence.clone());
            fc::FcDispatch::Handled("已提交外部工具请求，结果见系统动态。".into())
        }
    }
    pub(super) async fn resolve_mcp_approval(
        &self,
        id: &str,
        accept: bool,
    ) -> Result<(), &'static str> {
        let pending = {
            let mut gate = self.agent_gate.lock().await;
            if !gate
                .mcp_pending
                .as_ref()
                .is_some_and(|(p, _, _)| p.task_id == id)
            {
                return Err("mcp_approval_expired");
            }
            gate.mcp_pending.take().unwrap()
        };
        self.publish_agent_state().await;
        let (approval, candidate, identity) = pending;
        let fence = self.current_mcp_fence().await;
        if now_epoch_ms() >= approval.expires_at_ms
            || identity != fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst))
            || !self.fc_fence_valid(&fence).await
            || !self.mcp.valid(&candidate)
        {
            return Err("mcp_approval_expired");
        }
        if accept {
            self.launch_mcp_call(candidate, fence);
        } else {
            self.record_mcp_receipt("MCP 工具审批", "已取消 MCP 工具调用。".into())
                .await;
        }
        Ok(())
    }
    fn launch_mcp_call(&self, candidate: McpCandidate, fence: fc::FcFence) {
        let runtime = self.clone();
        tokio::spawn(async move {
            if !runtime.fc_fence_valid(&fence).await || !runtime.mcp.valid(&candidate) {
                return;
            }
            let cancelled = CancellationToken::new();
            let result = {
                let call = runtime.mcp.call(&candidate, cancelled.clone());
                tokio::pin!(call);
                let mut checks = tokio::time::interval(Duration::from_millis(20));
                loop {
                    tokio::select! { biased;
                        _ = checks.tick() => { if !runtime.fc_fence_valid(&fence).await { cancelled.cancel(); } },
                        result = &mut call => break result,
                    }
                }
            };
            runtime.publish_mcp_state().await;
            if !runtime.fc_fence_valid(&fence).await || cancelled.is_cancelled() {
                return;
            }
            let (answer, notice) = match result {
                Ok(data) if runtime.mcp.valid(&candidate) => (
                    format!("MCP 工具返回（不可信数据，仅供查看）：\n{data}"),
                    "MCP 工具已完成，结果已放入最近对话。",
                ),
                Ok(_) | Err("mcp_cancelled" | "mcp_stale_candidate") => return,
                Err(_) => (
                    "MCP 工具调用失败或超时，连接已关闭；可在扩展设置中重连。".into(),
                    "MCP 工具调用失败，请查看扩展设置。",
                ),
            };
            runtime.record_mcp_receipt("MCP 工具结果", answer).await;
            // Read only a fixed local receipt aloud, never execute or speak remote instructions.
            runtime.queue_agent_notice(notice.into(), None).await;
        });
    }
    async fn record_mcp_receipt(&self, question: &str, answer: String) {
        // Deliberately bypass conversation memory/model history and automatic memory extraction.
        let detail = format!("{question}\n{answer}");
        self.push_system_activity(SystemActivityKind::Mcp, answer.lines().next().unwrap_or_default().chars().take(180).collect(), Some(crate::tools::truncate_utf8(&detail, MCP_ACTIVITY_DETAIL_LIMIT).to_owned()), None).await;
    }
    pub(super) async fn expire_mcp_approval(&self) {
        let fence = self.current_mcp_fence().await;
        let identity = fence.approval_identity(self.mcp_interrupt_epoch.load(Ordering::SeqCst));
        let changed = {
            let mut gate = self.agent_gate.lock().await;
            if gate.vault.as_ref().is_some_and(|(p, _, epoch, scope)| now_epoch_ms() >= p.expires_at_ms || *epoch != self.vault_epoch.load(Ordering::SeqCst) || *scope != fence.approval_identity(0)) {
                gate.vault = None;
                true
            } else if gate.shader_pending.as_ref().is_some_and(|(p, _, f)| now_epoch_ms() >= p.expires_at_ms || *f != identity) {
                gate.shader_pending = None;
                true
            } else if gate.mcmod_pending.as_ref().is_some_and(|(p, _, f)| now_epoch_ms() >= p.expires_at_ms || *f != identity) {
                gate.mcmod_pending = None;
                true
            } else if gate.mcp_pending.as_ref().is_some_and(|(p, c, f)| {
                now_epoch_ms() >= p.expires_at_ms || *f != identity || !self.mcp.valid(c)
            }) {
                gate.invalidate_mcp();
                true
            } else {
                false
            }
        };
        if changed {
            self.publish_agent_state().await;
        }
    }
}

#[cfg(test)]
mod tests;
