//! Windows 11 桌面通知监听（WinRT `UserNotificationListener`）+ 快照差分兜底。
//!
//! 约束（与后端契约一致）：
//! - 只有用户显式启用「桌面播报 + Windows 通知来源」后才请求访问权限；权限请求只在 UI 线程发起。
//! - 绝不读取 `%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db`。
//! - 先按来源（AUMID）过滤，再决定是否读取正文；`SourceCountOnly` 模式完全不取正文。
//! - 事件订阅优先；遇到 `0x80070490`（或订阅失败）自动降级为 1–2 秒单飞快照差分，空闲退避，
//!   休眠恢复 / 重新授权 / 核心要求时重建基线（只标记已存在通知，不补播旧通知）。
//! - 四项诊断相互独立：权限 / 快照 / 订阅 / 真实已观测来源；`permission=allowed` 不等于已收到通知。
//! - 同一会话只允许一个宿主进程持有监听（命名互斥量），避免主程序与无头宿主重复播报。

use jarvis_core::pipeline::announcer::{DiscoveredWinApp, WinNotifyDiagnostics};
use jarvis_core::protocol::{AnnouncerConfig, WinNotifyAppConfig, WinNotifySourceMode};
use jarvis_core::JarvisRuntime;
use std::collections::HashMap;
use std::future::IntoFuture;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{
    KnownNotificationBindings, NotificationKinds, UserNotification, UserNotificationChangedEventArgs,
    UserNotificationChangedKind,
};

/// `ERROR_NOT_FOUND`：WinRT 通知接口在部分系统/策略下不可用。
const ERR_NOT_FOUND: u32 = 0x80070490;
/// 快照差分：活跃期轮询间隔（0.7 秒极速响应）。
const POLL_FAST_MS: u64 = 700;
/// 快照差分：空闲退避间隔（1.5 秒，兼顾低占用与秒级响应）。
const POLL_IDLE_MS: u64 = 1500;
/// 最近一次新通知之后多久算「活跃期」。
const ACTIVE_WINDOW_MS: i64 = 45_000;
/// 已订阅事件时的低频校准快照间隔。
const CALIBRATE_SECS: u64 = 20;
/// 监督循环节拍。
const TICK_MS: u64 = 500;
/// 去重表条目存活时间与上限。
const SEEN_TTL_MS: i64 = 10 * 60_000;
const SEEN_MAX: usize = 1024;
/// 从通知元素提取正文的最大字符数（核心还会再脱敏/截断）。
const MAX_BODY_CHARS: usize = 120;

const DENIED_DETAIL: &str =
    "通知访问被拒绝：请到「设置 > 隐私和安全性 > 通知」开启桌面应用通知访问后，再点击「请求通知访问」。";
const UNSPECIFIED_DETAIL: &str =
    "尚未授权通知访问（可重试）：点击「请求通知访问」并在系统提示中允许。";
const DISABLED_DETAIL: &str = "桌面播报或 Windows 通知来源未启用，已停止读取桌面通知。";

static HOST: OnceLock<Arc<Shared>> = OnceLock::new();
/// 主窗口宿主句柄：仅用于在 UI 线程发起 WinRT 权限请求（由 `start` 在启动时登记）。
static APP_HANDLE: OnceLock<tauri::AppHandle> = OnceLock::new();

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn fmt_hr(err: &windows::core::Error) -> String {
    format!("0x{:08X}", err.code().0 as u32)
}

fn hr_code(err: &windows::core::Error) -> u32 {
    err.code().0 as u32
}

fn permission_str(status: UserNotificationListenerAccessStatus) -> &'static str {
    if status == UserNotificationListenerAccessStatus::Allowed {
        "allowed"
    } else if status == UserNotificationListenerAccessStatus::Denied {
        "denied"
    } else {
        "unspecified"
    }
}

/// 宿主侧诊断草稿；真实已观测来源由核心维护，这里保存自动发现的应用元数据（零正文）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct HostDiag {
    permission: String,
    hresult: Option<String>,
    snapshot_fallback: bool,
    snapshot_last_count: u32,
    snapshot_last_at_ms: Option<i64>,
    subscription_active: bool,
    discovered_apps: Vec<DiscoveredWinApp>,
    detail: String,
}

impl Default for HostDiag {
    fn default() -> Self {
        Self {
            permission: "unknown".into(),
            hresult: None,
            snapshot_fallback: false,
            snapshot_last_count: 0,
            snapshot_last_at_ms: None,
            subscription_active: false,
            discovered_apps: Vec::new(),
            detail: String::new(),
        }
    }
}

impl HostDiag {
    fn to_core(&self) -> WinNotifyDiagnostics {
        WinNotifyDiagnostics {
            permission: if self.permission.is_empty() {
                "unknown".into()
            } else {
                self.permission.clone()
            },
            hresult: self.hresult.clone(),
            snapshot_fallback: self.snapshot_fallback,
            snapshot_last_count: self.snapshot_last_count,
            snapshot_last_at_ms: self.snapshot_last_at_ms,
            subscription_active: self.subscription_active,
            // 核心会保留自己的真实观测来源列表。
            observed_sources: Vec::new(),
            discovered_apps: self.discovered_apps.clone(),
            detail: self.detail.clone(),
        }
    }
}

/// 从通知列表收集去重的应用清单（仅读 `aumid` 与 `display_name`，严禁读取任何通知标题或正文）。
fn collect_discovered_apps<T: SnapshotToast>(items: &[T]) -> Vec<DiscoveredWinApp> {
    let mut out: Vec<DiscoveredWinApp> = Vec::new();
    for item in items {
        let Some(raw_aumid) = item.aumid() else {
            continue;
        };
        let aumid = raw_aumid.trim();
        if aumid.is_empty() {
            continue;
        }
        let display_name = item
            .display_name()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                let tail = aumid.rsplit(['\\', '/']).next().unwrap_or(aumid);
                tail.strip_suffix(".exe")
                    .or_else(|| tail.strip_suffix(".EXE"))
                    .unwrap_or(tail)
                    .to_string()
            });
        if let Some(existing) = out
            .iter_mut()
            .find(|d| d.aumid.eq_ignore_ascii_case(aumid))
        {
            if existing.display_name.trim().is_empty() && !display_name.is_empty() {
                existing.display_name = display_name;
            }
        } else if out.len() < 64 {
            out.push(DiscoveredWinApp {
                aumid: aumid.to_string(),
                display_name,
            });
        }
    }
    out.sort_by(|a, b| {
        a.display_name
            .to_ascii_lowercase()
            .cmp(&b.display_name.to_ascii_lowercase())
            .then_with(|| a.aumid.to_ascii_lowercase().cmp(&b.aumid.to_ascii_lowercase()))
    });
    out
}

fn merge_discovered_apps(target: &mut Vec<DiscoveredWinApp>, incoming: &[DiscoveredWinApp]) -> bool {
    let before = target.clone();
    for item in incoming {
        let aumid = item.aumid.trim();
        if aumid.is_empty() {
            continue;
        }
        if let Some(existing) = target
            .iter_mut()
            .find(|d| d.aumid.eq_ignore_ascii_case(aumid))
        {
            if existing.display_name.trim().is_empty() && !item.display_name.trim().is_empty() {
                existing.display_name = item.display_name.trim().to_string();
            }
        } else if target.len() < 64 {
            target.push(DiscoveredWinApp {
                aumid: aumid.to_string(),
                display_name: item.display_name.trim().to_string(),
            });
        }
    }
    target.sort_by(|a, b| {
        a.display_name
            .to_ascii_lowercase()
            .cmp(&b.display_name.to_ascii_lowercase())
            .then_with(|| a.aumid.to_ascii_lowercase().cmp(&b.aumid.to_ascii_lowercase()))
    });
    *target != before
}

struct Active {
    listener: UserNotificationListener,
    token: Option<i64>,
    fallback: bool,
}

struct SeenSet {
    map: HashMap<String, i64>,
    /// 龙娘 Phase 7 #2：订阅回调与定期校准共用的原子 in-flight 占坑集（key -> policy_gen），
    /// 严禁跨 `.await` 持锁；并发投递同一通知时仅胜出者读正文并入队，失败/过期按代次释放。
    in_flight: HashMap<String, u64>,
}

impl SeenSet {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            in_flight: HashMap::new(),
        }
    }

    /// 尝试占坑：已提交或同代次已有并发任务在处理则返回 false；否则登记 in-flight 返回 true。
    fn try_claim(&mut self, key: &str, policy_gen: u64) -> bool {
        if self.map.contains_key(key) {
            return false;
        }
        if self.in_flight.get(key) == Some(&policy_gen) {
            return false;
        }
        self.in_flight.insert(key.to_string(), policy_gen);
        true
    }

    /// 入队成功后提交已见记录并释放同代次占坑。
    fn commit_claim(&mut self, key: String, policy_gen: u64, now: i64) {
        if self.in_flight.get(&key) == Some(&policy_gen) {
            self.in_flight.remove(&key);
        }
        self.mark(key, now);
    }

    /// 失败或过时代次按代次释放占坑，绝不误删更新代次的占坑。
    fn release_claim(&mut self, key: &str, policy_gen: u64) {
        if self.in_flight.get(key) == Some(&policy_gen) {
            self.in_flight.remove(key);
        }
    }

    /// 返回 true 表示首次见到（应播报）。
    fn mark(&mut self, key: String, now: i64) -> bool {
        if self.map.contains_key(&key) {
            return false;
        }
        if self.map.len() >= SEEN_MAX {
            let cutoff = now - SEEN_TTL_MS;
            self.map.retain(|_, at| *at >= cutoff);
            if self.map.len() >= SEEN_MAX {
                // 极端情况下仍超限：清掉最旧的一半。
                let mut ages: Vec<(String, i64)> = self.map.iter().map(|(k, v)| (k.clone(), *v)).collect();
                ages.sort_by_key(|(_, at)| *at);
                for (k, _) in ages.into_iter().take(SEEN_MAX / 2) {
                    self.map.remove(&k);
                }
            }
        }
        self.map.insert(key, now);
        true
    }
}

