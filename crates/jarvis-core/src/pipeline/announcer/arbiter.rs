//! 播报仲裁：有界队列、审批优先、同源合并（带批内事件硬上限）、全局冷却、过期清理、
//! 空闲推迟与按 `(source, session_id, approval_id)` 跟踪的多审批单次补播。
//!
//! 这里只做纯逻辑（所有时间由调用方传入），方便单元测试覆盖边界。
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// 统一播报事件分类。序列化为 snake_case。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnouncerCategory {
    Approval,
    Failure,
    TaskDone,
    ImNotice,
    SystemNotice,
}

impl AnnouncerCategory {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::Failure => "failure",
            Self::TaskDone => "task_done",
            Self::ImNotice => "im_notice",
            Self::SystemNotice => "system_notice",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Some(match raw.trim() {
            "approval" | "Approval" => Self::Approval,
            "failure" | "Failure" => Self::Failure,
            "task_done" | "TaskDone" => Self::TaskDone,
            "im_notice" | "ImNotice" => Self::ImNotice,
            "system_notice" | "SystemNotice" => Self::SystemNotice,
            _ => return None,
        })
    }

    /// 数值越小优先级越高：审批 > 失败 > 任务完成 > IM > 系统提示。
    pub fn priority(self) -> u8 {
        match self {
            Self::Approval => 0,
            Self::Failure => 1,
            Self::TaskDone => 2,
            Self::ImNotice => 3,
            Self::SystemNotice => 4,
        }
    }
}

/// 统一事件 v1。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnouncerEvent {
    /// hook | webhook | win_notify | test
    pub source_kind: String,
    /// cli_id / app_id / webhook source
    pub source_id: String,
    pub event_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(default)]
    pub approval_id: Option<String>,
    pub category: AnnouncerCategory,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    #[serde(default)]
    pub project_hint: Option<String>,
    #[serde(default)]
    pub sanitized_snippet: Option<String>,
    #[serde(default)]
    pub simulated: bool,
}

#[derive(Debug, Clone)]
pub struct ArbiterLimits {
    pub merge_window_ms: i64,
    pub cooldown_ms: i64,
    pub ttl_ms: i64,
    pub approval_reminder_ms: i64,
    pub approval_reminder_enabled: bool,
    pub idle_defer_enabled: bool,
    pub idle_pause_ms: i64,
    pub max_queue: usize,
    /// 单个合并批保留明细事件的硬上限，防止突发事件洪水撑爆内存。
    pub max_merged_events: usize,
}

impl Default for ArbiterLimits {
    fn default() -> Self {
        Self::from_config(&AnnouncerConfig::default())
    }
}

impl ArbiterLimits {
    pub fn from_config(cfg: &AnnouncerConfig) -> Self {
        Self {
            merge_window_ms: i64::from(cfg.merge_window_secs) * 1000,
            cooldown_ms: i64::from(cfg.cooldown_secs) * 1000,
            ttl_ms: i64::from(cfg.event_ttl_secs) * 1000,
            approval_reminder_ms: i64::from(cfg.approval_reminder_secs) * 1000,
            approval_reminder_enabled: cfg.approval_reminder_enabled,
            idle_defer_enabled: cfg.idle_defer_enabled,
            idle_pause_ms: i64::from(cfg.idle_pause_secs) * 1000,
            max_queue: 32,
            max_merged_events: 16,
        }
    }
}

/// 已合并、可播报的一批事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventBatch {
    pub events: Vec<AnnouncerEvent>,
    pub category: AnnouncerCategory,
    pub source_kind: String,
    pub source_id: String,
    pub count: u32,
    pub first_at_ms: i64,
    pub ready_at_ms: i64,
    pub approval_id: Option<String>,
    /// 审批 60s 补播（仅 1 次）。
    pub reminder: bool,
    pub simulated: bool,
}

impl EventBatch {
    pub fn first(&self) -> &AnnouncerEvent {
        &self.events[0]
    }

    /// 合并后保留一条摘要：优先第一条非空摘要。
    pub fn snippet(&self) -> Option<&str> {
        self.events
            .iter()
            .find_map(|e| e.sanitized_snippet.as_deref())
    }

