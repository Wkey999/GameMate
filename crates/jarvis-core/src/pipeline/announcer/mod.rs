//! 全通道 AI 播报官：协议/状态、事件接入、仲裁播报闭环、快模型口语与降级、命令处理。
pub mod arbiter;
pub mod config;
pub mod hook_install;
pub mod input;
pub mod phrase;
pub mod pipe;
pub mod voice;
pub mod webhook;

use super::*;
pub use arbiter::{AnnouncerCategory, AnnouncerEvent, EventBatch};
pub use hook_install::HookApplyOutcome;

use crate::protocol::{
    ANNOUNCER_CLI_IDS, AnnouncerConfig, AnnouncerVerbosity, CoreCommand, CoreEvent,
    GameAttachStatus, SnapshotStatus, WinNotifySourceMode,
};
use arbiter::{Arbiter, ArbiterLimits, IngestResult};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub(crate) fn now_ms() -> i64 {
    super::now_epoch_ms() as i64
}

// ===== 对外状态类型（前端 Schema 见 docs/ANNOUNCER_PHASE1_SCHEMA.md） =====

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CliSourceState {
    NotInstalled,
    PendingTrust,
    Configured,
    Receiving,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliSourceStatus {
    pub cli_id: String,
    pub state: CliSourceState,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub hook_path: Option<String>,
    #[serde(default)]
    pub last_event_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WebhookStatus {
    pub enabled: bool,
    pub running: bool,
    pub port: u16,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub token_configured: bool,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WinObservedSource {
    pub app_id: String,
    pub display_name: String,
    pub aumid: String,
    pub first_seen_ms: i64,
    pub last_seen_ms: i64,
    pub count: u32,
}

/// 通知中心自动发现的可监听应用元数据（仅含 `aumid` 与 `display_name`，绝不读取或携带通知正文）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DiscoveredWinApp {
    pub aumid: String,
    pub display_name: String,
}

/// WinRT 通知 4 项独立诊断：权限 / 快照 / 订阅 / 真实已观测来源列表 + 自动发现应用清单。
/// `permission=allowed` 绝不代表「已真实收到通知」——只有 `observed_sources` 才代表。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct WinNotifyDiagnostics {
    /// "allowed" | "denied" | "unspecified" | "unknown" | "unsupported"
    pub permission: String,
    #[serde(default)]
    pub hresult: Option<String>,
    #[serde(default)]
    pub snapshot_fallback: bool,
    #[serde(default)]
    pub snapshot_last_count: u32,
    #[serde(default)]
    pub snapshot_last_at_ms: Option<i64>,
    #[serde(default)]
    pub subscription_active: bool,
    #[serde(default)]
    pub observed_sources: Vec<WinObservedSource>,
    /// 本机通知中心自动发现的应用清单（去重，仅 `aumid` + `display_name`，零通知正文）。
    #[serde(default)]
    pub discovered_apps: Vec<DiscoveredWinApp>,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnouncerHistoryItem {
    pub id: String,
    pub at_ms: i64,
    pub source_kind: String,
    pub source_id: String,
    pub category: String,
    /// queued | spoken | test_spoken | merged | dropped_* | cancelled_* | blocked_*
    pub action: String,
    /// 脱敏后摘要；绝不保存通知正文原文。
    pub summary: String,
    pub simulated: bool,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnouncerSubtitle {
    pub playback_id: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnouncerSpokenInfo {
    pub playback_id: String,
    pub at_ms: i64,
    pub source_kind: String,
    pub source_id: String,
    pub category: String,
    pub text: String,
    pub simulated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookFileDiff {
    pub path: String,
    pub before: String,
    pub after: String,
    pub create: bool,
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookInstallPreview {
    pub cli_id: String,
    #[serde(default)]
    pub preview_id: Option<String>,
    pub state: CliSourceState,
    #[serde(default)]
    pub files: Vec<HookFileDiff>,
    #[serde(default)]
    pub notes: Vec<String>,
    pub can_apply: bool,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookInstallResult {
    pub cli_id: String,
    /// preview | apply | remove
    pub action: String,
    pub ok: bool,
    pub changed: bool,
    pub message: String,
    pub state: CliSourceState,
    pub at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct AnnouncerState {
    #[serde(default)]
    pub config: AnnouncerConfig,
    #[serde(default)]
    pub revision: u64,
    #[serde(default)]
    pub effective_verbosity: AnnouncerVerbosity,
    #[serde(default)]
    pub quiet_active: bool,
    #[serde(default)]
    pub cli_statuses: Vec<CliSourceStatus>,
    #[serde(default)]
    pub webhook: WebhookStatus,
    #[serde(default)]
    pub win_notify: WinNotifyDiagnostics,
    #[serde(default)]
    pub history: Vec<AnnouncerHistoryItem>,
    #[serde(default)]
    pub queue_len: usize,
    #[serde(default)]
    pub subtitle: Option<AnnouncerSubtitle>,
    #[serde(default)]
    pub hook_previews: Vec<HookInstallPreview>,
    #[serde(default)]
    pub hook_results: Vec<HookInstallResult>,
    #[serde(default)]
    pub last_spoken: Option<AnnouncerSpokenInfo>,
    #[serde(default)]
    pub last_error: Option<String>,
}

// ===== 控制状态 =====

#[derive(Debug, Clone)]
enum Store {
    /// 测试/合成运行时：仅内存，不写盘。
    Memory,
    /// 独立 JSON 文件（测试或 overlay）。
    #[cfg(test)]
    Standalone(PathBuf),
    /// 主配置 config.json 的 `announcer` 字段。
    MainConfig,
}

struct Inner {
    config: AnnouncerConfig,
    arbiter: Arbiter,
    cli_statuses: Vec<CliSourceStatus>,
    webhook: WebhookStatus,
    win_notify: WinNotifyDiagnostics,
    history: VecDeque<AnnouncerHistoryItem>,
    hook_previews: Vec<HookInstallPreview>,
    hook_results: Vec<HookInstallResult>,
    /// 记录每个 CLI 最近一次预览时的精确状态凭据（哈希/长度/mtime/relay），用于 apply 强绑定防竞态校验。
    hook_preview_receipts: HashMap<String, hook_install::PreviewReceipt>,
    last_error: Option<String>,
    last_spoken: Option<AnnouncerSpokenInfo>,
    subtitle: Option<AnnouncerSubtitle>,
    seq: u64,
    home_dir: PathBuf,
    relay_path: PathBuf,
    /// 当前是否有播报在播（同一时刻只播一句）。
    speaking: bool,
    /// 当前在途/播报中的批次单调 ID（旧批次迟到收尾时比对，绝不误清已进场的新批次）。
    active_batch_id: Option<u64>,
    /// 当前在途/播报中的批次来源 `(source_kind, source_id)`，用于定向取消（绝不误伤其它通道）。
    active_source: Option<(String, String)>,
    win_baseline_rebuild: bool,
    last_cli_event: HashMap<String, i64>,
}

/// 供阻塞线程（如 `spawn_blocking` 内 TTS 外呼前一刻）无 async 直接读取的同步权威策略快照。
#[derive(Debug, Clone)]
pub(crate) struct AuthoritativePolicySnapshot {
    pub config: AnnouncerConfig,
    pub active_batch_id: Option<u64>,
    pub win_notify_policy_gen: u64,
}

/// 判定两份配置在 Windows 通知策略维度是否发生变化（主开关 / 桌面模式 / WinRT 开关 / 任意应用启停、增删、模式或 AUMID 候选）。
pub(super) fn win_notify_policy_changed(old: &AnnouncerConfig, next: &AnnouncerConfig) -> bool {
    if old.enabled != next.enabled
        || old.desktop_mode_enabled != next.desktop_mode_enabled
        || old.win_notify_enabled != next.win_notify_enabled
    {
        return true;
    }
    let canonical = |apps: &[crate::protocol::WinNotifyAppConfig]| -> Vec<(String, bool, WinNotifySourceMode, Vec<String>)> {
        let mut out: Vec<_> = apps
            .iter()
            .map(|a| {
                let mut cands = a.aumid_candidates.clone();
                cands.sort();
                cands.dedup();
                (a.app_id.clone(), a.enabled, a.mode, cands)
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    };
    canonical(&old.win_notify_apps) != canonical(&next.win_notify_apps)
}

pub(crate) struct Control {
    inner: Mutex<Inner>,
    store: Store,
    /// 取消代次：撤权 / 禁用 / 清空 / 删除应用 / 切回仅计数 / 云权限下调时同步递增，立即作废在途任务。
    cancel_gen: AtomicU64,
    /// Windows 通知策略代次：每次 `win_notify_enabled` 或 `win_notify_apps` 变更（含快关快开）在落盘临界区内同步单调递增。
    win_notify_policy_gen: AtomicU64,
    cancel_notify: tokio::sync::Notify,
    /// Webhook 实时鉴权槽：配置提交成功时同步刷新，零 400ms 延迟窗口。
    webhook_live: Arc<std::sync::RwLock<webhook::LiveWebhookAuth>>,
    /// 同步权威策略快照：与 `Inner` 同步更新，供 `spawn_blocking` 闭包发起网络请求前一刻无锁/同步校验。
    policy_snapshot: Arc<std::sync::RwLock<AuthoritativePolicySnapshot>>,
    /// 播报官后台管线（仲裁循环 / Webhook / 命名管道）是否已启动。
    background_started: std::sync::atomic::AtomicBool,
}

impl Control {
    pub(crate) fn new_real(mut config: AnnouncerConfig) -> Self {
        config.ensure_default_sources();
        let home = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
        let relay = hook_install::default_relay_path();
        let webhook_live = Arc::new(std::sync::RwLock::new(webhook::LiveWebhookAuth::from_config(
            &config,
        )));
        let policy_snapshot = Arc::new(std::sync::RwLock::new(AuthoritativePolicySnapshot {
            config: config.clone(),
            active_batch_id: None,
            win_notify_policy_gen: 1,
        }));
        let mut inner = Inner::new(config, home, relay.clone());
        inner.refresh_cli_statuses(&relay);
        Self {
            inner: Mutex::new(inner),
            store: Store::MainConfig,
            cancel_gen: AtomicU64::new(0),
            win_notify_policy_gen: AtomicU64::new(1),
            cancel_notify: tokio::sync::Notify::new(),
            webhook_live,
            policy_snapshot,
            background_started: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub(crate) fn new_synthetic() -> Self {
        let home =
            std::env::temp_dir().join(format!("gamemate-announcer-home-{}", std::process::id()));
        let cfg = AnnouncerConfig::default();
        let webhook_live = Arc::new(std::sync::RwLock::new(webhook::LiveWebhookAuth::from_config(
            &cfg,
        )));
        let policy_snapshot = Arc::new(std::sync::RwLock::new(AuthoritativePolicySnapshot {
            config: cfg.clone(),
            active_batch_id: None,
            win_notify_policy_gen: 1,
        }));
        let inner = Inner::new(
            cfg,
            home,
            PathBuf::from("gamemate-hook-relay.exe"),
        );
        Self {
            inner: Mutex::new(inner),
            store: Store::Memory,
            cancel_gen: AtomicU64::new(0),
            win_notify_policy_gen: AtomicU64::new(1),
            cancel_notify: tokio::sync::Notify::new(),
            webhook_live,
            policy_snapshot,
            background_started: std::sync::atomic::AtomicBool::new(false),
        }
    }

    #[cfg(test)]
    pub(crate) fn new_with_file(path: PathBuf, home: PathBuf, relay: PathBuf) -> Self {
        let cfg = config::load_from_file(&path);
        let webhook_live = Arc::new(std::sync::RwLock::new(webhook::LiveWebhookAuth::from_config(
            &cfg,
        )));
        let policy_snapshot = Arc::new(std::sync::RwLock::new(AuthoritativePolicySnapshot {
            config: cfg.clone(),
            active_batch_id: None,
            win_notify_policy_gen: 1,
        }));
        let inner = Inner::new(cfg, home, relay);
        Self {
            inner: Mutex::new(inner),
            store: Store::Standalone(path),
            cancel_gen: AtomicU64::new(0),
            win_notify_policy_gen: AtomicU64::new(1),
            cancel_notify: tokio::sync::Notify::new(),
            webhook_live,
            policy_snapshot,
            background_started: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub(crate) fn sync_webhook_live(&self, cfg: &AnnouncerConfig) {
        let mut guard = self.webhook_live.write().unwrap_or_else(|e| e.into_inner());
        *guard = webhook::LiveWebhookAuth::from_config(cfg);
    }

    pub(crate) fn win_notify_policy_gen(&self) -> u64 {
        self.win_notify_policy_gen.load(Ordering::Acquire)
    }

    pub(crate) fn bump_win_notify_policy_gen(&self) -> u64 {
        self.win_notify_policy_gen
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1)
    }

    pub(crate) fn sync_policy_snapshot(&self, cfg: &AnnouncerConfig, active_batch_id: Option<u64>) {
        let policy_gen = self.win_notify_policy_gen();
        let mut guard = self.policy_snapshot.write().unwrap_or_else(|e| e.into_inner());
        guard.config = cfg.clone();
        guard.active_batch_id = active_batch_id;
        guard.win_notify_policy_gen = policy_gen;
    }

    pub(crate) fn read_policy_snapshot(&self) -> AuthoritativePolicySnapshot {
        self.policy_snapshot
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 无 async 同步校验：供异步激活后及 `spawn_blocking` 实际发起云 TTS 网络外呼前一刻调用。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn check_pre_tts_sync(
        &self,
        expected_revision: Option<u64>,
        cancel_gen: u64,
        batch_id: Option<u64>,
        source: Option<(&str, &str)>,
        initial_local_tts_only: bool,
        is_test: bool,
    ) -> Option<bool> {
        if self.cancel_gen() != cancel_gen {
            return None;
        }
        let snap = self.read_policy_snapshot();
        if let Some(bid) = batch_id
            && snap.active_batch_id != Some(bid)
        {
            return None;
        }
        if let Some(rev) = expected_revision
            && snap.config.revision != rev
        {
            return None;
        }
        let now = now_ms();
        if snap.config.verbosity == AnnouncerVerbosity::Muted || snap.config.quiet_active(now) {
            return None;
        }
        if is_test {
            return Some(initial_local_tts_only);
        }
        if !snap.config.enabled || !snap.config.desktop_mode_enabled {
            return None;
        }
        let Some((kind, id)) = source else {
            return Some(true);
        };
        let still_enabled = match kind {
            "hook" => snap.config.cli_enabled(id),
            "webhook" => snap.config.webhook_enabled,
            "win_notify" => {
                snap.config.win_notify_enabled
                    && snap
                        .config
                        .win_notify_apps
                        .iter()
                        .any(|a| a.app_id == id && a.enabled)
            }
            "test" => true,
            _ => false,
        };
        if !still_enabled {
            return None;
        }
        let now_local_only = !cloud_tts_allowed_for_source(&snap.config, kind, id);
        if !initial_local_tts_only && now_local_only {
            return None;
        }
        Some(initial_local_tts_only || now_local_only)
    }

    pub(crate) fn cancel_gen(&self) -> u64 {
        self.cancel_gen.load(Ordering::Acquire)
    }

    pub(crate) fn bump_cancel_gen(&self) -> u64 {
        let next = self.cancel_gen.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.cancel_notify.notify_waiters();
        next
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn persist(&self, cfg: &AnnouncerConfig) -> Result<(), String> {
        match &self.store {
            Store::Memory => Ok(()),
            #[cfg(test)]
            Store::Standalone(path) => config::save_to_file(path, cfg),
            Store::MainConfig => crate::secrets::save_announcer_config(cfg),
        }
    }

    /// 对外状态视图：`config.webhook_token` 一律置空，严禁随状态或事件泄露明文令牌。
    pub(crate) fn state(&self) -> AnnouncerState {
        let now = now_ms();
        let inner = self.lock();
        let mut sanitized_cfg = inner.config.clone();
        let token_configured = !sanitized_cfg.webhook_token.trim().is_empty();
        sanitized_cfg.webhook_token.clear();
        let mut webhook = inner.webhook.clone();
        webhook.token_configured = token_configured;
        AnnouncerState {
            config: sanitized_cfg,
            revision: inner.config.revision,
            effective_verbosity: inner.config.effective_verbosity(now),
            quiet_active: inner.config.quiet_active(now),
            cli_statuses: inner.cli_statuses.clone(),
            webhook,
            win_notify: inner.win_notify.clone(),
            history: inner.history.iter().cloned().collect(),
            queue_len: inner.arbiter.queue_len(),
            subtitle: inner.subtitle.clone(),
            hook_previews: inner.hook_previews.clone(),
            hook_results: inner.hook_results.clone(),
            last_spoken: inner.last_spoken.clone(),
            last_error: inner.last_error.clone(),
        }
    }
}

impl Inner {
    fn new(config: AnnouncerConfig, home_dir: PathBuf, relay_path: PathBuf) -> Self {
        let arbiter = Arbiter::new(ArbiterLimits::from_config(&config));
        let token_configured = !config.webhook_token.trim().is_empty();
        let webhook = WebhookStatus {
            enabled: config.webhook_enabled,
            running: false,
            port: config.webhook_port,
            url: if config.webhook_port != 0 {
                format!("http://127.0.0.1:{}{}", config.webhook_port, webhook::WEBHOOK_PATH)
            } else {
                String::new()
            },
            token_configured,
            last_error: None,
        };
        Self {
            config,
            arbiter,
            cli_statuses: Vec::new(),
            webhook,
            win_notify: WinNotifyDiagnostics {
                permission: "unknown".into(),
                ..Default::default()
            },
            history: VecDeque::new(),
            hook_previews: Vec::new(),
            hook_results: Vec::new(),
            hook_preview_receipts: HashMap::new(),
            last_error: None,
            last_spoken: None,
            subtitle: None,
            seq: 0,
            home_dir,
            relay_path,
            speaking: false,
            active_batch_id: None,
            active_source: None,
            win_baseline_rebuild: false,
            last_cli_event: HashMap::new(),
        }
    }

    fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    fn push_history(&mut self, item: AnnouncerHistoryItem) {
        self.history.push_front(item);
        while self.history.len() > 20 {
            self.history.pop_back();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn history_item(
        &mut self,
        now: i64,
        source_kind: &str,
        source_id: &str,
        category: &str,
        action: &str,
        summary: &str,
        simulated: bool,
        count: u32,
    ) {
        let seq = self.next_seq();
        self.push_history(AnnouncerHistoryItem {
            id: format!("ann-{now}-{seq}"),
            at_ms: now,
            source_kind: source_kind.into(),
            source_id: source_id.into(),
            category: category.into(),
            action: action.into(),
            summary: phrase::truncate_chars(&phrase::redact_sensitive(summary), 60),
            simulated,
            count,
        });
    }

    fn refresh_cli_statuses(&mut self, relay_path: &Path) {
        let home = self.home_dir.clone();
        let mut list = Vec::new();
        for cli in ANNOUNCER_CLI_IDS {
            let (mut state, mut detail) = hook_install::detect_state(cli, &home, relay_path);
            let last = self.last_cli_event.get(*cli).copied();
            // P1-3：codex / dsh 初始状态为 PendingTrust，收到真实事件后刷新不得倒退回 PendingTrust。
            if matches!(state, CliSourceState::Configured | CliSourceState::PendingTrust)
                && last.is_some()
            {
                state = CliSourceState::Receiving;
                detail = "已收到事件".into();
            }
            let hook_path = match *cli {
                "codebuddy" => Some(home.join(".codebuddy/settings.json")),
                "workbuddy" => Some(home.join(".workbuddy/settings.json")),
                "workbuddy_ai" => Some(home.join(".workbuddy-ai/settings.json")),
                "codex" => Some(home.join(".codex/hooks.json")),
                "antigravity" => Some(home.join(".gemini/config/hooks.json")),
                "claude" => Some(home.join(".claude/settings.json")),
                "dsh" => Some(home.join(hook_install::DSH_OVERLAY_REL)),
                _ => None,
            };
            list.push(CliSourceStatus {
                cli_id: (*cli).into(),
                state,
                detail,
                hook_path: hook_path.map(|p| p.display().to_string()),
                last_event_at_ms: last,
            });
        }
        self.cli_statuses = list;
    }

    fn set_cli_state(&mut self, cli_id: &str, state: CliSourceState, detail: String) {
        if let Some(entry) = self.cli_statuses.iter_mut().find(|s| s.cli_id == cli_id) {
            entry.state = state;
            entry.detail = detail;
        }
    }
}

// ===== 门禁（严格区分真实无游戏与游戏附着；复用全套战斗/PvP/联麦/录音/PTT/QA/审批/音乐/静默保护） =====

fn in_game_combat(s: &SnapshotStatus) -> bool {
    matches!(s.game_status, GameAttachStatus::Attached { .. })
        && s.live_telemetry.as_ref().is_some_and(|t| {
            t.in_combat
                || t.active_boss_name.is_some()
                || t.nearby_threats
                    .iter()
                    .any(|n| n.hp > 0 && n.distance_m <= 45.)
        })
}

/// 是否处于「纯桌面独立播报模式」：总开关开启、桌面独立模式开启，且当前真实无游戏附着（`NoGame`）。
/// 在该模式下播报官可脱离语音伴随开麦会话（`s.running == false`）独立运行并出声/弹字幕，
/// 已附着游戏时绝不绕过游戏门禁，且仍 100% 保留 PvP / 战斗 / 联麦 / 录音 / PTT / QA / 音乐 / 安静窗 / 静音档保护。
pub(crate) fn desktop_standalone_active(s: &SnapshotStatus, cfg: &AnnouncerConfig) -> bool {
    cfg.enabled
        && cfg.desktop_mode_enabled
        && matches!(s.game_status, GameAttachStatus::NoGame)
}

/// 播报门禁（纯快照层校验）。任何一次发声（排队/调模型前/合成后/播放前）都必须复核。
pub(crate) fn gate_allows(
    s: &SnapshotStatus,
    cfg: &AnnouncerConfig,
    now_ms: i64,
) -> Result<(), &'static str> {
    if !cfg.enabled {
        return Err("disabled");
    }
    if !cfg.desktop_mode_enabled {
        return Err("desktop_mode_disabled");
    }
    if !s.running && !desktop_standalone_active(s, cfg) {
        return Err("not_running");
    }
    if cfg.verbosity == AnnouncerVerbosity::Muted {
        return Err("muted");
    }
    if cfg.quiet_active(now_ms) {
        return Err("quiet");
    }
    if matches!(s.game_status, GameAttachStatus::PausedForPvp { .. }) {
        return Err("pvp_protection");
    }
    if in_game_combat(s) {
        return Err("combat_protection");
    }
    if s.pending_tool_approval.is_some() {
        return Err("announcer_busy");
    }
    if s.coop_voice_active && s.audio_config.auto_protect_coop_voice {
        return Err("announcer_busy");
    }
    if s.media_status.playing {
        return Err("announcer_busy");
    }
    if s.continuity.as_ref().is_some_and(|n| n.muted) {
        return Err("quiet");
    }
    Ok(())
}

/// 测试播报门禁：纯桌面独立模式（`NoGame && desktop_mode_enabled`）允许未开麦伴随直接试播，
/// 但严禁绕过已附着游戏运行态 / 静音档 / 安静窗 / PvP / 战斗 / 联麦 / 媒体占用。
pub(crate) fn test_gate_allows(s: &SnapshotStatus, now_ms: i64) -> Result<(), &'static str> {
    let standalone_test_ok = s.announcer.config.desktop_mode_enabled
        && matches!(s.game_status, GameAttachStatus::NoGame);
    if !s.running && !standalone_test_ok {
        return Err("not_running");
    }
    if s.announcer.config.verbosity == AnnouncerVerbosity::Muted {
        return Err("muted");
    }
    if s.announcer.config.quiet_active(now_ms) {
        return Err("quiet");
    }
    if matches!(s.game_status, GameAttachStatus::PausedForPvp { .. }) {
        return Err("pvp_protection");
    }
    if in_game_combat(s) {
        return Err("combat_protection");
    }
    if s.pending_tool_approval.is_some()
        || (s.coop_voice_active && s.audio_config.auto_protect_coop_voice)
        || s.media_status.playing
    {
        return Err("announcer_busy");
    }
    Ok(())
}

fn source_display_name(cfg: &AnnouncerConfig, source_kind: &str, source_id: &str) -> String {
    match source_kind {
        "win_notify" => cfg
            .win_notify_apps
            .iter()
            .find(|a| a.app_id == source_id)
            .map(|a| a.display_name.clone())
            .unwrap_or_else(|| source_id.to_string()),
        "hook" => match source_id {
            "codebuddy" => "CodeBuddy".into(),
            "workbuddy" => "WorkBuddy".into(),
            "workbuddy_ai" => "WorkBuddy AI".into(),
            "codex" => "Codex".into(),
            "antigravity" => "Antigravity".into(),
            "claude" => "Claude Code".into(),
            "dsh" => "DSH".into(),
            other => other.to_string(),
        },
        "webhook" => "Webhook".into(),
        "test" => "测试".into(),
        _ => source_id.to_string(),
    }
}

/// 校验一个在途批次的来源授权在当前配置下是否仍然有效（含切回仅计数模式时作废旧正文）。
fn source_batch_still_allowed(cfg: &AnnouncerConfig, batch: &EventBatch) -> bool {
    match batch.source_kind.as_str() {
        "hook" => cfg.enabled && cfg.cli_enabled(&batch.source_id),
        "webhook" => cfg.enabled && cfg.webhook_enabled,
        "win_notify" => {
            cfg.enabled
                && cfg.win_notify_enabled
                && cfg.win_notify_apps.iter().any(|a| {
                    a.app_id == batch.source_id
                        && a.enabled
                        && (batch.snippet().is_none() || a.mode == WinNotifySourceMode::SummaryWithBody)
                })
        }
        "test" => true,
        _ => false,
    }
}

fn cloud_summary_allowed(cfg: &AnnouncerConfig, batch: &EventBatch) -> bool {
    if batch.simulated || !cfg.use_fast_model {
        return false;
    }
    // 审批事件、无正文事件或已足够精简的短摘要（<= 24 字）直接走 0ms 本地搭档口语模板，免去 1.5–3s 云 LLM 往返。
    if batch.category == AnnouncerCategory::Approval {
        return false;
    }
    let Some(snippet) = batch.snippet().map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    if snippet.chars().count() <= 24 {
        return false;
    }
    match batch.source_kind.as_str() {
        "win_notify" => cfg.win_notify_apps.iter().any(|a| {
            a.app_id == batch.source_id
                && a.enabled
                && a.mode == WinNotifySourceMode::SummaryWithBody
                && a.allow_cloud_summary
        }),
        "hook" => cfg.cli_enabled(&batch.source_id),
        "webhook" => cfg.webhook_enabled,
        _ => false,
    }
}

/// 按来源判定当前权威配置是否允许云 TTS（fail-closed：未知来源或未匹配规则一律禁止）。
pub(crate) fn cloud_tts_allowed_for_source(
    cfg: &AnnouncerConfig,
    source_kind: &str,
    source_id: &str,
) -> bool {
    match source_kind {
        "win_notify" => cfg
            .win_notify_apps
            .iter()
            .find(|a| a.app_id == source_id)
            .is_some_and(|a| cfg.win_notify_enabled && a.enabled && a.allow_cloud_tts),
        "hook" => cfg.cli_enabled(source_id),
        "webhook" => cfg.webhook_enabled,
        _ => false,
    }
}

/// Fail-closed：找不到应用规则或未知来源一律禁止云 TTS，强制走本地 SAPI。
fn cloud_tts_allowed(cfg: &AnnouncerConfig, batch: &EventBatch) -> bool {
    cloud_tts_allowed_for_source(cfg, &batch.source_kind, &batch.source_id)
}

impl JarvisRuntime {
    /// 运行时动态门禁（在 `gate_allows` 基础上叠加 PBZ / 联麦 / 录音 / PTT / QA / 音乐 / 静默计划 / 附着失焦隔离）。
    pub(super) fn announcer_runtime_protections_ok(&self, s: &SnapshotStatus) -> Result<(), &'static str> {
        if !self.pbz.try_lock().is_ok_and(|t| !t.boss_active()) {
            return Err("combat_protection");
        }
        if self.qa_in_flight.load(Ordering::Acquire)
            || self.mic_flags.recording.load(Ordering::Acquire)
            || self.mic_flags.ptt_held.load(Ordering::Acquire)
            || self.tts.music_state().is_some_and(|m| !m.paused)
        {
            return Err("announcer_busy");
        }
        if self.proactive_muted(&s.persona_config.proactive, chrono::Local::now().naive_local()) {
            return Err("quiet");
        }
        // 严格区分「真实无游戏」与「游戏仍附着」：绝不放行已附着但失焦的游戏，也不把云鸣潮前台当纯桌面。
        match &s.game_status {
            GameAttachStatus::Attached { .. } => {
                if !self.synthetic
                    && !self
                        .attached_pid
                        .try_read()
                        .is_ok_and(|pid| pid.is_some_and(pbz::foreground))
                {
                    return Err("game_unfocused");
                }
            }
            GameAttachStatus::NoGame => {
                if !self.synthetic && foreground_wuthering_cloud_pid().is_some() {
                    return Err("game_foreground");
                }
            }
            GameAttachStatus::PausedForPvp { .. } => return Err("pvp_protection"),
        }
        Ok(())
    }

    pub(super) fn announcer_gate_ok(&self, s: &SnapshotStatus, expected_revision: u64) -> bool {
        let cfg = &s.announcer.config;
        cfg.revision == expected_revision
            && gate_allows(s, cfg, now_ms()).is_ok()
            && self.announcer_runtime_protections_ok(s).is_ok()
    }

    pub(super) async fn refresh_announcer_snapshot(&self) {
        let state = self.announcer.state();
        let mut snapshot = self.state.write().await;
        if snapshot.announcer != state {
            snapshot.announcer = state.clone();
            let _ = self
                .events_tx
                .send(CoreEvent::AnnouncerStateChanged(Box::new(state)));
        }
    }

    pub(super) fn emit_announcer_state(&self) {
        let state = self.announcer.state();
        let _ = self
            .events_tx
            .send(CoreEvent::AnnouncerStateChanged(Box::new(state)));
    }

    pub(crate) fn announcer_ttl_ms(&self) -> i64 {
        let cfg = self.announcer.lock().config.clone();
        i64::from(cfg.event_ttl_secs) * 1000
    }

    pub(crate) fn announcer_webhook_live_auth(&self) -> Arc<std::sync::RwLock<webhook::LiveWebhookAuth>> {
        Arc::clone(&self.announcer.webhook_live)
    }

    pub(crate) fn announcer_webhook_config(&self) -> (bool, bool, u16, String, u64) {
        let cfg = self.announcer.lock().config.clone();
        (
            cfg.enabled,
            cfg.webhook_enabled,
            cfg.webhook_port,
            cfg.webhook_token,
            cfg.revision,
        )
    }

    pub(crate) async fn announcer_set_webhook_status(&self, status: WebhookStatus) {
        {
            let mut inner = self.announcer.lock();
            if inner.webhook == status {
                return;
            }
            inner.webhook = status;
        }
        self.refresh_announcer_snapshot().await;
    }

    /// 实际发起 TTS 合成前重读同步权威配置，校验代次、batch_id、revision、来源启用状态及云 TTS 权限未被下调。
    pub(crate) fn announcer_pre_tts_policy(
        &self,
        expected_revision: Option<u64>,
        cancel_gen: u64,
        batch_id: Option<u64>,
        source: Option<(&str, &str)>,
        initial_local_tts_only: bool,
        is_test: bool,
    ) -> Option<bool> {
        self.announcer.check_pre_tts_sync(
            expected_revision,
            cancel_gen,
            batch_id,
            source,
            initial_local_tts_only,
            is_test,
        )
    }

    /// 停止伴随会话时同步清空播报队列、递增取消代次并中止在途播报。
    pub(super) async fn announcer_on_session_stopped(&self) {
        self.announcer.bump_cancel_gen();
        {
            let mut inner = self.announcer.lock();
            inner.arbiter.clear();
            inner.active_batch_id = None;
            inner.active_source = None;
            inner.speaking = false;
            inner.subtitle = None;
            self.announcer.sync_policy_snapshot(&inner.config, None);
        }
        self.stop_announcer_voice().await;
        self.refresh_announcer_snapshot().await;
    }

    /// 定向撤销指定来源（如撤权/停用 `win_notify` 时只清系统通知及当前属于该来源的在途/播报任务，
    /// 绝不误清 CLI / Webhook 队列与播报）。
    pub async fn announcer_cancel_source(&self, source_kind: &str, source_id: Option<&str>) {
        let mut should_stop_voice = false;
        {
            let mut inner = self.announcer.lock();
            match source_id {
                Some(id) => inner.arbiter.remove_source(source_kind, id),
                None => inner.arbiter.remove_source_kind(source_kind),
            }
            let active_matches = inner.active_source.as_ref().is_some_and(|(k, id)| {
                k == source_kind && source_id.is_none_or(|target| id == target)
            });
            if active_matches {
                inner.active_batch_id = None;
                inner.active_source = None;
                inner.speaking = false;
                should_stop_voice = true;
                self.announcer.sync_policy_snapshot(&inner.config, None);
                self.announcer.bump_cancel_gen();
            }
        }
        if should_stop_voice {
            self.stop_announcer_voice().await;
        }
        self.refresh_announcer_snapshot().await;
    }

    /// 仅测试/夹具：读取当前配置。
    #[cfg(test)]
    pub(crate) async fn announcer_test_config(&self) -> AnnouncerConfig {
        self.announcer.lock().config.clone()
    }

    /// 仅测试/夹具：直接替换配置（走持久化）。
    #[cfg(test)]
    pub(crate) async fn announcer_test_set_config(&self, cfg: AnnouncerConfig) {
        let _ = self.announcer.persist(&cfg);
        self.announcer.sync_webhook_live(&cfg);
        {
            let mut inner = self.announcer.lock();
            inner.arbiter.set_limits(ArbiterLimits::from_config(&cfg));
            inner.config = cfg;
            self.announcer
                .sync_policy_snapshot(&inner.config, inner.active_batch_id);
        }
        self.refresh_announcer_snapshot().await;
    }

    #[cfg(test)]
    pub(crate) fn announcer_history_snapshot(&self) -> Vec<AnnouncerHistoryItem> {
        self.announcer.lock().history.iter().cloned().collect()
    }

    // ===== 事件接入 =====

    /// 接入统一事件；返回是否真实入队（Queued/Merged）。
    /// - 纯桌面独立模式（`enabled && desktop_mode_enabled && NoGame`）允许脱离语音伴随开麦运行；
    /// - 若携带 `win_guard = Some((expected_policy_gen, app_id, display_name, aumid))`，在最后一次 `.await` 之后、
    ///   与 `arbiter.ingest` 同一把 `inner` 锁内原子复核 `policy_gen` 与正文模式，过期或降级回仅计数直接拒绝，
    ///   绝不写入队列、历史或已观测来源。
    pub(crate) async fn ingest_announcer_event_internal(
        &self,
        event: AnnouncerEvent,
        win_guard: Option<(u64, &str, &str, &str)>,
    ) -> bool {
        let now = now_ms();
        let (running, no_game) = {
            let s = self.state.read().await;
            (s.running, matches!(s.game_status, GameAttachStatus::NoGame))
        };
        let outcome = {
            let mut inner = self.announcer.lock();
            if let Some((expected_policy_gen, app_id, _display_name, _aumid)) = win_guard {
                if self.announcer.win_notify_policy_gen() != expected_policy_gen {
                    return false;
                }
                if !(inner.config.enabled
                    && inner.config.desktop_mode_enabled
                    && inner.config.win_notify_enabled)
                {
                    return false;
                }
                let Some(app) = inner
                    .config
                    .win_notify_apps
                    .iter()
                    .find(|a| a.app_id == app_id && a.enabled)
                else {
                    return false;
                };
                if event.sanitized_snippet.is_some()
                    && app.mode != WinNotifySourceMode::SummaryWithBody
                {
                    return false;
                }
            }
            let standalone_ok = inner.config.enabled && inner.config.desktop_mode_enabled && no_game;
            let master_blocked = event.source_kind != "test"
                && (!inner.config.enabled || (!running && !standalone_ok));
            let source_blocked = match event.source_kind.as_str() {
                "hook" => !inner.config.cli_enabled(&event.source_id),
                "win_notify" => {
                    !inner.config.win_notify_enabled
                        || !inner
                            .config
                            .win_notify_apps
                            .iter()
                            .any(|a| a.app_id == event.source_id && a.enabled)
                }
                "webhook" => !inner.config.webhook_enabled,
                "test" => false,
                _ => true,
            };
            if master_blocked || source_blocked {
                if win_guard.is_some() {
                    return false;
                }
                let category = event.category.as_str();
                // 停用或来源被拒时绝不留存正文摘要。
                inner.history_item(
                    now,
                    &event.source_kind,
                    &event.source_id,
                    category,
                    if master_blocked {
                        "blocked_disabled"
                    } else {
                        "blocked_source"
                    },
                    "",
                    event.simulated,
                    1,
                );
                None
            } else {
                if let Some((_expected_policy_gen, app_id, display_name, aumid)) = win_guard {
                    let diag = &mut inner.win_notify;
                    if let Some(src) = diag.observed_sources.iter_mut().find(|s| s.aumid == aumid) {
                        src.last_seen_ms = now;
                        src.count = src.count.saturating_add(1);
                        if src.display_name.is_empty() && !display_name.is_empty() {
                            src.display_name = display_name.to_string();
                        }
                    } else {
                        diag.observed_sources.push(WinObservedSource {
                            app_id: app_id.to_string(),
                            display_name: display_name.to_string(),
                            aumid: aumid.to_string(),
                            first_seen_ms: now,
                            last_seen_ms: now,
                            count: 1,
                        });
                    }
                }
                let result = inner.arbiter.ingest(event.clone(), now);
                let category = event.category.as_str();
                let snippet = event.sanitized_snippet.clone().unwrap_or_default();
                match result {
                    IngestResult::Queued { merged } => {
                        inner.history_item(
                            now,
                            &event.source_kind,
                            &event.source_id,
                            category,
                            if merged { "merged" } else { "queued" },
                            &snippet,
                            event.simulated,
                            1,
                        );
                        Some(true)
                    }
                    IngestResult::Dropped(reason) => {
                        inner.history_item(
                            now,
                            &event.source_kind,
                            &event.source_id,
                            category,
                            &format!("dropped_{reason}"),
                            &snippet,
                            event.simulated,
                            1,
                        );
                        Some(false)
                    }
                }
            }
        };
        if let Some(queued) = outcome {
            self.emit_announcer_state();
            queued
        } else {
            false
        }
    }

    pub(crate) async fn ingest_announcer_event(&self, event: AnnouncerEvent) -> bool {
        self.ingest_announcer_event_internal(event, None).await
    }

    /// 命名管道消息 → 统一事件（或撤销审批补播）；总开关关闭且非桌面独立运行时直接忽略并丢弃摘要。
    pub(crate) async fn ingest_pipe_message(&self, msg: pipe::PipeMessage) {
        let (running, no_game) = {
            let s = self.state.read().await;
            (s.running, matches!(s.game_status, GameAttachStatus::NoGame))
        };
        {
            let inner = self.announcer.lock();
            let standalone_ok = inner.config.desktop_mode_enabled && no_game;
            if !inner.config.enabled || (!running && !standalone_ok) {
                return;
            }
        }
        let now = now_ms();
        let cli = msg.cli.clone();
        let event_name = hook_install::extract_hook_event_name(&msg.payload);
        if event_name.eq_ignore_ascii_case("SubagentStop") {
            return;
        }
        if hook_install::is_approval_cancel_event(&event_name) {
            let session = hook_install::extract_hook_session_id(&msg.payload);
            let approval = hook_install::extract_hook_approval_id(&msg.payload);
            let allow_unscoped_global = hook_install::is_global_approval_cancel_event(&event_name);
            let mut inner = self.announcer.lock();
            inner.arbiter.cancel_approval_matching_scoped(
                Some("hook"),
                Some(&cli),
                session.as_deref(),
                approval.as_deref(),
                allow_unscoped_global,
            );
        }
        let ttl = self.announcer_ttl_ms();
        let Some(event) = hook_install::hook_payload_to_event(&cli, &msg.payload, now, ttl) else {
            return;
        };
        {
            let mut inner = self.announcer.lock();
            inner.last_cli_event.insert(cli.clone(), now);
            if let Some(entry) = inner.cli_statuses.iter_mut().find(|s| s.cli_id == cli) {
                entry.state = CliSourceState::Receiving;
                entry.detail = "已收到事件".into();
                entry.last_event_at_ms = Some(now);
            }
        }
        self.ingest_announcer_event(event).await;
    }

    // ===== WinRT 通知接入（由桌面宿主调用） =====

    #[allow(dead_code)]
    pub fn announcer_win_notify_policy_gen(&self) -> u64 {
        self.announcer.win_notify_policy_gen()
    }

    /// 原子读取 `(win_notify_policy_gen, win_notify_enabled, config)`，供 WinRT 快照发起前成对捕获。
    #[allow(dead_code)]
    pub fn announcer_win_notify_snapshot_policy(&self) -> (u64, bool, AnnouncerConfig) {
        let inner = self.announcer.lock();
        let policy_gen = self.announcer.win_notify_policy_gen();
        let mut cfg = inner.config.clone();
        cfg.webhook_token.clear();
        (policy_gen, inner.config.win_notify_enabled, cfg)
    }

    #[allow(dead_code)]
    pub fn announcer_win_notify_config(&self) -> (bool, AnnouncerConfig) {
        let (_, enabled, cfg) = self.announcer_win_notify_snapshot_policy();
        (enabled, cfg)
    }

    #[allow(dead_code)]
    pub fn announcer_learn_aumid(&self, app_id: &str, aumid: &str) {
        let mut inner = self.announcer.lock();
        if let Some(app) = inner
            .config
            .win_notify_apps
            .iter_mut()
            .find(|a| a.app_id == app_id)
            && app.learned_aumid.as_deref() != Some(aumid)
        {
            app.learned_aumid = Some(aumid.to_string());
        }
    }

    #[allow(dead_code)]
    pub async fn announcer_set_win_diagnostics(&self, mut diag: WinNotifyDiagnostics) {
        let changed = {
            let mut inner = self.announcer.lock();
            // 真实已观测来源列表只由核心在收到真实通知时维护，宿主上报诊断时不得覆盖。
            diag.observed_sources = inner.win_notify.observed_sources.clone();
            // 自动发现应用清单增量去重合并（保留本会话已发现项，上限 64 条）。
            let mut merged = inner.win_notify.discovered_apps.clone();
            for item in diag.discovered_apps {
                let aumid = item.aumid.trim();
                if aumid.is_empty() {
                    continue;
                }
                if let Some(existing) = merged
                    .iter_mut()
                    .find(|d| d.aumid.eq_ignore_ascii_case(aumid))
                {
                    if existing.display_name.trim().is_empty() && !item.display_name.trim().is_empty() {
                        existing.display_name = item.display_name.trim().to_string();
                    }
                } else if merged.len() < 64 {
                    merged.push(DiscoveredWinApp {
                        aumid: aumid.to_string(),
                        display_name: item.display_name.trim().to_string(),
                    });
                }
            }
            merged.sort_by(|a, b| {
                a.display_name
                    .to_ascii_lowercase()
                    .cmp(&b.display_name.to_ascii_lowercase())
                    .then_with(|| a.aumid.to_ascii_lowercase().cmp(&b.aumid.to_ascii_lowercase()))
            });
            diag.discovered_apps = merged;
            if inner.win_notify == diag {
                false
            } else {
                inner.win_notify = diag;
                true
            }
        };
        if changed {
            self.refresh_announcer_snapshot().await;
        }
    }

    #[allow(dead_code)]
    pub fn announcer_record_observed_source(
        &self,
        app_id: &str,
        display_name: &str,
        aumid: &str,
        now: i64,
    ) {
        let mut inner = self.announcer.lock();
        let diag = &mut inner.win_notify;
        if let Some(src) = diag.observed_sources.iter_mut().find(|s| s.aumid == aumid) {
            src.last_seen_ms = now;
            src.count = src.count.saturating_add(1);
            if src.display_name.is_empty() && !display_name.is_empty() {
                src.display_name = display_name.to_string();
            }
        } else {
            diag.observed_sources.push(WinObservedSource {
                app_id: app_id.to_string(),
                display_name: display_name.to_string(),
                aumid: aumid.to_string(),
                first_seen_ms: now,
                last_seen_ms: now,
                count: 1,
            });
        }
    }

    #[allow(dead_code)]
    pub fn announcer_take_win_baseline_rebuild(&self) -> bool {
        let mut inner = self.announcer.lock();
        std::mem::take(&mut inner.win_baseline_rebuild)
    }

    #[allow(dead_code)]
    pub fn announcer_mark_win_baseline_rebuild(&self) {
        self.announcer.lock().win_baseline_rebuild = true;
    }

    /// 来自桌面通知监听器的已过滤事件（带策略代次核验）：
    /// 仅当 `expected_policy_gen == current_win_notify_policy_gen()` 且来源启用时才入队，否则静默丢弃；
    /// 未知或仅计数来源强行丢弃正文（fail-closed）。
    #[allow(clippy::too_many_arguments)]
    #[allow(dead_code)]
    pub async fn announcer_ingest_win_notify_guarded(
        &self,
        expected_policy_gen: u64,
        app_id: &str,
        aumid: &str,
        display_name: &str,
        notification_id: &str,
        creation_ticks: i64,
        snippet: Option<String>,
    ) -> bool {
        let allow_body = {
            let inner = self.announcer.lock();
            if self.announcer.win_notify_policy_gen() != expected_policy_gen {
                return false;
            }
            if !(inner.config.enabled
                && inner.config.desktop_mode_enabled
                && inner.config.win_notify_enabled)
            {
                return false;
            }
            let Some(app) = inner
                .config
                .win_notify_apps
                .iter()
                .find(|a| a.app_id == app_id && a.enabled)
            else {
                return false;
            };
            app.mode == WinNotifySourceMode::SummaryWithBody
        };
        let sanitized = if allow_body {
            snippet.and_then(|s| phrase::sanitize_snippet(&s, phrase::MAX_SNIPPET_CHARS))
        } else {
            None
        };
        let now = now_ms();
        let ttl = self.announcer_ttl_ms();
        let category = if app_id.starts_with("Weixin") || app_id.contains("Teams") {
            AnnouncerCategory::ImNotice
        } else {
            AnnouncerCategory::SystemNotice
        };
        let event = AnnouncerEvent {
            source_kind: "win_notify".into(),
            source_id: app_id.to_string(),
            event_id: format!("win:{aumid}:{notification_id}:{creation_ticks}"),
            session_id: None,
            turn_id: None,
            approval_id: None,
            category,
            created_at_ms: now,
            expires_at_ms: now.saturating_add(ttl),
            project_hint: None,
            sanitized_snippet: sanitized,
            simulated: false,
        };
        // 龙娘 Phase 7 #1：把 expected_policy_gen 传入 ingest_announcer_event_internal，
        // 在最后一次 `.await` 之后、与 `arbiter.ingest` 同一把 `inner` 锁内复核策略代次与正文模式，
        // 并返回真实入队结果 bool。
        self.ingest_announcer_event_internal(
            event,
            Some((expected_policy_gen, app_id, display_name, aumid)),
        )
        .await
    }

    /// 兼容核心单测入口：使用当前最新策略代次提交过滤后的桌面通知事件。
    #[allow(clippy::too_many_arguments)]
    #[allow(dead_code)]
    pub async fn announcer_ingest_win_notify(
        &self,
        app_id: &str,
        aumid: &str,
        display_name: &str,
        notification_id: &str,
        creation_ticks: i64,
        snippet: Option<String>,
    ) {
        let policy_gen = self.announcer.win_notify_policy_gen();
        let _ = self
            .announcer_ingest_win_notify_guarded(
                policy_gen,
                app_id,
                aumid,
                display_name,
                notification_id,
                creation_ticks,
                snippet,
            )
            .await;
    }

    /// 查询播报官后台管线是否已启动（受管桥接模式下应保持 `false`）。
    pub fn announcer_background_started(&self) -> bool {
        self.announcer
            .background_started
            .load(Ordering::Acquire)
    }

    // ===== 仲裁播报闭环 =====

    pub(super) fn spawn_announcer(&self) {
        if self
            .announcer
            .background_started
            .swap(true, Ordering::AcqRel)
        {
            return;
        }
        let rt = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(250));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                rt.tick_announcer().await;
            }
        });
        webhook::spawn_supervisor(self.clone());
        #[cfg(windows)]
        {
            let rt = self.clone();
            let handle = tokio::runtime::Handle::current();
            let name = pipe::pipe_name();
            std::thread::Builder::new()
                .name("announcer-pipe".into())
                .spawn(move || {
                    pipe::serve(name, move |msg| {
                        let rt = rt.clone();
                        handle.spawn(async move {
                            rt.ingest_pipe_message(msg).await;
                        });
                    });
                })
                .ok();
        }
    }

    pub(crate) async fn tick_announcer(&self) {
        let now = now_ms();
        let input = if self.synthetic {
            input::DesktopInput::default()
        } else {
            input::probe()
        };
        let s = self.state.read().await.clone();
        if self.announcer_runtime_protections_ok(&s).is_err() || !self.announcer_channel_idle(&s) {
            self.announcer.lock().arbiter.expire(now);
            return;
        }
        let cancel_gen = self.announcer.cancel_gen();
        let drained = {
            let mut inner = self.announcer.lock();
            if inner.speaking {
                return;
            }
            if gate_allows(&s, &inner.config, now).is_err() {
                inner.arbiter.expire(now);
                return;
            }
            let prev_last_spoken = inner.arbiter.last_spoken_at_ms();
            let idle_pause = inner.arbiter.limits().idle_pause_ms;
            let batch = inner
                .arbiter
                .drain(now, input.user_active(idle_pause), input.locked);
            if let Some(b) = batch {
                if !source_batch_still_allowed(&inner.config, &b) {
                    inner.arbiter.restore_last_spoken(prev_last_spoken);
                    None
                } else {
                    let batch_id = inner.next_seq();
                    inner.speaking = true;
                    inner.active_batch_id = Some(batch_id);
                    inner.active_source = Some((b.source_kind.clone(), b.source_id.clone()));
                    self.announcer
                        .sync_policy_snapshot(&inner.config, inner.active_batch_id);
                    let rev = inner.config.revision;
                    inner.history_item(
                        now,
                        &b.source_kind,
                        &b.source_id,
                        b.category.as_str(),
                        if b.reminder { "queued_reminder" } else { "ready" },
                        b.snippet().unwrap_or(""),
                        b.simulated,
                        b.count,
                    );
                    Some((b, batch_id, rev, prev_last_spoken))
                }
            } else {
                None
            }
        };
        let Some((batch, batch_id, revision, prev_last_spoken)) = drained else {
            return;
        };
        self.emit_announcer_state();
        let rt = self.clone();
        tokio::spawn(async move {
            rt.deliver_announcer_batch(batch, batch_id, revision, cancel_gen, prev_last_spoken)
                .await;
        });
    }

    async fn deliver_announcer_batch(
        &self,
        batch: EventBatch,
        batch_id: u64,
        revision: u64,
        cancel_gen: u64,
        prev_last_spoken: Option<i64>,
    ) {
        let now = now_ms();
        let (cfg, api) = {
            let s = self.state.read().await;
            (s.announcer.config.clone(), s.advanced_settings.api.clone())
        };
        let display = source_display_name(&cfg, &batch.source_kind, &batch.source_id);
        let verbosity = cfg.effective_verbosity(now);

        let check_all = |s: &SnapshotStatus| -> bool {
            self.announcer.cancel_gen() == cancel_gen
                && self.announcer_gate_ok(s, revision)
                && source_batch_still_allowed(&s.announcer.config, &batch)
                && (self.synthetic || !input::probe().locked)
        };

        // 第 2 次门禁：调模型前绑定来源授权、取消代次、revision 与锁屏。
        let gate_ok = {
            let s = self.state.read().await;
            check_all(&s)
        };
        if !gate_ok {
            self.announcer_abort_batch(&batch, batch_id, "cancelled_gate", prev_last_spoken);
            return;
        }

        // 外部 simulated 事件严禁绕过正常长度限制与脱敏模板。
        let line = if batch.simulated {
            if batch.source_kind == "test" {
                batch
                    .snippet()
                    .and_then(|s| phrase::sanitize_snippet(s, phrase::MAX_SPOKEN_CHARS))
                    .unwrap_or_else(|| phrase::template_line(&batch, &display, verbosity, true))
            } else {
                phrase::template_line(&batch, &display, verbosity, true)
            }
        } else {
            let mut line = None;
            if cloud_summary_allowed(&cfg, &batch) {
                let prompt = phrase::fast_model_prompt(&batch, &display, verbosity);
                // P0-4：先注册/enable cancel_notify 等待器再复核 cancel_gen，彻底消除漏通知竞态窗口。
                let cancel_wait = self.announcer.cancel_notify.notified();
                tokio::pin!(cancel_wait);
                cancel_wait.as_mut().enable();
                if self.announcer.cancel_gen() != cancel_gen {
                    self.announcer_abort_batch(
                        &batch,
                        batch_id,
                        "cancelled_revoked",
                        prev_last_spoken,
                    );
                    return;
                }
                let model_res = tokio::select! {
                    res = super::proactive::short_line_announcer(&api, prompt) => Some(res),
                    _ = &mut cancel_wait => None,
                };
                match model_res {
                    None => {
                        self.announcer_abort_batch(
                            &batch,
                            batch_id,
                            "cancelled_revoked",
                            prev_last_spoken,
                        );
                        return;
                    }
                    Some(Some(raw)) => {
                        line = phrase::validate_fast_line(&raw);
                    }
                    Some(None) => {}
                }
            }
            line.unwrap_or_else(|| phrase::template_line(&batch, &display, verbosity, false))
        };

        // 第 3 次门禁：模型返回后 / 合成 TTS 前再次核验全部授权、取消代次与锁屏。
        let gate_ok = {
            let s = self.state.read().await;
            check_all(&s)
        };
        if !gate_ok {
            self.announcer_abort_batch(&batch, batch_id, "cancelled_gate", prev_last_spoken);
            return;
        }

        let playback_id = {
            let mut inner = self.announcer.lock();
            let seq = inner.next_seq();
            format!("announcer-{seq}-{now}")
        };
        let local_tts_only = !cloud_tts_allowed(&cfg, &batch);
        let outcome = self
            .speak_announcer_text(
                &line,
                &playback_id,
                revision,
                cancel_gen,
                Some(batch_id),
                local_tts_only,
                (&batch.source_kind, &batch.source_id),
            )
            .await;
        let spoken = matches!(outcome, super::speech::AnnouncerSpeakOutcome::Played);
        {
            let mut inner = self.announcer.lock();
            // P0-4：仅当本批次仍是当前活跃批次时才清理活跃槽与恢复冷却，绝不误清已进场的新批次。
            if inner.active_batch_id == Some(batch_id) {
                inner.speaking = false;
                inner.active_batch_id = None;
                inner.active_source = None;
                self.announcer.sync_policy_snapshot(&inner.config, None);
                if spoken {
                    inner.arbiter.mark_spoken(now_ms());
                } else {
                    inner.arbiter.restore_last_spoken(prev_last_spoken);
                }
            }
            let action = match outcome {
                super::speech::AnnouncerSpeakOutcome::Played => "spoken",
                super::speech::AnnouncerSpeakOutcome::Busy => "cancelled_busy",
                super::speech::AnnouncerSpeakOutcome::Cancelled => "cancelled",
                super::speech::AnnouncerSpeakOutcome::Failed => "failed_tts",
            };
            inner.history_item(
                now_ms(),
                &batch.source_kind,
                &batch.source_id,
                batch.category.as_str(),
                action,
                &line,
                batch.simulated,
                batch.count,
            );
            if spoken {
                inner.last_spoken = Some(AnnouncerSpokenInfo {
                    playback_id: playback_id.clone(),
                    at_ms: now_ms(),
                    source_kind: batch.source_kind.clone(),
                    source_id: batch.source_id.clone(),
                    category: batch.category.as_str().into(),
                    text: line.clone(),
                    simulated: batch.simulated,
                });
            }
        }
        self.refresh_announcer_snapshot().await;
    }

    fn announcer_abort_batch(
        &self,
        batch: &EventBatch,
        batch_id: u64,
        action: &str,
        prev_last_spoken: Option<i64>,
    ) {
        let mut inner = self.announcer.lock();
        if inner.active_batch_id == Some(batch_id) {
            inner.speaking = false;
            inner.active_batch_id = None;
            inner.active_source = None;
            self.announcer.sync_policy_snapshot(&inner.config, None);
            inner.arbiter.restore_last_spoken(prev_last_spoken);
        }
        inner.history_item(
            now_ms(),
            &batch.source_kind,
            &batch.source_id,
            batch.category.as_str(),
            action,
            "",
            batch.simulated,
            batch.count,
        );
        drop(inner);
        self.emit_announcer_state();
    }

    pub(super) fn announcer_playback_started(&self, playback_id: &str, text: &str) {
        let mut inner = self.announcer.lock();
        inner.subtitle = Some(AnnouncerSubtitle {
            playback_id: playback_id.to_string(),
            text: text.to_string(),
        });
        drop(inner);
        self.emit_announcer_state();
    }

    /// 只清理匹配的播放 ID，避免旧播放的收尾误清掉新字幕。
    pub(super) fn announcer_playback_finished(&self, playback_id: &str) {
        let mut inner = self.announcer.lock();
        let matched = inner
            .subtitle
            .as_ref()
            .is_some_and(|s| s.playback_id == playback_id);
        if matched {
            inner.subtitle = None;
        }
        drop(inner);
        if matched {
            self.emit_announcer_state();
        }
    }

    /// F9 / 打断 / 停伴随 / 撤权时同步清理字幕。
    pub(super) fn announcer_clear_subtitle(&self) {
        let mut inner = self.announcer.lock();
        let had = inner.subtitle.take().is_some();
        inner.speaking = false;
        inner.active_batch_id = None;
        inner.active_source = None;
        self.announcer.sync_policy_snapshot(&inner.config, None);
        drop(inner);
        if had {
            self.emit_announcer_state();
        }
    }

    /// 停止当前正在播放的播报（仅当播报器自己是当前发声者时）；
    /// 严禁调用 `tts.stop_now()`（会把 BGM 一并停掉），仅通过 `stop_generation` 停当前播报音轨。
    pub(super) async fn stop_announcer_voice(&self) {
        let id = self.announcer_speech_generation.swap(0, Ordering::AcqRel);
        let play_gen = self.announcer_play_gen.swap(0, Ordering::AcqRel);
        self.announcer_clear_subtitle();
        if id == 0 {
            if play_gen != 0 {
                let _ = self.tts.stop_generation(play_gen);
            }
            return;
        }
        let next = id.wrapping_add(1);
        if self
            .speech_generation
            .compare_exchange(id, next, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        self.mic_flags
            .suppress_auto_vad
            .store(false, Ordering::Relaxed);
        if play_gen != 0 {
            let _ = self.tts.stop_generation(play_gen);
        }
        self.tts.set_music_volume(1.0);
        let rt = self.clone();
        tokio::spawn(async move { rt.finish_speech_interrupt(next).await });
    }

    // ===== 窄命令处理 =====

    pub(super) async fn handle_announcer_command(
        &self,
        cmd: CoreCommand,
    ) -> Result<SnapshotStatus, &'static str> {
        match cmd {
            CoreCommand::AnnouncerGetState => {
                self.refresh_cli_statuses_and_publish().await;
                self.refresh_announcer_snapshot().await;
                Ok(self.state.read().await.clone())
            }
            CoreCommand::AnnouncerUpdateConfig {
                expected_revision,
                patch,
            } => {
                self.announcer_update_config(expected_revision, &patch)
                    .await?;
                Ok(self.state.read().await.clone())
            }
            CoreCommand::AnnouncerPreviewHookInstall { cli_id } => {
                if !ANNOUNCER_CLI_IDS.contains(&cli_id.as_str()) {
                    return Err("announcer_unknown_cli");
                }
                let (home, relay) = {
                    let inner = self.announcer.lock();
                    (inner.home_dir.clone(), inner.relay_path.clone())
                };
                let plan = hook_install::preview_plan(&cli_id, &home, &relay);
                let preview = plan.preview;
                {
                    let mut inner = self.announcer.lock();
                    if let Some(receipt) = plan.receipt {
                        inner.hook_preview_receipts.insert(cli_id.clone(), receipt);
                    } else {
                        inner.hook_preview_receipts.remove(&cli_id);
                    }
                    inner.hook_previews.retain(|p| p.cli_id != cli_id);
                    inner.hook_previews.push(preview.clone());
                    inner.set_cli_state(
                        &cli_id,
                        preview.state,
                        preview
                            .error
                            .clone()
                            .unwrap_or_else(|| "已生成预览".into()),
                    );
                    let now = now_ms();
                    inner
                        .hook_results
                        .retain(|r| !(r.cli_id == cli_id && r.action == "preview"));
                    inner.hook_results.push(HookInstallResult {
                        cli_id: cli_id.clone(),
                        action: "preview".into(),
                        ok: preview.can_apply,
                        changed: preview.files.iter().any(|f| f.changed),
                        message: preview
                            .error
                            .clone()
                            .unwrap_or_else(|| "预览已生成".into()),
                        state: preview.state,
                        at_ms: now,
                    });
                }
                self.refresh_announcer_snapshot().await;
                Ok(self.state.read().await.clone())
            }
            CoreCommand::AnnouncerApplyHookInstall { cli_id, preview_id } => {
                if !ANNOUNCER_CLI_IDS.contains(&cli_id.as_str()) {
                    return Err("announcer_unknown_cli");
                }
                let requested_id = preview_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);
                // 一次性校验并消费匹配的 preview_id：不匹配旧 ID 拒绝且不消费新凭据，匹配则原子取出一次性消费。
                let (home, relay, consumed_receipt) = {
                    let mut inner = self.announcer.lock();
                    let home = inner.home_dir.clone();
                    let relay = inner.relay_path.clone();
                    let receipt = match requested_id.as_deref() {
                        Some(req_id) => {
                            let matches_current = inner
                                .hook_preview_receipts
                                .get(&cli_id)
                                .is_some_and(|r| r.preview_id == req_id);
                            if matches_current {
                                inner.hook_preview_receipts.remove(&cli_id)
                            } else {
                                // 传了旧/错误 preview_id：保留当前最新凭据（供正确凭据使用），把当前凭据副本传给校验函数以返回 preview_stale。
                                inner.hook_preview_receipts.get(&cli_id).cloned()
                            }
                        }
                        None => None,
                    };
                    (home, relay, receipt)
                };
                let cid = cli_id.clone();
                let outcome = tokio::task::spawn_blocking(move || {
                    hook_install::apply_with_receipt(
                        &cid,
                        &home,
                        &relay,
                        requested_id.as_deref(),
                        consumed_receipt.as_ref(),
                    )
                })
                .await
                .map_err(|_| "announcer_install_failed")?;
                self.store_hook_outcome(&cli_id, "apply", outcome).await;
                Ok(self.state.read().await.clone())
            }
            CoreCommand::AnnouncerRemoveHookInstall { cli_id } => {
                if !ANNOUNCER_CLI_IDS.contains(&cli_id.as_str()) {
                    return Err("announcer_unknown_cli");
                }
                let (home, relay) = {
                    let inner = self.announcer.lock();
                    (inner.home_dir.clone(), inner.relay_path.clone())
                };
                let cid = cli_id.clone();
                let outcome = tokio::task::spawn_blocking(move || {
                    hook_install::remove(&cid, &home, &relay)
                })
                .await
                .map_err(|_| "announcer_remove_failed")?;
                {
                    let mut inner = self.announcer.lock();
                    inner.hook_preview_receipts.remove(&cli_id);
                }
                self.store_hook_outcome(&cli_id, "remove", outcome).await;
                Ok(self.state.read().await.clone())
            }
            CoreCommand::AnnouncerRequestWinNotifyAccess
            | CoreCommand::AnnouncerRunWinNotifyDiagnostics => {
                {
                    let mut inner = self.announcer.lock();
                    if inner.win_notify.permission == "unknown"
                        || inner.win_notify.detail.is_empty()
                    {
                        inner.win_notify.detail =
                            "桌面端宿主将执行 WinRT UserNotificationListener 权限请求与诊断。"
                                .into();
                    }
                }
                self.refresh_announcer_snapshot().await;
                Ok(self.state.read().await.clone())
            }
            CoreCommand::AnnouncerTestSpeak {
                sample_kind,
                text_override,
            } => {
                self.announcer_test_speak(&sample_kind, text_override.as_deref())
                    .await?;
                Ok(self.state.read().await.clone())
            }
            CoreCommand::AnnouncerClearQueue => {
                self.announcer.bump_cancel_gen();
                {
                    let mut inner = self.announcer.lock();
                    inner.arbiter.clear();
                    inner.active_batch_id = None;
                    inner.active_source = None;
                    inner.speaking = false;
                    inner.history_item(
                        now_ms(),
                        "control",
                        "clear_queue",
                        "system_notice",
                        "cleared",
                        "",
                        false,
                        0,
                    );
                }
                self.stop_announcer_voice().await;
                self.refresh_announcer_snapshot().await;
                Ok(self.state.read().await.clone())
            }
            _ => Err("announcer_invalid_command"),
        }
    }

    async fn refresh_cli_statuses_and_publish(&self) {
        let mut inner = self.announcer.lock();
        let relay = inner.relay_path.clone();
        inner.refresh_cli_statuses(&relay);
    }

    async fn store_hook_outcome(&self, cli_id: &str, action: &str, outcome: HookApplyOutcome) {
        let now = now_ms();
        {
            let mut inner = self.announcer.lock();
            // P0-8 体验优化：旧/过期 preview_id 被拒时保留当前已展示的新预览，不被回退覆盖。
            if !(action == "apply" && !outcome.ok && outcome.message == "preview_stale") {
                inner.hook_previews.retain(|p| p.cli_id != cli_id);
                inner.hook_previews.push(outcome.preview.clone());
            }
            inner
                .hook_results
                .retain(|r| !(r.cli_id == cli_id && r.action == action));
            inner.hook_results.push(HookInstallResult {
                cli_id: cli_id.to_string(),
                action: action.into(),
                ok: outcome.ok,
                changed: outcome.changed,
                message: outcome.message.clone(),
                state: outcome.preview.state,
                at_ms: now,
            });
            if !outcome.ok {
                inner.last_error = Some(outcome.message.clone());
            }
            let relay = inner.relay_path.clone();
            inner.refresh_cli_statuses(&relay);
        }
        self.refresh_announcer_snapshot().await;
    }

    async fn announcer_update_config(
        &self,
        expected_revision: u64,
        patch: &serde_json::Value,
    ) -> Result<(), &'static str> {
        let now = now_ms();
        let mut stop_voice = false;
        let mut bump_cancel = false;
        let next_cfg = {
            let mut inner = self.announcer.lock();
            if inner.config.revision != expected_revision {
                return Err("revision_conflict");
            }
            let next = config::apply_patch(&inner.config, patch)?;
            // 先落盘，成功后才替换内存（失败即回滚，不假报成功）。
            if self.announcer.persist(&next).is_err() {
                inner.last_error = Some("persist_failed".into());
                return Err("persist_failed");
            }
            let old = std::mem::replace(&mut inner.config, next.clone());
            // P1-3：在同步临界区内立即递增 win_notify_policy_gen，消除轮询间隙快关快开与异步快照竞态。
            if win_notify_policy_changed(&old, &next) {
                self.announcer.bump_win_notify_policy_gen();
            }
            // P1-5：提交成功瞬间同步刷新共享 Webhook 鉴权槽（零 400ms 延迟窗口）。
            self.announcer.sync_webhook_live(&next);
            inner.arbiter.set_limits(ArbiterLimits::from_config(&next));
            // 同步更新 webhook 配置视图（即使尚未启服，也不滞后）。
            inner.webhook.enabled = next.webhook_enabled;
            inner.webhook.port = next.webhook_port;
            inner.webhook.token_configured = !next.webhook_token.trim().is_empty();
            inner.webhook.url = if next.webhook_port != 0 {
                format!("http://127.0.0.1:{}{}", next.webhook_port, webhook::WEBHOOK_PATH)
            } else {
                String::new()
            };

            let mut invalidated_sources: Vec<(&'static str, String)> = Vec::new();
            // 收集被关闭、被删除、从 SummaryWithBody 降回 SourceCountOnly，或云摘要/云 TTS 权限下调的应用。
            for prev_app in &old.win_notify_apps {
                let next_app = next
                    .win_notify_apps
                    .iter()
                    .find(|a| a.app_id == prev_app.app_id);
                let cloud_downgraded = next_app.is_some_and(|a| {
                    (prev_app.allow_cloud_summary && !a.allow_cloud_summary)
                        || (prev_app.allow_cloud_tts && !a.allow_cloud_tts)
                });
                let revoked = match next_app {
                    None => true,
                    Some(a) => {
                        !a.enabled
                            || (prev_app.mode == WinNotifySourceMode::SummaryWithBody
                                && a.mode != WinNotifySourceMode::SummaryWithBody)
                            || cloud_downgraded
                    }
                };
                if revoked {
                    inner.arbiter.remove_source("win_notify", &prev_app.app_id);
                    invalidated_sources.push(("win_notify", prev_app.app_id.clone()));
                    if cloud_downgraded {
                        bump_cancel = true;
                    }
                }
            }
            if old.use_fast_model && !next.use_fast_model {
                bump_cancel = true;
            }
            for app in &next.win_notify_apps {
                if !app.enabled {
                    inner.arbiter.remove_source("win_notify", &app.app_id);
                    invalidated_sources.push(("win_notify", app.app_id.clone()));
                }
            }
            if !next.win_notify_enabled {
                inner.arbiter.remove_source_kind("win_notify");
            }
            if old.win_notify_enabled && !next.win_notify_enabled {
                inner.win_baseline_rebuild = true;
            }
            for cli in &next.cli_sources {
                if !cli.enabled {
                    inner.arbiter.remove_source("hook", &cli.cli_id);
                    invalidated_sources.push(("hook", cli.cli_id.clone()));
                }
            }
            if !next.webhook_enabled {
                inner.arbiter.remove_source_kind("webhook");
            }

            // 如果当前在途/播报批次归属上述失效或权限下调来源，立即作废取消代次并停播。
            if let Some((ref ak, ref aid)) = inner.active_source {
                let active_invalid = (ak == "win_notify" && !next.win_notify_enabled)
                    || (ak == "webhook" && !next.webhook_enabled)
                    || invalidated_sources
                        .iter()
                        .any(|(k, id)| k == ak && id == aid);
                if active_invalid {
                    inner.active_batch_id = None;
                    inner.active_source = None;
                    inner.speaking = false;
                    stop_voice = true;
                    bump_cancel = true;
                }
            }
            // P0-4：在任何 `.await` 之前同步判定全局禁播/权限下调并立刻递增 cancel_gen + 刷新同步策略快照，
            // 绝不留出 await 前的并发竞态窗口。
            let global_disallowed_by_cfg = !next.enabled
                || !next.desktop_mode_enabled
                || next.verbosity == AnnouncerVerbosity::Muted
                || next.quiet_active(now);
            if global_disallowed_by_cfg {
                inner.arbiter.clear();
                inner.active_batch_id = None;
                inner.active_source = None;
                inner.speaking = false;
                stop_voice = true;
                bump_cancel = true;
            }
            inner.last_error = None;
            self.announcer
                .sync_policy_snapshot(&inner.config, inner.active_batch_id);
            if bump_cancel {
                self.announcer.bump_cancel_gen();
                bump_cancel = false;
            }
            next
        };

        // P0-3：使用已提交的新配置 `next_cfg` 复核完整快照门禁（含 running / PvP / 战斗等运行态）。
        let still_allowed = {
            let s = self.state.read().await;
            gate_allows(&s, &next_cfg, now).is_ok()
        };
        if !still_allowed {
            let mut inner = self.announcer.lock();
            inner.arbiter.clear();
            inner.active_batch_id = None;
            inner.active_source = None;
            inner.speaking = false;
            self.announcer.sync_policy_snapshot(&inner.config, None);
            self.announcer.bump_cancel_gen();
            stop_voice = true;
        }
        let _ = bump_cancel;
        if stop_voice {
            self.stop_announcer_voice().await;
        }
        self.refresh_announcer_snapshot().await;
        Ok(())
    }

    async fn announcer_test_speak(
        &self,
        sample_kind: &str,
        text_override: Option<&str>,
    ) -> Result<(), &'static str> {
        let now = now_ms();
        {
            let s = self.state.read().await;
            test_gate_allows(&s, now)?;
            if !self.announcer_channel_idle(&s) {
                return Err("announcer_busy");
            }
        }
        let line = match text_override.and_then(|t| phrase::sanitize_snippet(t, 36)) {
            Some(t) => t,
            None => match sample_kind {
                "approval" => "测试播报：审批请求在等你确认。".to_string(),
                "failure" => "测试播报：任务执行出错了。".to_string(),
                "task_done" => "测试播报：任务已经完成。".to_string(),
                "im" => "测试播报：微信来了两条新消息。".to_string(),
                _ => "测试播报：有一条新提醒。".to_string(),
            },
        };
        let cancel_gen = self.announcer.cancel_gen();
        let (batch_id, playback_id) = {
            let mut inner = self.announcer.lock();
            if inner.speaking {
                return Err("announcer_busy");
            }
            let batch_id = inner.next_seq();
            inner.speaking = true;
            inner.active_batch_id = Some(batch_id);
            inner.active_source = Some(("test".into(), "test_speak".into()));
            self.announcer
                .sync_policy_snapshot(&inner.config, inner.active_batch_id);
            let seq = inner.next_seq();
            (batch_id, format!("announcer-test-{seq}-{now}"))
        };
        let rt = self.clone();
        let line_for_task = line.clone();
        let playback_for_task = playback_id.clone();
        tokio::spawn(async move {
            let revision = rt.announcer.lock().config.revision;
            let outcome = rt
                .speak_announcer_text_test(
                    &line_for_task,
                    &playback_for_task,
                    revision,
                    cancel_gen,
                    Some(batch_id),
                )
                .await;
            {
                let mut inner = rt.announcer.lock();
                if inner.active_batch_id == Some(batch_id) {
                    inner.speaking = false;
                    inner.active_batch_id = None;
                    inner.active_source = None;
                    rt.announcer.sync_policy_snapshot(&inner.config, None);
                }
                let action = match outcome {
                    super::speech::AnnouncerSpeakOutcome::Played => "test_spoken",
                    super::speech::AnnouncerSpeakOutcome::Busy => "cancelled_busy",
                    super::speech::AnnouncerSpeakOutcome::Cancelled => "cancelled",
                    super::speech::AnnouncerSpeakOutcome::Failed => "failed_tts",
                };
                inner.history_item(
                    now_ms(),
                    "test",
                    "test_speak",
                    "system_notice",
                    action,
                    &line_for_task,
                    true,
                    1,
                );
                if action == "test_spoken" {
                    inner.last_spoken = Some(AnnouncerSpokenInfo {
                        playback_id: playback_for_task.clone(),
                        at_ms: now_ms(),
                        source_kind: "test".into(),
                        source_id: "test_speak".into(),
                        category: "system_notice".into(),
                        text: line_for_task.clone(),
                        simulated: true,
                    });
                }
            }
            rt.refresh_announcer_snapshot().await;
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{AnnouncerVerbosity, GameAttachStatus, WinNotifySourceMode};

    fn ev(source: &str, category: AnnouncerCategory, now: i64) -> AnnouncerEvent {
        AnnouncerEvent {
            source_kind: "hook".into(),
            source_id: source.into(),
            event_id: format!("e-{now}"),
            session_id: Some("s1".into()),
            turn_id: None,
            approval_id: None,
            category,
            created_at_ms: now,
            expires_at_ms: now + 120_000,
            project_hint: None,
            sanitized_snippet: Some("任务 验证码 123456".into()),
            simulated: false,
        }
    }

    #[tokio::test]
    async fn update_config_optimistic_lock_and_persistence_rollback() {
        let rt = JarvisRuntime::new_synthetic();
        // P0-6：统一乐观锁错误码为 revision_conflict。
        assert_eq!(
            rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
                expected_revision: 99,
                patch: serde_json::json!({"enabled": true}),
            })
            .await
            .unwrap_err(),
            "revision_conflict"
        );
        let snap = rt
            .handle_command(CoreCommand::AnnouncerUpdateConfig {
                expected_revision: 0,
                patch: serde_json::json!({"enabled": true, "desktop_mode_enabled": true}),
            })
            .await
            .unwrap();
        assert_eq!(snap.announcer.revision, 1);
        assert!(snap.announcer.config.enabled);
        assert_eq!(snap.announcer.config.revision, 1);
        // 旧 revision 再次提交冲突。
        assert_eq!(
            rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
                expected_revision: 0,
                patch: serde_json::json!({"verbosity": "brief"}),
            })
            .await
            .unwrap_err(),
            "revision_conflict"
        );
        // 非法补丁不改状态。
        assert_eq!(
            rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
                expected_revision: 1,
                patch: serde_json::json!({"webhook_port": 0}),
            })
            .await
            .unwrap_err(),
            "announcer_invalid_port"
        );
        assert_eq!(rt.announcer_test_config().await.revision, 1);
    }

    #[tokio::test]
    async fn update_config_uses_next_config_for_still_allowed_without_stale_clearing() {
        let rt = JarvisRuntime::new_synthetic();
        {
            let mut s = rt.state.write().await;
            s.running = true;
        }
        // 1) 从关闭切换到开启时，不应按旧配置误清队列。
        let now = now_ms();
        {
            let mut inner = rt.announcer.lock();
            inner.arbiter.ingest(ev("codex", AnnouncerCategory::TaskDone, now), now);
        }
        let snap = rt
            .handle_command(CoreCommand::AnnouncerUpdateConfig {
                expected_revision: 0,
                patch: serde_json::json!({"enabled": true, "desktop_mode_enabled": true}),
            })
            .await
            .unwrap();
        assert_eq!(snap.announcer.queue_len, 1, "开启总开关时绝不应误清队列");

        // 2) 关闭总开关时必须立即清队并递增取消代次。
        let cg_before = rt.announcer.cancel_gen();
        let snap2 = rt
            .handle_command(CoreCommand::AnnouncerUpdateConfig {
                expected_revision: 1,
                patch: serde_json::json!({"enabled": false}),
            })
            .await
            .unwrap();
        assert_eq!(snap2.announcer.queue_len, 0, "关闭总开关必须立即清队");
        assert!(rt.announcer.cancel_gen() > cg_before);

        // 3) 切到 muted / 设置 quiet_until 时也必须立即清队。
        rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
            expected_revision: 2,
            patch: serde_json::json!({"enabled": true, "desktop_mode_enabled": true}),
        })
        .await
        .unwrap();
        rt.ingest_announcer_event(ev("codex", AnnouncerCategory::TaskDone, now))
            .await;
        assert_eq!(rt.announcer.state().queue_len, 1);
        let snap3 = rt
            .handle_command(CoreCommand::AnnouncerUpdateConfig {
                expected_revision: 3,
                patch: serde_json::json!({"verbosity": "muted"}),
            })
            .await
            .unwrap();
        assert_eq!(snap3.announcer.queue_len, 0);
    }

    #[tokio::test]
    async fn webhook_token_never_leaks_in_snapshot_or_events_and_is_preserved_on_empty_patch() {
        let rt = JarvisRuntime::new_synthetic();
        let mut rx = rt.subscribe();
        let token = "secret-webhook-token-never-leak-1234";
        let snap = rt
            .handle_command(CoreCommand::AnnouncerUpdateConfig {
                expected_revision: 0,
                patch: serde_json::json!({"webhook_token": token}),
            })
            .await
            .unwrap();
        assert!(snap.announcer.config.webhook_token.is_empty());
        assert!(snap.announcer.webhook.token_configured);
        assert!(!serde_json::to_string(&snap).unwrap().contains(token));
        // 事件总线同样不含明文 token。
        while let Ok(ev) = rx.try_recv() {
            let serialized = serde_json::to_string(&ev).unwrap();
            assert!(!serialized.contains(token), "CoreEvent 不得泄露明文 webhook_token");
        }
        // 更新其它字段不传或传空 token，原 token 必须保留。
        let snap2 = rt
            .handle_command(CoreCommand::AnnouncerUpdateConfig {
                expected_revision: 1,
                patch: serde_json::json!({"cooldown_secs": 15, "webhook_token": ""}),
            })
            .await
            .unwrap();
        assert!(snap2.announcer.config.webhook_token.is_empty());
        assert!(snap2.announcer.webhook.token_configured);
        assert_eq!(rt.announcer_test_config().await.webhook_token, token);
    }

    #[tokio::test]
    async fn update_config_rolls_back_when_disk_write_fails() {
        let dir = std::env::temp_dir().join(format!(
            "gamemate-announcer-rollback-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("announcer.json");
        std::fs::create_dir_all(&path).unwrap();
        let rt = JarvisRuntime::new_synthetic();
        let control = Control::new_with_file(path.clone(), dir.clone(), PathBuf::from("relay.exe"));
        let rt2 = JarvisRuntime {
            announcer: std::sync::Arc::new(control),
            ..rt.clone()
        };
        let err = rt2
            .handle_command(CoreCommand::AnnouncerUpdateConfig {
                expected_revision: 0,
                patch: serde_json::json!({"enabled": true}),
            })
            .await;
        assert_eq!(err.unwrap_err(), "persist_failed");
        let snap = rt2
            .handle_command(CoreCommand::AnnouncerGetState)
            .await
            .unwrap();
        assert_eq!(snap.announcer.revision, 0);
        assert!(!snap.announcer.config.enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn pending_trust_cli_stays_receiving_after_refresh_when_event_received() {
        let dir = std::env::temp_dir().join(format!(
            "gamemate-announcer-p13-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let relay = dir.join("gamemate-hook-relay.exe");
        std::fs::write(&relay, b"stub").unwrap();
        assert!(hook_install::apply("codex", &dir, &relay).ok);
        assert!(hook_install::apply("dsh", &dir, &relay).ok);

        let mut inner = Inner::new(AnnouncerConfig::default(), dir.clone(), relay.clone());
        inner.refresh_cli_statuses(&relay);
        assert_eq!(
            inner.cli_statuses.iter().find(|s| s.cli_id == "codex").unwrap().state,
            CliSourceState::PendingTrust
        );
        assert_eq!(
            inner.cli_statuses.iter().find(|s| s.cli_id == "dsh").unwrap().state,
            CliSourceState::PendingTrust
        );

        inner.last_cli_event.insert("codex".into(), now_ms());
        inner.last_cli_event.insert("dsh".into(), now_ms());
        inner.refresh_cli_statuses(&relay);
        assert_eq!(
            inner.cli_statuses.iter().find(|s| s.cli_id == "codex").unwrap().state,
            CliSourceState::Receiving
        );
        assert_eq!(
            inner.cli_statuses.iter().find(|s| s.cli_id == "dsh").unwrap().state,
            CliSourceState::Receiving
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn gating_is_independent_and_keeps_game_protections() {
        let rt = JarvisRuntime::new_synthetic();
        let mut s = rt.state.read().await.clone();
        let mut cfg = AnnouncerConfig::default();
        assert!(cfg.desktop_mode_enabled, "桌面独立模式默认开启");
        assert_eq!(gate_allows(&s, &cfg, 1_000), Err("disabled"));
        cfg.enabled = true;
        // 纯桌面独立模式（NoGame + enabled + desktop_mode_enabled）：未启动开麦伴随（running=false）也放行。
        assert!(gate_allows(&s, &cfg, 1_000).is_ok());
        assert!(test_gate_allows(&s, 1_000).is_ok());
        // 关闭桌面独立模式：拦截。
        cfg.desktop_mode_enabled = false;
        assert_eq!(gate_allows(&s, &cfg, 1_000), Err("desktop_mode_disabled"));
        cfg.desktop_mode_enabled = true;
        // 游戏已附着但未启动伴随：仍严格要求 running=true，绝不把游戏当桌面放行。
        s.game_status = GameAttachStatus::Attached {
            game_id: "wuwa".into(),
            display_name: "鸣潮".into(),
            save_tier: "none".into(),
        };
        assert_eq!(gate_allows(&s, &cfg, 1_000), Err("not_running"));
        assert_eq!(test_gate_allows(&s, 1_000), Err("not_running"));
        s.running = true;
        s.game_status = GameAttachStatus::NoGame;
        assert!(gate_allows(&s, &cfg, 1_000).is_ok());
        // 安静窗口。
        cfg.quiet_until = Some(2_000);
        assert_eq!(gate_allows(&s, &cfg, 1_000), Err("quiet"));
        assert!(gate_allows(&s, &cfg, 2_000).is_ok());
        cfg.quiet_until = None;
        // 游戏内 PvP / 战斗保护。
        s.game_status = GameAttachStatus::PausedForPvp {
            process_name: "wuwa.exe".into(),
        };
        assert_eq!(gate_allows(&s, &cfg, 1_000), Err("pvp_protection"));
        assert_eq!(test_gate_allows(&s, 1_000), Err("pvp_protection"));
        s.game_status = GameAttachStatus::Attached {
            game_id: "wuwa".into(),
            display_name: "鸣潮".into(),
            save_tier: "none".into(),
        };
        let telemetry: crate::telemetry::LiveTelemetrySnapshot =
            serde_json::from_value(serde_json::json!({
                "game_id":"wuwa","source":"test","timestamp_ms":0,"map_id_str":null,"region_name":null,
                "block_pos":null,"world_pos":null,"hp":null,"max_hp":null,"fp":null,"max_fp":null,
                "in_combat":true,"last_grace_name":null,"active_boss_name":null,"active_boss_hp_ratio":null,
                "summary_line":""
            }))
            .unwrap();
        s.live_telemetry = Some(telemetry);
        assert_eq!(gate_allows(&s, &cfg, 1_000), Err("combat_protection"));
        assert_eq!(test_gate_allows(&s, 1_000), Err("combat_protection"));
        // 非游戏 + 桌面开关 + 伴随运行：允许。
        s.game_status = GameAttachStatus::NoGame;
        s.live_telemetry = None;
        assert!(gate_allows(&s, &cfg, 1_000).is_ok());
        // 联麦保护 / 媒体播放阻断。
        s.coop_voice_active = true;
        s.audio_config.auto_protect_coop_voice = true;
        assert_eq!(gate_allows(&s, &cfg, 1_000), Err("announcer_busy"));
        s.coop_voice_active = false;
        // 静音档：常规与试播均拦截。
        cfg.verbosity = AnnouncerVerbosity::Muted;
        s.announcer.config.verbosity = AnnouncerVerbosity::Muted;
        assert_eq!(gate_allows(&s, &cfg, 1_000), Err("muted"));
        assert_eq!(test_gate_allows(&s, 1_000), Err("muted"));
    }

    #[tokio::test]
    async fn unknown_sources_fail_closed_for_cloud_tts_and_summary() {
        let cfg = AnnouncerConfig::default();
        let unknown_win = EventBatch {
            events: vec![],
            category: AnnouncerCategory::SystemNotice,
            source_kind: "win_notify".into(),
            source_id: "Unknown.App".into(),
            count: 1,
            first_at_ms: 0,
            ready_at_ms: 0,
            approval_id: None,
            reminder: false,
            simulated: false,
        };
        assert!(!cloud_tts_allowed(&cfg, &unknown_win), "未知来源必须 fail-closed 拒绝云 TTS");
        assert!(!cloud_summary_allowed(&cfg, &unknown_win), "未知来源必须 fail-closed 拒绝云摘要");

        let unknown_kind = EventBatch {
            source_kind: "mystery".into(),
            ..unknown_win
        };
        assert!(!cloud_tts_allowed(&cfg, &unknown_kind));
        assert!(!cloud_summary_allowed(&cfg, &unknown_kind));
    }

    #[tokio::test]
    async fn cancel_source_only_clears_target_kind_and_preserves_other_channels() {
        let rt = JarvisRuntime::new_synthetic();
        {
            let mut s = rt.state.write().await;
            s.running = true;
        }
        let mut cfg = rt.announcer_test_config().await;
        cfg.enabled = true;
        cfg.desktop_mode_enabled = true;
        cfg.win_notify_enabled = true;
        rt.announcer_test_set_config(cfg).await;

        let now = now_ms();
        rt.announcer_ingest_win_notify("Weixin", "Weixin", "微信", "1", 100, None)
            .await;
        rt.ingest_announcer_event(ev("codex", AnnouncerCategory::TaskDone, now))
            .await;
        assert_eq!(rt.announcer.state().queue_len, 2);

        rt.announcer_cancel_source("win_notify", None).await;
        assert_eq!(rt.announcer.state().queue_len, 1, "停用 win_notify 绝不误清 CLI 事件");
    }

    #[tokio::test]
    async fn im_source_count_only_never_sends_body_to_cloud_and_blocks_when_disabled() {
        let rt = JarvisRuntime::new_synthetic();
        {
            let mut s = rt.state.write().await;
            s.running = true;
        }
        let mut cfg = rt.announcer_test_config().await;
        cfg.enabled = true;
        cfg.win_notify_enabled = true;
        rt.announcer_test_set_config(cfg).await;
        let batch = EventBatch {
            events: vec![],
            category: AnnouncerCategory::ImNotice,
            source_kind: "win_notify".into(),
            source_id: "Weixin".into(),
            count: 2,
            first_at_ms: 0,
            ready_at_ms: 0,
            approval_id: None,
            reminder: false,
            simulated: false,
        };
        let cfg = rt.announcer_test_config().await;
        assert!(!cloud_summary_allowed(&cfg, &batch));
        // 默认沿用当前搭档音色（allow_cloud_tts=true），同时保留 IM 仅来源与计数（不发正文到云摘要）。
        assert!(cloud_tts_allowed(&cfg, &batch));
        let mut local_only_cfg = cfg.clone();
        for app in &mut local_only_cfg.win_notify_apps {
            if app.app_id == "Weixin" {
                app.allow_cloud_tts = false;
            }
        }
        assert!(
            !cloud_tts_allowed(&local_only_cfg, &batch),
            "用户显式关闭云音色时必须回退纯本地 SAPI"
        );
        let weixin = cfg
            .win_notify_apps
            .iter()
            .find(|a| a.app_id == "Weixin")
            .unwrap();
        assert_eq!(weixin.mode, WinNotifySourceMode::SourceCountOnly);
        // 关闭微信后事件被阻断。
        let mut off = cfg.clone();
        for app in &mut off.win_notify_apps {
            if app.app_id == "Weixin" {
                app.enabled = false;
            }
        }
        rt.announcer_test_set_config(off).await;
        let now = now_ms();
        assert!(!rt.ingest_announcer_event(ev("Weixin", AnnouncerCategory::ImNotice, now)).await);
        // hook 来源未启用时也阻断；启用后入队。
        let mut on = rt.announcer_test_config().await;
        on.cli_sources
            .iter_mut()
            .find(|s| s.cli_id == "codex")
            .unwrap()
            .enabled = false;
        rt.announcer_test_set_config(on).await;
        let hook_ev = AnnouncerEvent {
            source_kind: "hook".into(),
            source_id: "codex".into(),
            ..ev("codex", AnnouncerCategory::TaskDone, now)
        };
        assert!(!rt.ingest_announcer_event(hook_ev).await);
        let mut on = rt.announcer_test_config().await;
        on.cli_sources
            .iter_mut()
            .find(|s| s.cli_id == "codex")
            .unwrap()
            .enabled = true;
        rt.announcer_test_set_config(on).await;
        let hook_ev = AnnouncerEvent {
            source_kind: "hook".into(),
            source_id: "codex".into(),
            ..ev("codex", AnnouncerCategory::TaskDone, now)
        };
        assert!(rt.ingest_announcer_event(hook_ev).await);
        // 历史摘要已脱敏。
        let history = rt.announcer_history_snapshot();
        assert!(history.iter().all(|h| !h.summary.contains("123456")));
    }

    #[tokio::test]
    async fn clear_queue_and_test_speak_force_simulated() {
        let rt = JarvisRuntime::new_synthetic();
        // 关闭桌面独立模式且未启动伴随时，试播必须返回 not_running。
        rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
            expected_revision: 0,
            patch: serde_json::json!({ "desktop_mode_enabled": false }),
        })
        .await
        .unwrap();
        assert_eq!(
            rt.handle_command(CoreCommand::AnnouncerTestSpeak {
                sample_kind: "approval".into(),
                text_override: None,
            })
            .await
            .unwrap_err(),
            "not_running"
        );
        // 开启桌面独立模式后，即使 running=false（未开麦伴随）也允许桌面独立试播。
        rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
            expected_revision: 1,
            patch: serde_json::json!({ "desktop_mode_enabled": true }),
        })
        .await
        .unwrap();
        let now = now_ms();
        rt.ingest_announcer_event(AnnouncerEvent {
            source_kind: "test".into(),
            source_id: "unit".into(),
            event_id: "t1".into(),
            session_id: None,
            turn_id: None,
            approval_id: None,
            category: AnnouncerCategory::TaskDone,
            created_at_ms: now,
            expires_at_ms: now + 60_000,
            project_hint: None,
            sanitized_snippet: None,
            simulated: true,
        })
        .await;
        let snap = rt.handle_command(CoreCommand::AnnouncerGetState).await.unwrap();
        assert!(snap.announcer.queue_len >= 1);
        let snap = rt
            .handle_command(CoreCommand::AnnouncerClearQueue)
            .await
            .unwrap();
        assert_eq!(snap.announcer.queue_len, 0);
        let _snap = rt
            .handle_command(CoreCommand::AnnouncerTestSpeak {
                sample_kind: "approval".into(),
                text_override: Some("自定义 验证码 998877".into()),
            })
            .await
            .unwrap();
        let mut item = None;
        for _ in 0..40 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            let history = rt.announcer_history_snapshot();
            item = history.into_iter().find(|h| {
                h.action == "test_spoken" || h.action == "failed_tts" || h.action == "cancelled"
            });
            if item.is_some() {
                break;
            }
        }
        let item = item.expect("测试播报应写入历史");
        assert!(item.simulated);
        assert!(!item.summary.contains("998877"));
    }

    #[tokio::test]
    async fn stale_batch_abort_never_clears_newer_batch_and_cloud_downgrade_revokes_immediately() {
        let rt = JarvisRuntime::new_synthetic();
        {
            let mut s = rt.state.write().await;
            s.running = true;
        }
        // 1) 模拟新批次 batch_id=200 已进场，旧批次 batch_id=100 迟到 abort 绝不能误清 active_batch_id / speaking / 冷却。
        let old_batch = EventBatch {
            events: vec![],
            category: AnnouncerCategory::TaskDone,
            source_kind: "hook".into(),
            source_id: "codex".into(),
            count: 1,
            first_at_ms: 0,
            ready_at_ms: 0,
            approval_id: None,
            reminder: false,
            simulated: false,
        };
        {
            let mut inner = rt.announcer.lock();
            inner.speaking = true;
            inner.active_batch_id = Some(200);
            inner.active_source = Some(("hook".into(), "claude".into()));
            inner.arbiter.mark_spoken(999_999);
        }
        rt.announcer_abort_batch(&old_batch, 100, "cancelled_gate", Some(123));
        {
            let inner = rt.announcer.lock();
            assert!(inner.speaking, "旧批次收尾绝不能误清已进场新批次的 speaking");
            assert_eq!(inner.active_batch_id, Some(200));
            assert_eq!(inner.active_source, Some(("hook".into(), "claude".into())));
            assert_eq!(inner.arbiter.last_spoken_at_ms(), Some(999_999));
        }

        // 2) allow_cloud_summary / allow_cloud_tts 从 true -> false 必须立即递增 cancel_gen 并清该来源排队。
        let mut apps = AnnouncerConfig::default().win_notify_apps;
        apps[0].allow_cloud_summary = true;
        apps[0].allow_cloud_tts = true;
        rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
            expected_revision: 0,
            patch: serde_json::json!({
                "enabled": true,
                "desktop_mode_enabled": true,
                "win_notify_enabled": true,
                "win_notify_apps": apps,
            }),
        })
        .await
        .unwrap();
        rt.announcer_ingest_win_notify("Weixin", "Weixin", "微信", "n1", 1, None)
            .await;
        assert_eq!(rt.announcer.state().queue_len, 1);

        let cg_before = rt.announcer.cancel_gen();
        let mut downgraded = rt.announcer_test_config().await.win_notify_apps;
        downgraded[0].allow_cloud_tts = false;
        rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
            expected_revision: 1,
            patch: serde_json::json!({ "win_notify_apps": downgraded }),
        })
        .await
        .unwrap();
        assert!(rt.announcer.cancel_gen() > cg_before, "云 TTS 权限下调必须立即递增 cancel_gen");
        assert_eq!(rt.announcer.state().queue_len, 0, "云权限下调必须同步清该来源排队");
    }

    #[tokio::test]
    async fn hook_install_preview_id_one_time_consumption_and_stale_rejection() {
        let dir = std::env::temp_dir().join(format!(
            "gamemate-announcer-preview-id-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let relay = dir.join("gamemate-hook-relay.exe");
        std::fs::write(&relay, b"stub").unwrap();

        let rt = JarvisRuntime::new_synthetic();
        {
            let mut inner = rt.announcer.lock();
            inner.home_dir = dir.clone();
            inner.relay_path = relay.clone();
        }

        // 1) 生成预览 A
        let snap_a = rt
            .handle_command(CoreCommand::AnnouncerPreviewHookInstall {
                cli_id: "codex".into(),
            })
            .await
            .unwrap();
        let id_a = snap_a
            .announcer
            .hook_previews
            .iter()
            .find(|p| p.cli_id == "codex")
            .and_then(|p| p.preview_id.clone())
            .expect("预览 A 必须返回非空 preview_id");

        // 2) 外部改动配置文件后再生成预览 B
        let codex_file = dir.join(".codex").join("hooks.json");
        std::fs::create_dir_all(codex_file.parent().unwrap()).unwrap();
        std::fs::write(&codex_file, r#"{"hooks":{},"custom":true}"#).unwrap();

        let snap_b = rt
            .handle_command(CoreCommand::AnnouncerPreviewHookInstall {
                cli_id: "codex".into(),
            })
            .await
            .unwrap();
        let id_b = snap_b
            .announcer
            .hook_previews
            .iter()
            .find(|p| p.cli_id == "codex")
            .and_then(|p| p.preview_id.clone())
            .expect("预览 B 必须返回非空 preview_id");
        assert_ne!(id_a, id_b, "每次预览必须签发唯一 preview_id");

        // 3) 用旧凭据 A 提交 apply 必遭拒绝（preview_stale），且不得消费 B 的凭据
        let stale_snap = rt
            .handle_command(CoreCommand::AnnouncerApplyHookInstall {
                cli_id: "codex".into(),
                preview_id: Some(id_a),
            })
            .await
            .unwrap();
        let stale_res = stale_snap
            .announcer
            .hook_results
            .iter()
            .find(|r| r.cli_id == "codex" && r.action == "apply")
            .expect("应返回 apply 结果");
        assert!(!stale_res.ok);
        assert_eq!(stale_res.message, "preview_stale");
        // 旧 preview_id 被拒时必须保留当前展示的最新预览 B，不把界面上的新预览覆盖清掉。
        let kept_preview_id = stale_snap
            .announcer
            .hook_previews
            .iter()
            .find(|p| p.cli_id == "codex")
            .and_then(|p| p.preview_id.as_deref());
        assert_eq!(kept_preview_id, Some(id_b.as_str()));

        // 4) 用最新凭据 B 提交 apply 一次成功
        let ok_snap = rt
            .handle_command(CoreCommand::AnnouncerApplyHookInstall {
                cli_id: "codex".into(),
                preview_id: Some(id_b.clone()),
            })
            .await
            .unwrap();
        let ok_res = ok_snap
            .announcer
            .hook_results
            .iter()
            .find(|r| r.cli_id == "codex" && r.action == "apply")
            .expect("应返回 apply 成功结果");
        assert!(ok_res.ok, "最新 preview_id 应一次 apply 成功: {:?}", ok_res);

        // 5) 二次复用凭据 B 必遭拒绝（已被一次性消费）
        let reuse_snap = rt
            .handle_command(CoreCommand::AnnouncerApplyHookInstall {
                cli_id: "codex".into(),
                preview_id: Some(id_b),
            })
            .await
            .unwrap();
        let reuse_res = reuse_snap
            .announcer
            .hook_results
            .iter()
            .find(|r| r.cli_id == "codex" && r.action == "apply")
            .expect("应返回二次复用拒绝结果");
        assert!(!reuse_res.ok);
        assert_eq!(reuse_res.message, "preview_required");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn pipe_numeric_session_id_and_missing_session_id_approval_cancel_isolation() {
        let rt = JarvisRuntime::new_synthetic();
        {
            let mut s = rt.state.write().await;
            s.running = true;
        }
        rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
            expected_revision: 0,
            patch: serde_json::json!({
                "enabled": true,
                "desktop_mode_enabled": true,
            }),
        })
        .await
        .unwrap();

        // 通过原始管道 JSON 入口注入两会话数字 ID 1 和 2，持有相同审批号 "a"。
        rt.ingest_pipe_message(pipe::PipeMessage {
            cli: "codex".into(),
            payload: serde_json::json!({
                "hook_event_name": "PermissionRequest",
                "session_id": 1,
                "approval_id": "a"
            }),
        })
        .await;
        rt.ingest_pipe_message(pipe::PipeMessage {
            cli: "codex".into(),
            payload: serde_json::json!({
                "hook_event_name": "PermissionRequest",
                "session_id": 2,
                "approval_id": "a"
            }),
        })
        .await;
        assert_eq!(rt.announcer.state().queue_len, 2);

        // 缺 session_id 的 PostToolUse / UserPromptSubmit 严禁扩大范围去清其他会话审批。
        rt.ingest_pipe_message(pipe::PipeMessage {
            cli: "codex".into(),
            payload: serde_json::json!({
                "hook_event_name": "PostToolUse",
                "approval_id": "a"
            }),
        })
        .await;
        rt.ingest_pipe_message(pipe::PipeMessage {
            cli: "codex".into(),
            payload: serde_json::json!({
                "hook_event_name": "UserPromptSubmit"
            }),
        })
        .await;
        assert_eq!(
            rt.announcer.state().queue_len,
            2,
            "缺 session_id 的撤销事件绝不能误清会话 1 或 2"
        );

        // 向数字会话 1 发送 PostToolUse：只撤销会话 1，会话 2 必须完整保留。
        rt.ingest_pipe_message(pipe::PipeMessage {
            cli: "codex".into(),
            payload: serde_json::json!({
                "hook_event_name": "PostToolUse",
                "session_id": 1,
                "approval_id": "a"
            }),
        })
        .await;
        let mut inner = rt.announcer.lock();
        assert_eq!(inner.arbiter.queue_len(), 1, "只应撤销会话 1，保留会话 2");
        let remaining = inner
            .arbiter
            .drain(now_ms() + 1_000, false, false)
            .expect("会话 2 的审批必须完整保留");
        assert_eq!(remaining.first().session_id.as_deref(), Some("2"));
        assert_eq!(remaining.approval_id.as_deref(), Some("a"));
        assert!(
            inner.arbiter.pending_approval_active(),
            "会话 2 的待补催审批状态必须保留"
        );
    }

    #[tokio::test]
    async fn phase7_win_notify_policy_gen_and_mode_rechecked_under_ingest_lock() {
        let rt = JarvisRuntime::new_synthetic();
        // 故意保持 running == false，同时验证桌面独立模式脱离伴随可正常入队，
        // 以及在 ingest 锁内复核 policy_gen 与正文模式（过时代次或降级回仅计数直接拒入队且不留历史）。
        let mut apps = AnnouncerConfig::default().win_notify_apps;
        for a in &mut apps {
            if a.app_id == "Weixin" {
                a.enabled = true;
                a.mode = WinNotifySourceMode::SummaryWithBody;
            }
        }
        rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
            expected_revision: 0,
            patch: serde_json::json!({
                "enabled": true,
                "desktop_mode_enabled": true,
                "win_notify_enabled": true,
                "win_notify_apps": apps,
            }),
        })
        .await
        .unwrap();
        let gen_body = rt.announcer_win_notify_policy_gen();

        // 1) 在最后一次 await（读 state）处用 state.write() 制造确定性屏障：
        //    挂起带 gen_body 与正文的入队任务 → 期间把微信降级回 SourceCountOnly（policy_gen 递增）→ 释放屏障 →
        //    断言在 inner 锁内被拒（返回 false、队列为 0、历史为 0、已观测来源为 0）。
        let state_barrier = rt.state.write().await;
        let rt_bg = rt.clone();
        let ingest_task = tokio::spawn(async move {
            rt_bg
                .announcer_ingest_win_notify_guarded(
                    gen_body,
                    "Weixin",
                    r"D:\program\Weixin\Weixin.exe",
                    "微信",
                    "901",
                    1000,
                    Some("不应进入队列的旧正文".into()),
                )
                .await
        });
        tokio::task::yield_now().await;

        // 趁 ingest_task 卡在 state.read().await 屏障时，将微信降级回 SourceCountOnly 并推进 policy_gen。
        {
            let mut inner = rt.announcer.lock();
            for a in &mut inner.config.win_notify_apps {
                if a.app_id == "Weixin" {
                    a.mode = WinNotifySourceMode::SourceCountOnly;
                }
            }
            rt.announcer.bump_win_notify_policy_gen();
        }
        drop(state_barrier);

        let accepted = ingest_task.await.unwrap();
        assert!(!accepted, "过时代次/降级后绝不能返回 true");
        assert_eq!(rt.announcer.state().queue_len, 0, "过时代次绝不能进队列");
        assert!(
            rt.announcer_history_snapshot().is_empty(),
            "过时代次绝不能写入历史"
        );
        assert!(
            rt.announcer.state().win_notify.observed_sources.is_empty(),
            "过时代次绝不能写入已观测来源"
        );

        // 2) 使用最新 policy_gen 且无正文（符合仅计数模式），在 running == false 纯桌面模式下应真实入队返回 true。
        let gen_now = rt.announcer_win_notify_policy_gen();
        let accepted_now = rt
            .announcer_ingest_win_notify_guarded(
                gen_now,
                "Weixin",
                r"D:\program\Weixin\Weixin.exe",
                "微信",
                "902",
                2000,
                None,
            )
            .await;
        assert!(accepted_now, "桌面独立模式下最新代次应正常入队");
        assert_eq!(rt.announcer.state().queue_len, 1);

        // 3) WorkBuddy 管道事件在 running == false 纯桌面独立模式下也应直接入队。
        rt.ingest_pipe_message(pipe::PipeMessage {
            cli: "workbuddy".into(),
            payload: serde_json::json!({
                "hook_event_name": "Stop",
                "session_id": "wb-s1",
                "cwd": r"C:\Users\demo\work\demo",
                "last_assistant_message": "已完成汇总"
            }),
        })
        .await;
        assert_eq!(rt.announcer.state().queue_len, 2);
    }

    #[tokio::test]
    async fn background_tasks_without_announcer_skips_announcer_pipeline() {
        let rt = JarvisRuntime::new_synthetic();
        assert!(!rt.announcer_background_started());
        rt.spawn_background_tasks_with_announcer(false).await;
        assert!(
            !rt.announcer_background_started(),
            "受管桥接模式传 enable_announcer=false 时绝不启动播报官后台管线"
        );
    }

    #[test]
    fn v1_to_v2_gentle_migration_and_feishu_aumid_backfill() {
        // 1) 未手动改过默认延迟参数的 v1 旧配置：无感迁移到 v2 秒级默认，且补齐 com.electron.Feishu。
        let mut v1_default = AnnouncerConfig::default();
        v1_default.version = 1;
        v1_default.idle_defer_enabled = true;
        v1_default.idle_pause_secs = 5;
        v1_default.merge_window_secs = 3;
        v1_default.cooldown_secs = 20;
        for app in &mut v1_default.win_notify_apps {
            if app.app_id == "Feishu" {
                app.enabled = false;
                app.aumid_candidates.retain(|c| c != "com.electron.Feishu");
            }
        }
        v1_default.ensure_default_sources();
        assert_eq!(v1_default.version, 2);
        assert!(!v1_default.idle_defer_enabled);
        assert_eq!(v1_default.idle_pause_secs, 2);
        assert_eq!(v1_default.merge_window_secs, 1);
        assert_eq!(v1_default.cooldown_secs, 5);
        let feishu = v1_default
            .win_notify_apps
            .iter()
            .find(|a| a.app_id == "Feishu")
            .unwrap();
        assert!(!feishu.enabled, "不得覆盖用户已关闭的开关");
        assert!(
            feishu
                .aumid_candidates
                .iter()
                .any(|c| c == "com.electron.Feishu"),
            "旧配置飞书必须自动补齐 com.electron.Feishu"
        );

        // 2) 用户手动改过冷却参数的 v1 配置：保留用户自定义值，仅升级 version。
        let mut v1_custom = AnnouncerConfig::default();
        v1_custom.version = 1;
        v1_custom.idle_defer_enabled = true;
        v1_custom.idle_pause_secs = 5;
        v1_custom.merge_window_secs = 3;
        v1_custom.cooldown_secs = 45;
        v1_custom.ensure_default_sources();
        assert_eq!(v1_custom.version, 2);
        assert!(v1_custom.idle_defer_enabled, "自定义配置不得被静默覆盖");
        assert_eq!(v1_custom.cooldown_secs, 45);
    }

    #[test]
    fn cloud_summary_smart_bypass_for_short_and_approval_events() {
        let cfg = AnnouncerConfig::default();
        let make_batch = |source_kind: &str,
                          source_id: &str,
                          category: AnnouncerCategory,
                          snippet: Option<&str>| {
            let mut e = ev(source_id, category, 1_000);
            e.source_kind = source_kind.into();
            e.sanitized_snippet = snippet.map(|s| s.to_string());
            arbiter::EventBatch {
                events: vec![e],
                category,
                source_kind: source_kind.into(),
                source_id: source_id.into(),
                count: 1,
                first_at_ms: 1_000,
                ready_at_ms: 1_000,
                approval_id: None,
                reminder: false,
                simulated: false,
            }
        };

        // 空摘要、短摘要（<=24 字符）、审批类一律跳过快模型直接 0ms 本地播报。
        assert!(!cloud_summary_allowed(
            &cfg,
            &make_batch("hook", "workbuddy", AnnouncerCategory::TaskDone, None)
        ));
        assert!(!cloud_summary_allowed(
            &cfg,
            &make_batch(
                "hook",
                "workbuddy",
                AnnouncerCategory::TaskDone,
                Some("编译完成了")
            )
        ));
        assert!(!cloud_summary_allowed(
            &cfg,
            &make_batch(
                "hook",
                "workbuddy",
                AnnouncerCategory::Approval,
                Some("这是一段超过二十四个字符的审批说明内容用于验证审批类跳过快模型")
            )
        ));
        // >24 字符的非审批授权事件仍允许走快模型概括。
        assert!(cloud_summary_allowed(
            &cfg,
            &make_batch(
                "hook",
                "workbuddy",
                AnnouncerCategory::TaskDone,
                Some("已经完成了全部单元测试验证并且重新生成了独立便携运行目录供验收")
            )
        ));
        // 未授权云摘要的聊天应用即便 >24 字符也绝不外呼快模型。
        assert!(!cloud_summary_allowed(
            &cfg,
            &make_batch(
                "win_notify",
                "Weixin",
                AnnouncerCategory::ImNotice,
                Some("这是一段超过二十四个字符的微信聊天正文绝不能发送到云端模型")
            )
        ));
    }
}