struct Shared {
    runtime: JarvisRuntime,
    diag: Mutex<HostDiag>,
    seen: Mutex<SeenSet>,
    last_activity_ms: AtomicI64,
    force_fallback: std::sync::atomic::AtomicBool,
    /// 监听代次：停用或撤权时递增，立即作废在途 `NotificationChanged` 回调与快照。
    generation: AtomicU64,
    /// 已成功完成静默基线的策略代次（0 表示尚未建立基线，必须先静默建基线，绝不读正文/入队）。
    baseline_committed_gen: AtomicU64,
    _instance: InstanceGuard,
}

struct InstanceGuard(usize);

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // SAFETY: 句柄由本守卫独占持有；以 usize 保存以满足跨线程共享要求。
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(windows::Win32::Foundation::HANDLE(
                self.0 as *mut core::ffi::c_void,
            ));
        }
    }
}

/// 跨进程单实例保护：主程序与无头宿主只允许一个持有监听。
fn acquire_instance() -> Option<InstanceGuard> {
    use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::core::{HSTRING, PCWSTR};
    let name = HSTRING::from("Local\\GameMateAnnouncerWinNotifyListener");
    // SAFETY: 标准命名互斥量创建；句柄由 InstanceGuard 持有至进程退出。
    unsafe {
        match CreateMutexW(None, false, PCWSTR(name.as_ptr())) {
            Ok(handle) => {
                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let _ = CloseHandle(handle);
                    None
                } else {
                    Some(InstanceGuard(handle.0 as usize))
                }
            }
            Err(_) => None,
        }
    }
}

async fn query_access_status() -> Result<UserNotificationListenerAccessStatus, windows::core::Error> {
    tokio::task::spawn_blocking(|| {
        let listener = UserNotificationListener::Current()?;
        listener.GetAccessStatus()
    })
    .await
    .unwrap_or_else(|_| {
        Err(windows::core::Error::from_hresult(windows::core::HRESULT(
            0x80004005u32 as i32,
        )))
    })
}

fn dedupe_key(aumid: &str, id: u32, creation_ticks: i64) -> String {
    format!("{aumid}|{id}|{creation_ticks}")
}

/// 供真实 WinRT 通知与异步交错单测复用的最小抽象，确保正文读取只在通过策略代次校验后触发。
trait SnapshotToast {
    fn aumid(&self) -> Option<String>;
    fn display_name(&self) -> Option<String>;
    fn id(&self) -> u32;
    fn creation_ticks(&self) -> i64;
    /// 仅当 `baseline_committed_gen == snap_gen == now_gen` 且来源为 `SummaryWithBody` 时才可调用。
    fn read_body(&self) -> Option<String>;
}

impl SnapshotToast for UserNotification {
    fn aumid(&self) -> Option<String> {
        let app_info = self.AppInfo().ok()?;
        let aumid = app_info.AppUserModelId().ok()?.to_string();
        let trimmed = aumid.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }

    fn display_name(&self) -> Option<String> {
        self.AppInfo()
            .ok()?
            .DisplayInfo()
            .ok()?
            .DisplayName()
            .ok()
            .map(|h| h.to_string())
    }

    fn id(&self) -> u32 {
        self.Id().unwrap_or(0)
    }

    fn creation_ticks(&self) -> i64 {
        self.CreationTime().map(|d| d.UniversalTime).unwrap_or(0)
    }