    pub fn project_hint(&self) -> Option<&str> {
        self.events.iter().find_map(|e| e.project_hint.as_deref())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestResult {
    Queued { merged: bool },
    Dropped(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ApprovalKey {
    source_kind: String,
    source_id: String,
    session_id: Option<String>,
    approval_id: Option<String>,
}

impl ApprovalKey {
    fn from_event(event: &AnnouncerEvent) -> Option<Self> {
        // 缺少 session_id 与 approval_id，或来源未注册可靠审批解决/撤销事件时，严禁盲目开启 60s 补催。
        if event.session_id.is_none() && event.approval_id.is_none() {
            return None;
        }
        let reliable_cancel = event.source_kind == "hook"
            && hook_install::cli_supports_approval_cancel(&event.source_id);
        if !reliable_cancel {
            return None;
        }
        Some(Self {
            source_kind: event.source_kind.clone(),
            source_id: event.source_id.clone(),
            session_id: event.session_id.clone(),
            approval_id: event.approval_id.clone(),
        })
    }

    /// 严格联合匹配 `(source_kind, source_id, session_id, approval_id)`：
    /// 1) 原审批带有 `session_id` 时，取消事件必须携带一致的 `session_id`，缺 `session_id` 绝不跨会话误清；
    /// 2) 即使 `approval_id` 相同，同源不同会话也绝不互串撤销；
    /// 3) 当 `session_id` 与 `approval_id` 均缺失时，仅全局结束事件允许撤销同源无 `session_id` 的旧审批，
    ///    非全局事件（如 `PostToolUse` / `UserPromptSubmit`）严禁扩大撤销范围。
    fn matches_cancel_fields(
        entry_source_kind: &str,
        entry_source_id: &str,
        entry_session_id: Option<&str>,
        entry_approval_id: Option<&str>,
        source_kind: Option<&str>,
        source_id: Option<&str>,
        session_id: Option<&str>,
        approval_id: Option<&str>,
        allow_unscoped_global: bool,
    ) -> bool {
        if let Some(sk) = source_kind
            && entry_source_kind != sk
        {
            return false;
        }
        if let Some(si) = source_id
            && entry_source_id != si
        {
            return false;
        }
        if let Some(my_sid) = entry_session_id {
            let Some(req_sid) = session_id else {
                return false;
            };
            if my_sid != req_sid {
                return false;
            }
            if let Some(req_aid) = approval_id {
                return entry_approval_id == Some(req_aid);
            }
            return true;
        }
        if session_id.is_some() {
            return false;
        }
        if let Some(req_aid) = approval_id {
            return entry_approval_id == Some(req_aid);
        }
        allow_unscoped_global && (source_kind.is_some() || source_id.is_some())
    }

    fn matches_cancel(
        &self,
        source_kind: Option<&str>,
        source_id: Option<&str>,
        session_id: Option<&str>,
        approval_id: Option<&str>,
        allow_unscoped_global: bool,
    ) -> bool {
        Self::matches_cancel_fields(
            &self.source_kind,
            &self.source_id,
            self.session_id.as_deref(),
            self.approval_id.as_deref(),
            source_kind,
            source_id,
            session_id,
            approval_id,
            allow_unscoped_global,
        )
    }
}

#[derive(Debug, Clone)]
struct PendingApproval {
    key: ApprovalKey,
    event: AnnouncerEvent,
    due_ms: i64,
    reminded: bool,
    cancelled: bool,
}

#[derive(Debug)]
pub struct Arbiter {
    limits: ArbiterLimits,
    queue: VecDeque<EventBatch>,
    last_spoken_at_ms: Option<i64>,
    pending_approvals: Vec<PendingApproval>,
    pub(crate) dropped_expired: u32,
    pub(crate) dropped_full: u32,
}

impl Default for Arbiter {
    fn default() -> Self {
        Self::new(ArbiterLimits::default())
    }
}

impl Arbiter {
    pub fn new(limits: ArbiterLimits) -> Self {
        Self {
            limits,
            queue: VecDeque::new(),
            last_spoken_at_ms: None,
            pending_approvals: Vec::new(),
            dropped_expired: 0,
            dropped_full: 0,
        }
    }

    pub fn set_limits(&mut self, limits: ArbiterLimits) {
        self.limits = limits;
    }

    pub fn limits(&self) -> &ArbiterLimits {
        &self.limits
    }

    /// 队列中的事件总数（合并批按保留明细条数计）。
    pub fn queue_len(&self) -> usize {
        self.queue.iter().map(|b| b.events.len()).sum()
    }

    pub fn pending_approval_active(&self) -> bool {
        self.pending_approvals
            .iter()
            .any(|p| !p.cancelled && !p.reminded)
    }

    /// 撤销匹配的待补播审批，并同步清理队列中尚未播出的同批原审批；
    /// `allow_unscoped_global == false` 时，缺 `session_id`（或 `session_id` 与 `approval_id` 均缺）
    /// 绝不扩大范围撤销其他会话或同来源全部审批。
    pub fn cancel_approval_matching_scoped(
        &mut self,
        source_kind: Option<&str>,
        source_id: Option<&str>,
        session_id: Option<&str>,
        approval_id: Option<&str>,
        allow_unscoped_global: bool,
    ) {
        for p in &mut self.pending_approvals {
            if !p.cancelled
                && p.key.matches_cancel(
                    source_kind,
                    source_id,
                    session_id,
                    approval_id,
                    allow_unscoped_global,
                )
            {
                p.cancelled = true;
            }
        }
        self.pending_approvals.retain(|p| !p.cancelled);
        self.queue.retain(|b| {
            if b.category != AnnouncerCategory::Approval {
                return true;
            }
            let matched = b.events.iter().any(|e| {
                ApprovalKey::matches_cancel_fields(
                    &e.source_kind,
                    &e.source_id,
                    e.session_id.as_deref(),
                    e.approval_id.as_deref(),
                    source_kind,
                    source_id,
                    session_id,
                    approval_id,
                    allow_unscoped_global,
                )
            });
            !matched
        });
    }

    pub fn cancel_approval_matching(
        &mut self,
        source_kind: Option<&str>,
        source_id: Option<&str>,
        session_id: Option<&str>,
        approval_id: Option<&str>,
    ) {
        self.cancel_approval_matching_scoped(source_kind, source_id, session_id, approval_id, false);
    }

    pub fn cancel_approval(&mut self, session_id: Option<&str>) {
        self.cancel_approval_matching_scoped(None, None, session_id, None, false);
    }

    /// 收到后续工具执行 / 失败 / 取消 / 结束事件时撤销对应会话或审批。
    fn maybe_cancel_approval(&mut self, event: &AnnouncerEvent) {
        let allow_unscoped_global = matches!(
            event.category,
            AnnouncerCategory::TaskDone | AnnouncerCategory::Failure
        );
        self.cancel_approval_matching_scoped(
            Some(&event.source_kind),
            Some(&event.source_id),
            event.session_id.as_deref(),
            event.approval_id.as_deref(),
            allow_unscoped_global,
        );
    }

    pub fn ingest(&mut self, event: AnnouncerEvent, now_ms: i64) -> IngestResult {
        if event.expires_at_ms <= now_ms {
            self.dropped_expired = self.dropped_expired.saturating_add(1);
            return IngestResult::Dropped("expired");
        }
        if event.category == AnnouncerCategory::Approval {
            if let Some(key) = ApprovalKey::from_event(&event) {
                self.pending_approvals.retain(|p| p.key != key);
                if self.pending_approvals.len() >= self.limits.max_queue {
                    self.pending_approvals.remove(0);
                }
                self.pending_approvals.push(PendingApproval {
                    key,
                    due_ms: now_ms.saturating_add(self.limits.approval_reminder_ms),
                    event: event.clone(),
                    reminded: false,
                    cancelled: false,
                });
            }
        } else {
            self.maybe_cancel_approval(&event);
        }

        // 同源合并：仅 IM / 系统通知在合并窗内做防刷屏合并；审批/失败/任务完成立即可播不硬等合并窗。
        let coalesceable = matches!(
            event.category,
            AnnouncerCategory::ImNotice | AnnouncerCategory::SystemNotice
        );
        if coalesceable
            && let Some(batch) = self.queue.iter_mut().find(|b| {
                !b.reminder
                    && b.category == event.category
                    && b.source_kind == event.source_kind
                    && b.source_id == event.source_id
                    && now_ms.saturating_sub(b.first_at_ms) <= self.limits.merge_window_ms
            })
        {
            if batch.events.len() < self.limits.max_merged_events.max(1) {
                batch.events.push(event);
            }
            batch.count = batch.count.saturating_add(1);
            return IngestResult::Queued { merged: true };
        }

        // 有界队列：满时优先保留高优先级事件。
        if self.queue.len() >= self.limits.max_queue {
            let worst = self
                .queue
                .iter()
                .enumerate()
                .filter(|(_, b)| !b.reminder)
                .max_by_key(|(idx, b)| (b.category.priority(), std::cmp::Reverse(*idx)))
                .map(|(idx, _)| idx);
            match worst {
                Some(idx) if self.queue[idx].category.priority() > event.category.priority() => {
                    self.queue.remove(idx);
                    self.dropped_full = self.dropped_full.saturating_add(1);
                }
                _ => {
                    self.dropped_full = self.dropped_full.saturating_add(1);
                    return IngestResult::Dropped("queue_full");
                }
            }
        }

        let ready_at_ms = if matches!(
            event.category,
            AnnouncerCategory::Approval | AnnouncerCategory::Failure | AnnouncerCategory::TaskDone
        ) {
            now_ms
        } else {
            now_ms.saturating_add(self.limits.merge_window_ms)
        };
        let batch = EventBatch {
            category: event.category,
            source_kind: event.source_kind.clone(),
            source_id: event.source_id.clone(),
            approval_id: event.approval_id.clone(),
            count: 1,
            first_at_ms: now_ms,
            ready_at_ms,
            reminder: false,
            simulated: event.simulated,
            events: vec![event],
        };
        self.queue.push_back(batch);
        IngestResult::Queued { merged: false }
    }

    /// 清理已过期事件；返回清理掉的条数。
    pub fn expire(&mut self, now_ms: i64) -> u32 {
        let mut removed = 0u32;
        let mut kept = VecDeque::with_capacity(self.queue.len());
        while let Some(mut batch) = self.queue.pop_front() {
            let before = batch.events.len();
            batch.events.retain(|e| e.expires_at_ms > now_ms);
            let gone = before - batch.events.len();
            if gone > 0 {
                removed = removed.saturating_add(gone as u32);
                batch.count = batch.count.saturating_sub(gone as u32).max(batch.events.len() as u32);
            }
            if !batch.events.is_empty() {
                kept.push_back(batch);
            }
        }
        self.queue = kept;
        self.pending_approvals
            .retain(|p| !p.cancelled && p.event.expires_at_ms > now_ms);
        self.dropped_expired = self.dropped_expired.saturating_add(removed);
        removed
    }

    pub fn clear(&mut self) {
        self.queue.clear();
        self.pending_approvals.clear();
    }

    /// 撤销某个具体来源并清掉它尚未播报的排队事件与待补播审批。
    pub fn remove_source(&mut self, source_kind: &str, source_id: &str) {
        self.queue
            .retain(|b| !(b.source_kind == source_kind && b.source_id == source_id));
        self.pending_approvals
            .retain(|p| !(p.event.source_kind == source_kind && p.event.source_id == source_id));
    }

    /// 撤销整类来源（例如停用 `win_notify` 时只清系统通知，绝不误伤 CLI / Webhook）。
    pub fn remove_source_kind(&mut self, source_kind: &str) {
        self.queue.retain(|b| b.source_kind != source_kind);
        self.pending_approvals
            .retain(|p| p.event.source_kind != source_kind);
    }

    /// 取出下一条可以播报的批次。
    ///
    /// - `user_active`：最近 `idle_pause_secs` 秒内有键鼠输入（持续活动推迟，审批除外）。
    /// - `locked`：锁屏时一律不播。
    /// - 审批 60s 补播每个 `(source, session_id, approval_id)` 只发 1 次，且必须仍未被撤销 / 过期。
    pub fn drain(&mut self, now_ms: i64, user_active: bool, locked: bool) -> Option<EventBatch> {
        self.expire(now_ms);
        if locked {
            return None;
        }
        if let Some(last) = self.last_spoken_at_ms
            && now_ms.saturating_sub(last) < self.limits.cooldown_ms
        {
            return None;
        }

        // 审批补播优先（按到期最早顺序挑选）。
        if self.limits.approval_reminder_enabled {
            let due_idx = self
                .pending_approvals
                .iter()
                .enumerate()
                .filter(|(_, p)| !p.cancelled && !p.reminded && now_ms >= p.due_ms)
                .min_by_key(|(idx, p)| (p.due_ms, *idx))
                .map(|(idx, _)| idx);
            if let Some(idx) = due_idx {
                let p = &mut self.pending_approvals[idx];
                p.reminded = true;
                let mut event = p.event.clone();
                event.event_id = format!("{}:reminder", event.event_id);
                let batch = EventBatch {
                    category: AnnouncerCategory::Approval,
                    source_kind: event.source_kind.clone(),
                    source_id: event.source_id.clone(),
                    approval_id: event.approval_id.clone(),
                    count: 1,
                    first_at_ms: now_ms,
                    ready_at_ms: now_ms,
                    reminder: true,
                    simulated: event.simulated,
                    events: vec![event],
                };
                self.last_spoken_at_ms = Some(now_ms);
                return Some(batch);
            }
        }

        // 选优先级最高、最先到期的可播批次。审批事件不受合并等待和空闲推迟影响。
        let pick = self
            .queue
            .iter()
            .enumerate()
            .filter(|(_, b)| b.ready_at_ms <= now_ms)
            .min_by_key(|(idx, b)| (b.category.priority(), b.first_at_ms, *idx))
            .map(|(idx, _)| idx)?;
        if user_active
            && self.limits.idle_defer_enabled
            && self.queue[pick].category != AnnouncerCategory::Approval
        {
            return None;
        }
        let batch = self.queue.remove(pick)?;
        self.last_spoken_at_ms = Some(now_ms);
        Some(batch)
    }

    /// 播报成功时更新发声时刻。
    pub fn mark_spoken(&mut self, at_ms: i64) {
        self.last_spoken_at_ms = Some(at_ms);
    }

    /// 播报被取消/通道忙碌/TTS 失败时回滚冷却时间戳，确保失败不白占冷却窗口。
    pub fn restore_last_spoken(&mut self, previous: Option<i64>) {
        self.last_spoken_at_ms = previous;
    }

    pub fn last_spoken_at_ms(&self) -> Option<i64> {
        self.last_spoken_at_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(id: &str, source: &str, category: AnnouncerCategory, now: i64) -> AnnouncerEvent {
        AnnouncerEvent {
            source_kind: "hook".into(),
            source_id: source.into(),
            event_id: id.into(),
            session_id: Some("s1".into()),
            turn_id: None,
            approval_id: (category == AnnouncerCategory::Approval).then(|| "a1".into()),
            category,
            created_at_ms: now,
            expires_at_ms: now + 120_000,
            project_hint: None,
            sanitized_snippet: None,
            simulated: false,
        }
    }

    #[test]
    fn merge_same_source_within_window_counts_and_caps_stored_events() {
        let mut limits = ArbiterLimits::default();
        limits.max_merged_events = 3;
        let mut a = Arbiter::new(limits);
        for i in 0..10 {
            a.ingest(ev(&format!("{i}"), "codex", AnnouncerCategory::ImNotice, 1_000 + i * 100), 1_000 + i * 100);
        }
        let batch = a.drain(4_000, false, false).unwrap();
        assert_eq!(batch.count, 10);
        assert_eq!(batch.events.len(), 3, "合并批内明细受硬上限限制");
    }

    #[test]
    fn approval_beats_other_categories_and_skips_merge_wait() {
        let mut a = Arbiter::default();
        a.ingest(ev("1", "codex", AnnouncerCategory::ImNotice, 1_000), 1_000);
        a.ingest(ev("2", "codex", AnnouncerCategory::Approval, 1_500), 1_500);
        let batch = a.drain(1_500, false, false).unwrap();
        assert_eq!(batch.category, AnnouncerCategory::Approval);
        assert!(!batch.reminder);
    }

    #[test]
    fn cooldown_blocks_until_elapsed_and_rollback_frees_cooldown() {
        let mut a = Arbiter::default();
        a.ingest(ev("1", "codex", AnnouncerCategory::Approval, 0), 0);
        a.ingest(ev("2", "codex", AnnouncerCategory::Approval, 1_000), 1_000);
        let prev = a.last_spoken_at_ms();
        assert!(a.drain(0, false, false).is_some());
        // 默认 5s 冷却内不再播。
        assert!(a.drain(4_999, false, false).is_none());
        // 取消/失败回滚冷却后立即可播下一条。
        a.restore_last_spoken(prev);
        assert!(a.drain(1_000, false, false).is_some());
    }

    #[test]
    fn expiry_drops_old_events() {
        let mut a = Arbiter::default();
        let mut e = ev("1", "codex", AnnouncerCategory::TaskDone, 0);
        e.expires_at_ms = 5_000;
        a.ingest(e, 0);
        assert_eq!(a.expire(5_000), 1);
        assert_eq!(a.queue_len(), 0);
        let mut old = ev("2", "codex", AnnouncerCategory::TaskDone, 0);
        old.expires_at_ms = 1_000;
        assert_eq!(a.ingest(old, 2_000), IngestResult::Dropped("expired"));
    }

    #[test]
    fn task_done_and_failure_skip_merge_wait_while_im_coalesces() {
        let mut a = Arbiter::default();
        assert!(!a.limits().idle_defer_enabled, "默认关闭输入停顿延迟以实现秒级播报");
        assert_eq!(a.limits().merge_window_ms, 1_000);
        assert_eq!(a.limits().cooldown_ms, 5_000);

        // TaskDone 0s 立即就绪。
        a.ingest(ev("1", "workbuddy", AnnouncerCategory::TaskDone, 1_000), 1_000);
        let done = a.drain(1_000, false, false).expect("TaskDone 应 0ms 立即就绪");
        assert_eq!(done.category, AnnouncerCategory::TaskDone);

        // Failure 0s 立即就绪（过 5s 冷却后）。
        a.ingest(ev("2", "workbuddy", AnnouncerCategory::Failure, 6_000), 6_000);
        let fail = a.drain(6_000, false, false).expect("Failure 应 0ms 立即就绪");
        assert_eq!(fail.category, AnnouncerCategory::Failure);

        // ImNotice 仍走 1s 合并窗。
        a.ingest(ev("3", "Weixin", AnnouncerCategory::ImNotice, 12_000), 12_000);
        assert!(a.drain(12_500, false, false).is_none(), "ImNotice 在 1s 合并窗内等待合并");
        a.ingest(ev("4", "Weixin", AnnouncerCategory::ImNotice, 12_600), 12_600);
        let im = a.drain(13_000, false, false).expect("ImNotice 过 1s 窗口后合并产出");
        assert_eq!(im.category, AnnouncerCategory::ImNotice);
        assert_eq!(im.count, 2);
    }

    #[test]
    fn idle_defer_holds_non_approval_until_idle() {
        let mut limits = ArbiterLimits::default();
        limits.idle_defer_enabled = true;
        let mut a = Arbiter::new(limits);
        a.ingest(ev("1", "codex", AnnouncerCategory::TaskDone, 0), 0);
        assert!(a.drain(3_000, true, false).is_none());
        let batch = a.drain(5_000, false, false).unwrap();
        assert_eq!(batch.category, AnnouncerCategory::TaskDone);
        a.ingest(ev("2", "codex", AnnouncerCategory::Approval, 30_000), 30_000);
        assert!(a.drain(30_000, true, false).is_some());
    }

    #[test]
    fn locked_screen_never_speaks() {
        let mut a = Arbiter::default();
        a.ingest(ev("1", "codex", AnnouncerCategory::Approval, 0), 0);
        assert!(a.drain(0, false, true).is_none());
        assert!(a.drain(1_000, false, false).is_some());
    }

    #[test]
    fn tracks_multiple_approvals_independently_and_never_reminds_unidentified_approvals() {
        let mut a = Arbiter::default();
        // 缺少 session_id 与 approval_id：无法确认是否仍在等待 -> 不安排补播。
        let mut anon = ev("anon", "codex", AnnouncerCategory::Approval, 0);
        anon.session_id = None;
        anon.approval_id = None;
        a.ingest(anon, 0);
        assert!(!a.pending_approval_active());
        assert!(a.drain(0, false, false).is_some());
        assert!(a.drain(65_000, false, false).is_none());

        // 多审批并行：codex(s1,a1) 与 claude(s2,a2) 互不覆盖。
        let mut e1 = ev("1", "codex", AnnouncerCategory::Approval, 100_000);
        e1.session_id = Some("s1".into());
        e1.approval_id = Some("a1".into());
        let mut e2 = ev("2", "claude", AnnouncerCategory::Approval, 101_000);
        e2.session_id = Some("s2".into());
        e2.approval_id = Some("a2".into());
        a.ingest(e1, 100_000);
        a.ingest(e2, 101_000);
        // 撤销 codex/s1 同步清理队列中未播出的原审批与待补播记录，但不影响 claude/s2。
        a.cancel_approval_matching(Some("hook"), Some("codex"), Some("s1"), None);
        let next = a.drain(125_000, false, false).unwrap();
        assert_eq!(next.source_id, "claude");
        assert_eq!(next.approval_id.as_deref(), Some("a2"));
        let rem = a.drain(161_000, false, false).unwrap();
        assert!(rem.reminder);
        assert_eq!(rem.source_id, "claude");
        assert_eq!(rem.approval_id.as_deref(), Some("a2"));
        // 只补催一次。
        assert!(a.drain(250_000, false, false).is_none());
    }

    #[test]
    fn approval_reminder_revoked_by_later_tool_or_end_event() {
        let mut a = Arbiter::default();
        a.ingest(ev("1", "codex", AnnouncerCategory::Approval, 0), 0);
        a.drain(0, false, false).unwrap();
        a.ingest(ev("2", "codex", AnnouncerCategory::TaskDone, 10_000), 10_000);
        assert!(!a.pending_approval_active());
        let batch = a.drain(70_000, false, false).unwrap();
        assert_eq!(batch.category, AnnouncerCategory::TaskDone);
        assert!(!batch.reminder);
        assert!(a.drain(200_000, false, false).is_none());
    }

    #[test]
    fn queue_is_bounded_and_keeps_high_priority() {
        let mut limits = ArbiterLimits::default();
        limits.max_queue = 2;
        let mut a = Arbiter::new(limits);
        a.ingest(ev("1", "codex", AnnouncerCategory::SystemNotice, 0), 0);
        a.ingest(ev("2", "claude", AnnouncerCategory::SystemNotice, 1), 1);
        assert_eq!(
            a.ingest(ev("3", "dsh", AnnouncerCategory::SystemNotice, 2), 2),
            IngestResult::Dropped("queue_full")
        );
        assert_eq!(a.queue_len(), 2);
        a.ingest(ev("4", "dsh", AnnouncerCategory::Failure, 3), 3);
        assert_eq!(a.queue_len(), 2);
        assert!(a.queue.iter().any(|b| b.category == AnnouncerCategory::Failure));
    }

    #[test]
    fn remove_source_kind_only_clears_matching_kind() {
        let mut a = Arbiter::default();
        let mut win = ev("1", "Weixin", AnnouncerCategory::ImNotice, 0);
        win.source_kind = "win_notify".into();
        let cli = ev("2", "codex", AnnouncerCategory::Approval, 0);
        a.ingest(win, 0);
        a.ingest(cli, 0);
        a.remove_source_kind("win_notify");
        assert_eq!(a.queue_len(), 1);
        let next = a.drain(10_000, false, false).unwrap();
        assert_eq!(next.source_kind, "hook");
        assert_eq!(next.source_id, "codex");
    }

    #[test]
    fn same_source_different_sessions_with_identical_approval_id_stay_isolated() {
        let mut a = Arbiter::default();
        let mut s1 = ev("1", "codex", AnnouncerCategory::Approval, 0);
        s1.session_id = Some("sess-A".into());
        s1.approval_id = Some("tool-1".into());
        let mut s2 = ev("2", "codex", AnnouncerCategory::Approval, 100);
        s2.session_id = Some("sess-B".into());
        s2.approval_id = Some("tool-1".into());
        a.ingest(s1, 0);
        a.ingest(s2, 100);

        // 撤销 (codex, sess-A, tool-1)：只能取消 sess-A，绝不误伤 sess-B。
        a.cancel_approval_matching(Some("hook"), Some("codex"), Some("sess-A"), Some("tool-1"));
        let next = a.drain(200, false, false).unwrap();
        assert_eq!(next.first().session_id.as_deref(), Some("sess-B"));
        assert_eq!(next.approval_id.as_deref(), Some("tool-1"));
        // sess-B 的 60s 补催仍然有效。
        let rem = a.drain(60_200, false, false).unwrap();
        assert!(rem.reminder);
        assert_eq!(rem.first().session_id.as_deref(), Some("sess-B"));

        // 未注册可靠撤销事件的来源（如 webhook / antigravity）绝不开启 60s 补催。
        let mut wh = ev("3", "dsh", AnnouncerCategory::Approval, 100_000);
        wh.source_kind = "webhook".into();
        wh.session_id = Some("sess-W".into());
        wh.approval_id = Some("tool-W".into());
        a.ingest(wh, 100_000);
        let first_wh = a.drain(100_000, false, false).unwrap();
        assert!(!first_wh.reminder);
        assert!(a.drain(170_000, false, false).is_none(), "无可靠撤销事件的来源不得补催");
    }
}
