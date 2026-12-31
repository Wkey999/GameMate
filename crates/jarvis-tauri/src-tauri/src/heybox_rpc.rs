//! 小黑盒纯 PC 一体化无头受管引擎（`GameMate.exe --heybox-bridge`）。
//!
//! 协议 v2：NDJSON stdio，stdout 只写协议帧（单行 JSON + `\n` + flush）。
//! - 握手：`ready` / `already_running` 错误帧
//! - 控制：`ping` -> `pong`、`quit` -> `bye`
//! - RPC：`invoke` -> `result`，仅允许 52 个既有 Tauri 命令白名单，写请求按 `req_id` 有界 LRU 去重
//! - 事件：`event`（session_id + 递增 seq），高频麦克风电平合并到 <= 5 Hz，响应优先于电平

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{Hash, Hasher};
use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use jarvis_core::protocol::{CoreCommand, MusicLyricSnapshot};
use jarvis_core::{CoreEvent, JarvisRuntime};
use serde_json::{Value, json};
use tauri::{AppHandle, Manager};

use crate::heybox_companion::{StdoutSink, instance_lock};
use crate::subtitle_native::SubtitleOverlayController;

pub const PROTOCOL: u32 = 2;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const ALREADY_RUNNING_MESSAGE: &str =
    "检测到本机已有另一个 GameMate 实例正在运行，请先退出后再启动小黑盒版。";
pub const LOCK_FAILED_MESSAGE: &str = "无法获取实例互斥锁，已拒绝启动。";
pub const ID_CONFLICT_MESSAGE: &str = "请求编号冲突，已拒绝执行";
pub const UNAUTHORIZED_PATH_MESSAGE: &str =
    "启动脚本路径未经原生文件选择框授权，已拒绝写入遥测组件或修改配置。";
pub const CAPABILITIES: [&str; 5] = ["rpc", "events", "subtitle", "voice", "vision"];

/// 高频电平事件最小发送间隔（<= 5 Hz）。
pub const LEVEL_INTERVAL: Duration = Duration::from_millis(200);
const PRIORITY_CAPACITY: usize = 1024;
const EVENT_CAPACITY: usize = 256;
const DEDUPE_CAPACITY: usize = 256;

static BRIDGE_MODE: AtomicBool = AtomicBool::new(false);
static ACTIVE_BRIDGE: OnceLock<Arc<Bridge>> = OnceLock::new();

pub fn mark_bridge_mode() {
    BRIDGE_MODE.store(true, Ordering::Release);
}

pub fn is_bridge_mode() -> bool {
    BRIDGE_MODE.load(Ordering::Acquire)
}

pub fn install_active_bridge(bridge: Arc<Bridge>) {
    let _ = ACTIVE_BRIDGE.set(bridge);
}

/// 供 lib.rs 里已有的 Tauri 事件发射点（模型下载进度等）在桥接态改道到事件流。
pub fn emit_bridge_event(event: &str, payload: Value) {
    if let Some(bridge) = ACTIVE_BRIDGE.get() {
        bridge.emit_event(event, payload);
    }
}

// ───────────────────────────── 帧格式 ─────────────────────────────

fn json_str(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
}

fn json_value(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".to_string())
}

pub fn frame_ready(session_id: &str) -> String {
    let capabilities = json_value(&json!(CAPABILITIES));
    format!(
        "{{\"type\":\"ready\",\"protocol\":{PROTOCOL},\"mode\":\"bridge\",\"version\":\"{VERSION}\",\"session_id\":{},\"capabilities\":{capabilities}}}\n",
        json_str(session_id)
    )
}

pub fn frame_already_running() -> String {
    frame_error("already_running", ALREADY_RUNNING_MESSAGE)
}

pub fn frame_lock_failed() -> String {
    frame_error("lock_failed", LOCK_FAILED_MESSAGE)
}

pub fn frame_error(code: &str, message: &str) -> String {
    format!(
        "{{\"type\":\"error\",\"protocol\":{PROTOCOL},\"code\":{},\"message\":{}}}\n",
        json_str(code),
        json_str(message)
    )
}

pub fn frame_pong(id: &str, pings: usize) -> String {
    format!(
        "{{\"id\":{},\"type\":\"pong\",\"protocol\":{PROTOCOL},\"mode\":\"bridge\",\"pings\":{pings},\"version\":\"{VERSION}\"}}\n",
        json_str(id)
    )
}

pub fn frame_bye(id: &str) -> String {
    format!(
        "{{\"id\":{},\"type\":\"bye\",\"protocol\":{PROTOCOL},\"mode\":\"bridge\",\"version\":\"{VERSION}\"}}\n",
        json_str(id)
    )
}

pub fn frame_result_ok(session_id: &str, id: &str, data: &Value) -> String {
    format!(
        "{{\"type\":\"result\",\"session_id\":{},\"id\":{},\"ok\":true,\"data\":{}}}\n",
        json_str(session_id),
        json_str(id),
        json_value(data)
    )
}

pub fn frame_result_err(session_id: &str, id: &str, error: &RpcError) -> String {
    format!(
        "{{\"type\":\"result\",\"session_id\":{},\"id\":{},\"ok\":false,\"error\":{{\"code\":{},\"message\":{}}}}}\n",
        json_str(session_id),
        json_str(id),
        json_str(&error.code),
        json_str(&error.message)
    )
}

pub fn frame_event(session_id: &str, seq: u64, event: &str, payload: &Value) -> String {
    format!(
        "{{\"type\":\"event\",\"session_id\":{},\"seq\":{seq},\"event\":{},\"payload\":{}}}\n",
        json_str(session_id),
        json_str(event),
        json_value(payload)
    )
}

// ───────────────────────────── 入站解析 ─────────────────────────────

#[derive(Debug, PartialEq)]
pub enum BridgeInbound {
    Ping { id: String },
    Quit { id: String },
    Invoke { id: String, cmd: String, args: Value },
    InvalidInvoke { id: String, code: String, message: String },
    Ignored,
}

pub fn sanitize_id(raw: Option<String>, fallback: &str) -> String {
    let candidate = raw.unwrap_or_else(|| fallback.to_string());
    let cleaned: String = candidate
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .take(48)
        .collect();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

/// 解析一行入站 NDJSON；空行、非法 JSON 或缺少字符串 `type` 返回 None。
pub fn parse_bridge_line(line: &str) -> Option<BridgeInbound> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let value: Value = serde_json::from_str(trimmed).ok()?;
    let obj = value.as_object()?;
    let kind = obj.get("type")?.as_str()?.trim();
    if kind.is_empty() {
        return None;
    }
    let raw_id = obj.get("id").and_then(|v| v.as_str()).map(str::to_string);
    let id = sanitize_id(raw_id, "msg");
    Some(match kind {
        "ping" => BridgeInbound::Ping { id },
        "quit" => BridgeInbound::Quit { id },
        "invoke" => {
            let cmd = obj
                .get("cmd")
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if cmd.is_empty() {
                return Some(BridgeInbound::InvalidInvoke {
                    id,
                    code: "invalid_request".to_string(),
                    message: "invoke 缺少命令名称。".to_string(),
                });
            }
            let args = match obj.get("args") {
                None | Some(Value::Null) => json!({}),
                Some(Value::Object(map)) => Value::Object(map.clone()),
                Some(_) => {
                    return Some(BridgeInbound::InvalidInvoke {
                        id,
                        code: "invalid_args".to_string(),
                        message: "invoke 的 args 必须是 JSON 对象。".to_string(),
                    });
                }
            };
            BridgeInbound::Invoke { id, cmd, args }
        }
        _ => BridgeInbound::Ignored,
    })
}

// ───────────────────────────── 有界单写队列 ─────────────────────────────

struct OutboxInner {
    priority: VecDeque<String>,
    events: VecDeque<(String, Value)>,
    level: Option<(String, Value)>,
    closed: bool,
    dropped_events: u64,
    last_level_emit: Option<Instant>,
}

/// 单写线程队列：响应/控制帧 > 普通事件 > 高频电平（只保留最新值，按 <= 5 Hz 发送）。
pub struct Outbox {
    inner: Mutex<OutboxInner>,
    cv: Condvar,
    writer: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Outbox {
    pub fn new(sink: StdoutSink, session_id: String) -> Arc<Self> {
        let outbox = Arc::new(Self {
            inner: Mutex::new(OutboxInner {
                priority: VecDeque::new(),
                events: VecDeque::new(),
                level: None,
                closed: false,
                dropped_events: 0,
                last_level_emit: None,
            }),
            cv: Condvar::new(),
            writer: Mutex::new(None),
        });
        let worker = outbox.clone();
        let handle = std::thread::Builder::new()
            .name("gamemate-heybox-bridge-writer".into())
            .spawn(move || worker.writer_loop(sink, session_id))
            .ok();
        if let Ok(mut slot) = outbox.writer.lock() {
            *slot = handle;
        }
        outbox
    }

    pub fn push_priority(&self, line: String) {
        let Ok(mut inner) = self.inner.lock() else { return };
        if inner.closed {
            return;
        }
        if inner.priority.len() >= PRIORITY_CAPACITY {
            inner.priority.pop_front();
        }
        inner.priority.push_back(line);
        self.cv.notify_all();
    }

    pub fn push_event(&self, event: &str, payload: Value) {
        let Ok(mut inner) = self.inner.lock() else { return };
        if inner.closed {
            return;
        }
        if inner.events.len() >= EVENT_CAPACITY {
            inner.events.pop_front();
            inner.dropped_events = inner.dropped_events.saturating_add(1);
        }
        inner.events.push_back((event.to_string(), payload));
        self.cv.notify_all();
    }

    pub fn push_level(&self, event: &str, payload: Value) {
        let Ok(mut inner) = self.inner.lock() else { return };
        if inner.closed {
            return;
        }
        inner.level = Some((event.to_string(), payload));
        self.cv.notify_all();
    }

    pub fn close(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.closed = true;
            self.cv.notify_all();
        }
    }