    fn read_body(&self) -> Option<String> {
        extract_body(self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnapshotOutcome {
    /// 快照返回后策略代次或监听代次已变化：整批丢弃（0 正文读取、0 入队），下一轮强制静默建基线。
    DiscardedStale { count: u32 },
    /// 静默建基线完成并已提交 `baseline_committed_gen = snap_gen`（0 正文读取、0 入队）。
    BaselineCommitted { count: u32, policy_gen: u64 },
    /// 正常增量快照处理完成（仅当 `baseline_committed_gen == snap_gen == now_gen`）。
    Processed { count: u32, ingested: u32 },
}

fn match_toast_with_cfg<T: SnapshotToast>(
    runtime: &JarvisRuntime,
    toast: &T,
    win_notify_enabled: bool,
    cfg: &AnnouncerConfig,
) -> Option<(MatchedSource, String)> {
    if !(win_notify_enabled && cfg.enabled && cfg.desktop_mode_enabled) {
        return None;
    }
    let aumid = toast.aumid()?;
    if aumid.trim().is_empty() {
        return None;
    }
    let app: WinNotifyAppConfig = cfg
        .win_notify_apps
        .iter()
        .find(|a| a.enabled && a.matches_aumid(&aumid))
        .cloned()?;
    if app.learned_aumid.as_deref() != Some(aumid.as_str()) {
        runtime.announcer_learn_aumid(&app.app_id, &aumid);
    }
    let display_name = if app.display_name.is_empty() {
        toast.display_name().unwrap_or_default()
    } else {
        app.display_name.clone()
    };
    Some((
        MatchedSource {
            app_id: app.app_id.clone(),
            display_name,
            summary_with_body: app.mode == WinNotifySourceMode::SummaryWithBody,
        },
        aumid,
    ))
}

/// 快照返回后的统一处理闭环（生产 `poll_snapshot` 与异步交错单测共用）：
/// 1. 立即核对 `now_gen == snap_gen`，不相等则整批丢弃（0 正文读取、0 入队）；
/// 2. `baseline_committed_gen != snap_gen` 或 `force_baseline` 时仅做静默基线（0 正文读取、0 入队），
///    结束前再次确认 `now_gen == snap_gen` 才提交 `baseline_committed_gen = snap_gen`；
/// 3. 仅当 `baseline_committed_gen == snap_gen == now_gen` 且去重键未见时才按需读取正文并带 `snap_gen` 入队。
#[allow(clippy::too_many_arguments)]
async fn process_snapshot_batch<T: SnapshotToast>(
    runtime: &JarvisRuntime,
    seen: &Mutex<SeenSet>,
    baseline_committed_gen: &AtomicU64,
    listener_gen: &AtomicU64,
    expected_listener_gen: u64,
    last_activity_ms: &AtomicI64,
    snap_gen: u64,
    snap_enabled: bool,
    snap_cfg: &AnnouncerConfig,
    force_baseline: bool,
    items: &[T],
) -> SnapshotOutcome {
    let count = items.len() as u32;
    if listener_gen.load(Ordering::Acquire) != expected_listener_gen
        || runtime.announcer_win_notify_policy_gen() != snap_gen
        || !(snap_enabled && snap_cfg.enabled && snap_cfg.desktop_mode_enabled)
    {
        return SnapshotOutcome::DiscardedStale { count };
    }

    let committed_gen = baseline_committed_gen.load(Ordering::Acquire);
    let run_baseline = force_baseline || committed_gen != snap_gen;
    if run_baseline {
        let now = now_ms();
        for item in items {
            if listener_gen.load(Ordering::Acquire) != expected_listener_gen
                || runtime.announcer_win_notify_policy_gen() != snap_gen
            {
                return SnapshotOutcome::DiscardedStale { count };
            }
            let Some((_matched, aumid)) = match_toast_with_cfg(runtime, item, snap_enabled, snap_cfg)
            else {
                continue;
            };
            // 静默基线严禁读取通知正文（0 正文读取、0 入队）。
            let key = dedupe_key(&aumid, item.id(), item.creation_ticks());
            let mut guard = seen.lock().unwrap_or_else(|e| e.into_inner());
            guard.mark(key, now);
        }
        if listener_gen.load(Ordering::Acquire) != expected_listener_gen
            || runtime.announcer_win_notify_policy_gen() != snap_gen
        {
            return SnapshotOutcome::DiscardedStale { count };
        }
        baseline_committed_gen.store(snap_gen, Ordering::Release);
        return SnapshotOutcome::BaselineCommitted {
            count,
            policy_gen: snap_gen,
        };
    }

    let mut ingested = 0u32;
    for item in items {
        match process_single_toast(
            runtime,
            seen,
            baseline_committed_gen,
            listener_gen,
            Some(expected_listener_gen),
            last_activity_ms,
            snap_gen,
            snap_enabled,
            snap_cfg,
            item,
        )
        .await
        {
            SingleToastOutcome::Ingested => {
                ingested = ingested.saturating_add(1);
            }
            SingleToastOutcome::Skipped => {}
            SingleToastOutcome::Stale => {
                return SnapshotOutcome::DiscardedStale { count };
            }
        }
    }
    SnapshotOutcome::Processed { count, ingested }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SingleToastOutcome {
    /// 已见过、并发被另一条路径占坑或不匹配白名单：跳过（0 正文读取、0 入队）。
    Skipped,
    /// 策略代次或监听代次失效/未提交基线/核心拒收：按代次释放占坑。
    Stale,
    /// 唯一胜出者读取正文并成功入队，已提交 SeenSet。
    Ingested,
}

/// 单条通知处理（订阅回调 `NotificationChanged` 与定期校准快照共用）：
/// 通过 `SeenSet::try_claim` 原子占坑（不跨 `.await` 持锁），保证并发投递同一通知时
/// 正文读取、核心入队与批次计数均为 1，失败或过期按 `snap_gen` 安全释放占坑。
#[allow(clippy::too_many_arguments)]
async fn process_single_toast<T: SnapshotToast>(
    runtime: &JarvisRuntime,
    seen: &Mutex<SeenSet>,
    baseline_committed_gen: &AtomicU64,
    listener_gen: &AtomicU64,
    expected_listener_gen: Option<u64>,
    last_activity_ms: &AtomicI64,
    snap_gen: u64,
    snap_enabled: bool,
    snap_cfg: &AnnouncerConfig,
    item: &T,
) -> SingleToastOutcome {
    let gen_valid = || {
        expected_listener_gen.is_none_or(|g| listener_gen.load(Ordering::Acquire) == g)
            && runtime.announcer_win_notify_policy_gen() == snap_gen
            && baseline_committed_gen.load(Ordering::Acquire) == snap_gen
    };
    if !gen_valid() {
        return SingleToastOutcome::Stale;
    }
    let Some((matched, aumid)) = match_toast_with_cfg(runtime, item, snap_enabled, snap_cfg) else {
        return SingleToastOutcome::Skipped;
    };
    let id = item.id();
    let creation_ticks = item.creation_ticks();
    let key = dedupe_key(&aumid, id, creation_ticks);
    {
        let mut guard = seen.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.try_claim(&key, snap_gen) {
            return SingleToastOutcome::Skipped;
        }
    }
    if !gen_valid() {
        seen.lock()
            .unwrap_or_else(|e| e.into_inner())
            .release_claim(&key, snap_gen);
        return SingleToastOutcome::Stale;
    }
    let snippet = if matched.summary_with_body {
        item.read_body()
    } else {
        None
    };
    if !gen_valid() {
        seen.lock()
            .unwrap_or_else(|e| e.into_inner())
            .release_claim(&key, snap_gen);
        return SingleToastOutcome::Stale;
    }
    let accepted = runtime
        .announcer_ingest_win_notify_guarded(
            snap_gen,
            &matched.app_id,
            &aumid,
            &matched.display_name,
            &id.to_string(),
            creation_ticks,
            snippet,
        )
        .await;
    if !accepted {
        seen.lock()
            .unwrap_or_else(|e| e.into_inner())
            .release_claim(&key, snap_gen);
        return SingleToastOutcome::Stale;
    }
    let now = now_ms();
    {
        let mut guard = seen.lock().unwrap_or_else(|e| e.into_inner());
        guard.commit_claim(key, snap_gen, now);
    }
    last_activity_ms.store(now, Ordering::Relaxed);
    SingleToastOutcome::Ingested
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    s.chars().take(max).collect()
}

fn collect_binding_texts(binding: &windows::UI::Notifications::NotificationBinding) -> Vec<String> {
    let Ok(texts) = binding.GetTextElements() else {
        return Vec::new();
    };
    let Ok(len) = texts.Size() else {
        return Vec::new();
    };
    let mut parts: Vec<String> = Vec::new();
    for i in 0..len.min(4) {
        let Ok(el) = texts.GetAt(i) else { continue };
        let Ok(text) = el.Text() else { continue };
        let text = text.to_string();
        let trimmed = text.trim();
        if !trimmed.is_empty() && !parts.iter().any(|p| p == trimmed) {
            parts.push(trimmed.to_string());
        }
    }
    parts
}

/// 仅在来源模式允许时读取通知正文；`SourceCountOnly` 绝不调用这里。
/// 优先读 `ToastGeneric`，若缺失或为空则遍历 `Visual.Bindings()` 兜底（兼容传统 ToastText01/02 等模板）。
fn extract_body(notif: &UserNotification) -> Option<String> {
    let toast = notif.Notification().ok()?;
    let visual = toast.Visual().ok()?;
    let mut parts = KnownNotificationBindings::ToastGeneric()
        .ok()
        .and_then(|binding_name| visual.GetBinding(&binding_name).ok())
        .map(|binding| collect_binding_texts(&binding))
        .unwrap_or_default();
    if parts.is_empty()
        && let Ok(bindings) = visual.Bindings()
        && let Ok(b_len) = bindings.Size()
    {
        for bi in 0..b_len.min(4) {
            let Ok(binding) = bindings.GetAt(bi) else {
                continue;
            };
            for text in collect_binding_texts(&binding) {
                if !parts.iter().any(|p| p == &text) {
                    parts.push(text);
                }
                if parts.len() >= 4 {
                    break;
                }
            }
            if parts.len() >= 4 {
                break;
            }
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(truncate_chars(&parts.join(" "), MAX_BODY_CHARS))
    }
}

/// 来源匹配结果：先过滤来源，再决定是否取正文。
struct MatchedSource {
    app_id: String,
    display_name: String,
    summary_with_body: bool,
}

impl Shared {
    async fn update_diag(&self, f: impl FnOnce(&mut HostDiag)) {
        let to_publish = {
            let mut d = self.diag.lock().unwrap_or_else(|e| e.into_inner());
            let before = d.clone();
            f(&mut d);
            if *d == before {
                None
            } else {
                Some(d.to_core())
            }
        };
        if let Some(core_diag) = to_publish {
            self.runtime.announcer_set_win_diagnostics(core_diag).await;
        }
    }

    async fn process_notification(&self, notif: UserNotification, expected_gen: Option<u64>) {
        let (snap_gen, enabled, cfg) = self.runtime.announcer_win_notify_snapshot_policy();
        if !(enabled && cfg.enabled && cfg.desktop_mode_enabled) {
            return;
        }
        let _ = process_single_toast(
            &self.runtime,
            &self.seen,
            &self.baseline_committed_gen,
            &self.generation,
            expected_gen,
            &self.last_activity_ms,
            snap_gen,
            enabled,
            &cfg,
            &notif,
        )
        .await;
    }

    async fn on_changed(
        self: &Arc<Self>,
        listener: UserNotificationListener,
        kind: UserNotificationChangedKind,
        id: u32,
        expected_gen: u64,
    ) {
        if kind != UserNotificationChangedKind::Added {
            return;
        }
        if self.generation.load(Ordering::Acquire) != expected_gen {
            return;
        }
        // 开关关闭或当前策略代次尚未完成基线提交时，不读取通知内容。
        let (snap_gen, enabled, cfg) = self.runtime.announcer_win_notify_snapshot_policy();
        if !(enabled && cfg.enabled && cfg.desktop_mode_enabled) {
            return;
        }
        if self.baseline_committed_gen.load(Ordering::Acquire) != snap_gen {
            return;
        }
        match listener.GetNotification(id) {
            Ok(notif) => self.process_notification(notif, Some(expected_gen)).await,
            Err(err) => {
                if hr_code(&err) == ERR_NOT_FOUND {
                    // 事件通道失效（0x80070490）：下一拍由监督循环降级为快照差分。
                    self.force_fallback.store(true, Ordering::SeqCst);
                }
            }
        }
    }

    async fn stop_active(&self, active: &mut Option<Active>, detail: &str, cancel_win_source: bool) {
        let was_active = active.is_some();
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.baseline_committed_gen.store(0, Ordering::Release);
        if let Some(a) = active.take() {
            if let Some(token) = a.token {
                let _ = a.listener.RemoveNotificationChanged(token);
            }
        }
        self.update_diag(|d| {
            d.subscription_active = false;
            d.snapshot_fallback = false;
            d.detail = detail.to_string();
        })
        .await;
        if was_active && cancel_win_source {
            // P1-4 / 龙娘 P1-3：仅定向撤销 win_notify 来源与归属其的在途/播报任务，绝不误清 CLI / Webhook。
            self.runtime.announcer_cancel_source("win_notify", None).await;
        }
    }

    async fn subscribe(self: &Arc<Self>) -> Result<Active, windows::core::Error> {
        let listener = UserNotificationListener::Current()?;
        let shared = self.clone();
        let handle = tokio::runtime::Handle::current();
        let sub_gen = self.generation.load(Ordering::Acquire);
        // handler 非 Send，只在注册作用域内存活，事件源会自行持有引用。
        let registration = {
            let handler = TypedEventHandler::<
                UserNotificationListener,
                UserNotificationChangedEventArgs,
            >::new(move |sender, args| {
                let Some(args) = args.as_ref() else {
                    return Ok(());
                };
                let Ok(kind) = args.ChangeKind() else {
                    return Ok(());
                };
                let Ok(id) = args.UserNotificationId() else {
                    return Ok(());
                };
                let Some(listener) = sender.as_ref().cloned() else {
                    return Ok(());
                };
                let shared = shared.clone();
                handle.spawn(async move {
                    shared.on_changed(listener, kind, id, sub_gen).await;
                });
                Ok(())
            });
            listener.NotificationChanged(&handler)
        };
        match registration {
            Ok(token) => {
                self.update_diag(|d| {
                    d.subscription_active = true;
                    d.snapshot_fallback = false;
                    d.hresult = None;
                    d.detail = "已订阅桌面通知变更事件。".into();
                })
                .await;
                Ok(Active {
                    listener,
                    token: Some(token),
                    fallback: false,
                })
            }
            Err(err) => {
                let hr = fmt_hr(&err);
                // 订阅失败（含 0x80070490）：自动降级为快照差分，诊断如实记录 HRESULT 与真实轮询周期。
                self.update_diag(|d| {
                    d.subscription_active = false;
                    d.snapshot_fallback = true;
                    d.hresult = Some(hr.clone());
                    d.detail = format!(
                        "订阅通知事件失败（{hr}），已自动切换为快照差分兜底（活跃 0.7 秒 / 空闲 1.5 秒轮询）。"
                    );
                })
                .await;
                Ok(Active {
                    listener,
                    token: None,
                    fallback: true,
                })
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn poll_snapshot(
        &self,
        listener: &UserNotificationListener,
        force_baseline: bool,
        expected_listener_gen: u64,
        snap_gen: u64,
        snap_enabled: bool,
        snap_cfg: &AnnouncerConfig,
    ) -> Result<(SnapshotOutcome, Vec<DiscoveredWinApp>), windows::core::Error> {
        let op = listener.GetNotificationsAsync(NotificationKinds::Toast)?;
        // 先把快照拷贝到 Vec 并释放 WinRT 集合（其句柄非 Send），再进入统一策略代次门禁处理。
        let items: Vec<UserNotification> = {
            let list = op.await?;
            let len = list.Size()?;
            let mut items = Vec::with_capacity(len as usize);
            for i in 0..len {
                if let Ok(notif) = list.GetAt(i) {
                    items.push(notif);
                }
            }
            items
        };
        let discovered = collect_discovered_apps(&items);
        let outcome = process_snapshot_batch(
            &self.runtime,
            &self.seen,
            &self.baseline_committed_gen,
            &self.generation,
            expected_listener_gen,
            &self.last_activity_ms,
            snap_gen,
            snap_enabled,
            snap_cfg,
            force_baseline,
            &items,
        )
        .await;
        Ok((outcome, discovered))
    }

    async fn supervise(self: Arc<Self>) {
        let mut active: Option<Active> = None;
        let mut needs_baseline = true;
        let mut next_access_check = Instant::now();
        let mut last_tick = Instant::now();
        let mut last_calibrate = Instant::now() - Duration::from_secs(3600);
        let mut last_snapshot_publish = Instant::now() - Duration::from_secs(3600);
        let mut retry_after: Option<Instant> = None;
        let mut tick = tokio::time::interval(Duration::from_millis(TICK_MS));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tick.tick().await;
            let now = Instant::now();
            // 休眠/恢复检测：节拍被拉长说明系统刚恢复，重建基线避免补播旧通知。
            if now.duration_since(last_tick) > Duration::from_secs(5) {
                self.baseline_committed_gen.store(0, Ordering::Release);
                needs_baseline = true;
            }
            last_tick = now;
            if self.runtime.announcer_take_win_baseline_rebuild() {
                self.baseline_committed_gen.store(0, Ordering::Release);
                needs_baseline = true;
            }

            let (snap_gen, enabled, cfg) = self.runtime.announcer_win_notify_snapshot_policy();
            let want = enabled && cfg.enabled && cfg.desktop_mode_enabled;
            if !want {
                if active.is_some() {
                    self.stop_active(&mut active, DISABLED_DETAIL, true).await;
                } else {
                    self.baseline_committed_gen.store(0, Ordering::Release);
                    self.update_diag(|d| {
                        if d.subscription_active || d.snapshot_fallback || d.detail != DISABLED_DETAIL {
                            d.subscription_active = false;
                            d.snapshot_fallback = false;
                            d.detail = DISABLED_DETAIL.into();
                        }
                    })
                    .await;
                }
                needs_baseline = true;
                last_calibrate = now - Duration::from_secs(3600);
                continue;
            }

            // P1-3：基于单调递增的 win_notify_policy_gen，任何策略变动（含两拍之间快关快开）
            // 都会使 baseline_committed_gen != snap_gen，强制先静默建基线，绝不回放停用期旧通知。
            if self.baseline_committed_gen.load(Ordering::Acquire) != snap_gen {
                needs_baseline = true;
            }

            if retry_after.is_some_and(|t| now < t) {
                continue;
            }

            // 事件通道报 0x80070490：立刻降级为快照差分并重建基线。
            if self.force_fallback.swap(false, Ordering::SeqCst) {
                if let Some(a) = active.as_mut() {
                    if let Some(token) = a.token.take() {
                        let _ = a.listener.RemoveNotificationChanged(token);
                    }
                    a.fallback = true;
                    self.baseline_committed_gen.store(0, Ordering::Release);
                    needs_baseline = true;
                    self.update_diag(|d| {
                        d.subscription_active = false;
                        d.snapshot_fallback = true;
                        d.hresult = Some(format!("0x{ERR_NOT_FOUND:08X}"));
                        d.detail =
                            "通知事件订阅已失效（0x80070490），已自动切换为快照差分兜底（活跃 0.7 秒 / 空闲 1.5 秒轮询）。"
                                .into();
                    })
                    .await;
                }
            }

            if now >= next_access_check || active.is_none() {
                next_access_check = now + Duration::from_secs(if active.is_some() { 5 } else { 2 });
                match query_access_status().await {
                    Ok(status) if status == UserNotificationListenerAccessStatus::Allowed => {
                        self.update_diag(|d| {
                            d.permission = "allowed".into();
                            d.hresult = None;
                            if !d.subscription_active && !d.snapshot_fallback {
                                d.detail = "已授权，正在准备桌面通知监听。".into();
                            }
                        })
                        .await;
                        if active.is_none() {
                            match self.subscribe().await {
                                Ok(a) => {
                                    active = Some(a);
                                    self.baseline_committed_gen.store(0, Ordering::Release);
                                    needs_baseline = true;
                                }
                                Err(err) => {
                                    let hr = fmt_hr(&err);
                                    let unsupported = hr_code(&err) == ERR_NOT_FOUND;
                                    self.update_diag(|d| {
                                        d.permission = if unsupported { "unsupported" } else { "allowed" }.into();
                                        d.subscription_active = false;
                                        d.snapshot_fallback = false;
                                        d.hresult = Some(hr.clone());
                                        d.detail = format!(
                                            "无法连接 Windows 通知监听（{hr}）；不会读取 wpndatabase.db，稍后自动重试。"
                                        );
                                    })
                                    .await;
                                    retry_after = Some(now + Duration::from_secs(15));
                                    continue;
                                }
                            }
                        }
                    }
                    Ok(status) if status == UserNotificationListenerAccessStatus::Denied => {
                        if active.is_some() {
                            self.stop_active(&mut active, DENIED_DETAIL, true).await;
                        }
                        self.baseline_committed_gen.store(0, Ordering::Release);
                        self.update_diag(|d| {
                            d.permission = "denied".into();
                            d.hresult = None;
                            d.detail = DENIED_DETAIL.into();
                        })
                        .await;
                        needs_baseline = true;
                        continue;
                    }
                    Ok(_) => {
                        if active.is_some() {
                            self.stop_active(&mut active, UNSPECIFIED_DETAIL, true).await;
                        }
                        self.baseline_committed_gen.store(0, Ordering::Release);
                        self.update_diag(|d| {
                            d.permission = "unspecified".into();
                            d.hresult = None;
                            d.detail = UNSPECIFIED_DETAIL.into();
                        })
                        .await;
                        needs_baseline = true;
                        continue;
                    }
                    Err(err) => {
                        let hr = fmt_hr(&err);
                        let unsupported = hr_code(&err) == ERR_NOT_FOUND;
                        if active.is_some() {
                            self.stop_active(&mut active, "查询通知访问状态失败，已停止读取。", true)
                                .await;
                        }
                        self.baseline_committed_gen.store(0, Ordering::Release);
                        self.update_diag(|d| {
                            d.permission = if unsupported { "unsupported" } else { "unknown" }.into();
                            d.subscription_active = false;
                            d.snapshot_fallback = false;
                            d.hresult = Some(hr.clone());
                            d.detail = format!("查询通知访问状态失败（{hr}），稍后自动重试。");
                        })
                        .await;
                        retry_after = Some(now + Duration::from_secs(10));
                        continue;
                    }
                }
            }

            let Some(active_ref) = active.as_ref() else {
                continue;
            };
            let fallback = active_ref.fallback;
            let listener = active_ref.listener.clone();

            let (poll_policy_gen, poll_enabled, poll_cfg) =
                self.runtime.announcer_win_notify_snapshot_policy();
            if !(poll_enabled && poll_cfg.enabled && poll_cfg.desktop_mode_enabled) {
                continue;
            }
            if self.baseline_committed_gen.load(Ordering::Acquire) != poll_policy_gen {
                needs_baseline = true;
            }

            let should_poll = if fallback {
                let last_activity = self.last_activity_ms.load(Ordering::Relaxed);
                let fast = last_activity > 0 && now_ms() - last_activity < ACTIVE_WINDOW_MS;
                let interval = Duration::from_millis(if fast { POLL_FAST_MS } else { POLL_IDLE_MS });
                needs_baseline || now.duration_since(last_calibrate) >= interval
            } else {
                needs_baseline || now.duration_since(last_calibrate) >= Duration::from_secs(CALIBRATE_SECS)
            };
            if !should_poll {
                continue;
            }
            last_calibrate = now;
            let force_baseline = needs_baseline;
            let listener_gen = self.generation.load(Ordering::Acquire);
            match self
                .poll_snapshot(
                    &listener,
                    force_baseline,
                    listener_gen,
                    poll_policy_gen,
                    poll_enabled,
                    &poll_cfg,
                )
                .await
            {
                Ok((outcome, discovered)) => {
                    let count = match outcome {
                        SnapshotOutcome::DiscardedStale { count } => {
                            // 策略代次在异步快照期间变化：整批已丢弃，下一拍必须按最新代次执行静默基线。
                            needs_baseline = true;
                            count
                        }
                        SnapshotOutcome::BaselineCommitted { count, policy_gen } => {
                            // 仅当基线快照成功且期间策略代次未变时才清除 needs_baseline。
                            needs_baseline =
                                self.runtime.announcer_win_notify_policy_gen() != policy_gen;
                            count
                        }
                        SnapshotOutcome::Processed { count, .. } => count,
                    };
                    let has_new_discovered = {
                        let mut d = self.diag.lock().unwrap_or_else(|e| e.into_inner());
                        merge_discovered_apps(&mut d.discovered_apps, &discovered)
                    };
                    let publish = has_new_discovered
                        || count != self.diag.lock().unwrap_or_else(|e| e.into_inner()).snapshot_last_count
                        || now.duration_since(last_snapshot_publish) >= Duration::from_secs(5);
                    if publish {
                        last_snapshot_publish = now;
                        let at = now_ms();
                        self.update_diag(|d| {
                            d.snapshot_last_count = count;
                            d.snapshot_last_at_ms = Some(at);
                            merge_discovered_apps(&mut d.discovered_apps, &discovered);
                        })
                        .await;
                    }
                }
                Err(err) => {
                    let hr = fmt_hr(&err);
                    if hr_code(&err) == ERR_NOT_FOUND {
                        // 快照也报 0x80070490：WinRT 通知接口不可用；绝不改读 wpndatabase.db。
                        self.stop_active(
                            &mut active,
                            &format!(
                                "WinRT 通知接口不可用（{hr}），无法读取桌面通知；不会读取 wpndatabase.db。"
                            ),
                            true,
                        )
                        .await;
                        self.update_diag(|d| {
                            d.permission = "unsupported".into();
                            d.hresult = Some(hr.clone());
                        })
                        .await;
                        retry_after = Some(now + Duration::from_secs(15));
                        needs_baseline = true;
                    } else {
                        self.update_diag(|d| {
                            d.hresult = Some(hr.clone());
                            d.detail = format!("读取通知快照失败（{hr}），稍后重试。");
                        })
                        .await;
                        retry_after = Some(now + Duration::from_secs(3));
                    }
                }
            }
        }
    }
}

/// 启动桌面通知监听监督循环（进程内只启动一次；跨进程由命名互斥量保证单实例）。
pub async fn start(app: tauri::AppHandle, runtime: JarvisRuntime) {
    if HOST.get().is_some() {
        return;
    }
    let _ = APP_HANDLE.set(app);
    let Some(instance) = acquire_instance() else {
        let diag = HostDiag {
            permission: "unknown".into(),
            detail: "另一个 GameMate 宿主进程正在监听桌面通知（单实例保护），本进程不重复读取。"
                .into(),
            ..Default::default()
        };
        runtime.announcer_set_win_diagnostics(diag.to_core()).await;
        return;
    };
    let shared = Arc::new(Shared {
        runtime,
        diag: Mutex::new(HostDiag::default()),
        seen: Mutex::new(SeenSet::new()),
        last_activity_ms: AtomicI64::new(0),
        force_fallback: std::sync::atomic::AtomicBool::new(false),
        generation: AtomicU64::new(0),
        baseline_committed_gen: AtomicU64::new(0),
        _instance: instance,
    });
    if HOST.set(shared.clone()).is_err() {
        return;
    }
    tokio::spawn(shared.supervise());
}

/// 用户显式启用开关后，从 UI 线程发起 WinRT 权限请求。
pub async fn request_access(runtime: &JarvisRuntime) {
    let (enabled, cfg) = runtime.announcer_win_notify_config();
    if !(enabled && cfg.enabled && cfg.desktop_mode_enabled) {
        let diag = HostDiag {
            permission: "unknown".into(),
            detail: "请先启用桌面播报与 Windows 通知来源，再请求通知访问权限。".into(),
            ..Default::default()
        };
        publish_diag(runtime, diag).await;
        return;
    }
    let Some(app) = APP_HANDLE.get() else {
        let diag = HostDiag {
            permission: "unknown".into(),
            detail: "桌面宿主尚未就绪，无法发起通知权限请求。".into(),
            ..Default::default()
        };
        publish_diag(runtime, diag).await;
        return;
    };
    // 权限请求必须在 UI 线程发起：在 UI 线程创建 IAsyncOperation，再回到异步任务等待结果。
    let (tx, rx) = tokio::sync::oneshot::channel();
    let dispatched = app.run_on_main_thread(move || {
        let result = UserNotificationListener::Current()
            .and_then(|listener| listener.RequestAccessAsync());
        let _ = tx.send(result);
    });
    if dispatched.is_err() {
        let diag = HostDiag {
            permission: "unknown".into(),
            detail: "无法在 UI 线程发起通知权限请求，请重试。".into(),
            ..Default::default()
        };
        publish_diag(runtime, diag).await;
        return;
    }
    let outcome = match rx.await {
        Ok(Ok(op)) => match op.into_future().await {
            Ok(status) => {
                let perm = permission_str(status);
                let detail = match perm {
                    "allowed" => "已获得通知访问权限。",
                    "denied" => DENIED_DETAIL,
                    _ => UNSPECIFIED_DETAIL,
                };
                HostDiag {
                    permission: perm.into(),
                    hresult: None,
                    detail: detail.into(),
                    ..Default::default()
                }
            }
            Err(err) => {
                let hr = fmt_hr(&err);
                let unsupported = hr_code(&err) == ERR_NOT_FOUND;
                HostDiag {
                    permission: if unsupported { "unsupported" } else { "unknown" }.into(),
                    hresult: Some(hr.clone()),
                    detail: format!("请求通知访问失败（{hr}），请稍后重试。"),
                    ..Default::default()
                }
            }
        },
        Ok(Err(err)) => {
            let hr = fmt_hr(&err);
            let unsupported = hr_code(&err) == ERR_NOT_FOUND;
            HostDiag {
                permission: if unsupported { "unsupported" } else { "unknown" }.into(),
                hresult: Some(hr.clone()),
                detail: format!("无法连接 Windows 通知接口（{hr}）；不会读取 wpndatabase.db。"),
                ..Default::default()
            }
        }
        Err(_) => HostDiag {
            permission: "unknown".into(),
            detail: "通知权限请求被中断，请重试。".into(),
            ..Default::default()
        },
    };
    apply_host_diag(runtime, outcome).await;
}

/// 只覆盖权限 / HRESULT / 说明，保留订阅与快照状态。
async fn apply_host_diag(runtime: &JarvisRuntime, update: HostDiag) {
    if let Some(shared) = HOST.get() {
        shared
            .update_diag(|d| {
                d.permission = update.permission;
                d.hresult = update.hresult;
                d.detail = update.detail;
            })
            .await;
    } else {
        publish_diag(runtime, update).await;
    }
}

async fn publish_diag(runtime: &JarvisRuntime, diag: HostDiag) {
    runtime.announcer_set_win_diagnostics(diag.to_core()).await;
}

async fn read_snapshot_count_and_discovered(
) -> Result<(u32, Vec<DiscoveredWinApp>), windows::core::Error> {
    let listener = UserNotificationListener::Current()?;
    let op = listener.GetNotificationsAsync(NotificationKinds::Toast)?;
    let list = op.await?;
    let len = list.Size()?;
    let mut items = Vec::with_capacity(len as usize);
    for i in 0..len {
        if let Ok(notif) = list.GetAt(i) {
            items.push(notif);
        }
    }
    let discovered = collect_discovered_apps(&items);
    Ok((len, discovered))
}

/// 独立诊断：实时查询权限、尝试一次快照计数并顺带自动发现本机可监听应用清单（仅元数据、零正文）。
pub async fn run_diagnostics(runtime: &JarvisRuntime) {
    let status = query_access_status().await;
    let mut snapshot_count: Option<u32> = None;
    let mut snapshot_err: Option<String> = None;
    let mut discovered_apps: Vec<DiscoveredWinApp> = Vec::new();
    if matches!(&status, Ok(s) if *s == UserNotificationListenerAccessStatus::Allowed) {
        match read_snapshot_count_and_discovered().await {
            Ok((count, discovered)) => {
                snapshot_count = Some(count);
                discovered_apps = discovered;
            }
            Err(err) => snapshot_err = Some(fmt_hr(&err)),
        }
    }

    let (permission, hresult, detail) = match &status {
        Ok(s) => {
            let perm = permission_str(*s);
            let hr = snapshot_err.clone();
            let detail = match perm {
                "allowed" => match &snapshot_err {
                    Some(hr) => format!("权限已允许，但读取通知快照失败（{hr}）。"),
                    None => "诊断完成：权限已允许；订阅与快照状态见各字段，已观测来源见列表。".to_string(),
                },
                "denied" => DENIED_DETAIL.to_string(),
                _ => UNSPECIFIED_DETAIL.to_string(),
            };
            (perm.to_string(), hr, detail)
        }
        Err(err) => {
            let hr = fmt_hr(err);
            let unsupported = hr_code(err) == ERR_NOT_FOUND;
            (
                if unsupported { "unsupported".into() } else { "unknown".into() },
                Some(hr.clone()),
                format!("查询通知访问状态失败（{hr}）；不会读取 wpndatabase.db。"),
            )
        }
    };

    let at = now_ms();
    if let Some(shared) = HOST.get() {
        shared
            .update_diag(|d| {
                d.permission = permission;
                d.hresult = hresult;
                d.detail = detail;
                merge_discovered_apps(&mut d.discovered_apps, &discovered_apps);
                if let Some(count) = snapshot_count {
                    d.snapshot_last_count = count;
                    d.snapshot_last_at_ms = Some(at);
                }
            })
            .await;
    } else {
        let diag = HostDiag {
            permission,
            hresult,
            snapshot_last_count: snapshot_count.unwrap_or(0),
            snapshot_last_at_ms: snapshot_count.map(|_| at),
            discovered_apps,
            detail,
            ..Default::default()
        };
        publish_diag(runtime, diag).await;
    }
}

// 明确禁止：本模块绝不读取 %LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db，
// 所有通知均通过 WinRT UserNotificationListener 或由此得到的快照读取。

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct AppMatchPolicy {
    app_id: String,
    enabled: bool,
    mode: WinNotifySourceMode,
    aumid_candidates: Vec<String>,
}

/// 基线策略跟踪器：使用独立 `baseline_initialized` 与完整匹配策略 `(app_id, enabled, mode, aumid_candidates)`，
/// 确保「空白名单 → 启用首个来源」与「同 ID 改 AUMID 候选 / 切换模式」均触发基线重建，不回放旧通知。
#[cfg(test)]
#[derive(Debug, Default)]
struct BaselinePolicyTracker {
    baseline_initialized: bool,
    last_policy: Vec<AppMatchPolicy>,
}

#[cfg(test)]
impl BaselinePolicyTracker {
    fn canonical(apps: &[WinNotifyAppConfig]) -> Vec<AppMatchPolicy> {
        let mut out: Vec<AppMatchPolicy> = apps
            .iter()
            .map(|a| {
                let mut candidates = a.aumid_candidates.clone();
                candidates.sort();
                candidates.dedup();
                AppMatchPolicy {
                    app_id: a.app_id.clone(),
                    enabled: a.enabled,
                    mode: a.mode,
                    aumid_candidates: candidates,
                }
            })
            .collect();
        out.sort_by(|a, b| a.app_id.cmp(&b.app_id));
        out
    }

    /// 检查是否需要重建基线，并在无需重建时立即同步 `last_policy`（例如单应用停用或移除），
    /// 防止总开关保持开启时「停用→期间收到旧通知→重新启用」漏检策略变化而回放停用期旧通知。
    fn sync_policy(&mut self, apps: &[WinNotifyAppConfig]) -> bool {
        if !self.baseline_initialized {
            return true;
        }
        let cur = Self::canonical(apps);
        if cur == self.last_policy {
            return false;
        }
        // 任意来源新启用（含从空白名单启用首个来源、停用后再启用）、切换模式、或变更 AUMID 候选均需重建基线。
        let rebuild = cur.iter().any(|next| {
            if !next.enabled {
                return false;
            }
            match self.last_policy.iter().find(|prev| prev.app_id == next.app_id) {
                None => true,
                Some(prev) => {
                    !prev.enabled
                        || prev.mode != next.mode
                        || prev.aumid_candidates != next.aumid_candidates
                }
            }
        });
        if !rebuild {
            self.last_policy = cur;
        }
        rebuild
    }

    fn commit_baseline(&mut self, apps: &[WinNotifyAppConfig]) {
        self.last_policy = Self::canonical(apps);
        self.baseline_initialized = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, enabled: bool, mode: WinNotifySourceMode, candidates: &[&str]) -> WinNotifyAppConfig {
        WinNotifyAppConfig {
            app_id: id.into(),
            display_name: id.into(),
            enabled,
            mode,
            allow_cloud_summary: false,
            allow_cloud_tts: false,
            aumid_candidates: candidates.iter().map(|s| (*s).to_string()).collect(),
            learned_aumid: None,
        }
    }

    #[test]
    fn baseline_tracker_rebuilds_from_empty_whitelist_and_on_aumid_candidate_changes() {
        let mut tracker = BaselinePolicyTracker::default();
        // 1) 初始空白名单：需要首次基线，提交后归稳。
        let empty: Vec<WinNotifyAppConfig> = vec![];
        assert!(tracker.sync_policy(&empty));
        tracker.commit_baseline(&empty);
        assert!(!tracker.sync_policy(&empty));

        // 2) 空 → 启用首个来源：必须重建基线（旧逻辑依赖 !last_app_policy.is_empty() 会漏掉）。
        let first_enabled = vec![app("Weixin", true, WinNotifySourceMode::SourceCountOnly, &["Weixin"])];
        assert!(tracker.sync_policy(&first_enabled));
        tracker.commit_baseline(&first_enabled);
        assert!(!tracker.sync_policy(&first_enabled));

        // 3) 同 ID 改 AUMID 候选：必须重建基线。
        let changed_candidates = vec![app(
            "Weixin",
            true,
            WinNotifySourceMode::SourceCountOnly,
            &["Weixin", "Tencent.WeChat"],
        )];
        assert!(tracker.sync_policy(&changed_candidates));
        tracker.commit_baseline(&changed_candidates);
        assert!(!tracker.sync_policy(&changed_candidates));

        // 4) 历史静默、新通知只报一次（SeenSet 语义验证）。
        let mut seen = SeenSet::new();
        let old_key = dedupe_key("Tencent.WeChat", 10, 1000);
        // 基线标记旧通知：首次 mark 记录为已见但不播报。
        assert!(seen.mark(old_key.clone(), 1000));
        // 基线后轮询再次看到旧通知 -> 返回 false（静默不回放）。
        assert!(!seen.mark(old_key, 2000));
        // 新通知到来 -> 首次返回 true（播报一次），重复扫描返回 false。
        let new_key = dedupe_key("Tencent.WeChat", 11, 3000);
        assert!(seen.mark(new_key.clone(), 3000));
        assert!(!seen.mark(new_key, 4000));
    }

    #[test]
    fn disabling_and_reenabling_single_app_while_master_on_rebuilds_baseline_without_replaying_old_toast() {
        let mut tracker = BaselinePolicyTracker::default();
        let mut seen = SeenSet::new();
        let enabled_weixin = vec![app("Weixin", true, WinNotifySourceMode::SourceCountOnly, &["Weixin"])];
        let disabled_weixin = vec![app("Weixin", false, WinNotifySourceMode::SourceCountOnly, &["Weixin"])];

        // 1) 总开关保持开启，微信初始启用并完成基线提交。
        assert!(tracker.sync_policy(&enabled_weixin));
        tracker.commit_baseline(&enabled_weixin);
        assert!(!tracker.sync_policy(&enabled_weixin));

        // 2) 单关微信（总开关不变）：sync_policy 立即更新 last_policy，记录微信已停用。
        assert!(!tracker.sync_policy(&disabled_weixin));

        // 3) 停用期间收到一条旧通知（因微信已停用未进入 SeenSet）。
        let during_disabled_key = dedupe_key("Weixin", 501, 10_000);

        // 4) 重新启用微信：sync_policy 必须检测到策略变化并要求先静默重建基线。
        assert!(
            tracker.sync_policy(&enabled_weixin),
            "总开关未关时，微信停用后再启用必须触发重建基线"
        );
        // 基线扫描静默登记停用期旧通知（0 次播报），成功后提交基线。
        let mut spoken_during_reenable = 0u32;
        assert!(seen.mark(during_disabled_key.clone(), 15_000));
        tracker.commit_baseline(&enabled_weixin);
        assert!(!tracker.sync_policy(&enabled_weixin));
        // 后续常规轮询再次扫描到停用期旧通知：因已在基线 SeenSet 中，播报次数仍为 0。
        if seen.mark(during_disabled_key, 16_000) {
            spoken_during_reenable += 1;
        }
        assert_eq!(spoken_during_reenable, 0, "停用期旧通知绝不能在重启后回放");

        // 5) 注入重启后的下一条新通知：仅播报 1 次。
        let fresh_key = dedupe_key("Weixin", 502, 20_000);
        let mut spoken_fresh = 0u32;
        if seen.mark(fresh_key.clone(), 20_000) {
            spoken_fresh += 1;
        }
        if seen.mark(fresh_key, 21_000) {
            spoken_fresh += 1;
        }
        assert_eq!(spoken_fresh, 1, "重启后的新通知应且仅应播报 1 次");
    }

    struct FakeToast {
        aumid: String,
        display_name: String,
        id: u32,
        creation_ticks: i64,
        body: String,
        body_reads: Arc<std::sync::atomic::AtomicUsize>,
    }

    impl FakeToast {
        fn new(id: u32, ticks: i64, body: &str) -> (Self, Arc<std::sync::atomic::AtomicUsize>) {
            let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            (
                Self {
                    aumid: "Weixin".into(),
                    display_name: "微信".into(),
                    id,
                    creation_ticks: ticks,
                    body: body.into(),
                    body_reads: reads.clone(),
                },
                reads,
            )
        }
    }

    impl SnapshotToast for FakeToast {
        fn aumid(&self) -> Option<String> {
            Some(self.aumid.clone())
        }
        fn display_name(&self) -> Option<String> {
            Some(self.display_name.clone())
        }
        fn id(&self) -> u32 {
            self.id
        }
        fn creation_ticks(&self) -> i64 {
            self.creation_ticks
        }
        fn read_body(&self) -> Option<String> {
            self.body_reads.fetch_add(1, Ordering::SeqCst);
            Some(self.body.clone())
        }
    }

    async fn set_weixin_enabled(rt: &JarvisRuntime, rev: u64, enabled: bool) -> u64 {
        let mut apps = rt.announcer_win_notify_config().1.win_notify_apps;
        for a in &mut apps {
            if a.app_id == "Weixin" {
                a.enabled = enabled;
                a.mode = WinNotifySourceMode::SummaryWithBody;
            }
        }
        let snap = rt
            .handle_command(jarvis_core::protocol::CoreCommand::AnnouncerUpdateConfig {
                expected_revision: rev,
                patch: serde_json::json!({
                    "enabled": true,
                    "desktop_mode_enabled": true,
                    "win_notify_enabled": true,
                    "win_notify_apps": apps,
                }),
            })
            .await
            .unwrap();
        snap.announcer.revision
    }

    #[tokio::test]
    async fn interleaving_1_async_snapshot_across_disable_and_reenable_never_reads_or_ingests_stale_toast() {
        let rt = JarvisRuntime::new_synthetic();
        rt.set_synthetic_running(true).await;
        let seen = Arc::new(Mutex::new(SeenSet::new()));
        let baseline_committed_gen = Arc::new(AtomicU64::new(0));
        let listener_gen = Arc::new(AtomicU64::new(1));
        let last_activity_ms = Arc::new(AtomicI64::new(0));

        // 1) 总开关开 + 微信启用（SummaryWithBody），建立初始基线。
        let rev = set_weixin_enabled(&rt, 0, true).await;
        let (g1, en1, cfg1) = rt.announcer_win_notify_snapshot_policy();
        let empty: Vec<FakeToast> = vec![];
        assert_eq!(
            process_snapshot_batch(
                &rt,
                &seen,
                &baseline_committed_gen,
                &listener_gen,
                1,
                &last_activity_ms,
                g1,
                en1,
                &cfg1,
                false,
                &empty,
            )
            .await,
            SnapshotOutcome::BaselineCommitted {
                count: 0,
                policy_gen: g1,
            }
        );

        // 2) 单关微信并让监听观察到停用（提交停用态基线 g2）。
        let rev = set_weixin_enabled(&rt, rev, false).await;
        let (g2, en2, cfg2) = rt.announcer_win_notify_snapshot_policy();
        assert!(g2 > g1);
        assert_eq!(
            process_snapshot_batch(
                &rt,
                &seen,
                &baseline_committed_gen,
                &listener_gen,
                1,
                &last_activity_ms,
                g2,
                en2,
                &cfg2,
                false,
                &empty,
            )
            .await,
            SnapshotOutcome::BaselineCommitted {
                count: 0,
                policy_gen: g2,
            }
        );

        // 3) 停用期产生通知 501；发起普通快照（捕获 g2），在系统返回前用屏障暂停。
        let (toast_501, reads_501) = FakeToast::new(501, 10_000, "停用期旧消息正文");
        let barrier_entered = Arc::new(tokio::sync::Barrier::new(2));
        let barrier_release = Arc::new(tokio::sync::Barrier::new(2));
        let rt_snap = rt.clone();
        let seen_snap = seen.clone();
        let committed_snap = baseline_committed_gen.clone();
        let lgen_snap = listener_gen.clone();
        let act_snap = last_activity_ms.clone();
        let entered_clone = barrier_entered.clone();
        let release_clone = barrier_release.clone();

        let inflight = tokio::spawn(async move {
            let (snap_gen, snap_en, snap_cfg) = rt_snap.announcer_win_notify_snapshot_policy();
            assert_eq!(snap_gen, g2);
            // 模拟 WinRT GetNotificationsAsync 尚未返回时停在屏障处。
            entered_clone.wait().await;
            release_clone.wait().await;
            let items = vec![toast_501];
            process_snapshot_batch(
                &rt_snap,
                &seen_snap,
                &committed_snap,
                &lgen_snap,
                1,
                &act_snap,
                snap_gen,
                snap_en,
                &snap_cfg,
                false,
                &items,
            )
            .await
        });

        // 4) 快照已发出但未返回期间，重新启用微信（policy_gen 推进到 g3）。
        barrier_entered.wait().await;
        let _rev = set_weixin_enabled(&rt, rev, true).await;
        let (g3, en3, cfg3) = rt.announcer_win_notify_snapshot_policy();
        assert!(g3 > g2);
        // 释放包含 501 的过期快照。
        barrier_release.wait().await;
        let outcome = inflight.await.unwrap();
        assert_eq!(outcome, SnapshotOutcome::DiscardedStale { count: 1 });
        assert_eq!(reads_501.load(Ordering::SeqCst), 0, "过期快照不得读取 501 正文");
        let state = rt
            .handle_command(jarvis_core::protocol::CoreCommand::AnnouncerGetState)
            .await
            .unwrap();
        assert_eq!(state.announcer.queue_len, 0, "过期快照不得将 501 入队");

        // 5) 下一轮按最新代次 g3 执行静默基线（含 501）：仍为 0 正文读取、0 入队。
        let (toast_501_base, reads_501_base) = FakeToast::new(501, 10_000, "停用期旧消息正文");
        let base_items = vec![toast_501_base];
        assert_eq!(
            process_snapshot_batch(
                &rt,
                &seen,
                &baseline_committed_gen,
                &listener_gen,
                1,
                &last_activity_ms,
                g3,
                en3,
                &cfg3,
                false,
                &base_items,
            )
            .await,
            SnapshotOutcome::BaselineCommitted {
                count: 1,
                policy_gen: g3,
            }
        );
        assert_eq!(reads_501_base.load(Ordering::SeqCst), 0, "静默基线不得读取 501 正文");
        let state = rt
            .handle_command(jarvis_core::protocol::CoreCommand::AnnouncerGetState)
            .await
            .unwrap();
        assert_eq!(state.announcer.queue_len, 0, "静默基线不得将 501 入队");

        // 6) 新通知 502 到达（快照同时含 501 与 502）：501 仍 0 正文读取/0 入队，502 仅入队 1 次。
        let (toast_501_after, reads_501_after) = FakeToast::new(501, 10_000, "停用期旧消息正文");
        let (toast_502, reads_502) = FakeToast::new(502, 20_000, "重启后的新消息");
        let next_items = vec![toast_501_after, toast_502];
        assert_eq!(
            process_snapshot_batch(
                &rt,
                &seen,
                &baseline_committed_gen,
                &listener_gen,
                1,
                &last_activity_ms,
                g3,
                en3,
                &cfg3,
                false,
                &next_items,
            )
            .await,
            SnapshotOutcome::Processed {
                count: 2,
                ingested: 1,
            }
        );
        assert_eq!(reads_501_after.load(Ordering::SeqCst), 0, "历史 501 不得读取正文");
        assert_eq!(reads_502.load(Ordering::SeqCst), 1, "新通知 502 应仅读取一次正文");
        let state = rt
            .handle_command(jarvis_core::protocol::CoreCommand::AnnouncerGetState)
            .await
            .unwrap();
        assert_eq!(state.announcer.queue_len, 1, "仅新通知 502 应入队 1 次");
    }

    #[tokio::test]
    async fn interleaving_2_fast_disable_and_reenable_between_polls_rebuilds_baseline_by_policy_gen() {
        let rt = JarvisRuntime::new_synthetic();
        rt.set_synthetic_running(true).await;
        let seen = Mutex::new(SeenSet::new());
        let baseline_committed_gen = AtomicU64::new(0);
        let listener_gen = AtomicU64::new(1);
        let last_activity_ms = AtomicI64::new(0);

        // 1) 总开关开 + 微信启用，完成基线提交（g1）。
        let rev = set_weixin_enabled(&rt, 0, true).await;
        let (g1, en1, cfg1) = rt.announcer_win_notify_snapshot_policy();
        let empty: Vec<FakeToast> = vec![];
        assert_eq!(
            process_snapshot_batch(
                &rt,
                &seen,
                &baseline_committed_gen,
                &listener_gen,
                1,
                &last_activity_ms,
                g1,
                en1,
                &cfg1,
                false,
                &empty,
            )
            .await,
            SnapshotOutcome::BaselineCommitted {
                count: 0,
                policy_gen: g1,
            }
        );

        // 2) 两次轮询间隙内快速完成微信「关 → 开」（中间无任何快照采样），配置内容前后完全相同但 policy_gen 递增。
        let rev = set_weixin_enabled(&rt, rev, false).await;
        let g_mid = rt.announcer_win_notify_policy_gen();
        let _rev = set_weixin_enabled(&rt, rev, true).await;
        let (g3, en3, cfg3) = rt.announcer_win_notify_snapshot_policy();
        assert!(g_mid > g1 && g3 > g_mid, "快关快开必须使 policy_gen 单调递增");

        // 3) 下一次采样拿到含停用期 501 的快照：因 baseline_committed_gen (g1) != g3，必先静默建基线。
        let (toast_501, reads_501) = FakeToast::new(501, 10_000, "快关快开停用期旧消息");
        let items_with_501 = vec![toast_501];
        assert_eq!(
            process_snapshot_batch(
                &rt,
                &seen,
                &baseline_committed_gen,
                &listener_gen,
                1,
                &last_activity_ms,
                g3,
                en3,
                &cfg3,
                false,
                &items_with_501,
            )
            .await,
            SnapshotOutcome::BaselineCommitted {
                count: 1,
                policy_gen: g3,
            }
        );
        assert_eq!(reads_501.load(Ordering::SeqCst), 0, "快关快开静默基线不得读取 501 正文");
        let state = rt
            .handle_command(jarvis_core::protocol::CoreCommand::AnnouncerGetState)
            .await
            .unwrap();
        assert_eq!(state.announcer.queue_len, 0, "停用期 501 不得入队");

        // 4) 随后新通知 502 到达：仅入队 1 次，重复扫描不再入队。
        let (toast_501_dup, reads_501_dup) = FakeToast::new(501, 10_000, "快关快开停用期旧消息");
        let (toast_502, reads_502) = FakeToast::new(502, 20_000, "重启后新消息");
        let items_with_502 = vec![toast_501_dup, toast_502];
        assert_eq!(
            process_snapshot_batch(
                &rt,
                &seen,
                &baseline_committed_gen,
                &listener_gen,
                1,
                &last_activity_ms,
                g3,
                en3,
                &cfg3,
                false,
                &items_with_502,
            )
            .await,
            SnapshotOutcome::Processed {
                count: 2,
                ingested: 1,
            }
        );
        assert_eq!(reads_501_dup.load(Ordering::SeqCst), 0);
        assert_eq!(reads_502.load(Ordering::SeqCst), 1);

        // 再扫描一次确认 502 不重复入队。
        let (toast_502_again, reads_502_again) = FakeToast::new(502, 20_000, "重启后新消息");
        assert_eq!(
            process_snapshot_batch(
                &rt,
                &seen,
                &baseline_committed_gen,
                &listener_gen,
                1,
                &last_activity_ms,
                g3,
                en3,
                &cfg3,
                false,
                &[toast_502_again],
            )
            .await,
            SnapshotOutcome::Processed {
                count: 1,
                ingested: 0,
            }
        );
        assert_eq!(reads_502_again.load(Ordering::SeqCst), 0);
        let state = rt
            .handle_command(jarvis_core::protocol::CoreCommand::AnnouncerGetState)
            .await
            .unwrap();
        assert_eq!(state.announcer.queue_len, 1, "新通知 502 应且仅应入队 1 次");
    }

    #[tokio::test]
    async fn phase7_concurrent_callback_and_snapshot_same_toast_reads_and_ingests_once() {
        let rt = JarvisRuntime::new_synthetic();
        // 不开启 running（纯桌面独立模式），验证订阅回调与定期校准并发投递同一 502 时：
        // 正文读取次数、成功入队次数与队列/历史批次 count 均为 1；且失败占坑按代次释放不阻塞新代次。
        let _rev = set_weixin_enabled(&rt, 0, true).await;
        let seen = Arc::new(Mutex::new(SeenSet::new()));
        let baseline_committed_gen = Arc::new(AtomicU64::new(0));
        let listener_gen = Arc::new(AtomicU64::new(1));
        let last_activity_ms = Arc::new(AtomicI64::new(0));

        let (g1, en1, cfg1) = rt.announcer_win_notify_snapshot_policy();
        let empty: Vec<FakeToast> = vec![];
        assert_eq!(
            process_snapshot_batch(
                &rt,
                &seen,
                &baseline_committed_gen,
                &listener_gen,
                1,
                &last_activity_ms,
                g1,
                en1,
                &cfg1,
                false,
                &empty,
            )
            .await,
            SnapshotOutcome::BaselineCommitted {
                count: 0,
                policy_gen: g1,
            }
        );

        let shared_reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let toast_cb = FakeToast {
            aumid: r"D:\program\Weixin\Weixin.exe".into(),
            display_name: "微信".into(),
            id: 502,
            creation_ticks: 20_000,
            body: "并发同一条微信消息".into(),
            body_reads: shared_reads.clone(),
        };
        let toast_snap = FakeToast {
            aumid: r"D:\program\Weixin\Weixin.exe".into(),
            display_name: "微信".into(),
            id: 502,
            creation_ticks: 20_000,
            body: "并发同一条微信消息".into(),
            body_reads: shared_reads.clone(),
        };

        let snap_items = [toast_snap];
        let (cb_res, snap_res) = tokio::join!(
            process_single_toast(
                &rt,
                &seen,
                &baseline_committed_gen,
                &listener_gen,
                Some(1),
                &last_activity_ms,
                g1,
                en1,
                &cfg1,
                &toast_cb,
            ),
            process_snapshot_batch(
                &rt,
                &seen,
                &baseline_committed_gen,
                &listener_gen,
                1,
                &last_activity_ms,
                g1,
                en1,
                &cfg1,
                false,
                &snap_items,
            )
        );
        let total_ingested = u32::from(cb_res == SingleToastOutcome::Ingested)
            + match snap_res {
                SnapshotOutcome::Processed { ingested, .. } => ingested,
                other => panic!("unexpected snapshot outcome: {other:?}"),
            };
        assert_eq!(shared_reads.load(Ordering::SeqCst), 1, "并发同一 502 仅允许读 1 次正文");
        assert_eq!(total_ingested, 1, "并发同一 502 仅允许成功入队 1 次");
        let state = rt
            .handle_command(jarvis_core::protocol::CoreCommand::AnnouncerGetState)
            .await
            .unwrap();
        assert_eq!(state.announcer.queue_len, 1, "队列长度应严格为 1");
        assert_eq!(state.announcer.history.len(), 1, "历史仅应记 1 条入队");
        assert_eq!(state.announcer.history[0].count, 1, "批次 count 应严格为 1");

        // 验证失败/过期占坑按代次释放，绝不误删更新代次的占坑。
        let mut s = SeenSet::new();
        assert!(s.try_claim("k1", 10));
        assert!(!s.try_claim("k1", 10), "同代次并发必须互斥");
        // 新代次接管占坑后，旧代次释放不得清除新代次占坑。
        assert!(s.try_claim("k1", 11));
        s.release_claim("k1", 10);
        assert!(!s.try_claim("k1", 11), "旧代次释放绝不能误删新代次占坑");
        s.release_claim("k1", 11);
        assert!(s.try_claim("k1", 11), "新代次释放后可重新占坑");
    }

    #[test]
    fn collect_discovered_apps_deduplicates_without_reading_notification_body() {
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let items = vec![
            FakeToast {
                aumid: "OpenAI.Codex_2p2nqsd0c76g0!App".into(),
                display_name: "ChatGPT".into(),
                id: 1,
                creation_ticks: 100,
                body: "绝不可读取的私人对话".into(),
                body_reads: reads.clone(),
            },
            FakeToast {
                aumid: "openai.codex_2p2nqsd0c76g0!app".into(),
                display_name: "ChatGPT".into(),
                id: 2,
                creation_ticks: 200,
                body: "重复项也不得读取".into(),
                body_reads: reads.clone(),
            },
            FakeToast {
                aumid: "com.stablyai.orca".into(),
                display_name: "Orca".into(),
                id: 3,
                creation_ticks: 300,
                body: "绝不可读取".into(),
                body_reads: reads.clone(),
            },
        ];
        let discovered = collect_discovered_apps(&items);
        assert_eq!(reads.load(Ordering::SeqCst), 0, "自动发现应用绝不能读取任何通知正文");
        assert_eq!(discovered.len(), 2, "同 AUMID 忽略大小写去重");
        assert_eq!(discovered[0].display_name, "ChatGPT");
        assert_eq!(discovered[1].display_name, "Orca");
    }
}
