use super::*;

pub(super) fn substantive(record: &QaEvidenceRecord) -> bool {
    !record.answer.trim().is_empty()
        && record.failure.is_none()
        && !record.refused
        && !["agent-", "media-", "song-", "system-", "mcp-"]
            .iter()
            .any(|prefix| record.id.starts_with(prefix))
        && !record
            .evidence_sources
            .iter()
            .any(|source| source.contains("本地回执") || source.contains("系统错误"))
}

impl JarvisRuntime {
    pub(super) async fn desktop_scope(&self) -> String {
        let state = self.state.read().await;
        let scope = ConversationScope::new(&state.persona_config.tone, &state.game_status);
        let topic = self.conversation.lock().await.active_topic_id();
        serde_json::to_string(&(scope, topic)).unwrap_or_default()
    }

    pub(super) async fn latest_substantive(&self) -> Option<QaEvidenceRecord> {
        let state = self.state.read().await;
        state
            .recent_qa
            .iter()
            .filter(|r| {
                substantive(r)
                    && r.persona_tone
                        .as_ref()
                        .is_none_or(|tone| *tone == state.persona_config.tone)
            })
            // recent_qa is newest first; keep that order when timestamps share a millisecond.
            .reduce(|latest, next| {
                if next.timestamp_ms > latest.timestamp_ms {
                    next
                } else {
                    latest
                }
            })
            .cloned()
    }

    pub(super) async fn save_last_answer(&self, original: &str, generation: u64) -> bool {
        self.save_last_answer_fenced(original, generation, None).await.is_some()
    }
    pub(super) async fn save_last_answer_fenced(&self, original: &str, generation: u64, fence: Option<&fc::FcFence>) -> Option<&'static str> {
        let mut owner = None;
        let reply = if let Some(record) = self.latest_substantive().await {
            let scope = self.desktop_scope().await;
            let mut gate = self.agent_gate.lock().await;
            if self.speech_generation.load(Ordering::SeqCst) != generation {
                return None;
            }
            let state = self.state.read().await;
            if fence.is_some_and(|f| !self.fc_state_valid(&state,f)) { return None; }
            let result = gate.register_desktop(&record.answer, Some(record.question.as_str()), scope, now_epoch_ms());
            drop(state);
            match result {
                Ok(id) => {
                    owner = Some(id);
                    "将保存已预览的上一轮回答为桌面 Markdown，不生成新内容。120 秒内说确认执行或取消。"
                }
                Err("agent_approval_pending") => "还有一项操作等待确认，请先确认或取消。",
                Err(_) => "这条回答为空或过长，暂不能保存为桌面 Markdown。",
            }
        } else {
            "当前话题没有可保存的实质回答，请先让我回答或指定一个可用的外部 Agent 生成内容。"
        };
        self.publish_agent_state().await;
        self.record_desktop_reply(original, reply.into()).await;
        self.queue_desktop_notice(reply.into(), owner);
        self.reset_to_listening().await;
        Some(reply)
    }

    pub(super) fn queue_desktop_notice(&self, text: String, owner: Option<String>) {
        let mut notices = self.desktop_notices.lock().unwrap();
        notices.push_back((text, owner));
        while notices.len() > 8 {
            notices.pop_front();
        }
        drop(notices);
        if !self.synthetic {
            self.start_agent_ticks();
        }
    }

    pub(super) async fn handle_desktop_utterance(&self, text: &str) -> bool {
        if !crate::tools::desktop_intent(text) {
            return false;
        }
        let action = crate::tools::intent::strip_leading(text, crate::tools::intent::COURTESY);
        if ![
            "写",
            "存",
            "保存",
            "放",
            "导出",
            "整理",
            "生成",
            "把",
            "在桌面",
            "桌面",
        ]
        .iter()
        .any(|verb| action.starts_with(verb))
        {
            return false;
        }
        // Writing a new document requires an available configured executor; plain saving never does.
        let new_document = ["写一份", "写个", "写一篇", "生成", "整理", "改写", "总结"]
            .iter()
            .any(|word| action.contains(word));
        if new_document {
            return self
                .create_desktop_document(text, self.speech_generation.load(Ordering::SeqCst))
                .await;
        }
        self.save_last_answer(text, self.speech_generation.load(Ordering::SeqCst))
            .await
    }
    pub(super) async fn create_desktop_document(&self, text: &str, generation: u64) -> bool {
        let cfg = self
            .state
            .read()
            .await
            .advanced_settings
            .external_agents
            .clone();
        if cfg.enabled
            && !self.synthetic
            && self
                .agent_registry
                .read()
                .await
                .statuses()
                .iter()
                .all(|a| !a.available)
        {
            if let Ok(registry) =
                tokio::task::spawn_blocking(crate::tools::ToolRegistry::detect).await
            {
                *self.agent_registry.write().await = registry;
            }
        }
        let available = cfg.enabled
            && self
                .agent_registry
                .read()
                .await
                .statuses()
                .iter()
                .any(|agent| agent.agent == cfg.preferred_agent && agent.available);
        if available {
            let records = self.state.read().await.recent_qa.clone();
            let task = super::tools::task_with_context(text, &records);
            let request = crate::tools::AgentRequest {
                agent: cfg.preferred_agent,
                task,
                export_to_desktop: true,
                model: None,
                target: None,
            };
            let reply = match self
                .dispatch_agent_proposal(request, text, Some(generation))
                .await
            {
                Ok(_) => "将交给首选 Agent 生成桌面 Markdown，请先确认审批。".into(),
                Err("agent_cancelled") => return false,
                Err(code) => format!("暂未创建文档：{code}。"),
            };
            self.record_desktop_reply(text, reply).await;
            return true;
        }
        if self.latest_substantive().await.is_none() {
            let reply = "没有可用的首选 Agent，也没有当前话题中可保存的回答。请先启用可用 Agent 或让我回答。";
            self.record_desktop_reply(text, reply.into()).await;
            self.queue_desktop_notice(reply.into(), None);
            return true;
        }
        self.save_last_answer(text, generation).await
    }
}