    /// 关闭队列并把队列里剩余帧（bye/error 等）冲刷完再返回。
    pub fn close_and_join(&self) {
        self.close();
        let handle = self.writer.lock().ok().and_then(|mut slot| slot.take());
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }

    fn writer_loop(&self, mut sink: StdoutSink, session_id: String) {
        let mut seq: u64 = 0;
        loop {
            let Ok(mut inner) = self.inner.lock() else { return };
            let line = loop {
                if let Some(line) = inner.priority.pop_front() {
                    break line;
                }
                if let Some((event, payload)) = inner.events.pop_front() {
                    seq = seq.saturating_add(1);
                    break frame_event(&session_id, seq, &event, &payload);
                }
                if inner.level.is_some() {
                    let now = Instant::now();
                    let due = inner
                        .last_level_emit
                        .map_or(true, |last| now.duration_since(last) >= LEVEL_INTERVAL);
                    if due || inner.closed {
                        let (event, payload) = inner.level.take().expect("level present");
                        inner.last_level_emit = Some(now);
                        seq = seq.saturating_add(1);
                        break frame_event(&session_id, seq, &event, &payload);
                    }
                    let last = inner.last_level_emit.unwrap_or(now);
                    let wait = LEVEL_INTERVAL.saturating_sub(now.duration_since(last));
                    let Ok((guard, _)) = self.cv.wait_timeout(inner, wait) else { return };
                    inner = guard;
                    continue;
                }
                if inner.closed {
                    return;
                }
                let Ok(guard) = self.cv.wait(inner) else { return };
                inner = guard;
            };
            drop(inner);
            let _ = sink.write_all(line.as_bytes());
            let _ = sink.flush();
        }
    }
}

// ───────────────────────────── req_id 去重缓存 ─────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct RpcError {
    pub code: String,
    pub message: String,
}

impl RpcError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CachedReply {
    Ok(Value),
    Err(RpcError),
}

#[derive(Debug, PartialEq)]
pub enum DedupeGate {
    Execute,
    Replay(CachedReply),
    InFlight,
    Conflict,
}

#[derive(Debug, Clone)]
struct DedupeEntry {
    digest: String,
    reply: CachedReply,
}

/// 有界 LRU：按 req_id 缓存写请求终态，同时保存 `cmd + canonical args` 摘要。
/// 同 req_id 同摘要 → 幂等重放；同 req_id 不同 cmd/args → Conflict 拒绝执行。
pub struct DedupeCache {
    cap: usize,
    order: VecDeque<String>,
    map: HashMap<String, DedupeEntry>,
    in_flight: HashMap<String, String>,
}

impl DedupeCache {
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            order: VecDeque::new(),
            map: HashMap::new(),
            in_flight: HashMap::new(),
        }
    }

    pub fn begin(&mut self, req_id: &str, digest: &str) -> DedupeGate {
        if let Some(entry) = self.map.get(req_id) {
            if entry.digest != digest {
                return DedupeGate::Conflict;
            }
            let reply = entry.reply.clone();
            if let Some(pos) = self.order.iter().position(|key| key == req_id) {
                if let Some(key) = self.order.remove(pos) {
                    self.order.push_back(key);
                }
            }
            return DedupeGate::Replay(reply);
        }
        if let Some(in_flight_digest) = self.in_flight.get(req_id) {
            return if in_flight_digest == digest {
                DedupeGate::InFlight
            } else {
                DedupeGate::Conflict
            };
        }
        self.in_flight.insert(req_id.to_string(), digest.to_string());
        DedupeGate::Execute
    }

    pub fn finish(&mut self, req_id: &str, digest: &str, reply: CachedReply) {
        self.in_flight.remove(req_id);
        if !self.map.contains_key(req_id) {
            while self.order.len() >= self.cap {
                let Some(oldest) = self.order.pop_front() else { break };
                self.map.remove(&oldest);
            }
            self.order.push_back(req_id.to_string());
        }
        self.map.insert(
            req_id.to_string(),
            DedupeEntry {
                digest: digest.to_string(),
                reply,
            },
        );
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.map.len()
    }
}

/// 规范化 JSON：对象键递归排序、字符串标准转义、数字用标准十进制表示。
fn canonical_json(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => json_str(text),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().map(canonical_json).collect();
            format!("[{}]", parts.join(","))
        }
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .iter()
                .map(|key| format!("{}:{}", json_str(key), canonical_json(&map[*key])))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

/// 写请求摘要：`cmd + canonical args` 的双 64 位哈希（128 bit 十六进制）。
pub fn request_digest(cmd: &str, args: &Value) -> String {
    let canonical = canonical_json(args);
    let mut first = DefaultHasher::new();
    cmd.hash(&mut first);
    canonical.hash(&mut first);
    let mut second = DefaultHasher::new();
    0x9E37_79B9_7F4A_7C15u64.hash(&mut second);
    cmd.hash(&mut second);
    canonical.hash(&mut second);
    format!("{:016x}{:016x}", first.finish(), second.finish())
}

pub fn id_conflict_error() -> RpcError {
    RpcError::new("id_conflict", ID_CONFLICT_MESSAGE)
}

pub fn unauthorized_path_error() -> RpcError {
    RpcError::new("unauthorized_path", UNAUTHORIZED_PATH_MESSAGE)
}

pub const CORE_COMMAND_DENIED_MESSAGE: &str =
    "该核心命令不在小黑盒受管白名单内，已拒绝执行。";

/// 规范化启动脚本路径：去空白与引号、尽量 canonicalize、统一分隔符并转小写（Windows 大小写不敏感）。
pub fn normalize_launcher_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(canonical) = std::fs::canonicalize(trimmed) {
        return canonical
            .to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase();
    }
    trimmed
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

/// 校验前端传入的启动脚本路径是否已由原生选择框或当前保存配置授权；空值走默认安全探测。
pub fn launcher_path_is_authorized(raw: &str, authorized: &HashSet<String>) -> bool {
    let normalized = normalize_launcher_path(raw);
    !normalized.is_empty() && authorized.contains(&normalized)
}

// ───────────────────────────── 命令白名单 ─────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandSpec {
    pub name: &'static str,
    pub is_write: bool,
}

macro_rules! cmd {
    ($name:literal, $write:literal) => {
        CommandSpec {
            name: $name,
            is_write: $write,
        }
    };
}

/// 52 个既有 Tauri invoke 命令的显式白名单（与 lib.rs `generate_handler!` 一一对应）。
pub const COMMANDS: [CommandSpec; 52] = [
    cmd!("get_agent_task_output", false),
    cmd!("save_agent_task_to_desktop", true),
    cmd!("open_agent_saved_file", true),
    cmd!("pick_and_import_local_song_audio", true),
    cmd!("save_local_song_entry", true),
    cmd!("delete_local_song_entry", true),
    cmd!("inspect_musicdl_cache", false),
    cmd!("delete_cached_musicdl_song", true),
    cmd!("inspect_local_songs", false),
    cmd!("open_local_songs_dir", true),
    cmd!("init_local_songs_template", true),
    cmd!("check_app_update", false),
    cmd!("open_release_page", true),
    cmd!("dispatch_core_command", true),
    cmd!("toggle_minecraft_mod", true),
    cmd!("manage_memories", true),
    cmd!("open_preparation_report", true),
    cmd!("show_main_model_settings", true),
    cmd!("system_readings", false),
    cmd!("save_custom_companion", true),
    cmd!("load_companion_artwork", false),
    cmd!("open_fish_voice_library", true),
    cmd!("open_news_article", true),
    cmd!("open_elden_ring_in_steam", true),
    cmd!("open_mod_engine_download", true),
    cmd!("open_elden_ring_mod_package", true),
    cmd!("select_elden_ring_mod_launcher", true),
    cmd!("select_offline_game", true),
    cmd!("prepare_elden_ring_telemetry", true),
    cmd!("install_elden_ring_companion", true),
    cmd!("open_api_key_page", true),
    cmd!("start_model_download", true),
    cmd!("pause_model_download", true),
    cmd!("model_download_active", false),
    cmd!("pick_directory_dialog", true),
    cmd!("pick_and_import_model", true),
    cmd!("hide_to_tray", true),
    cmd!("set_subtitle_overlay_enabled", true),
    cmd!("get_subtitle_overlay_enabled", false),
    cmd!("set_lyrics_overlay_enabled", true),
    cmd!("get_lyrics_overlay_enabled", false),
    cmd!("set_subtitle_overlay_locked", true),
    cmd!("get_subtitle_overlay_locked", false),
    cmd!("reset_subtitle_overlay_position", true),
    cmd!("set_subtitle_overlay_visible", true),
    cmd!("update_subtitle_overlay_style", true),
    cmd!("preview_subtitle_overlay", true),
    cmd!("get_appearance", false),
    cmd!("save_appearance", true),
    cmd!("apply_window_material", true),
    cmd!("set_window_theme", true),
    cmd!("show_main_window", true),
];

pub fn lookup_command(name: &str) -> Option<CommandSpec> {
    COMMANDS.iter().find(|spec| spec.name == name).copied()
}

pub fn unknown_command_error(name: &str) -> RpcError {
    RpcError::new("unknown_command", format!("不支持的命令：{name}"))
}

// ───────────────────────────── 冲突检测 ─────────────────────────────

pub enum BridgeLockOutcome {
    Acquired(instance_lock::InstanceLock),
    AlreadyRunning,
    Failed(Option<u32>),
}

/// 进程级持锁槽：互斥锁句柄保留至进程真正终止，由 Windows 内核在退出瞬间释放。
/// 停核、清字幕、回收子进程期间绝不提前关闭锁，确保独立版无法抢入。
static RETAINED_INSTANCE_LOCK: OnceLock<instance_lock::InstanceLock> = OnceLock::new();

pub fn retain_instance_lock(lock: instance_lock::InstanceLock) {
    if let Err(lock) = RETAINED_INSTANCE_LOCK.set(lock) {
        // 槽位已占用（理论上不会发生）：泄漏句柄，同样保持至进程终止。
        std::mem::forget(lock);
    }
}

/// 在 `JarvisRuntime::new` 之前执行：先抢 SID 命名互斥体，再排查未持新锁的旧版 `GameMate.exe`。
pub fn acquire_bridge_lock() -> BridgeLockOutcome {
    match instance_lock::acquire() {
        instance_lock::LockOutcome::AlreadyRunning => BridgeLockOutcome::AlreadyRunning,
        instance_lock::LockOutcome::Failed(err) => BridgeLockOutcome::Failed(err),
        instance_lock::LockOutcome::Acquired(lock) => {
            if instance_lock::other_gamemate_processes().is_empty() {
                BridgeLockOutcome::Acquired(lock)
            } else {
                drop(lock);
                BridgeLockOutcome::AlreadyRunning
            }
        }
    }
}

pub fn write_already_running_frame(mut sink: StdoutSink) {
    let line = frame_already_running();
    let _ = sink.write_all(line.as_bytes());
    let _ = sink.flush();
}

pub fn write_lock_failed_frame(mut sink: StdoutSink) {
    let line = frame_lock_failed();
    let _ = sink.write_all(line.as_bytes());
    let _ = sink.flush();
}

// ───────────────────────────── 桥接引擎 ─────────────────────────────

pub struct Bridge {
    app: AppHandle,
    runtime: JarvisRuntime,
    overlay: SubtitleOverlayController,
    outbox: Arc<Outbox>,
    session_id: String,
    pings: AtomicUsize,
    shutting_down: AtomicBool,
    dedupe: Mutex<DedupeCache>,
    /// 本会话内经原生文件选择框授权（或来自当前保存配置）的启动脚本规范化路径。
    authorized_launchers: Mutex<HashSet<String>>,
}

impl Bridge {
    pub fn start(
        app: AppHandle,
        runtime: JarvisRuntime,
        overlay: SubtitleOverlayController,
        sink: StdoutSink,
        lock: Option<instance_lock::InstanceLock>,
    ) -> Arc<Self> {
        // 互斥锁句柄保留至进程真正终止（内核在退出瞬间释放），停服/回收期间绝不提前关闭。
        if let Some(lock) = lock {
            retain_instance_lock(lock);
        }
        let session_id = uuid::Uuid::new_v4().to_string();
        let outbox = Outbox::new(sink, session_id.clone());
        outbox.push_priority(frame_ready(&session_id));
        let bridge = Arc::new(Self {
            app,
            runtime,
            overlay,
            outbox,
            session_id,
            pings: AtomicUsize::new(0),
            shutting_down: AtomicBool::new(false),
            dedupe: Mutex::new(DedupeCache::new(DEDUPE_CAPACITY)),
            authorized_launchers: Mutex::new(HashSet::new()),
        });
        install_active_bridge(bridge.clone());
        let worker = bridge.clone();
        let _ = std::thread::Builder::new()
            .name("gamemate-heybox-bridge-stdin".into())
            .spawn(move || worker.read_stdin());
        bridge
    }

    fn remember_authorized_launcher(&self, path: &str) {
        let normalized = normalize_launcher_path(path);
        if normalized.is_empty() {
            return;
        }
        if let Ok(mut set) = self.authorized_launchers.lock() {
            set.insert(normalized);
        }
    }

    /// 仅允许：空值（默认安全探测）、原生选择框选过的路径、当前保存配置里的路径。
    async fn authorize_configured_launcher(
        &self,
        configured: Option<String>,
    ) -> Result<Option<String>, RpcError> {
        let Some(path) = configured else {
            return Ok(None);
        };
        let normalized = normalize_launcher_path(&path);
        if normalized.is_empty() {
            return Ok(None);
        }
        let mut authorized = self
            .authorized_launchers
            .lock()
            .map(|set| launcher_path_is_authorized(&path, &set))
            .unwrap_or(false);
        if !authorized {
            if let Ok(snapshot) = self
                .runtime
                .handle_command(CoreCommand::GetSnapshotStatus)
                .await
            {
                let saved = snapshot
                    .advanced_settings
                    .save
                    .elden_ring_mod_launcher_path;
                let saved_normalized = normalize_launcher_path(&saved);
                if !saved_normalized.is_empty() && saved_normalized == normalized {
                    if let Ok(mut set) = self.authorized_launchers.lock() {
                        set.insert(saved_normalized);
                    }
                    authorized = true;
                }
            }
        }
        if authorized {
            Ok(Some(path))
        } else {
            Err(unauthorized_path_error())
        }
    }

    pub fn emit_event(&self, event: &str, payload: Value) {
        self.outbox.push_event(event, payload);
    }

    pub fn emit_resync(&self, skipped: u64) {
        self.emit_event("bridge-resync-required", json!({ "skipped": skipped }));
    }

    fn emit_navigate(&self, page: &str) {
        self.emit_event(
            "heybox-navigate",
            json!({ "page": page, "target": page }),
        );
    }

    fn emit_overlay_state(&self, event: &str, enabled: Option<bool>) {
        let overlay = self.app.state::<SubtitleOverlayController>();
        let subtitle_enabled = overlay.is_subtitle_enabled();
        let lyrics_enabled = overlay.is_lyrics_enabled();
        let locked = overlay.is_locked();
        let enabled = enabled.unwrap_or(if event == "lyrics-overlay-changed" {
            lyrics_enabled
        } else {
            subtitle_enabled
        });
        self.emit_event(
            event,
            json!({
                "subtitleEnabled": subtitle_enabled,
                "lyricsEnabled": lyrics_enabled,
                "locked": locked,
                "enabled": enabled,
            }),
        );
    }

    /// 白名单脱敏播报官状态后再跨小黑盒桥接转发（绝不泄露令牌、通知原文/摘要、第三方配置 diff、
    /// `cli_statuses[].detail` 本机路径、已观测来源或本地路径）。
    fn sanitize_announcer_for_bridge(
        state: &mut jarvis_core::pipeline::announcer::AnnouncerState,
    ) {
        use jarvis_core::pipeline::announcer::{
            AnnouncerState, CliSourceState, CliSourceStatus, WebhookStatus, WinNotifyDiagnostics,
        };
        let mut safe_cfg = state.config.clone();
        safe_cfg.webhook_token.clear();
        for app in &mut safe_cfg.win_notify_apps {
            app.learned_aumid = None;
        }
        let cli_statuses = state
            .cli_statuses
            .iter()
            .map(|cli| CliSourceStatus {
                cli_id: cli.cli_id.clone(),
                state: cli.state,
                detail: match cli.state {
                    CliSourceState::NotInstalled => "未发现".into(),
                    CliSourceState::PendingTrust => "待信任".into(),
                    CliSourceState::Configured => "已配置".into(),
                    CliSourceState::Receiving => "已收到".into(),
                },
                hook_path: None,
                last_event_at_ms: cli.last_event_at_ms,
            })
            .collect();
        *state = AnnouncerState {
            config: safe_cfg,
            revision: state.revision,
            effective_verbosity: state.effective_verbosity,
            quiet_active: state.quiet_active,
            cli_statuses,
            webhook: WebhookStatus {
                enabled: state.webhook.enabled,
                running: state.webhook.running,
                port: state.webhook.port,
                url: String::new(),
                token_configured: state.webhook.token_configured,
                last_error: None,
            },
            win_notify: WinNotifyDiagnostics {
                permission: state.win_notify.permission.clone(),
                hresult: None,
                snapshot_fallback: state.win_notify.snapshot_fallback,
                snapshot_last_count: state.win_notify.snapshot_last_count,
                snapshot_last_at_ms: state.win_notify.snapshot_last_at_ms,
                subscription_active: state.win_notify.subscription_active,
                observed_sources: Vec::new(),
                discovered_apps: Vec::new(),
                detail: String::new(),
            },
            history: Vec::new(),
            queue_len: state.queue_len,
            subtitle: None,
            hook_previews: Vec::new(),
            hook_results: Vec::new(),
            last_spoken: None,
            last_error: None,
        };
    }

    /// 小黑盒全部 `SnapshotStatus` 出口统一白名单脱敏。
    fn sanitize_snapshot_for_bridge(
        mut snapshot: jarvis_core::SnapshotStatus,
    ) -> jarvis_core::SnapshotStatus {
        Self::sanitize_announcer_for_bridge(&mut snapshot.announcer);
        snapshot
    }

    /// 转发 `jarvis-core-event`：高频麦克风电平合并到 <= 5 Hz，其它事件走普通事件队列。
    pub fn forward_core_event(&self, ev: &CoreEvent) {
        let value = match ev {
            CoreEvent::AnnouncerStateChanged(st) => {
                let mut clean = (**st).clone();
                Self::sanitize_announcer_for_bridge(&mut clean);
                let Ok(v) = serde_json::to_value(CoreEvent::AnnouncerStateChanged(Box::new(clean)))
                else {
                    return;
                };
                v
            }
            other => {
                let Ok(v) = serde_json::to_value(other) else { return };
                v
            }
        };
        let kind = value.get("event").and_then(|v| v.as_str()).unwrap_or("");
        if is_high_frequency_event(kind, &value) {
            self.outbox.push_level("jarvis-core-event", value);
        } else {
            self.outbox.push_event("jarvis-core-event", value);
        }
    }

    pub fn emit_bye(&self, id: &str) {
        self.outbox.push_priority(frame_bye(id));
    }

    /// 优雅停服：停止 JarvisRuntime、清电影字幕、Job 失效时显式回收子进程、冲刷队列后退出；
    /// 互斥锁句柄保留至进程真正终止（内核在退出瞬间释放），3 秒兜底强退。
    pub fn shutdown(self: &Arc<Self>) {
        if self.shutting_down.swap(true, Ordering::AcqRel) {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("gamemate-heybox-bridge-exit".into())
            .spawn(|| {
                std::thread::sleep(Duration::from_secs(3));
                std::process::exit(0);
            });
        let app = self.app.clone();
        let runtime = self.runtime.clone();
        let overlay = self.overlay.clone();
        let bridge = self.clone();
        tauri::async_runtime::spawn(async move {
            let _ = runtime.handle_command(CoreCommand::StopSession).await;
            overlay.clear_dialogue();
            overlay.update_lyrics(MusicLyricSnapshot::default());
            overlay.set_game_active(false);
            // 互斥锁句柄已由 retain_instance_lock 持有至进程终止，这里绝不提前 drop。
            if !crate::heybox_companion::job::is_active() {
                let killed =
                    crate::heybox_companion::job::terminate_descendants_of_current_process();
                crate::heybox_companion::log_stderr_safe(&format!(
                    "[heybox] Job Object 未生效，停服时显式回收子进程：terminated={killed}"
                ));
            }
            bridge.outbox.close_and_join();
            app.exit(0);
        });
    }

    fn handle_invoke(self: &Arc<Self>, id: String, cmd: String, args: Value) {
        let Some(spec) = lookup_command(&cmd) else {
            let error = unknown_command_error(&cmd);
            self.outbox
                .push_priority(frame_result_err(&self.session_id, &id, &error));
            return;
        };
        let digest = if spec.is_write {
            Some(request_digest(&cmd, &args))
        } else {
            None
        };
        if let Some(digest) = digest.as_deref() {
            let gate = match self.dedupe.lock() {
                Ok(mut cache) => cache.begin(&id, digest),
                Err(_) => DedupeGate::Execute,
            };
            match gate {
                DedupeGate::Replay(reply) => {
                    self.outbox
                        .push_priority(reply_frame(&self.session_id, &id, &reply));
                    return;
                }
                // 同 req_id 仍在执行：首请求会回包，这里不重复执行也不再发第二份。
                DedupeGate::InFlight => return,
                // 同 req_id 但 cmd/args 不同：立即拒绝，绝不复用旧结果或执行新请求。
                DedupeGate::Conflict => {
                    self.outbox.push_priority(frame_result_err(
                        &self.session_id,
                        &id,
                        &id_conflict_error(),
                    ));
                    return;
                }
                DedupeGate::Execute => {}
            }
        }
        let bridge = self.clone();
        tauri::async_runtime::spawn(async move {
            let reply = match dispatch_command(&bridge, &cmd, args).await {
                Ok(data) => CachedReply::Ok(data),
                Err(error) => CachedReply::Err(error),
            };
            if let Some(digest) = digest.as_deref() {
                if let Ok(mut cache) = bridge.dedupe.lock() {
                    cache.finish(&id, digest, reply.clone());
                }
            }
            bridge
                .outbox
                .push_priority(reply_frame(&bridge.session_id, &id, &reply));
        });
    }

    fn read_stdin(self: Arc<Self>) {
        let stdin = io::stdin();
        let mut reader = io::BufReader::new(stdin.lock());
        let mut line = String::new();
        loop {
            line.clear();
            match reader.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => match parse_bridge_line(&line) {
                    Some(BridgeInbound::Ping { id }) => {
                        let pings = self.pings.fetch_add(1, Ordering::AcqRel) + 1;
                        self.outbox.push_priority(frame_pong(&id, pings));
                    }
                    Some(BridgeInbound::Quit { id }) => {
                        self.emit_bye(&id);
                        self.shutdown();
                        return;
                    }
                    Some(BridgeInbound::Invoke { id, cmd, args }) => {
                        self.handle_invoke(id, cmd, args);
                    }
                    Some(BridgeInbound::InvalidInvoke { id, code, message }) => {
                        let error = RpcError::new(code, message);
                        self.outbox
                            .push_priority(frame_result_err(&self.session_id, &id, &error));
                    }
                    Some(BridgeInbound::Ignored) | None => {}
                },
                Err(_) => break,
            }
        }
        // stdin EOF：宿主关闭管道，视为会话结束，走完整停服 + Job 回收。
        self.emit_bye("stdin-eof");
        self.shutdown();
    }
}

fn reply_frame(session_id: &str, id: &str, reply: &CachedReply) -> String {
    match reply {
        CachedReply::Ok(data) => frame_result_ok(session_id, id, data),
        CachedReply::Err(error) => frame_result_err(session_id, id, error),
    }
}

/// 高频电平事件识别：显式 `mic_level`，或 `voice_phase_changed` 的 listening 麦克风电平流。
pub fn is_high_frequency_event(kind: &str, value: &Value) -> bool {
    if kind == "mic_level" {
        return true;
    }
    if kind == "voice_phase_changed" {
        let phase = value
            .pointer("/payload/phase")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        return phase == "listening";
    }
    false
}

// ───────────────────────────── 参数解析 ─────────────────────────────

fn invalid_args(message: impl Into<String>) -> RpcError {
    RpcError::new("invalid_args", message)
}

fn command_failed(message: impl Into<String>) -> RpcError {
    RpcError::new("command_failed", message)
}

fn core_error(code: &str) -> RpcError {
    let message = match code {
        "game_changed" => "游戏已切换，请重新读取当前状态。",
        "memory_invalid_command" => "不支持的记忆操作。",
        "busy" | "session_busy" => "核心正忙，请稍后重试。",
        "not_running" => "会话尚未开始。",
        "invalid_argument" => "参数无效。",
        "invalid_config" => "配置参数无效。",
        "voice_unavailable" => "语音服务不可用。",
        _ => "核心命令执行失败。",
    };
    RpcError::new(code, message)
}

fn arg_ref<'a>(args: &'a Value, snake: &str, camel: &str) -> Option<&'a Value> {
    let obj = args.as_object()?;
    obj.get(snake).or_else(|| obj.get(camel))
}

fn req_value(args: &Value, snake: &str, camel: &str) -> Result<Value, RpcError> {
    arg_ref(args, snake, camel)
        .cloned()
        .ok_or_else(|| invalid_args(format!("缺少参数 {camel}。")))
}

fn req_str(args: &Value, snake: &str, camel: &str) -> Result<String, RpcError> {
    match arg_ref(args, snake, camel) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(invalid_args(format!("参数 {camel} 必须是字符串。"))),
        None => Err(invalid_args(format!("缺少参数 {camel}。"))),
    }
}

fn opt_str(args: &Value, snake: &str, camel: &str) -> Result<Option<String>, RpcError> {
    match arg_ref(args, snake, camel) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(invalid_args(format!("参数 {camel} 必须是字符串或 null。"))),
    }
}

fn req_bool(args: &Value, snake: &str, camel: &str) -> Result<bool, RpcError> {
    match arg_ref(args, snake, camel) {
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err(invalid_args(format!("参数 {camel} 必须是布尔值。"))),
        None => Err(invalid_args(format!("缺少参数 {camel}。"))),
    }
}

fn opt_bool(args: &Value, snake: &str, camel: &str, default: bool) -> Result<bool, RpcError> {
    match arg_ref(args, snake, camel) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(_) => Err(invalid_args(format!("参数 {camel} 必须是布尔值。"))),
    }
}

fn req_f64(args: &Value, snake: &str, camel: &str) -> Result<f64, RpcError> {
    match arg_ref(args, snake, camel) {
        Some(Value::Number(number)) => number
            .as_f64()
            .ok_or_else(|| invalid_args(format!("参数 {camel} 必须是数字。"))),
        Some(_) => Err(invalid_args(format!("参数 {camel} 必须是数字。"))),
        None => Err(invalid_args(format!("缺少参数 {camel}。"))),
    }
}

fn req_serde<T: serde::de::DeserializeOwned>(
    args: &Value,
    snake: &str,
    camel: &str,
) -> Result<T, RpcError> {
    let value = req_value(args, snake, camel)?;
    serde_json::from_value(value)
        .map_err(|error| invalid_args(format!("参数 {camel} 格式不正确：{error}")))
}

fn to_value<T: serde::Serialize>(value: T) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|error| command_failed(format!("结果序列化失败：{error}")))
}

// ───────────────────────────── 52 命令分发 ─────────────────────────────

/// `dispatch_core_command` 的显式变体白名单：仅放行前端实际使用的 60 个业务变体。
/// 用穷尽 `match` 而不是通配分支，后续新增变体必须在此显式决定放行或拒绝。
pub fn core_command_allowed(cmd: &CoreCommand) -> bool {
    match cmd {
        CoreCommand::BindOfflineGame { .. }
        | CoreCommand::InstallMusicdl
        | CoreCommand::RefreshMcpServers
        | CoreCommand::RefreshMcpServer { .. }
        | CoreCommand::DisconnectMcpServer { .. }
        | CoreCommand::MediaControl { .. }
        | CoreCommand::PlayExternalSong { .. }
        | CoreCommand::RefreshMediaStatus
        | CoreCommand::LaunchMusicdlDownload { .. }
        | CoreCommand::SyncDownloadedSongs
        | CoreCommand::OpenRecommendedPluginUrl { .. }
        | CoreCommand::DetectDesktopPlugins
        | CoreCommand::OpenDesktopPluginUrl { .. }
        | CoreCommand::InstallDesktopPlugin { .. }
        | CoreCommand::DetectExternalAgents
        | CoreCommand::DispatchExternalAgent(_)
        | CoreCommand::RequestSaveBackup
        | CoreCommand::ResolveToolApproval { .. }
        | CoreCommand::CancelAgentTask { .. }
        | CoreCommand::ListAgentTasks
        | CoreCommand::StartSession
        | CoreCommand::StopSession
        | CoreCommand::UpdateAudioConfig(_)
        | CoreCommand::UpdateWeatherCity(_)
        | CoreCommand::UpdatePersonaConfig(_)
        | CoreCommand::UpdateAdvancedSettings { .. }
        | CoreCommand::ConfigureBailianTts { .. }
        | CoreCommand::InterruptSpeech
        | CoreCommand::PreviewLocalSong { .. }
        | CoreCommand::ClearConversation
        | CoreCommand::OpenConversationArchive(_)
        | CoreCommand::UpdatePlayerPreferences(_)
        | CoreCommand::DiceAuto(_)
        | CoreCommand::DismissDice(_)
        | CoreCommand::Dice(_)
        | CoreCommand::Continuity { .. }
        | CoreCommand::ListMemories
        | CoreCommand::AddMemory { .. }
        | CoreCommand::UpdateMemory { .. }
        | CoreCommand::DeleteMemory { .. }
        | CoreCommand::PurgeMemories
        | CoreCommand::CancelReminder(_)
        | CoreCommand::DeleteConversationArchive(_)
        | CoreCommand::ResolveMemorySuggestion { .. }
        | CoreCommand::AskTextQuestion { .. }
        | CoreCommand::AskPreparationQuestion { .. }
        | CoreCommand::TestEarcon
        | CoreCommand::TestScreenCapture
        | CoreCommand::TestDeathTease
        | CoreCommand::PreviewPersonaVoice(_)
        | CoreCommand::PrewarmPersonaVoiceCache
        | CoreCommand::ClearPersonaVoiceCache
        | CoreCommand::SyncSaveNow
        | CoreCommand::ReloadKnowledgeBase
        | CoreCommand::LaunchEldenRingMod
        | CoreCommand::ProbeLocalAsr
        | CoreCommand::StartMicCheck { .. }
        | CoreCommand::CancelMicCheck { .. }
        | CoreCommand::ToggleMinecraftMod { .. }
        | CoreCommand::GetSnapshotStatus => true,
        // 不在小黑盒受管白名单内：存档备份页 / 自定义搭档写入由桌面端处理。
        CoreCommand::OpenSaveBackups | CoreCommand::SaveCustomCompanion(_) => false,
        CoreCommand::AnnouncerGetState
        | CoreCommand::AnnouncerUpdateConfig { .. }
        | CoreCommand::AnnouncerPreviewHookInstall { .. }
        | CoreCommand::AnnouncerApplyHookInstall { .. }
        | CoreCommand::AnnouncerRemoveHookInstall { .. }
        | CoreCommand::AnnouncerRequestWinNotifyAccess
        | CoreCommand::AnnouncerRunWinNotifyDiagnostics
        | CoreCommand::AnnouncerTestSpeak { .. }
        | CoreCommand::AnnouncerClearQueue => false,
    }
}

pub fn filter_core_command(cmd: CoreCommand) -> Result<CoreCommand, RpcError> {
    if core_command_allowed(&cmd) {
        Ok(cmd)
    } else {
        Err(RpcError::new(
            "unauthorized_command",
            CORE_COMMAND_DENIED_MESSAGE,
        ))
    }
}

pub async fn dispatch_command(bridge: &Bridge, cmd: &str, args: Value) -> Result<Value, RpcError> {
    let Some(_spec) = lookup_command(cmd) else {
        return Err(unknown_command_error(cmd));
    };
    let app = &bridge.app;
    match cmd {
        "get_agent_task_output" => {
            let task_id = req_str(&args, "task_id", "taskId")?;
            let output = bridge.runtime.agent_task_output(&task_id).await;
            to_value(output)
        }
        "save_agent_task_to_desktop" => {
            let task_id = req_str(&args, "task_id", "taskId")?;
            bridge
                .runtime
                .save_agent_task_to_desktop(&task_id)
                .await
                .map(Value::String)
                .map_err(command_failed)
        }
        "open_agent_saved_file" => {
            let task_id = req_str(&args, "task_id", "taskId")?;
            bridge
                .runtime
                .open_agent_saved_file_with(&task_id, |path| {
                    if crate::open_external_link(&path.to_string_lossy()) {
                        Ok(())
                    } else {
                        Err("无法打开文件，请检查 Markdown 默认应用和文件是否仍存在。".into())
                    }
                })
                .await
                .map_err(command_failed)?;
            Ok(Value::Null)
        }
        "pick_and_import_local_song_audio" => {
            let result = crate::pick_and_import_local_song_audio_with_owner(0)
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "save_local_song_entry" => {
            let entry: jarvis_core::protocol::LocalSongUpsertRequest =
                req_serde(&args, "entry", "entry")?;
            let state = app.state::<JarvisRuntime>();
            let result = crate::save_local_song_entry(state, entry)
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "delete_local_song_entry" => {
            let song_id = req_str(&args, "song_id", "songId")?;
            let state = app.state::<JarvisRuntime>();
            let result = crate::delete_local_song_entry(state, song_id)
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "inspect_musicdl_cache" => {
            let state = app.state::<JarvisRuntime>();
            let result = crate::inspect_musicdl_cache(state)
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "delete_cached_musicdl_song" => {
            let song_id = req_str(&args, "song_id", "songId")?;
            let result = crate::delete_cached_musicdl_song_impl(&bridge.runtime, song_id)
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "inspect_local_songs" => {
            let state = app.state::<JarvisRuntime>();
            let result = crate::inspect_local_songs(state)
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "open_local_songs_dir" => {
            let state = app.state::<JarvisRuntime>();
            let result = crate::open_local_songs_dir(state)
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "init_local_songs_template" => {
            let state = app.state::<JarvisRuntime>();
            let result = crate::init_local_songs_template(state)
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "check_app_update" => {
            let result = crate::check_app_update(app.clone())
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "open_release_page" => {
            let url = req_str(&args, "url", "url")?;
            crate::open_release_page(url).map_err(command_failed)?;
            Ok(Value::Null)
        }
        "dispatch_core_command" => {
            let core_cmd: CoreCommand = req_serde(&args, "cmd", "cmd")?;
            let core_cmd = filter_core_command(core_cmd)?;
            let state = app.state::<JarvisRuntime>();
            let result = crate::dispatch_core_command(state, core_cmd)
                .await
                .map_err(core_error)?;
            to_value(Bridge::sanitize_snapshot_for_bridge(result))
        }
        "toggle_minecraft_mod" => {
            let file_name = req_str(&args, "file_name", "fileName")?;
            let enable = req_bool(&args, "enable", "enable")?;
            let state = app.state::<JarvisRuntime>();
            let result = crate::toggle_minecraft_mod(state, file_name, enable)
                .await
                .map_err(core_error)?;
            to_value(Bridge::sanitize_snapshot_for_bridge(result))
        }
        "manage_memories" => {
            let core_cmd: CoreCommand = req_serde(&args, "cmd", "cmd")?;
            let state = app.state::<JarvisRuntime>();
            let result = crate::manage_memories(state, core_cmd)
                .await
                .map_err(core_error)?;
            to_value(Bridge::sanitize_snapshot_for_bridge(result))
        }
        "open_preparation_report" => {
            bridge.emit_navigate("preparation_report");
            Ok(Value::Null)
        }
        "show_main_model_settings" => {
            bridge.emit_navigate("model_settings");
            Ok(Value::Null)
        }
        "system_readings" => {
            let readings = crate::system_readings::system_readings().await;
            to_value(readings)
        }
        "save_custom_companion" => {
            let name = req_str(&args, "name", "name")?;
            let fish_voice_id = req_str(&args, "fish_voice_id", "fishVoiceId")?;
            let artwork_value = req_value(&args, "artwork", "artwork")?;
            let artwork: crate::custom_companion::CompanionArtwork =
                serde_json::from_value(artwork_value)
                    .map_err(|error| invalid_args(format!("参数 artwork 格式不正确：{error}")))?;
            let state = app.state::<JarvisRuntime>();
            let result = crate::custom_companion::save_custom_companion(
                app.clone(),
                state,
                name,
                fish_voice_id,
                artwork,
            )
            .await
            .map_err(command_failed)?;
            to_value(Bridge::sanitize_snapshot_for_bridge(result))
        }
        "load_companion_artwork" => {
            let id = req_str(&args, "id", "id")?;
            let artwork =
                crate::custom_companion::load_companion_artwork(app.clone(), id)
                    .await
                    .map_err(command_failed)?;
            let value = to_value(artwork)?;
            ensure_safe_artwork(&value)?;
            Ok(value)
        }
        "open_fish_voice_library" => {
            crate::custom_companion::open_fish_voice_library().map_err(command_failed)?;
            Ok(Value::Null)
        }
        "open_news_article" => {
            let url = req_str(&args, "url", "url")?;
            let state = app.state::<JarvisRuntime>();
            crate::open_news_article(url, state)
                .await
                .map_err(command_failed)?;
            Ok(Value::Null)
        }
        "open_elden_ring_in_steam" => {
            crate::open_elden_ring_in_steam().map_err(command_failed)?;
            Ok(Value::Null)
        }
        "open_mod_engine_download" => {
            crate::open_mod_engine_download().map_err(command_failed)?;
            Ok(Value::Null)
        }
        "open_elden_ring_mod_package" => {
            crate::open_elden_ring_mod_package().map_err(command_failed)?;
            Ok(Value::Null)
        }
        "select_elden_ring_mod_launcher" => {
            let result = crate::select_elden_ring_mod_launcher_with_owner(0)
                .await
                .map_err(command_failed)?;
            if let Some(path) = result.as_deref() {
                bridge.remember_authorized_launcher(path);
            }
            to_value(result)
        }
        "select_offline_game" => {
            let result = crate::select_offline_game_with_owner(0)
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "prepare_elden_ring_telemetry" => {
            let configured = opt_str(&args, "configured_launcher", "configuredLauncher")?;
            let configured = bridge.authorize_configured_launcher(configured).await?;
            let result = crate::prepare_elden_ring_telemetry(configured).map_err(command_failed)?;
            to_value(result)
        }
        "install_elden_ring_companion" => {
            let configured = opt_str(&args, "configured_launcher", "configuredLauncher")?;
            let configured = bridge.authorize_configured_launcher(configured).await?;
            let result = crate::install_elden_ring_companion(app.clone(), configured)
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "open_api_key_page" => {
            let provider = req_str(&args, "provider", "provider")?;
            crate::open_api_key_page(provider).map_err(command_failed)?;
            Ok(Value::Null)
        }
        "start_model_download" => {
            crate::start_model_download(app.clone()).map_err(command_failed)?;
            Ok(Value::Null)
        }
        "pause_model_download" => {
            crate::pause_model_download();
            Ok(Value::Null)
        }
        "model_download_active" => Ok(Value::Bool(crate::model_download_active())),
        "pick_directory_dialog" => {
            let result = crate::pick_directory_dialog_with_owner(0)
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "pick_and_import_model" => {
            let result = crate::pick_and_import_model_with_owner(0)
                .await
                .map_err(command_failed)?;
            to_value(result)
        }
        "hide_to_tray" => Ok(Value::Null),
        "set_subtitle_overlay_enabled" => {
            let enabled = req_bool(&args, "enabled", "enabled")?;
            let overlay = app.state::<SubtitleOverlayController>();
            let result = crate::set_subtitle_overlay_enabled(overlay, enabled)
                .map_err(command_failed)?;
            bridge.emit_overlay_state("subtitle-overlay-changed", Some(result));
            Ok(Value::Bool(result))
        }
        "get_subtitle_overlay_enabled" => {
            let overlay = app.state::<SubtitleOverlayController>();
            Ok(Value::Bool(crate::get_subtitle_overlay_enabled(overlay)))
        }
        "set_lyrics_overlay_enabled" => {
            let enabled = req_bool(&args, "enabled", "enabled")?;
            let overlay = app.state::<SubtitleOverlayController>();
            let result = crate::set_lyrics_overlay_enabled(overlay, enabled)
                .map_err(command_failed)?;
            bridge.emit_overlay_state("lyrics-overlay-changed", Some(result));
            Ok(Value::Bool(result))
        }
        "get_lyrics_overlay_enabled" => {
            let overlay = app.state::<SubtitleOverlayController>();
            Ok(Value::Bool(crate::get_lyrics_overlay_enabled(overlay)))
        }
        "set_subtitle_overlay_locked" => {
            let locked = req_bool(&args, "locked", "locked")?;
            let overlay = app.state::<SubtitleOverlayController>();
            let result =
                crate::set_subtitle_overlay_locked(overlay, locked).map_err(command_failed)?;
            bridge.emit_overlay_state("subtitle-overlay-changed", None);
            Ok(Value::Bool(result))
        }
        "get_subtitle_overlay_locked" => {
            let overlay = app.state::<SubtitleOverlayController>();
            Ok(Value::Bool(crate::get_subtitle_overlay_locked(overlay)))
        }
        "reset_subtitle_overlay_position" => {
            let overlay = app.state::<SubtitleOverlayController>();
            crate::reset_subtitle_overlay_position(app.clone(), overlay)
                .map_err(command_failed)?;
            bridge.emit_overlay_state("subtitle-overlay-changed", None);
            Ok(Value::Null)
        }
        "set_subtitle_overlay_visible" => {
            let visible = opt_bool(&args, "visible", "visible", false)?;
            crate::set_subtitle_overlay_visible(visible).map_err(command_failed)?;
            Ok(Value::Null)
        }
        "update_subtitle_overlay_style" => {
            let bottom_offset = req_f64(&args, "bottom_offset", "bottomOffset")?;
            let style_json = req_str(&args, "style_json", "styleJson")?;
            let show_preview = opt_bool(&args, "show_preview", "showPreview", false)?;
            let overlay = app.state::<SubtitleOverlayController>();
            crate::update_subtitle_overlay_style(overlay, bottom_offset, style_json, show_preview)
                .map_err(command_failed)?;
            bridge.emit_overlay_state("subtitle-overlay-changed", None);
            Ok(Value::Null)
        }
        "preview_subtitle_overlay" => {
            let overlay = app.state::<SubtitleOverlayController>();
            crate::preview_subtitle_overlay(overlay).map_err(command_failed)?;
            Ok(Value::Null)
        }
        "get_appearance" => {
            let result = crate::get_appearance(app.clone()).map_err(command_failed)?;
            to_value(result)
        }
        "save_appearance" => {
            let config = req_value(&args, "config", "config")?;
            crate::save_appearance(app.clone(), config).map_err(command_failed)?;
            Ok(Value::Null)
        }
        "apply_window_material" => Ok(Value::Bool(false)),
        "set_window_theme" => Ok(Value::Null),
        "show_main_window" => Ok(Value::Null),
        _ => Err(unknown_command_error(cmd)),
    }
}

fn ensure_safe_artwork(value: &Value) -> Result<(), RpcError> {
    let portrait = value.get("portrait").and_then(|v| v.as_str()).unwrap_or("");
    let avatar = value.get("avatar").and_then(|v| v.as_str()).unwrap_or("");
    let valid = |data: &str, prefix: &str, limit: usize| {
        data.strip_prefix(prefix).is_some_and(|encoded| {
            !encoded.is_empty()
                && encoded.len() <= limit
                && encoded
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
        })
    };
    if valid(portrait, "data:image/webp;base64,", 3_000_000)
        && valid(avatar, "data:image/png;base64,", 400_000)
    {
        Ok(())
    } else {
        Err(RpcError::new(
            "artwork_too_large",
            "搭档图片格式或大小不符合要求，请重新选择图片。",
        ))
    }
}

// ───────────────────────────── 单元测试 ─────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct SharedSink(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedSink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn lines(bytes: &[u8]) -> Vec<Value> {
        String::from_utf8_lossy(bytes)
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).expect("valid ndjson line"))
            .collect()
    }

    #[test]
    fn parses_bridge_protocol_v2_frames() {
        assert_eq!(parse_bridge_line(""), None);
        assert_eq!(parse_bridge_line("not-json"), None);
        assert_eq!(parse_bridge_line(r#"{"type":"ping"}"#).is_some(), true);
        assert_eq!(
            parse_bridge_line(r#"{"id":"p-1","type":"ping"}"#),
            Some(BridgeInbound::Ping { id: "p-1".into() })
        );
        assert_eq!(
            parse_bridge_line(r#"{"id":"q-1","type":"quit"}"#),
            Some(BridgeInbound::Quit { id: "q-1".into() })
        );
        assert_eq!(
            parse_bridge_line(
                r#"{"type":"invoke","id":"req_1","cmd":"dispatch_core_command","args":{"cmd":{"cmd":"get_snapshot_status"}}}"#
            ),
            Some(BridgeInbound::Invoke {
                id: "req_1".into(),
                cmd: "dispatch_core_command".into(),
                args: json!({"cmd": {"cmd": "get_snapshot_status"}}),
            })
        );
        assert_eq!(
            parse_bridge_line(r#"{"type":"invoke","id":"req_2","cmd":"system_readings"}"#),
            Some(BridgeInbound::Invoke {
                id: "req_2".into(),
                cmd: "system_readings".into(),
                args: json!({}),
            })
        );
        match parse_bridge_line(r#"{"type":"invoke","id":"req_3","cmd":"  "}"#) {
            Some(BridgeInbound::InvalidInvoke { id, code, .. }) => {
                assert_eq!(id, "req_3");
                assert_eq!(code, "invalid_request");
            }
            other => panic!("unexpected: {other:?}"),
        }
        match parse_bridge_line(r#"{"type":"invoke","id":"req_4","cmd":"x","args":[1]}"#) {
            Some(BridgeInbound::InvalidInvoke { code, .. }) => assert_eq!(code, "invalid_args"),
            other => panic!("unexpected: {other:?}"),
        }
        assert_eq!(
            parse_bridge_line(r#"{"id":"u","type":"unknown"}"#),
            Some(BridgeInbound::Ignored)
        );
        assert_eq!(
            parse_bridge_line(r#"{"id":"bad/id","type":"ping"}"#),
            Some(BridgeInbound::Ping { id: "badid".into() })
        );
    }

    #[test]
    fn formats_v2_control_result_error_and_event_frames() {
        let ready: Value = serde_json::from_str(frame_ready("sess-1").trim()).unwrap();
        assert_eq!(ready["type"], "ready");
        assert_eq!(ready["protocol"], 2);
        assert_eq!(ready["mode"], "bridge");
        assert_eq!(ready["version"], VERSION);
        assert_eq!(ready["session_id"], "sess-1");
        assert_eq!(ready["capabilities"], json!(["rpc", "events", "subtitle", "voice", "vision"]));

        let error: Value = serde_json::from_str(frame_already_running().trim()).unwrap();
        assert_eq!(error["type"], "error");
        assert_eq!(error["protocol"], 2);
        assert_eq!(error["code"], "already_running");
        assert_eq!(error["message"], ALREADY_RUNNING_MESSAGE);

        let pong: Value = serde_json::from_str(frame_pong("p1", 3).trim()).unwrap();
        assert_eq!(pong["id"], "p1");
        assert_eq!(pong["type"], "pong");
        assert_eq!(pong["protocol"], 2);
        assert_eq!(pong["mode"], "bridge");
        assert_eq!(pong["pings"], 3);
        assert_eq!(pong["version"], VERSION);

        let bye: Value = serde_json::from_str(frame_bye("q1").trim()).unwrap();
        assert_eq!(bye["type"], "bye");
        assert_eq!(bye["mode"], "bridge");
        assert_eq!(bye["id"], "q1");

        let ok: Value = serde_json::from_str(
            frame_result_ok("sess-1", "r1", &json!({"a": 1})).trim(),
        )
        .unwrap();
        assert_eq!(ok["type"], "result");
        assert_eq!(ok["session_id"], "sess-1");
        assert_eq!(ok["id"], "r1");
        assert_eq!(ok["ok"], true);
        assert_eq!(ok["data"]["a"], 1);

        let err: Value = serde_json::from_str(
            frame_result_err(
                "sess-1",
                "r2",
                &RpcError::new("unknown_command", "不支持的命令：x"),
            )
            .trim(),
        )
        .unwrap();
        assert_eq!(err["type"], "result");
        assert_eq!(err["session_id"], "sess-1");
        assert_eq!(err["ok"], false);
        assert_eq!(err["error"]["code"], "unknown_command");
        assert_eq!(err["error"]["message"], "不支持的命令：x");

        let conflict: Value = serde_json::from_str(
            frame_result_err("sess-1", "r3", &id_conflict_error()).trim(),
        )
        .unwrap();
        assert_eq!(conflict["type"], "result");
        assert_eq!(conflict["session_id"], "sess-1");
        assert_eq!(conflict["ok"], false);
        assert_eq!(conflict["error"]["code"], "id_conflict");
        assert_eq!(conflict["error"]["message"], ID_CONFLICT_MESSAGE);

        let unauthorized: Value = serde_json::from_str(
            frame_result_err("sess-1", "r4", &unauthorized_path_error()).trim(),
        )
        .unwrap();
        assert_eq!(unauthorized["error"]["code"], "unauthorized_path");
        assert_eq!(unauthorized["error"]["message"], UNAUTHORIZED_PATH_MESSAGE);

        let lock_failed: Value = serde_json::from_str(frame_lock_failed().trim()).unwrap();
        assert_eq!(lock_failed["type"], "error");
        assert_eq!(lock_failed["protocol"], 2);
        assert_eq!(lock_failed["code"], "lock_failed");
        assert_eq!(lock_failed["message"], LOCK_FAILED_MESSAGE);

        let ev: Value = serde_json::from_str(
            frame_event("sess-1", 7, "jarvis-core-event", &json!({"event": "qa_completed"}))
                .trim(),
        )
        .unwrap();
        assert_eq!(ev["type"], "event");
        assert_eq!(ev["session_id"], "sess-1");
        assert_eq!(ev["seq"], 7);
        assert_eq!(ev["event"], "jarvis-core-event");
        assert_eq!(ev["payload"]["event"], "qa_completed");

        // 所有帧必须单行，且中文不被转义成非法 JSON。
        assert_eq!(frame_already_running().matches('\n').count(), 1);
        assert!(frame_already_running().ends_with('\n'));
    }

    #[test]
    fn whitelist_has_exactly_52_unique_commands_and_rejects_unknown() {
        assert_eq!(COMMANDS.len(), 52);
        let unique: HashSet<&str> = COMMANDS.iter().map(|spec| spec.name).collect();
        assert_eq!(unique.len(), 52);
        for required in [
            "dispatch_core_command",
            "manage_memories",
            "system_readings",
            "get_agent_task_output",
            "save_agent_task_to_desktop",
            "open_agent_saved_file",
            "toggle_minecraft_mod",
            "inspect_local_songs",
            "save_local_song_entry",
            "delete_local_song_entry",
            "init_local_songs_template",
            "open_local_songs_dir",
            "inspect_musicdl_cache",
            "delete_cached_musicdl_song",
            "check_app_update",
            "open_release_page",
            "open_news_article",
            "open_api_key_page",
            "open_fish_voice_library",
            "open_elden_ring_in_steam",
            "open_mod_engine_download",
            "open_elden_ring_mod_package",
            "prepare_elden_ring_telemetry",
            "install_elden_ring_companion",
            "start_model_download",
            "pause_model_download",
            "model_download_active",
            "set_subtitle_overlay_enabled",
            "get_subtitle_overlay_enabled",
            "set_lyrics_overlay_enabled",
            "get_lyrics_overlay_enabled",
            "set_subtitle_overlay_locked",
            "get_subtitle_overlay_locked",
            "reset_subtitle_overlay_position",
            "set_subtitle_overlay_visible",
            "update_subtitle_overlay_style",
            "preview_subtitle_overlay",
            "get_appearance",
            "save_appearance",
            "save_custom_companion",
            "load_companion_artwork",
            "pick_directory_dialog",
            "pick_and_import_model",
            "pick_and_import_local_song_audio",
            "select_elden_ring_mod_launcher",
            "select_offline_game",
            "open_preparation_report",
            "show_main_model_settings",
            "hide_to_tray",
            "apply_window_material",
            "set_window_theme",
            "show_main_window",
        ] {
            assert!(lookup_command(required).is_some(), "missing {required}");
        }
        assert!(lookup_command("__proto__").is_none());
        assert!(lookup_command("eval").is_none());
        assert!(lookup_command("").is_none());
        let error = unknown_command_error("bogus_cmd");
        assert_eq!(error.code, "unknown_command");
        assert!(error.message.contains("bogus_cmd"));
        assert!(lookup_command("dispatch_core_command").unwrap().is_write);
        assert!(!lookup_command("inspect_local_songs").unwrap().is_write);
        assert!(!lookup_command("get_appearance").unwrap().is_write);
    }

    #[test]
    fn dedupe_cache_is_bounded_lru_and_blocks_in_flight_duplicates() {
        let mut cache = DedupeCache::new(3);
        assert_eq!(cache.begin("a", "d-a"), DedupeGate::Execute);
        // 执行中重复 req_id 同摘要：不重复执行
        assert_eq!(cache.begin("a", "d-a"), DedupeGate::InFlight);
        // 执行中同 req_id 但摘要不同：立即冲突拒绝
        assert_eq!(cache.begin("a", "d-other"), DedupeGate::Conflict);
        cache.finish("a", "d-a", CachedReply::Ok(json!(1)));
        assert_eq!(
            cache.begin("a", "d-a"),
            DedupeGate::Replay(CachedReply::Ok(json!(1)))
        );
        // 已完成同 req_id 但 cmd/args 不同：冲突，绝不复用旧结果
        assert_eq!(cache.begin("a", "d-other"), DedupeGate::Conflict);
        cache.finish("b", "d-b", CachedReply::Err(RpcError::new("e", "x")));
        cache.finish("c", "d-c", CachedReply::Ok(json!(3)));
        assert_eq!(cache.len(), 3);
        // 触碰 a，使 b 成为最旧；插入 d 后 b 应被淘汰
        assert!(matches!(cache.begin("a", "d-a"), DedupeGate::Replay(_)));
        cache.finish("d", "d-d", CachedReply::Ok(json!(4)));
        assert_eq!(cache.len(), 3);
        assert_eq!(cache.begin("b", "d-b"), DedupeGate::Execute);
        assert!(matches!(cache.begin("c", "d-c"), DedupeGate::Replay(_)));
        assert!(matches!(cache.begin("a", "d-a"), DedupeGate::Replay(_)));
        assert!(matches!(cache.begin("d", "d-d"), DedupeGate::Replay(_)));
        // 冲突请求不能留下 in_flight 残留，后续同 req_id 同摘要仍可执行。
        assert_eq!(cache.begin("e", "d-e1"), DedupeGate::Execute);
        assert_eq!(cache.begin("e", "d-e2"), DedupeGate::Conflict);
        assert_eq!(cache.begin("e", "d-e1"), DedupeGate::InFlight);
        cache.finish("e", "d-e1", CachedReply::Ok(json!(5)));
        assert!(matches!(cache.begin("e", "d-e1"), DedupeGate::Replay(_)));
    }

    #[test]
    fn request_digest_is_canonical_and_sensitive_to_cmd_and_args() {
        let a = json!({"b": 1, "a": {"y": [1, 2], "x": "中文"}});
        let b = json!({"a": {"x": "中文", "y": [1, 2]}, "b": 1});
        assert_eq!(canonical_json(&a), canonical_json(&b));
        assert_eq!(request_digest("cmd", &a), request_digest("cmd", &b));
        assert_ne!(request_digest("cmd", &a), request_digest("other", &a));
        assert_ne!(
            request_digest("cmd", &json!({"a": 1})),
            request_digest("cmd", &json!({"a": 2}))
        );
        assert_ne!(
            request_digest("cmd", &json!({"a": [1, 2]})),
            request_digest("cmd", &json!({"a": [2, 1]}))
        );
        // 32 位十六进制摘要
        let digest = request_digest("cmd", &a);
        assert_eq!(digest.len(), 32);
        assert!(digest.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn core_command_whitelist_explicitly_allows_frontend_variants_and_denies_others() {
        let allowed = [
            json!({"cmd": "get_snapshot_status"}),
            json!({"cmd": "dice_auto", "payload": true}),
            json!({"cmd": "continuity", "payload": {"revision": 0, "game_id": "elden_ring", "action": "load"}}),
            json!({"cmd": "toggle_minecraft_mod", "payload": {"file_name": "a.jar", "enable": true}}),
            json!({"cmd": "list_memories"}),
            json!({"cmd": "ask_text_question", "payload": {"question": "hi", "include_screenshot": false}}),
        ];
        for value in allowed {
            let cmd: CoreCommand = serde_json::from_value(value.clone()).expect("valid command");
            assert!(core_command_allowed(&cmd), "should allow {value}");
            assert!(filter_core_command(cmd).is_ok());
        }
        for value in [
            json!({"cmd": "open_save_backups"}),
            json!({"cmd": "save_custom_companion", "payload": {"name": "x", "fish_voice_id": "y", "artwork_id": "z"}}),
        ] {
            let cmd: CoreCommand = serde_json::from_value(value.clone()).expect("valid command");
            assert!(!core_command_allowed(&cmd), "should deny {value}");
            let error = filter_core_command(cmd).unwrap_err();
            assert_eq!(error.code, "unauthorized_command");
            assert_eq!(error.message, CORE_COMMAND_DENIED_MESSAGE);
        }
    }

    #[test]
    fn launcher_path_authorization_normalizes_and_rejects_arbitrary_paths() {
        assert_eq!(normalize_launcher_path("  \"C:/Games/Mod/launchmod_eldenring.bat\"  "), "c:\\games\\mod\\launchmod_eldenring.bat");
        assert_eq!(normalize_launcher_path(""), "");
        assert_eq!(normalize_launcher_path("   "), "");
        let mut authorized = HashSet::new();
        authorized.insert(normalize_launcher_path("C:\\Games\\Mod\\launchmod_eldenring.bat"));
        assert!(launcher_path_is_authorized(
            "c:/games/mod/LAUNCHMOD_ELDENRING.BAT",
            &authorized
        ));
        assert!(!launcher_path_is_authorized(
            "C:\\Games\\Mod\\evil.bat",
            &authorized
        ));
        assert!(!launcher_path_is_authorized("", &authorized));
        assert!(!launcher_path_is_authorized(
            "C:\\Games\\Mod\\launchmod_eldenring.bat",
            &HashSet::new()
        ));
    }

    #[test]
    fn outbox_throttles_level_to_5hz_and_keeps_latest() {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let sink = SharedSink(buffer.clone());
        let outbox = Outbox::new(Box::new(sink), "sess".to_string());
        for level in 1..=50u32 {
            outbox.push_level(
                "jarvis-core-event",
                json!({"event": "voice_phase_changed", "payload": {"phase": "listening", "mic_level": level}}),
            );
        }
        std::thread::sleep(Duration::from_millis(420));
        outbox.push_level(
            "jarvis-core-event",
            json!({"event": "voice_phase_changed", "payload": {"phase": "listening", "mic_level": 99}}),
        );
        std::thread::sleep(Duration::from_millis(260));
        outbox.close_and_join();
        let frames = lines(&buffer.lock().unwrap());
        // 420ms 内最多 3 帧（0/200/400ms 节拍），再加最终 99 一帧
        assert!(frames.len() <= 4, "too many level frames: {}", frames.len());
        assert!(frames.len() >= 2, "expected at least 2 level frames");
        let last = frames.last().unwrap();
        assert_eq!(last["payload"]["payload"]["mic_level"], 99);
        // 中间被合并掉的值不应逐个出现
        let levels: Vec<u64> = frames
            .iter()
            .map(|f| f["payload"]["payload"]["mic_level"].as_u64().unwrap())
            .collect();
        assert!(!levels.contains(&25), "stale intermediate level leaked: {levels:?}");
        for frame in &frames {
            assert_eq!(frame["type"], "event");
            assert_eq!(frame["session_id"], "sess");
        }
        let seqs: Vec<u64> = frames.iter().map(|f| f["seq"].as_u64().unwrap()).collect();
        assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn outbox_serves_responses_before_pending_level() {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let sink = SharedSink(buffer.clone());
        let outbox = Outbox::new(Box::new(sink), "sess".to_string());
        outbox.push_level("jarvis-core-event", json!({"n": 1}));
        std::thread::sleep(Duration::from_millis(20));
        outbox.push_level("jarvis-core-event", json!({"n": 2}));
        outbox.push_priority("{\"type\":\"result\",\"id\":\"r1\",\"ok\":true,\"data\":null}\n".into());
        std::thread::sleep(Duration::from_millis(60));
        outbox.close_and_join();
        let text = String::from_utf8(buffer.lock().unwrap().clone()).unwrap();
        let pos_priority = text.find("\"id\":\"r1\"").expect("priority frame");
        let pos_level2 = text.find("\"n\":2").expect("pending level flushed on close");
        assert!(
            pos_priority < pos_level2,
            "priority response must precede pending level: {text}"
        );
    }

    #[test]
    fn resync_and_high_frequency_classification() {
        assert!(is_high_frequency_event("mic_level", &json!({})));
        assert!(is_high_frequency_event(
            "voice_phase_changed",
            &json!({"event": "voice_phase_changed", "payload": {"phase": "listening", "mic_level": 0.5}})
        ));
        assert!(!is_high_frequency_event(
            "voice_phase_changed",
            &json!({"event": "voice_phase_changed", "payload": {"phase": "speaking", "mic_level": 0.1}})
        ));
        assert!(!is_high_frequency_event("qa_completed", &json!({})));

        let buffer = Arc::new(Mutex::new(Vec::new()));
        let outbox = Outbox::new(Box::new(SharedSink(buffer.clone())), "sess".to_string());
        outbox.push_event("bridge-resync-required", json!({"skipped": 7}));
        outbox.close_and_join();
        let frames = lines(&buffer.lock().unwrap());
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0]["event"], "bridge-resync-required");
        assert_eq!(frames[0]["payload"]["skipped"], 7);
        assert_eq!(frames[0]["seq"], 1);
    }

    #[test]
    fn bridge_lock_conflicts_with_second_holder_and_releases() {
        let lock = match instance_lock::acquire() {
            instance_lock::LockOutcome::Acquired(lock) => lock,
            instance_lock::LockOutcome::AlreadyRunning => panic!("unexpected running instance"),
            instance_lock::LockOutcome::Failed(err) => panic!("mutex creation failed: {err:?}"),
        };
        assert!(matches!(
            acquire_bridge_lock(),
            BridgeLockOutcome::AlreadyRunning
        ));
        drop(lock);
        // 释放后应能重新获得（若机器上恰好还有其它 GameMate.exe 旧实例则跳过此断言）。
        if instance_lock::other_gamemate_processes().is_empty() {
            assert!(matches!(acquire_bridge_lock(), BridgeLockOutcome::Acquired(_)));
        }
    }

    #[test]
    fn args_accept_camel_and_snake_case() {
        let args = json!({"taskId": "t1", "fileName": "a.jar", "enable": true});
        assert_eq!(req_str(&args, "task_id", "taskId").unwrap(), "t1");
        assert_eq!(req_str(&args, "file_name", "fileName").unwrap(), "a.jar");
        assert!(req_bool(&args, "enable", "enable").unwrap());
        assert!(req_str(&args, "missing", "missing").is_err());
        assert_eq!(opt_str(&json!({"configuredLauncher": null}), "configured_launcher", "configuredLauncher").unwrap(), None);
        assert_eq!(
            req_f64(&json!({"bottomOffset": 12.5}), "bottom_offset", "bottomOffset").unwrap(),
            12.5
        );
    }

    #[test]
    fn heybox_bridge_sanitizes_sensitive_announcer_fields_across_all_snapshot_and_event_exits() {
        let mut st = jarvis_core::pipeline::announcer::AnnouncerState::default();
        st.config.webhook_token = "secret-bridge-token-123456".into();
        st.hook_previews.push(jarvis_core::pipeline::announcer::HookInstallPreview {
            cli_id: "codex".into(),
            preview_id: None,
            state: jarvis_core::pipeline::announcer::CliSourceState::Configured,
            files: vec![jarvis_core::pipeline::announcer::HookFileDiff {
                path: r"C:\Users\secret\.codex\hooks.json".into(),
                before: "secret-before".into(),
                after: "secret-after".into(),
                create: false,
                changed: true,
            }],
            notes: vec![],
            can_apply: true,
            error: None,
        });
        st.history.push(jarvis_core::pipeline::announcer::AnnouncerHistoryItem {
            id: "h1".into(),
            at_ms: 1,
            source_kind: "win_notify".into(),
            source_id: "Weixin".into(),
            category: "im_notice".into(),
            action: "spoken".into(),
            summary: "private-summary".into(),
            simulated: false,
            count: 1,
        });
        st.subtitle = Some(jarvis_core::pipeline::announcer::AnnouncerSubtitle {
            playback_id: "p1".into(),
            text: "private-subtitle".into(),
        });
        st.last_spoken = Some(jarvis_core::pipeline::announcer::AnnouncerSpokenInfo {
            playback_id: "p1".into(),
            at_ms: 1,
            source_kind: "win_notify".into(),
            source_id: "Weixin".into(),
            category: "im_notice".into(),
            text: "private-last-spoken".into(),
            simulated: false,
        });
        st.win_notify.observed_sources.push(
            jarvis_core::pipeline::announcer::WinObservedSource {
                app_id: "Weixin".into(),
                display_name: "微信".into(),
                aumid: "Secret.Weixin.Aumid".into(),
                first_seen_ms: 1,
                last_seen_ms: 2,
                count: 3,
            },
        );
        st.win_notify.discovered_apps.push(
            jarvis_core::pipeline::announcer::DiscoveredWinApp {
                aumid: "Secret.Discovered.App".into(),
                display_name: "SecretDiscoveredName".into(),
            },
        );
        st.cli_statuses.push(jarvis_core::pipeline::announcer::CliSourceStatus {
            cli_id: "codex".into(),
            state: jarvis_core::pipeline::announcer::CliSourceState::Configured,
            detail: r"已配置：C:\Users\secret\.codex\hooks.json".into(),
            hook_path: Some(r"C:\Users\secret\.codex\hooks.json".into()),
            last_event_at_ms: None,
        });

        // 1) 验证 SnapshotStatus 统一脱敏入口（dispatch_core_command / toggle_minecraft_mod / manage_memories / save_custom_companion 共用）。
        let rt = JarvisRuntime::new_synthetic();
        let mut snap = tauri::async_runtime::block_on(rt.handle_command(CoreCommand::GetSnapshotStatus)).unwrap();
        snap.announcer = st.clone();
        let clean_snap = Bridge::sanitize_snapshot_for_bridge(snap);
        for serialized in [
            serde_json::to_string(&clean_snap).unwrap(),
            {
                let mut ev_st = st.clone();
                Bridge::sanitize_announcer_for_bridge(&mut ev_st);
                serde_json::to_string(&CoreEvent::AnnouncerStateChanged(Box::new(ev_st))).unwrap()
            },
        ] {
            assert!(!serialized.contains("secret-bridge-token-123456"), "{serialized}");
            assert!(!serialized.contains("secret-before"), "{serialized}");
            assert!(!serialized.contains("private-summary"), "{serialized}");
            assert!(!serialized.contains("private-subtitle"), "{serialized}");
            assert!(!serialized.contains("private-last-spoken"), "{serialized}");
            assert!(!serialized.contains("Secret.Weixin.Aumid"), "{serialized}");
            assert!(!serialized.contains("Secret.Discovered.App"), "{serialized}");
            assert!(!serialized.contains("SecretDiscoveredName"), "{serialized}");
            assert!(!serialized.contains(r"C:\Users\secret"), "{serialized}");
            assert!(!serialized.contains(r"C:\\Users\\secret"), "{serialized}");
        }
        assert_eq!(clean_snap.announcer.cli_statuses[0].detail, "已配置");
        assert!(clean_snap.announcer.cli_statuses[0].hook_path.is_none());
        // 确认 4 个返回 SnapshotStatus 的小黑盒命令均登记在白名单中。
        for cmd in [
            "dispatch_core_command",
            "toggle_minecraft_mod",
            "manage_memories",
            "save_custom_companion",
        ] {
            assert!(lookup_command(cmd).is_some(), "missing command {cmd}");
        }
    }
}
