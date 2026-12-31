//! 无损 Hook 安装器：
//! - 预览只暴露我方自有项的最小脱敏差异（严禁泄露第三方配置全文 / env / 密钥 / 用户扩展字段）；
//! - 强校验转发器为绝对路径且存在（`hook_relay_missing`）、拒绝符号链接/重解析点、校验 JSON 顶层与目标节点类型、拒绝重复键；
//! - 归属判定严格比对完整我方条目指纹（`type`、`command`、`timeout=5` 且无用户新增键/matcher）；用户改过的条目保留绝不误删；
//! - `apply` 强绑定已存在的有效预览凭据（含 SHA-256 哈希、长度、修改时间、relay 路径），缺预览凭据或磁盘变化一律拒写；
//! - Windows 替换调用 `ReplaceFileW(..., flags=0)` 强制保留 ACL（不可降级，失败直接回滚）；新建文件验后失败自动删除回滚；
//! - DSH overlay 走同等 JSON 严格校验与逐项所有权判定，坏文件或无未改动自有项时绝不误删/覆盖。
//!
//! 绝不修改 `~/.orca/agent-hooks/dsh-hooks.json`；DSH 只写独立 overlay 文件。
use super::*;
use jsonc_parser::cst::{CstInputValue, CstRootNode};
use jsonc_parser::{CollectOptions, ParseOptions};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub const RELAY_MARKER: &str = "gamemate-hook-relay";
pub const DSH_OVERLAY_REL: &str = ".gamemate/announcer/dsh-hooks.overlay.json";
pub const OWN_HOOK_TIMEOUT_SECS: i64 = 5;

/// Claude / CodeBuddy / DSH 支持的完整事件集（含审批解决/撤销事件 `PostToolUse` / `UserPromptSubmit`）。
const CLAUDE_STYLE_EVENTS: &[&str] = &[
    "PermissionRequest",
    "Notification",
    "PostToolUse",
    "UserPromptSubmit",
    "Stop",
    "StopFailure",
];

/// Codex CLI 支持的完整事件集（额外注册 `Interrupt` 撤销事件）。
const CODEX_EVENTS: &[&str] = &[
    "PermissionRequest",
    "Notification",
    "PostToolUse",
    "UserPromptSubmit",
    "Interrupt",
    "Stop",
    "StopFailure",
];

const ANTIGRAVITY_GROUP: &str = "gamemate-notifier";
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetKind {
    ClaudeStyle,
    Antigravity,
    DshOverlay,
}

struct Target {
    kind: TargetKind,
    relative: &'static str,
    events: &'static [&'static str],
}

fn target(cli_id: &str) -> Option<Target> {
    Some(match cli_id {
        "codebuddy" => Target {
            kind: TargetKind::ClaudeStyle,
            relative: ".codebuddy/settings.json",
            events: CLAUDE_STYLE_EVENTS,
        },
        "workbuddy" => Target {
            kind: TargetKind::ClaudeStyle,
            relative: ".workbuddy/settings.json",
            events: CLAUDE_STYLE_EVENTS,
        },
        "workbuddy_ai" => Target {
            kind: TargetKind::ClaudeStyle,
            relative: ".workbuddy-ai/settings.json",
            events: CLAUDE_STYLE_EVENTS,
        },
        "codex" => Target {
            kind: TargetKind::ClaudeStyle,
            relative: ".codex/hooks.json",
            events: CODEX_EVENTS,
        },
        "claude" => Target {
            kind: TargetKind::ClaudeStyle,
            relative: ".claude/settings.json",
            events: CLAUDE_STYLE_EVENTS,
        },
        "antigravity" => Target {
            kind: TargetKind::Antigravity,
            relative: ".gemini/config/hooks.json",
            events: &["Stop"],
        },
        "dsh" => Target {
            kind: TargetKind::DshOverlay,
            relative: DSH_OVERLAY_REL,
            events: CLAUDE_STYLE_EVENTS,
        },
        _ => return None,
    })
}

/// 该 CLI 来源是否注册了可靠的审批解决/撤销事件（允许 60s 补催）。
pub fn cli_supports_approval_cancel(cli_id: &str) -> bool {
    matches!(
        cli_id,
        "codebuddy" | "workbuddy" | "workbuddy_ai" | "codex" | "claude" | "dsh"
    )
}

fn relay_binary_name() -> &'static str {
    if cfg!(windows) {
        "gamemate-hook-relay.exe"
    } else {
        "gamemate-hook-relay"
    }
}

/// 在给定主程序目录中查找转发器：优先 `<exe_dir>\gamemate-hook-relay.exe`，
/// 兼容 NSIS/Tauri 打包目录 `<exe_dir>\resources\gamemate-hook-relay.exe`。
pub fn resolve_relay_path_in_dir(exe_dir: &Path) -> PathBuf {
    let name = relay_binary_name();
    let direct = exe_dir.join(name);
    if direct.is_file() {
        return direct;
    }
    let bundled = exe_dir.join("resources").join(name);
    if bundled.is_file() {
        return bundled;
    }
    direct
}

/// 解析转发器路径：环境变量覆盖必须为**绝对路径且为现有文件**，否则回落到 exe 目录探测（绝不接受相对路径劫持）。
pub fn resolve_relay_path(env_override: Option<&std::ffi::OsStr>, exe_dir: Option<&Path>) -> PathBuf {
    if let Some(raw) = env_override
        && !raw.is_empty()
    {
        let p = PathBuf::from(raw);
        if p.is_absolute() && p.is_file() {
            return p;
        }
        // 非法或不存在的环境变量覆盖：返回原值以便后续 `validate_relay_path` 明确拒绝，绝不悄悄执行相对路径。
        return p;
    }
    exe_dir
        .map(resolve_relay_path_in_dir)
        .unwrap_or_else(|| PathBuf::from(relay_binary_name()))
}

/// 转发器可执行文件默认路径：环境变量覆盖（强校验绝对路径+存在） → `<exe_dir>\gamemate-hook-relay.exe` → `<exe_dir>\resources\gamemate-hook-relay.exe`。
pub fn default_relay_path() -> PathBuf {
    let env_val = std::env::var_os("GAMEMATE_HOOK_RELAY");
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    resolve_relay_path(env_val.as_deref(), exe_dir.as_deref())
}

fn validate_relay_path(relay_path: &Path) -> Result<(), &'static str> {
    if !relay_path.is_absolute() || !relay_path.is_file() {
        return Err("hook_relay_missing");
    }
    Ok(())
}

/// 写入配置的转发命令：统一把 Windows 反斜杠 `\` 转为正斜杠 `/`（兼容 PortableGit/Git Bash、cmd、PowerShell 与 CreateProcessW），
/// 路径含空格时用双引号包裹。
pub fn relay_command(relay_path: &Path, cli_id: &str) -> String {
    let exe = relay_path.display().to_string().replace('\\', "/");
    let exe = if exe.contains(' ') {
        format!("\"{exe}\"")
    } else {
        exe
    };
    format!("{exe} --cli {cli_id}")
}

fn target_cli_id_from_cmd(cmd: &str) -> Option<&str> {
    cmd.rsplit_once(" --cli ")
        .map(|(_, id)| id.trim())
        .filter(|id| !id.is_empty())
}

/// 判断某条 `command` 是否为本插件为同一 `cli_id` 生成的未改写转发命令：
/// - 精确匹配当前正斜杠 `target_cmd`；
/// - 或兼容旧版反斜杠写法及旧便携目录路径（如 `C:\...\gamemate-hook-relay.exe --cli workbuddy`），
///   但绝不允许附带额外参数或任意 shell 元字符（防止误删用户魔改命令）。
fn matches_own_command(command: &str, target_cmd: &str) -> bool {
    if command == target_cmd {
        return true;
    }
    let Some(cli_id) = target_cli_id_from_cmd(target_cmd) else {
        return false;
    };
    let suffix = format!(" --cli {cli_id}");
    let Some(raw_exe) = command.strip_suffix(&suffix) else {
        return false;
    };
    let trimmed = raw_exe.trim();
    if trimmed.is_empty() {
        return false;
    }
    let unquoted = if trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2 {
        &trimmed[1..trimmed.len() - 1]
    } else {
        if trimmed.contains('"') {
            return false;
        }
        trimmed
    };
    if unquoted
        .chars()
        .any(|c| matches!(c, '&' | '|' | ';' | '>' | '<' | '$' | '`' | '\n' | '\r'))
    {
        return false;
    }
    let normalized = unquoted.replace('\\', "/");
    let tail = normalized.rsplit('/').next().unwrap_or("");
    tail.eq_ignore_ascii_case("gamemate-hook-relay.exe")
        || tail.eq_ignore_ascii_case("gamemate-hook-relay")
}

fn handler_value(cmd: &str) -> CstInputValue {
    CstInputValue::Object(vec![
        ("type".into(), CstInputValue::String("command".into())),
        ("command".into(), CstInputValue::String(cmd.into())),
        (
            "timeout".into(),
            CstInputValue::Number(OWN_HOOK_TIMEOUT_SECS.to_string()),
        ),
    ])
}

fn group_value(cmd: &str) -> CstInputValue {
    CstInputValue::Object(vec![
        ("matcher".into(), CstInputValue::String(String::new())),
        ("hooks".into(), CstInputValue::Array(vec![handler_value(cmd)])),
    ])
}

fn target_path(cli_id: &str, home: &Path) -> Option<(Target, PathBuf)> {
    let t = target(cli_id)?;
    let path = home.join(t.relative);
    Some((t, path))
}

fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    let digest = Sha256::digest(bytes);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

/// 精确文件状态指纹（内容哈希 + 字节长度 + 修改时间纳秒 + 转发器路径）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFingerprint {
    pub exists: bool,
    pub sha256: Option<[u8; 32]>,
    pub len: u64,
    pub mtime_ns: Option<u128>,
}

fn fingerprint_file(path: &Path, bytes: Option<&[u8]>) -> FileFingerprint {
    match bytes {
        Some(b) => {
            let meta = std::fs::metadata(path).ok();
            let mtime_ns = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos());
            FileFingerprint {
                exists: true,
                sha256: Some(sha256_bytes(b)),
                len: b.len() as u64,
                mtime_ns,
            }
        }
        None => FileFingerprint {
            exists: false,
            sha256: None,
            len: 0,
            mtime_ns: None,
        },
    }
}

/// 预览凭据：`apply` 必须携带匹配的 `preview_id` 且只能一次性消费，绝不放行缺凭据或旧预览复用。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewReceipt {
    pub preview_id: String,
    pub cli_id: String,
    pub relay_path: PathBuf,
    pub fingerprint: FileFingerprint,
}

fn next_preview_id(cli_id: &str) -> String {
    static NEXT_PREVIEW_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let seq = NEXT_PREVIEW_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("prev-{cli_id}-{}-{seq}", now_ms())
}

/// 拒绝符号链接与 Windows 重解析点（检查 `home` 内每一级已存在的相对路径及目标文件本身）。
fn reject_symlink_or_reparse(home: &Path, relative: &str) -> Result<(), &'static str> {
    fn is_reparse_or_symlink(path: &Path) -> Result<bool, &'static str> {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(_) => return Err("read_failed"),
        };
        if meta.file_type().is_symlink() {
            return Ok(true);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
            if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                return Ok(true);
            }
        }
        Ok(false)
    }

    let mut cur = home.to_path_buf();
    for comp in Path::new(relative).components() {
        cur.push(comp);
        if is_reparse_or_symlink(&cur)? {
            return Err("symlink_rejected");
        }
    }
    Ok(())
}

/// 严格比对完整我方 handler 指纹：
/// - `type == "command"`、`command` 匹配当前命令或旧版未改写同 `cli_id` 转发命令（兼容旧反斜杠与旧便携目录迁移）；
/// - `timeout` 必须等于 `OWN_HOOK_TIMEOUT_SECS`（或历史 2 键无 timeout 项）；
/// - 绝不允许出现用户新增的任何额外键（如 `env` / `async` / `condition` 等）。
fn is_exact_own_handler(value: &serde_json::Value, cmd: &str) -> bool {
    let Some(map) = value.as_object() else {
        return false;
    };
    if map.get("type").and_then(|v| v.as_str()) != Some("command") {
        return false;
    }
    let Some(existing_cmd) = map.get("command").and_then(|v| v.as_str()) else {
        return false;
    };
    if !matches_own_command(existing_cmd, cmd) {
        return false;
    }
    if !map
        .keys()
        .all(|k| matches!(k.as_str(), "type" | "command" | "timeout"))
    {
        return false;
    }
    match map.get("timeout") {
        None => map.len() == 2,
        Some(v) => v.as_i64() == Some(OWN_HOOK_TIMEOUT_SECS) && map.len() == 3,
    }
}

/// 仅当命令与当前目标正斜杠命令完全一致时视为已是最新版（旧反斜杠/旧目录项可在重新挂载时无损替换升级）。
fn event_has_current_own_command(t: &Target, event_val: &serde_json::Value, cmd: &str) -> bool {
    let Some(arr) = event_val.as_array() else {
        return false;
    };
    match t.kind {
        TargetKind::ClaudeStyle | TargetKind::DshOverlay => arr.iter().any(|group| {
            group
                .get("hooks")
                .and_then(|h| h.as_array())
                .is_some_and(|handlers| {
                    handlers
                        .iter()
                        .any(|h| h.get("command").and_then(|c| c.as_str()) == Some(cmd))
                })
        }),
        TargetKind::Antigravity => arr
            .iter()
            .any(|h| h.get("command").and_then(|c| c.as_str()) == Some(cmd)),
    }
}

/// 判断一个 Claude/DSH 风格 matcher 组是否**完全未改动**：
/// 必须恰好只有 `matcher`（且值严格等于 `""`）与 `hooks` 两个键；用户删掉 `matcher`、改动 `matcher` 或新增键均视为已修改，必须保留。
fn is_unmodified_own_group_shell(group: &serde_json::Value) -> bool {
    let Some(map) = group.as_object() else {
        return false;
    };
    map.len() == 2
        && map.get("matcher").and_then(|v| v.as_str()) == Some("")
        && map.contains_key("hooks")
}

/// 仅在当前 CLI **声明的事件清单** (`t.events`) 内检测是否存在未改动的我方自有 handler。
fn contains_exact_own_entry(t: &Target, root: &serde_json::Value, cmd: &str) -> bool {
    match t.kind {
        TargetKind::ClaudeStyle | TargetKind::DshOverlay => root
            .get("hooks")
            .and_then(|v| v.as_object())
            .is_some_and(|hooks| {
                t.events.iter().any(|ev_name| {
                    hooks
                        .get(*ev_name)
                        .and_then(|ev| ev.as_array())
                        .is_some_and(|groups| {
                            groups.iter().any(|g| {
                                is_unmodified_own_group_shell(g)
                                    && g.get("hooks")
                                        .and_then(|h| h.as_array())
                                        .is_some_and(|hs| {
                                            hs.iter().any(|h| is_exact_own_handler(h, cmd))
                                        })
                            })
                        })
                })
            }),
        TargetKind::Antigravity => root
            .get(ANTIGRAVITY_GROUP)
            .and_then(|v| v.as_object())
            .is_some_and(|group| {
                t.events.iter().any(|ev_name| {
                    group
                        .get(*ev_name)
                        .and_then(|ev| ev.as_array())
                        .is_some_and(|hs| hs.iter().any(|h| is_exact_own_handler(h, cmd)))
                })
            }),
    }
}

/// 检测配置中是否存在任意带我方命令的条目（含用户微调过 timeout/matcher 的条目，供状态识别）。
fn contains_any_own_command(root: &serde_json::Value, cmd: &str) -> bool {
    fn walk(value: &serde_json::Value, cmd: &str) -> bool {
        match value {
            serde_json::Value::Object(map) => {
                if map.get("type").and_then(|t| t.as_str()) == Some("command")
                    && map.get("command").and_then(|c| c.as_str()) == Some(cmd)
                {
                    return true;
                }
                map.values().any(|v| walk(v, cmd))
            }
            serde_json::Value::Array(items) => items.iter().any(|v| walk(v, cmd)),
            _ => false,
        }
    }
    walk(root, cmd)
}

/// 仅提取未改动的我方自有项最小脱敏片段；绝不复制任何用户额外字段或第三方配置全文。
fn extract_own_snippet(t: &Target, root: &serde_json::Value, cmd: &str) -> String {
    let clean_handler = serde_json::json!({
        "type": "command",
        "command": cmd,
        "timeout": OWN_HOOK_TIMEOUT_SECS,
    });
    match t.kind {
        TargetKind::ClaudeStyle | TargetKind::DshOverlay => {
            let mut hooks_out = serde_json::Map::new();
            if let Some(hooks) = root.get("hooks").and_then(|v| v.as_object()) {
                for event in t.events {
                    let Some(arr) = hooks.get(*event).and_then(|v| v.as_array()) else {
                        continue;
                    };
                    let own_count = arr
                        .iter()
                        .filter(|group| {
                            is_unmodified_own_group_shell(group)
                                && group
                                    .get("hooks")
                                    .and_then(|v| v.as_array())
                                    .is_some_and(|hs| hs.iter().any(|h| is_exact_own_handler(h, cmd)))
                        })
                        .count();
                    if own_count > 0 {
                        let groups = (0..own_count)
                            .map(|_| {
                                serde_json::json!({
                                    "matcher": "",
                                    "hooks": [clean_handler],
                                })
                            })
                            .collect();
                        hooks_out.insert((*event).to_string(), serde_json::Value::Array(groups));
                    }
                }
            }
            if hooks_out.is_empty() {
                String::new()
            } else {
                serde_json::to_string_pretty(&serde_json::json!({ "hooks": hooks_out }))
                    .unwrap_or_default()
            }
        }
        TargetKind::Antigravity => {
            let mut group_out = serde_json::Map::new();
            if let Some(group) = root.get(ANTIGRAVITY_GROUP).and_then(|v| v.as_object()) {
                for event in t.events {
                    let Some(arr) = group.get(*event).and_then(|v| v.as_array()) else {
                        continue;
                    };
                    let own_count = arr.iter().filter(|h| is_exact_own_handler(h, cmd)).count();
                    if own_count > 0 {
                        let handlers = (0..own_count).map(|_| clean_handler.clone()).collect();
                        group_out.insert((*event).to_string(), serde_json::Value::Array(handlers));
                    }
                }
            }
            if group_out.is_empty() {
                String::new()
            } else {
                serde_json::to_string_pretty(&serde_json::json!({ ANTIGRAVITY_GROUP: group_out }))
                    .unwrap_or_default()
            }
        }
    }
}

/// 递归检查重复键；返回第一个重复键名。
fn duplicate_key(value: &jsonc_parser::ast::Value<'_>) -> Option<String> {
    use jsonc_parser::ast::Value as Ast;
    fn check_object(obj: &jsonc_parser::ast::Object<'_>) -> Option<String> {
        let mut seen = std::collections::HashSet::new();
        for prop in &obj.properties {
            let name = prop.name.as_str().to_string();
            if !seen.insert(name.clone()) {
                return Some(name);
            }
            if let Some(dup) = check(&prop.value) {
                return Some(dup);
            }
        }
        None
    }
    fn check(value: &jsonc_parser::ast::Value<'_>) -> Option<String> {
        match value {
            Ast::Object(obj) => check_object(obj),
            Ast::Array(arr) => arr.elements.iter().find_map(check),
            _ => None,
        }
    }
    check(value)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedText {
    pub value: serde_json::Value,
}

/// 解析 JSONC 文本：拒绝非法 UTF-8、语法错误、重复键；空文本视为空对象。
pub fn parse_strict(text: &str) -> Result<ParsedText, &'static str> {
    if text.trim().is_empty() {
        return Ok(ParsedText {
            value: serde_json::Value::Object(serde_json::Map::new()),
        });
    }
    let ast = jsonc_parser::parse_to_ast(text, &CollectOptions::default(), &ParseOptions::default())
        .map_err(|_| "bad_json")?;
    let Some(value) = ast.value.as_ref() else {
        return Err("bad_json");
    };
    if !matches!(value, jsonc_parser::ast::Value::Object(_)) {
        return Err("root_not_object");
    }
    if duplicate_key(value).is_some() {
        return Err("duplicate_key");
    }
    let parsed: serde_json::Value =
        jsonc_parser::parse_to_serde_value(text, &ParseOptions::default()).map_err(|_| "bad_json")?;
    if !parsed.is_object() {
        return Err("root_not_object");
    }
    Ok(ParsedText { value: parsed })
}

/// 校验目标结构节点类型，防止在非对象/非数组节点上盲写或破坏第三方配置。
fn validate_target_structure(t: &Target, root: &serde_json::Value) -> Result<(), &'static str> {
    let obj = root.as_object().ok_or("root_not_object")?;
    match t.kind {
        TargetKind::ClaudeStyle | TargetKind::DshOverlay => {
            if let Some(hooks) = obj.get("hooks") {
                let hooks_obj = hooks.as_object().ok_or("invalid_hooks_type")?;
                for event in t.events {
                    if let Some(ev) = hooks_obj.get(*event)
                        && !ev.is_array()
                    {
                        return Err("invalid_event_type");
                    }
                }
            }
        }
        TargetKind::Antigravity => {
            if let Some(group) = obj.get(ANTIGRAVITY_GROUP) {
                let group_obj = group.as_object().ok_or("invalid_hooks_type")?;
                for event in t.events {
                    if let Some(ev) = group_obj.get(*event)
                        && !ev.is_array()
                    {
                        return Err("invalid_event_type");
                    }
                }
            }
        }
    }
    Ok(())
}

fn strip_bom(bytes: &[u8]) -> (bool, &[u8]) {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        (true, rest)
    } else {
        (false, bytes)
    }
}

fn decode_text(bytes: &[u8]) -> Result<(bool, String), &'static str> {
    let (bom, rest) = strip_bom(bytes);
    let text = String::from_utf8(rest.to_vec()).map_err(|_| "bad_encoding")?;
    Ok((bom, text))
}

fn encode_text(bom: bool, text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() + 3);
    if bom {
        out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    }
    out.extend_from_slice(text.as_bytes());
    out
}

/// 在 CST 上无损追加（或将旧反斜杠/旧目录未改动自有项无损升级替换为）最新正斜杠自有 handler。返回新文本。
fn install_text(t: &Target, text: &str, cmd: &str) -> Result<String, &'static str> {
    let parsed = parse_strict(text)?;
    validate_target_structure(t, &parsed.value)?;
    let root = CstRootNode::parse(text, &ParseOptions::default()).map_err(|_| "bad_json")?;
    let obj = if text.trim().is_empty() {
        root.object_value_or_create().ok_or("root_not_object")?
    } else {
        root.object_value().ok_or("root_not_object")?
    };
    match t.kind {
        TargetKind::ClaudeStyle | TargetKind::DshOverlay => {
            let hooks = obj.object_value_or_set("hooks");
            for event in t.events {
                let arr = hooks.array_value_or_set(event);
                // 清理该事件下旧版反斜杠或旧便携目录的未改动自有项，避免残留坏条目或重复条目；
                // 用户改过 timeout/matcher/额外键的项一律保留绝不触碰。
                for group_node in arr.elements().into_iter().rev() {
                    let Some(group_val) = group_node.to_serde_value() else {
                        continue;
                    };
                    if !is_unmodified_own_group_shell(&group_val) {
                        continue;
                    }
                    let Some(group_obj) = group_node.as_object() else {
                        continue;
                    };
                    let Some(hooks_prop) = group_obj.get("hooks") else {
                        continue;
                    };
                    let Some(handlers_arr) = hooks_prop.value().and_then(|n| n.as_array()) else {
                        continue;
                    };
                    let mut removed_legacy = false;
                    for h_node in handlers_arr.elements().into_iter().rev() {
                        if let Some(h_val) = h_node.to_serde_value()
                            && is_exact_own_handler(&h_val, cmd)
                            && h_val.get("command").and_then(|c| c.as_str()) != Some(cmd)
                        {
                            h_node.remove();
                            removed_legacy = true;
                        }
                    }
                    if removed_legacy && handlers_arr.elements().is_empty() {
                        group_node.remove();
                    }
                }
                let ev_val = arr.to_serde_value().unwrap_or(serde_json::Value::Null);
                if !event_has_current_own_command(t, &ev_val, cmd) {
                    arr.append(group_value(cmd));
                }
            }
        }
        TargetKind::Antigravity => {
            let group = obj.object_value_or_set(ANTIGRAVITY_GROUP);
            let stop = group.array_value_or_set("Stop");
            for h_node in stop.elements().into_iter().rev() {
                if let Some(h_val) = h_node.to_serde_value()
                    && is_exact_own_handler(&h_val, cmd)
                    && h_val.get("command").and_then(|c| c.as_str()) != Some(cmd)
                {
                    h_node.remove();
                }
            }
            let ev_val = stop.to_serde_value().unwrap_or(serde_json::Value::Null);
            if !event_has_current_own_command(t, &ev_val, cmd) {
                stop.append(handler_value(cmd));
            }
        }
    }
    Ok(root.to_string())
}

/// 从 CST 上移除**完全未改动**的自有 handler（完整指纹匹配且外层组无用户修改）；
/// 用户改动过 timeout / 新增额外字段 / 修改 matcher 的项以及第三方对象一律保留绝不触碰。
fn remove_text(t: &Target, text: &str, cmd: &str) -> Result<(String, bool), &'static str> {
    if text.trim().is_empty() {
        return Ok((text.to_string(), false));
    }
    let parsed = parse_strict(text)?;
    validate_target_structure(t, &parsed.value)?;
    let root = CstRootNode::parse(text, &ParseOptions::default()).map_err(|_| "bad_json")?;
    let Some(obj) = root.object_value() else {
        return Err("root_not_object");
    };
    let mut removed = false;
    match t.kind {
        TargetKind::ClaudeStyle | TargetKind::DshOverlay => {
            let Some(hooks_prop) = obj.get("hooks") else {
                return Ok((root.to_string(), false));
            };
            let Some(hooks) = hooks_prop.value().and_then(|n| n.as_object()) else {
                return Err("invalid_hooks_type");
            };
            let mut hooks_touched = false;
            for event_prop in hooks.properties() {
                // P0-8：卸载严格限定在当前 CLI 声明的事件清单内，绝不遍历/删除未声明事件（如 SessionStart）。
                let ev_name = event_prop.name().and_then(|n| n.decoded_value().ok());
                if !ev_name
                    .as_deref()
                    .is_some_and(|name| t.events.contains(&name))
                {
                    continue;
                }
                let Some(event_arr) = event_prop.value().and_then(|n| n.as_array()) else {
                    continue;
                };
                let mut event_touched = false;
                let groups = event_arr.elements();
                for group_node in groups.into_iter().rev() {
                    let Some(group_val) = group_node.to_serde_value() else {
                        continue;
                    };
                    // 用户改过 matcher 或给组加了额外键：整组保留绝不触碰。
                    if !is_unmodified_own_group_shell(&group_val) {
                        continue;
                    }
                    let Some(group) = group_node.as_object() else {
                        continue;
                    };
                    let Some(handlers_prop) = group.get("hooks") else {
                        continue;
                    };
                    let Some(handlers) = handlers_prop.value().and_then(|n| n.as_array()) else {
                        continue;
                    };
                    let mut group_touched = false;
                    for h in handlers.elements().into_iter().rev() {
                        let is_ours = h
                            .to_serde_value()
                            .is_some_and(|v| is_exact_own_handler(&v, cmd));
                        if is_ours {
                            h.remove();
                            removed = true;
                            group_touched = true;
                            event_touched = true;
                            hooks_touched = true;
                        }
                    }
                    if group_touched {
                        let empty = group
                            .get("hooks")
                            .and_then(|p| p.value())
                            .and_then(|n| n.to_serde_value())
                            .and_then(|v| v.as_array().map(|a| a.is_empty()))
                            .unwrap_or(false);
                        if empty {
                            group_node.remove();
                        }
                    }
                }
                if event_touched {
                    let event_empty = event_prop
                        .value()
                        .and_then(|n| n.to_serde_value())
                        .and_then(|v| v.as_array().map(|a| a.is_empty()))
                        .unwrap_or(false);
                    if event_empty {
                        event_prop.remove();
                    }
                }
            }
            if hooks_touched {
                let hooks_empty = obj
                    .get("hooks")
                    .and_then(|p| p.value())
                    .and_then(|n| n.to_serde_value())
                    .and_then(|v| v.as_object().map(|o| o.is_empty()))
                    .unwrap_or(false);
                if hooks_empty
                    && let Some(p) = obj.get("hooks")
                {
                    p.remove();
                }
            }
        }
        TargetKind::Antigravity => {
            let Some(group_prop) = obj.get(ANTIGRAVITY_GROUP) else {
                return Ok((root.to_string(), false));
            };
            let mut group_touched = false;
            if let Some(group) = group_prop.value().and_then(|n| n.as_object()) {
                for event_prop in group.properties() {
                    let ev_name = event_prop.name().and_then(|n| n.decoded_value().ok());
                    if !ev_name
                        .as_deref()
                        .is_some_and(|name| t.events.contains(&name))
                    {
                        continue;
                    }
                    let Some(arr) = event_prop.value().and_then(|n| n.as_array()) else {
                        continue;
                    };
                    let mut event_touched = false;
                    for h in arr.elements().into_iter().rev() {
                        let is_ours = h
                            .to_serde_value()
                            .is_some_and(|v| is_exact_own_handler(&v, cmd));
                        if is_ours {
                            h.remove();
                            removed = true;
                            event_touched = true;
                            group_touched = true;
                        }
                    }
                    if event_touched {
                        let empty = event_prop
                            .value()
                            .and_then(|n| n.to_serde_value())
                            .and_then(|v| v.as_array().map(|a| a.is_empty()))
                            .unwrap_or(false);
                        if empty {
                            event_prop.remove();
                        }
                    }
                }
            }
            if group_touched {
                let group_empty = group_prop
                    .value()
                    .and_then(|n| n.to_serde_value())
                    .and_then(|v| v.as_object().map(|o| o.is_empty()))
                    .unwrap_or(false);
                if group_empty {
                    group_prop.remove();
                }
            }
        }
    }
    Ok((root.to_string(), removed))
}

/// 读取目标文件原始字节；不存在返回 None。
fn read_original(path: &Path) -> Result<Option<Vec<u8>>, &'static str> {
    match std::fs::read(path) {
        Ok(bytes) => {
            if bytes.len() as u64 > MAX_CONFIG_BYTES {
                return Err("file_too_large");
            }
            Ok(Some(bytes))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("read_failed"),
    }
}

/// 预览结果 + 精确文件状态凭据（供 `apply_with_receipt` 强绑定校验）。
#[derive(Debug, Clone)]
pub struct PreviewPlan {
    pub preview: HookInstallPreview,
    pub receipt: Option<PreviewReceipt>,
    pub(crate) full_after: Option<(bool, String)>,
}

/// 计算预览（不写盘）；返回的 `HookFileDiff` 仅含我方自有项最小脱敏差异，严禁携带第三方配置全文。
pub fn preview_plan(cli_id: &str, home: &Path, relay_path: &Path) -> PreviewPlan {
    let Some((t, path)) = target_path(cli_id, home) else {
        return PreviewPlan {
            preview: HookInstallPreview {
                cli_id: cli_id.into(),
                preview_id: None,
                state: CliSourceState::NotInstalled,
                files: Vec::new(),
                notes: Vec::new(),
                can_apply: false,
                error: Some("unknown_cli".into()),
            },
            receipt: None,
            full_after: None,
        };
    };
    let mut notes = Vec::new();
    let mut preview = HookInstallPreview {
        cli_id: cli_id.into(),
        preview_id: None,
        state: CliSourceState::NotInstalled,
        files: Vec::new(),
        notes: Vec::new(),
        can_apply: true,
        error: None,
    };

    if let Err(e) = validate_relay_path(relay_path) {
        preview.can_apply = false;
        preview.error = Some(e.into());
        preview.notes.push(format!(
            "未找到有效的绝对路径转发器组件 {}，已拒绝写入配置。",
            relay_path.display()
        ));
        return PreviewPlan {
            preview,
            receipt: None,
            full_after: None,
        };
    }

    if let Err(e) = reject_symlink_or_reparse(home, t.relative) {
        preview.can_apply = false;
        preview.error = Some(e.into());
        preview.notes.push("目标配置路径或其父目录为符号链接/重解析点，已拒绝修改。".into());
        return PreviewPlan {
            preview,
            receipt: None,
            full_after: None,
        };
    }

    if cli_id == "claude" && !home.join(".claude").exists() {
        preview.can_apply = false;
        preview.error = Some("not_installed".into());
        preview.notes.push("未检测到 Claude Code（~/.claude 不存在），发现后即可适配。".into());
        preview.state = CliSourceState::NotInstalled;
        return PreviewPlan {
            preview,
            receipt: None,
            full_after: None,
        };
    }
    if cli_id == "codex" {
        notes.push("Codex 需在 /hooks 中审阅并信任 GameMate 的转发命令；不会改动 config.toml notify。".into());
    }
    if cli_id == "dsh" {
        notes.push(format!(
            "DSH 绝不修改 ~/.orca/agent-hooks/dsh-hooks.json；仅生成独立 overlay：{DSH_OVERLAY_REL}。需显式加载该 overlay，或在 DSH 中把事件投递到本机回环 Webhook。"
        ));
    }
    if cli_id == "antigravity" {
        notes.push("保留 orca-status；新增独立顶层组 gamemate-notifier，Stop 仅在 fullyIdle && !continuationActive 时收尾。".into());
    }

    let cmd = relay_command(relay_path, cli_id);
    let original = match read_original(&path) {
        Ok(v) => v,
        Err(e) => {
            preview.can_apply = false;
            preview.error = Some(e.into());
            preview.notes = notes;
            return PreviewPlan {
                preview,
                receipt: None,
                full_after: None,
            };
        }
    };
    let fingerprint = fingerprint_file(&path, original.as_deref());

    let (bom, text) = match original.as_deref() {
        Some(bytes) => match decode_text(bytes) {
            Ok((bom, text)) => (bom, text),
            Err(e) => {
                preview.can_apply = false;
                preview.error = Some(e.into());
                preview.notes = notes;
                return PreviewPlan {
                    preview,
                    receipt: None,
                    full_after: None,
                };
            }
        },
        None => (false, String::new()),
    };
    let parsed_before = match parse_strict(&text) {
        Ok(p) => p,
        Err(e) => {
            preview.can_apply = false;
            preview.error = Some(e.into());
            preview.notes = notes;
            preview.notes.push("目标配置不是合法 JSON/JSONC 或存在重复键，已拒绝修改。".into());
            return PreviewPlan {
                preview,
                receipt: None,
                full_after: None,
            };
        }
    };
    if let Err(e) = validate_target_structure(&t, &parsed_before.value) {
        preview.can_apply = false;
        preview.error = Some(e.into());
        preview.notes = notes;
        preview.notes.push("目标配置中 hooks 或事件节点类型异常，已拒绝修改。".into());
        return PreviewPlan {
            preview,
            receipt: None,
            full_after: None,
        };
    }
    let after_full = match install_text(&t, &text, &cmd) {
        Ok(v) => v,
        Err(e) => {
            preview.can_apply = false;
            preview.error = Some(e.into());
            preview.notes = notes;
            return PreviewPlan {
                preview,
                receipt: None,
                full_after: None,
            };
        }
    };
    let parsed_after = match parse_strict(&after_full) {
        Ok(p) => p,
        Err(e) => {
            preview.can_apply = false;
            preview.error = Some(e.into());
            preview.notes = notes;
            return PreviewPlan {
                preview,
                receipt: None,
                full_after: None,
            };
        }
    };
    let changed = after_full != text;
    let before_snippet = extract_own_snippet(&t, &parsed_before.value, &cmd);
    let after_snippet = extract_own_snippet(&t, &parsed_after.value, &cmd);
    let state = detect_state(cli_id, home, relay_path).0;
    preview.files.push(HookFileDiff {
        path: path.display().to_string(),
        before: before_snippet,
        after: after_snippet,
        create: original.is_none(),
        changed,
    });
    preview.state = if state == CliSourceState::Receiving {
        state
    } else if t.kind == TargetKind::DshOverlay || cli_id == "codex" {
        CliSourceState::PendingTrust
    } else if changed || state != CliSourceState::NotInstalled {
        CliSourceState::Configured
    } else {
        CliSourceState::NotInstalled
    };
    preview.notes = notes;
    let preview_id = next_preview_id(cli_id);
    preview.preview_id = Some(preview_id.clone());
    let receipt = PreviewReceipt {
        preview_id,
        cli_id: cli_id.into(),
        relay_path: relay_path.to_path_buf(),
        fingerprint,
    };
    PreviewPlan {
        preview,
        receipt: Some(receipt),
        full_after: Some((bom, after_full)),
    }
}

/// 计算预览（不写盘）。
pub fn preview(cli_id: &str, home: &Path, relay_path: &Path) -> HookInstallPreview {
    preview_plan(cli_id, home, relay_path).preview
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HookApplyOutcome {
    pub ok: bool,
    pub changed: bool,
    pub message: String,
    pub preview: HookInstallPreview,
}

fn backup_path(path: &Path) -> PathBuf {
    let stamp = now_ms();
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "config".into());
    path.with_file_name(format!("{name}.gamemate-backup-{stamp}"))
}

/// Windows 原子替换：目标已存在时调用 `ReplaceFileW(..., flags=0)` 严格保留原有 ACL，
/// 不再使用 `REPLACEFILE_IGNORE_MERGE_ERRORS`，也不降级为丢 ACL 的 `rename`。
#[cfg(windows)]
fn replace_preserving_acl(tmp: &Path, target: &Path) -> Result<(), &'static str> {
    use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;
    if !target.exists() {
        return std::fs::rename(tmp, target).map_err(|_| "replace_failed");
    }
    let target_w: Vec<u16> = target
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let tmp_w: Vec<u16> = tmp
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: flags=0 要求严格保留目标文件 ACL/安全属性；失败直接返回错误，绝不降级丢 ACL。
    let ok = unsafe {
        ReplaceFileW(
            target_w.as_ptr(),
            tmp_w.as_ptr(),
            std::ptr::null(),
            0,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err("acl_replace_failed")
    }
}

#[cfg(not(windows))]
fn replace_preserving_acl(tmp: &Path, target: &Path) -> Result<(), &'static str> {
    std::fs::rename(tmp, target).map_err(|_| "replace_failed")
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), &'static str> {
    let parent = path.parent().ok_or("no_parent")?;
    std::fs::create_dir_all(parent).map_err(|_| "mkdir_failed")?;
    let tmp = parent.join(format!(
        ".{}.gamemate-{}-{}.tmp",
        path.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        std::process::id(),
        now_ms()
    ));
    let result = (|| -> Result<(), &'static str> {
        use std::io::Write;
        let mut file = std::fs::File::create(&tmp).map_err(|_| "write_failed")?;
        file.write_all(bytes).map_err(|_| "write_failed")?;
        file.sync_all().map_err(|_| "write_failed")?;
        drop(file);
        if let Ok(meta) = std::fs::metadata(path) {
            let _ = std::fs::set_permissions(&tmp, meta.permissions());
        }
        replace_preserving_acl(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

fn same_permissions_backup(path: &Path) -> Result<Option<PathBuf>, &'static str> {
    let Ok(meta) = std::fs::metadata(path) else {
        return Ok(None);
    };
    let backup = backup_path(path);
    std::fs::copy(path, &backup).map_err(|_| "backup_failed")?;
    let _ = std::fs::set_permissions(&backup, meta.permissions());
    Ok(Some(backup))
}

/// 应用安装：**必须**携带与当前预览一次性凭据匹配的 `preview_id`（缺失/被覆盖/已消费/磁盘变化一律拒写）；
/// 写前再次核验文件状态指纹与符号链接防 TOCTOU，写后重解析失败回滚（新建文件自动删除回滚）。
pub fn apply_with_receipt(
    cli_id: &str,
    home: &Path,
    relay_path: &Path,
    requested_preview_id: Option<&str>,
    expected_receipt: Option<&PreviewReceipt>,
) -> HookApplyOutcome {
    let plan = self::preview_plan(cli_id, home, relay_path);
    let mut preview = plan.preview;
    if !preview.can_apply || preview.error.is_some() {
        let code = preview.error.clone().unwrap_or_else(|| "invalid".into());
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: code,
            preview,
        };
    }
    let Some(req_id) = requested_preview_id.map(str::trim).filter(|s| !s.is_empty()) else {
        preview.can_apply = false;
        preview.error = Some("preview_required".into());
        preview
            .notes
            .push("挂载前必须先生成最新预览差异并携带 preview_id，请点击「预览变更」后再确认挂载。".into());
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: "preview_required".into(),
            preview,
        };
    };
    let Some(expected) = expected_receipt else {
        preview.can_apply = false;
        preview.error = Some("preview_required".into());
        preview
            .notes
            .push("未找到有效的未消费预览凭据，请重新点击「预览变更」后再确认挂载。".into());
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: "preview_required".into(),
            preview,
        };
    };
    let Some(ref current_receipt) = plan.receipt else {
        preview.can_apply = false;
        preview.error = Some("preview_required".into());
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: "preview_required".into(),
            preview,
        };
    };
    if expected.preview_id != req_id
        || expected.cli_id != current_receipt.cli_id
        || expected.relay_path != current_receipt.relay_path
        || expected.fingerprint != current_receipt.fingerprint
    {
        preview.can_apply = false;
        preview.error = Some("preview_stale".into());
        preview
            .notes
            .push("预览凭据已过期或与最新预览/磁盘状态不符，请重新预览后再确认挂载。".into());
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: "preview_stale".into(),
            preview,
        };
    }
    let Some((t, path)) = target_path(cli_id, home) else {
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: "unknown_cli".into(),
            preview,
        };
    };
    let Some(diff) = preview.files.first() else {
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: "no_preview".into(),
            preview,
        };
    };
    if !diff.changed {
        return HookApplyOutcome {
            ok: true,
            changed: false,
            message: "配置已是最新，无需修改。".into(),
            preview,
        };
    }
    let Some((bom, after_full)) = plan.full_after else {
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: "no_preview".into(),
            preview,
        };
    };
    // 写前再次检查符号链接与磁盘内容指纹，防止 TOCTOU 竞态。
    if let Err(e) = reject_symlink_or_reparse(home, t.relative) {
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: e.into(),
            preview,
        };
    }
    let current = match read_original(&path) {
        Ok(v) => v,
        Err(e) => {
            return HookApplyOutcome {
                ok: false,
                changed: false,
                message: e.into(),
                preview,
            };
        }
    };
    let current_fp = fingerprint_file(&path, current.as_deref());
    if current_fp != expected.fingerprint {
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: "file_changed".into(),
            preview,
        };
    }
    let existed_before = current.is_some();
    let bytes = encode_text(bom, &after_full);
    let backup = match same_permissions_backup(&path) {
        Ok(b) => b,
        Err(e) => {
            return HookApplyOutcome {
                ok: false,
                changed: false,
                message: e.into(),
                preview,
            };
        }
    };
    if let Err(e) = write_atomic(&path, &bytes) {
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: e.into(),
            preview,
        };
    }
    // 写后重解析 + 自有项存在校验；失败回滚（若原文件不存在则撤销自建文件）。
    let verified = (|| -> Result<(), &'static str> {
        let bytes = read_original(&path)?.ok_or("verify_failed")?;
        let (_, text) = decode_text(&bytes)?;
        let parsed = parse_strict(&text)?;
        validate_target_structure(&t, &parsed.value)?;
        let cmd = relay_command(relay_path, cli_id);
        if contains_any_own_command(&parsed.value, &cmd) {
            Ok(())
        } else {
            Err("verify_failed")
        }
    })();
    if let Err(e) = verified {
        let rollback_ok = rollback_file(&path, backup.as_deref(), existed_before);
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: if rollback_ok {
                format!("{e}_rolled_back")
            } else {
                "rollback_failed".into()
            },
            preview,
        };
    }
    preview.state = detect_state(cli_id, home, relay_path).0;
    HookApplyOutcome {
        ok: true,
        changed: true,
        message: "已安装，原始文件已备份。".into(),
        preview,
    }
}

fn rollback_file(path: &Path, backup: Option<&Path>, existed_before: bool) -> bool {
    if existed_before {
        match backup {
            Some(b) => std::fs::read(b)
                .ok()
                .is_some_and(|orig| write_atomic(path, &orig).is_ok()),
            None => false,
        }
    } else {
        match std::fs::remove_file(path) {
            Ok(()) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }
    }
}

/// 便捷安装（先生成预览凭据再立即应用，供测试或单步内部调用）。
#[cfg(test)]
pub fn apply(cli_id: &str, home: &Path, relay_path: &Path) -> HookApplyOutcome {
    let plan = preview_plan(cli_id, home, relay_path);
    let pid = plan.receipt.as_ref().map(|r| r.preview_id.as_str());
    apply_with_receipt(cli_id, home, relay_path, pid, plan.receipt.as_ref())
}

/// 卸载：只删除**完全未改动**的自有项（完整指纹匹配），绝不动用户改动项与第三方对象；
/// DSH overlay 同走严格 JSON 解析与逐项所有权校验，坏文件或无未改动自有项时绝不误删。
pub fn remove(cli_id: &str, home: &Path, relay_path: &Path) -> HookApplyOutcome {
    let Some((t, path)) = target_path(cli_id, home) else {
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: "unknown_cli".into(),
            preview: empty_preview(cli_id, CliSourceState::NotInstalled),
        };
    };
    if let Err(e) = reject_symlink_or_reparse(home, t.relative) {
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: e.into(),
            preview: empty_preview(cli_id, CliSourceState::NotInstalled),
        };
    }
    let cmd = relay_command(relay_path, cli_id);
    let original = match read_original(&path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => {
            return HookApplyOutcome {
                ok: true,
                changed: false,
                message: "配置文件不存在，无需移除。".into(),
                preview: empty_preview(cli_id, CliSourceState::NotInstalled),
            };
        }
        Err(e) => {
            return HookApplyOutcome {
                ok: false,
                changed: false,
                message: e.into(),
                preview: empty_preview(cli_id, CliSourceState::NotInstalled),
            };
        }
    };
    let (bom, text) = match decode_text(&original) {
        Ok(v) => v,
        Err(e) => {
            return HookApplyOutcome {
                ok: false,
                changed: false,
                message: e.into(),
                preview: empty_preview(cli_id, CliSourceState::NotInstalled),
            };
        }
    };
    let parsed_before = match parse_strict(&text) {
        Ok(p) => p,
        Err(e) => {
            return HookApplyOutcome {
                ok: false,
                changed: false,
                message: e.into(),
                preview: empty_preview(cli_id, CliSourceState::NotInstalled),
            };
        }
    };
    let (after, removed) = match remove_text(&t, &text, &cmd) {
        Ok(v) => v,
        Err(e) => {
            return HookApplyOutcome {
                ok: false,
                changed: false,
                message: e.into(),
                preview: empty_preview(cli_id, CliSourceState::NotInstalled),
            };
        }
    };
    let parsed_after = parse_strict(&after).ok();
    let before_snippet = extract_own_snippet(&t, &parsed_before.value, &cmd);
    let after_snippet = parsed_after
        .as_ref()
        .map(|p| extract_own_snippet(&t, &p.value, &cmd))
        .unwrap_or_default();
    let preview = HookInstallPreview {
        cli_id: cli_id.into(),
        preview_id: None,
        state: if removed {
            CliSourceState::NotInstalled
        } else {
            detect_state(cli_id, home, relay_path).0
        },
        files: vec![HookFileDiff {
            path: path.display().to_string(),
            before: before_snippet,
            after: after_snippet,
            create: false,
            changed: removed,
        }],
        notes: if removed {
            Vec::new()
        } else {
            vec!["没有找到完全未改动的自有项（用户改动过的项会被保留）。".into()]
        },
        can_apply: true,
        error: None,
    };
    if !removed {
        return HookApplyOutcome {
            ok: true,
            changed: false,
            message: "没有找到可移除的自有项。".into(),
            preview,
        };
    }
    // 写前重读校验。
    match read_original(&path) {
        Ok(Some(bytes)) if bytes == original => {}
        _ => {
            return HookApplyOutcome {
                ok: false,
                changed: false,
                message: "file_changed".into(),
                preview,
            };
        }
    }
    let backup = match same_permissions_backup(&path) {
        Ok(b) => b,
        Err(e) => {
            return HookApplyOutcome {
                ok: false,
                changed: false,
                message: e.into(),
                preview,
            };
        }
    };

    // DSH overlay 若移除自有项后已成空对象且备份成功，则删除该独立 overlay 文件；若仍有用户条目则保留写回。
    let dsh_now_empty = t.kind == TargetKind::DshOverlay
        && parsed_after
            .as_ref()
            .and_then(|p| p.value.as_object())
            .is_some_and(|o| o.is_empty());
    if dsh_now_empty {
        return match std::fs::remove_file(&path) {
            Ok(()) => HookApplyOutcome {
                ok: true,
                changed: true,
                message: "已移除 DSH overlay（原文件已备份）。".into(),
                preview,
            },
            Err(_) => HookApplyOutcome {
                ok: false,
                changed: false,
                message: "remove_failed".into(),
                preview,
            },
        };
    }

    let bytes = encode_text(bom, &after);
    if let Err(e) = write_atomic(&path, &bytes) {
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: e.into(),
            preview,
        };
    }
    let verified = (|| -> Result<(), &'static str> {
        let bytes = read_original(&path)?.ok_or("verify_failed")?;
        let (_, text) = decode_text(&bytes)?;
        let parsed = parse_strict(&text)?;
        if contains_exact_own_entry(&t, &parsed.value, &cmd) {
            Err("verify_failed")
        } else {
            Ok(())
        }
    })();
    if let Err(e) = verified {
        let rollback_ok = rollback_file(&path, backup.as_deref(), true);
        return HookApplyOutcome {
            ok: false,
            changed: false,
            message: if rollback_ok {
                format!("{e}_rolled_back")
            } else {
                "rollback_failed".into()
            },
            preview,
        };
    }
    HookApplyOutcome {
        ok: true,
        changed: true,
        message: "已移除 GameMate 自有 Hook，其它配置保持原样。".into(),
        preview,
    }
}

fn empty_preview(cli_id: &str, state: CliSourceState) -> HookInstallPreview {
    HookInstallPreview {
        cli_id: cli_id.into(),
        preview_id: None,
        state,
        files: Vec::new(),
        notes: Vec::new(),
        can_apply: true,
        error: None,
    }
}

/// 读取当前安装状态（不含 Receiving，由运行时事件刷新）；`detail` 不拼本机绝对路径（路径单独由 `hook_path` 承载）。
pub fn detect_state(cli_id: &str, home: &Path, relay_path: &Path) -> (CliSourceState, String) {
    let Some((t, path)) = target_path(cli_id, home) else {
        return (CliSourceState::NotInstalled, "unknown_cli".into());
    };
    if reject_symlink_or_reparse(home, t.relative).is_err() {
        return (CliSourceState::NotInstalled, "目标路径为符号链接，已跳过".into());
    }
    if cli_id == "claude" && !home.join(".claude").exists() {
        return (CliSourceState::NotInstalled, "未检测到 Claude Code".into());
    }
    let Ok(Some(bytes)) = read_original(&path) else {
        return (
            CliSourceState::NotInstalled,
            if cli_id == "dsh" {
                "未生成 DSH overlay".into()
            } else {
                "未找到配置文件".into()
            },
        );
    };
    let Ok((_, text)) = decode_text(&bytes) else {
        return (CliSourceState::NotInstalled, "配置文件编码异常".into());
    };
    let Ok(parsed) = parse_strict(&text) else {
        return (CliSourceState::NotInstalled, "配置文件无法解析".into());
    };
    let cmd = relay_command(relay_path, cli_id);
    if !contains_any_own_command(&parsed.value, &cmd) {
        return (CliSourceState::NotInstalled, "尚未安装".into());
    }
    if cli_id == "dsh" {
        (
            CliSourceState::PendingTrust,
            "overlay 已生成，需显式加载或配置回环 Webhook".into(),
        )
    } else if cli_id == "codex" {
        (
            CliSourceState::PendingTrust,
            "已写入 hooks.json，待 /hooks 审阅信任".into(),
        )
    } else {
        (CliSourceState::Configured, "已配置".into())
    }
}

/// 抽取事件名：兼容 `hook_event_name` / `hookEventName` / `event` / `event_name`。
pub fn extract_hook_event_name(payload: &serde_json::Value) -> String {
    payload
        .get("hook_event_name")
        .or_else(|| payload.get("hookEventName"))
        .or_else(|| payload.get("event"))
        .or_else(|| payload.get("event_name"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string()
}

/// 统一归一化 JSON 标识符字段（同时兼容非空字符串、有符号与无符号整数），
/// 入队映射与审批撤销共用同一逻辑，避免数字/字符串 `session_id` / `approval_id` 失配。
pub fn normalize_json_id(value: Option<&serde_json::Value>) -> Option<String> {
    let v = value?;
    if let Some(s) = v.as_str() {
        let t = s.trim();
        (!t.is_empty()).then(|| t.to_string())
    } else if let Some(n) = v.as_i64() {
        Some(n.to_string())
    } else if let Some(n) = v.as_u64() {
        Some(n.to_string())
    } else {
        None
    }
}

/// 抽取归一化后的会话标识（支持字符串与数字 ID）。
pub fn extract_hook_session_id(payload: &serde_json::Value) -> Option<String> {
    ["session_id", "sessionId", "conversationId", "conversation_id"]
        .iter()
        .find_map(|k| normalize_json_id(payload.get(*k)))
}

/// 抽取归一化后的审批标识（支持字符串与数字 ID）。
pub fn extract_hook_approval_id(payload: &serde_json::Value) -> Option<String> {
    [
        "approval_id",
        "approvalId",
        "tool_use_id",
        "toolUseId",
        "request_id",
    ]
    .iter()
    .find_map(|k| normalize_json_id(payload.get(*k)))
}

/// 是否为撤销审批补播的后续事件（工具执行 / 新话轮 / 中断 / 结束 / 失败）。
pub fn is_approval_cancel_event(event_name: &str) -> bool {
    matches!(
        event_name.to_ascii_lowercase().as_str(),
        "pretooluse"
            | "pre_tool_use"
            | "posttooluse"
            | "post_tool_use"
            | "userpromptsubmit"
            | "user_prompt_submit"
            | "interrupt"
            | "cancel"
            | "sessionend"
            | "session_end"
            | "stop"
            | "stopfailure"
            | "stop_failure"
            | "taskfailed"
            | "task_failed"
    )
}

/// 是否为全局结束/失败类事件（仅当原审批自身也无 `session_id` 时才允许无标识收尾；
/// `PostToolUse` / `PreToolUse` / `UserPromptSubmit` / `Interrupt` 等非全局事件绝不扩大撤销范围）。
pub fn is_global_approval_cancel_event(event_name: &str) -> bool {
    matches!(
        event_name.to_ascii_lowercase().as_str(),
        "sessionend" | "session_end" | "stop" | "stopfailure" | "stop_failure" | "taskfailed" | "task_failed"
    )
}

fn termination_indicates_failure(reason: &str) -> bool {
    let lower = reason.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if matches!(
        lower.as_str(),
        "normal" | "completed" | "complete" | "success" | "succeeded" | "end_turn" | "stop" | "done"
    ) {
        return false;
    }
    ["error", "fail", "abort", "timeout", "crash", "exception", "cancel"]
        .iter()
        .any(|kw| lower.contains(kw))
}

/// 把已解析的 hook 负载映射成统一事件；`SubagentStop` 忽略，工具/中断事件仅撤销审批不播报。
pub fn hook_payload_to_event(
    cli_id: &str,
    payload: &serde_json::Value,
    now_ms: i64,
    ttl_ms: i64,
) -> Option<AnnouncerEvent> {
    let event_name = extract_hook_event_name(payload);
    if event_name.eq_ignore_ascii_case("SubagentStop") {
        return None;
    }
    let str_or_int_field = |keys: &[&str]| -> Option<String> {
        keys.iter().find_map(|k| normalize_json_id(payload.get(*k)))
    };
    let str_field = |keys: &[&str]| -> Option<String> {
        keys.iter().find_map(|k| {
            payload
                .get(*k)
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
    };
    let session_id = extract_hook_session_id(payload);
    let turn_id = str_or_int_field(&["turn_id", "turnId", "executionNum", "execution_num"]);
    let approval_id = extract_hook_approval_id(payload);
    let project_hint = str_field(&["project", "cwd", "workspace", "project_hint"]).map(|p| {
        let p = p.replace('\\', "/");
        let tail = p.trim_end_matches('/').rsplit('/').next().unwrap_or(&p);
        phrase::truncate_chars(&phrase::redact_sensitive(tail), 24)
    });
    let termination_reason = str_field(&["terminationReason", "termination_reason"]);
    let snippet_raw = str_field(&[
        "message",
        "reason",
        "error",
        "last_assistant_message",
        "summary",
        "text",
        "title",
    ])
    .or_else(|| {
        termination_reason
            .as_deref()
            .filter(|r| termination_indicates_failure(r))
            .map(str::to_string)
    });
    let snippet = snippet_raw
        .as_deref()
        .and_then(|s| phrase::sanitize_snippet(s, phrase::MAX_SNIPPET_CHARS));

    let category = match event_name.as_str() {
        "PermissionRequest" | "permission_request" => AnnouncerCategory::Approval,
        "Notification" | "notification" => {
            let is_permission = payload
                .get("notification_type")
                .or_else(|| payload.get("notificationType"))
                .and_then(|v| v.as_str())
                .is_some_and(|t| t.contains("permission") || t.contains("approval"))
                || snippet_raw.as_deref().is_some_and(|m| {
                    m.contains("需要确认")
                        || m.contains("等待确认")
                        || m.contains("permission")
                        || m.contains("approval")
                });
            if is_permission {
                AnnouncerCategory::Approval
            } else {
                AnnouncerCategory::SystemNotice
            }
        }
        "Stop" | "stop" => {
            if cli_id == "antigravity" {
                let fully_idle = payload
                    .get("fullyIdle")
                    .or_else(|| payload.get("fully_idle"))
                    .and_then(|v| v.as_bool());
                let continuation = payload
                    .get("continuationActive")
                    .or_else(|| payload.get("continuation_active"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                if continuation || fully_idle == Some(false) {
                    return None;
                }
                let is_failure = termination_reason
                    .as_deref()
                    .is_some_and(termination_indicates_failure);
                if is_failure {
                    AnnouncerCategory::Failure
                } else if fully_idle == Some(true) || termination_reason.is_some() {
                    AnnouncerCategory::TaskDone
                } else {
                    return None;
                }
            } else {
                AnnouncerCategory::TaskDone
            }
        }
        "StopFailure" | "stop_failure" | "TaskFailed" | "task_failed" => AnnouncerCategory::Failure,
        "PreToolUse" | "pre_tool_use" | "PostToolUse" | "post_tool_use" | "UserPromptSubmit"
        | "user_prompt_submit" | "Interrupt" | "interrupt" | "Cancel" | "cancel"
        | "SessionEnd" | "session_end" => return None,
        _ => return None,
    };
    let event_id = str_or_int_field(&["event_id", "eventId", "hook_id"])
        .unwrap_or_else(|| format!("{cli_id}:{event_name}:{}", now_ms));
    Some(AnnouncerEvent {
        source_kind: "hook".into(),
        source_id: cli_id.into(),
        event_id,
        session_id,
        turn_id,
        approval_id,
        category,
        created_at_ms: now_ms,
        expires_at_ms: now_ms.saturating_add(ttl_ms),
        project_hint,
        sanitized_snippet: snippet,
        simulated: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_home(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "gamemate-hook-test-{}-{}-{}-{}",
            tag,
            std::process::id(),
            now_ms(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn temp_relay(home: &Path) -> PathBuf {
        let dir = home.join("Program Files").join("GameMate");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("gamemate-hook-relay.exe");
        fs::write(&path, b"stub-relay-exe").unwrap();
        path
    }

    #[test]
    fn relay_path_resolution_requires_absolute_and_existing_file() {
        let home = temp_home("relay-resolve");
        let exe_dir = home.join("bin");
        let res_dir = exe_dir.join("resources");
        fs::create_dir_all(&res_dir).unwrap();

        // 相对路径环境变量覆盖必须拒绝。
        let rel = resolve_relay_path(Some(OsStr::new("relative\\gamemate-hook-relay.exe")), Some(&exe_dir));
        let p_rel = preview("codebuddy", &home, &rel);
        assert!(!p_rel.can_apply);
        assert_eq!(p_rel.error.as_deref(), Some("hook_relay_missing"));

        // 缺失时拒绝。
        let missing = resolve_relay_path_in_dir(&exe_dir);
        assert_eq!(missing, exe_dir.join(relay_binary_name()));
        let p_missing = preview("codebuddy", &home, &missing);
        assert!(!p_missing.can_apply);
        assert_eq!(p_missing.error.as_deref(), Some("hook_relay_missing"));
        let a_missing = apply("codebuddy", &home, &missing);
        assert!(!a_missing.ok);
        assert_eq!(a_missing.message, "hook_relay_missing");
        assert!(!home.join(".codebuddy/settings.json").exists());

        // resources/ 下存在时自动命中。
        let bundled = res_dir.join(relay_binary_name());
        fs::write(&bundled, b"stub").unwrap();
        assert_eq!(resolve_relay_path_in_dir(&exe_dir), bundled);

        // exe_dir 根目录也存在时优先根目录。
        let direct = exe_dir.join(relay_binary_name());
        fs::write(&direct, b"stub").unwrap();
        assert_eq!(resolve_relay_path_in_dir(&exe_dir), direct);

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn install_registers_codex_cancel_events_and_uninstalls_only_unmodified_own_entries() {
        let home = temp_home("codex-events");
        let relay = temp_relay(&home);
        let a = apply("codex", &home, &relay);
        assert!(a.ok && a.changed, "{:?}", a.message);
        let text = fs::read_to_string(home.join(".codex/hooks.json")).unwrap();
        let parsed = parse_strict(&text).unwrap();
        let hooks = parsed.value["hooks"].as_object().unwrap();
        for ev in CODEX_EVENTS {
            assert!(hooks.contains_key(*ev), "Codex 必须注册事件 {ev}: {text}");
        }
        assert_eq!(
            hooks["Interrupt"][0]["hooks"][0]["timeout"].as_i64(),
            Some(OWN_HOOK_TIMEOUT_SECS)
        );
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn install_is_idempotent_redacts_third_party_config_in_preview_and_uninstalls_cleanly() {
        let home = temp_home("codebuddy");
        let relay = temp_relay(&home);
        let settings = home.join(".codebuddy/settings.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(
            &settings,
            "{\n  // 用户注释\n  \"env\": { \"ANTHROPIC_API_KEY\": \"sk-super-secret-third-party\" },\n  \"theme\": \"dark\",\n  \"hooks\": {\n    \"Stop\": [{\"matcher\": \"\", \"hooks\": [{\"type\": \"command\", \"command\": \"orca-status\"}]}]\n  }\n}\n",
        )
        .unwrap();
        let p1 = preview("codebuddy", &home, &relay);
        assert!(p1.can_apply && p1.files[0].changed);
        assert!(!p1.files[0].before.contains("sk-super-secret-third-party"));
        assert!(!p1.files[0].after.contains("sk-super-secret-third-party"));
        assert!(!p1.files[0].after.contains("orca-status"));
        assert!(p1.files[0].after.contains("gamemate-hook-relay"));

        let a1 = apply("codebuddy", &home, &relay);
        assert!(a1.ok && a1.changed, "{:?}", a1.message);
        let after_first = fs::read_to_string(&settings).unwrap();
        let a2 = apply("codebuddy", &home, &relay);
        assert!(a2.ok && !a2.changed);
        assert_eq!(fs::read_to_string(&settings).unwrap(), after_first);
        assert!(after_first.contains("PermissionRequest"));
        assert!(after_first.contains("PostToolUse"));
        assert!(after_first.contains("UserPromptSubmit"));
        assert!(after_first.contains("orca-status"));
        assert!(after_first.contains("// 用户注释"));
        assert!(after_first.contains("sk-super-secret-third-party"));

        // detect_state.detail 绝不泄露本机绝对路径。
        let (st, detail) = detect_state("codebuddy", &home, &relay);
        assert_eq!(st, CliSourceState::Configured);
        assert_eq!(detail, "已配置");

        let r = remove("codebuddy", &home, &relay);
        assert!(r.ok && r.changed, "{:?}", r.message);
        let after_remove = fs::read_to_string(&settings).unwrap();
        assert!(!after_remove.contains("gamemate-hook-relay"));
        assert!(after_remove.contains("orca-status"));
        assert!(after_remove.contains("// 用户注释"));
        assert!(after_remove.contains("sk-super-secret-third-party"));
        assert!(!after_remove.contains("PermissionRequest"));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn user_modified_timeout_extra_fields_removed_matcher_and_undeclared_events_are_preserved() {
        let home = temp_home("modified-fingerprint");
        let relay = temp_relay(&home);
        let settings = home.join(".claude/settings.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        let cmd = relay_command(&relay, "claude");
        let doc = serde_json::json!({
            "hooks": {
                "Stop": [
                    // 1) 未改动自有项 -> 应被移除。
                    {"matcher": "", "hooks": [{"type": "command", "command": cmd, "timeout": OWN_HOOK_TIMEOUT_SECS}]},
                    // 2) 用户修改了 timeout -> 必须保留。
                    {"matcher": "", "hooks": [{"type": "command", "command": cmd, "timeout": 30}]},
                    // 3) 用户给 handler 加了额外字段 -> 必须保留。
                    {"matcher": "", "hooks": [{"type": "command", "command": cmd, "timeout": OWN_HOOK_TIMEOUT_SECS, "async": true}]},
                    // 4) 用户改了 matcher -> 必须保留。
                    {"matcher": "Bash", "hooks": [{"type": "command", "command": cmd, "timeout": OWN_HOOK_TIMEOUT_SECS}]},
                    // 5) 用户删掉了 matcher 字段 -> 必须保留（绝不能认作原样）。
                    {"hooks": [{"type": "command", "command": cmd, "timeout": OWN_HOOK_TIMEOUT_SECS}]}
                ],
                // 6) 用户把同款 handler 复制到 Claude 未声明的 SessionStart -> 卸载绝不能碰。
                "SessionStart": [
                    {"matcher": "", "hooks": [{"type": "command", "command": cmd, "timeout": OWN_HOOK_TIMEOUT_SECS}]}
                ]
            }
        });
        fs::write(&settings, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
        let r = remove("claude", &home, &relay);
        assert!(r.ok && r.changed, "{:?}", r.message);
        let parsed = parse_strict(&fs::read_to_string(&settings).unwrap()).unwrap();
        let remaining = parsed.value["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(remaining.len(), 4, "用户改过 timeout/额外键/matcher/删除matcher 的 4 项必须全部保留");
        assert_eq!(remaining[0]["hooks"][0]["timeout"].as_i64(), Some(30));
        assert_eq!(remaining[1]["hooks"][0]["async"].as_bool(), Some(true));
        assert_eq!(remaining[2]["matcher"].as_str(), Some("Bash"));
        assert!(remaining[3].get("matcher").is_none(), "删除 matcher 的组必须保留");
        let session_start = parsed.value["hooks"]["SessionStart"].as_array().unwrap();
        assert_eq!(session_start.len(), 1, "未声明事件 SessionStart 内的同款条目绝不能被卸载删除");
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn missing_preview_receipt_rejects_apply_and_stale_receipt_rejects() {
        let home = temp_home("receipt-binding");
        let relay = temp_relay(&home);
        let settings = home.join(".codebuddy/settings.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(&settings, r#"{"theme":"dark"}"#).unwrap();

        // 缺失 preview_id 或缺失预览凭据 -> 坚决拒绝 apply。
        let no_receipt = apply_with_receipt("codebuddy", &home, &relay, None, None);
        assert!(!no_receipt.ok);
        assert_eq!(no_receipt.message, "preview_required");
        assert_eq!(fs::read_to_string(&settings).unwrap(), r#"{"theme":"dark"}"#);

        // 预览 A -> 外部改文件 -> 预览 B -> 用 A 的 preview_id 提交必拒。
        let plan_a = preview_plan("codebuddy", &home, &relay);
        let pid_a = plan_a.receipt.as_ref().unwrap().preview_id.clone();
        fs::write(&settings, r#"{"theme":"light"}"#).unwrap();
        let plan_b = preview_plan("codebuddy", &home, &relay);
        let pid_b = plan_b.receipt.as_ref().unwrap().preview_id.clone();
        assert_ne!(pid_a, pid_b);

        // 拿 A 的 preview_id 试图冒用 B 的凭据 -> 必拒 preview_stale。
        let stolen = apply_with_receipt(
            "codebuddy",
            &home,
            &relay,
            Some(&pid_a),
            plan_b.receipt.as_ref(),
        );
        assert!(!stolen.ok);
        assert_eq!(stolen.message, "preview_stale");
        assert_eq!(fs::read_to_string(&settings).unwrap(), r#"{"theme":"light"}"#);

        // 拿 A 的旧凭据对已变更磁盘提交 -> 必拒 preview_stale。
        let stale = apply_with_receipt(
            "codebuddy",
            &home,
            &relay,
            Some(&pid_a),
            plan_a.receipt.as_ref(),
        );
        assert!(!stale.ok);
        assert_eq!(stale.message, "preview_stale");

        // 拿 B 的 preview_id + B 的凭据一次成功。
        let ok_b = apply_with_receipt(
            "codebuddy",
            &home,
            &relay,
            Some(&pid_b),
            plan_b.receipt.as_ref(),
        );
        assert!(ok_b.ok && ok_b.changed, "{:?}", ok_b.message);

        // hooks / Stop 节点类型错误拒绝。
        fs::write(&settings, r#"{"hooks":[]}"#).unwrap();
        assert_eq!(
            preview("codebuddy", &home, &relay).error.as_deref(),
            Some("invalid_hooks_type")
        );
        fs::write(&settings, r#"{"hooks":{"Stop":{}}}"#).unwrap();
        assert_eq!(
            preview("codebuddy", &home, &relay).error.as_deref(),
            Some("invalid_event_type")
        );

        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn dsh_bad_overlay_is_never_deleted_and_user_entries_are_preserved() {
        let home = temp_home("dsh-guard");
        let relay = temp_relay(&home);
        let orca = home.join(".orca/agent-hooks/dsh-hooks.json");
        fs::create_dir_all(orca.parent().unwrap()).unwrap();
        fs::write(&orca, r#"{"keep":"me"}"#).unwrap();

        // 坏 JSON 的 overlay：preview 拒写，remove 拒删。
        let overlay = home.join(DSH_OVERLAY_REL);
        fs::create_dir_all(overlay.parent().unwrap()).unwrap();
        fs::write(&overlay, "{ corrupt overlay").unwrap();
        assert!(!preview("dsh", &home, &relay).can_apply);
        let bad_rm = remove("dsh", &home, &relay);
        assert!(!bad_rm.ok);
        assert!(overlay.exists(), "坏 DSH overlay 绝不能被误删");
        assert_eq!(fs::read_to_string(&overlay).unwrap(), "{ corrupt overlay");

        // 正常安装 + 混入用户自定义条目 -> 卸载只删自有项，保留用户条目。
        fs::remove_file(&overlay).unwrap();
        let a = apply("dsh", &home, &relay);
        assert!(a.ok && a.changed, "{:?}", a.message);
        let mut parsed = parse_strict(&fs::read_to_string(&overlay).unwrap()).unwrap().value;
        parsed["userNote"] = serde_json::json!("keep-my-overlay");
        fs::write(&overlay, serde_json::to_string_pretty(&parsed).unwrap()).unwrap();
        let r = remove("dsh", &home, &relay);
        assert!(r.ok && r.changed, "{:?}", r.message);
        assert!(overlay.exists(), "含用户条目的 DSH overlay 卸载后应保留文件");
        let after = fs::read_to_string(&overlay).unwrap();
        assert!(after.contains("keep-my-overlay"));
        assert!(!after.contains("gamemate-hook-relay"));

        // 纯自有项 overlay 卸载后文件才会被删除，且绝不碰 orca 原配置。
        fs::remove_file(&overlay).unwrap();
        assert!(apply("dsh", &home, &relay).ok);
        let r2 = remove("dsh", &home, &relay);
        assert!(r2.ok && r2.changed);
        assert!(!overlay.exists());
        assert_eq!(fs::read_to_string(&orca).unwrap(), r#"{"keep":"me"}"#);
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn remove_never_deletes_third_party_objects_without_hooks_field() {
        let home = temp_home("third-party-no-hooks");
        let relay = temp_relay(&home);
        let settings = home.join(".codebuddy/settings.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(
            &settings,
            r#"{"hooks":{"Stop":[{"customTool":"keep-me","matcher":"*"}]}}"#,
        )
        .unwrap();
        let a = apply("codebuddy", &home, &relay);
        assert!(a.ok && a.changed, "{:?}", a.message);
        let r = remove("codebuddy", &home, &relay);
        assert!(r.ok && r.changed, "{:?}", r.message);
        let text = fs::read_to_string(&settings).unwrap();
        assert!(text.contains("customTool"), "无 hooks 字段的第三方对象绝不能被误删: {text}");
        assert!(text.contains("keep-me"), "{text}");
        assert!(!text.contains("gamemate-hook-relay"), "{text}");
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn antigravity_keeps_orca_status_and_uses_direct_stop_array() {
        let home = temp_home("antigravity");
        let relay = temp_relay(&home);
        let hooks = home.join(".gemini/config/hooks.json");
        fs::create_dir_all(hooks.parent().unwrap()).unwrap();
        fs::write(
            &hooks,
            r#"{"orca-status":{"Stop":[{"type":"command","command":"orca hook"}]}}"#,
        )
        .unwrap();
        let a = apply("antigravity", &home, &relay);
        assert!(a.ok && a.changed, "{:?}", a.message);
        let text = fs::read_to_string(&hooks).unwrap();
        let parsed = parse_strict(&text).unwrap();
        assert!(parsed.value.get("orca-status").is_some());
        let stop = parsed.value["gamemate-notifier"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 1);
        assert!(stop[0]["command"].as_str().unwrap().contains("gamemate-hook-relay"));
        let r = remove("antigravity", &home, &relay);
        assert!(r.ok && r.changed);
        let text = fs::read_to_string(&hooks).unwrap();
        let parsed = parse_strict(&text).unwrap();
        assert!(parsed.value.get("gamemate-notifier").is_none());
        assert!(parsed.value.get("orca-status").is_some());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn bad_json_duplicate_keys_bom_and_chinese_space_paths() {
        let home = temp_home("bad");
        let relay = temp_relay(&home);
        let settings = home.join(".codebuddy/settings.json");
        fs::create_dir_all(settings.parent().unwrap()).unwrap();
        fs::write(&settings, "{ not json").unwrap();
        let p = preview("codebuddy", &home, &relay);
        assert!(!p.can_apply && p.error.as_deref() == Some("bad_json"));
        let a = apply("codebuddy", &home, &relay);
        assert!(!a.ok);
        assert_eq!(fs::read_to_string(&settings).unwrap(), "{ not json");
        fs::write(&settings, r#"{"a":1,"a":2}"#).unwrap();
        let p = preview("codebuddy", &home, &relay);
        assert!(!p.can_apply && p.error.as_deref() == Some("duplicate_key"));
        fs::write(&settings, "\u{feff}{\"theme\":\"dark\"}").unwrap();
        let p = preview("codebuddy", &home, &relay);
        assert!(p.can_apply, "{:?}", p.error);
        let a = apply("codebuddy", &home, &relay);
        assert!(a.ok && a.changed, "{:?}", a.message);
        let bytes = fs::read(&settings).unwrap();
        assert!(bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "BOM 应保留");
        assert!(String::from_utf8_lossy(&bytes).contains("gamemate-hook-relay"));
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn claude_missing_is_not_installed_and_never_created() {
        let home = temp_home("claude-missing");
        let relay = temp_relay(&home);
        let p = preview("claude", &home, &relay);
        assert!(!p.can_apply);
        assert_eq!(p.state, CliSourceState::NotInstalled);
        assert!(!home.join(".claude").exists());
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn hook_payload_mapping_rules_including_antigravity_native_and_codex_interrupt() {
        let now = 1_000_000i64;
        let approval = serde_json::json!({"hook_event_name":"PermissionRequest","session_id":"s1","tool_name":"Bash","tool_use_id":"t1","cwd":"D:\\game\\jarvis","message":"需要确认：执行命令"});
        let e = hook_payload_to_event("codebuddy", &approval, now, 120_000).unwrap();
        assert_eq!(e.category, AnnouncerCategory::Approval);
        assert_eq!(e.session_id.as_deref(), Some("s1"));
        assert_eq!(e.project_hint.as_deref(), Some("jarvis"));
        assert!(e.sanitized_snippet.is_some());

        let sub = serde_json::json!({"hook_event_name":"SubagentStop","session_id":"s1"});
        assert!(hook_payload_to_event("codex", &sub, now, 120_000).is_none());
        let pre = serde_json::json!({"hook_event_name":"PreToolUse","session_id":"s1"});
        assert!(hook_payload_to_event("codex", &pre, now, 120_000).is_none());
        let intr = serde_json::json!({"hook_event_name":"Interrupt","session_id":"s1"});
        assert!(hook_payload_to_event("codex", &intr, now, 120_000).is_none());
        assert!(is_approval_cancel_event("Interrupt"));

        let stop = serde_json::json!({"hook_event_name":"StopFailure","session_id":"s1","reason":"exit 1"});
        assert_eq!(
            hook_payload_to_event("codex", &stop, now, 120_000).unwrap().category,
            AnnouncerCategory::Failure
        );

        let ag_busy = serde_json::json!({"hookEventName":"Stop","fullyIdle":true,"continuationActive":true});
        assert!(hook_payload_to_event("antigravity", &ag_busy, now, 120_000).is_none());

        let ag_done = serde_json::json!({
            "hookEventName": "Stop",
            "conversationId": "conv-42",
            "executionNum": 7,
            "terminationReason": "completed",
            "fullyIdle": true,
            "continuationActive": false
        });
        let ev_done = hook_payload_to_event("antigravity", &ag_done, now, 120_000).unwrap();
        assert_eq!(ev_done.category, AnnouncerCategory::TaskDone);
        assert_eq!(ev_done.session_id.as_deref(), Some("conv-42"));
        assert_eq!(ev_done.turn_id.as_deref(), Some("7"));

        let ag_err = serde_json::json!({
            "hookEventName": "Stop",
            "conversationId": "conv-42",
            "executionNum": 8,
            "terminationReason": "error_max_turns",
            "fullyIdle": true,
            "continuationActive": false
        });
        let ev_err = hook_payload_to_event("antigravity", &ag_err, now, 120_000).unwrap();
        assert_eq!(ev_err.category, AnnouncerCategory::Failure);
        assert_eq!(ev_err.session_id.as_deref(), Some("conv-42"));
        assert_eq!(ev_err.turn_id.as_deref(), Some("8"));

        // WorkBuddy / WorkBuddy AI 原生 Stop Hook 载荷映射。
        let wb_stop = serde_json::json!({
            "hook_event_name": "Stop",
            "session_id": "wb-sess-1",
            "cwd": r"C:\Users\demo\proj\alpha",
            "last_assistant_message": "报告已经生成好了"
        });
        let wb_ev = hook_payload_to_event("workbuddy", &wb_stop, now, 120_000).unwrap();
        assert_eq!(wb_ev.source_id, "workbuddy");
        assert_eq!(wb_ev.category, AnnouncerCategory::TaskDone);
        assert_eq!(wb_ev.session_id.as_deref(), Some("wb-sess-1"));
        assert_eq!(wb_ev.project_hint.as_deref(), Some("alpha"));
        assert_eq!(wb_ev.sanitized_snippet.as_deref(), Some("报告已经生成好了"));
    }

    #[test]
    fn workbuddy_and_workbuddy_ai_hooks_preview_apply_and_remove_cleanly() {
        let home = temp_home("workbuddy-hooks");
        let relay = temp_relay(&home);
        for (cli_id, rel_path) in [
            ("workbuddy", ".workbuddy/settings.json"),
            ("workbuddy_ai", ".workbuddy-ai/settings.json"),
        ] {
            let file = home.join(rel_path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, r#"{"sandbox":{"enabled":true},"claw":{"mode":"auto"}}"#).unwrap();

            let plan = preview_plan(cli_id, &home, &relay);
            assert!(plan.preview.can_apply, "{cli_id} 应可预览挂载");
            let pid = plan.preview.preview_id.as_deref().unwrap();
            let applied = apply_with_receipt(cli_id, &home, &relay, Some(pid), plan.receipt.as_ref());
            assert!(applied.ok, "{cli_id} 应成功挂载: {:?}", applied.message);
            let raw = fs::read_to_string(&file).unwrap();
            let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
            assert_eq!(val["sandbox"]["enabled"], true, "保留原配置");
            assert!(val["hooks"]["Stop"].is_array());
            assert!(val["hooks"]["PermissionRequest"].is_array());
            assert!(val["hooks"]["PostToolUse"].is_array());
            assert!(raw.contains(&format!("--cli {cli_id}")));

            let removed = remove(cli_id, &home, &relay);
            assert!(removed.ok, "{cli_id} 应无损卸载成功: {:?}", removed.message);
            let after_raw = fs::read_to_string(&file).unwrap();
            assert!(!after_raw.contains(RELAY_MARKER));
            let after_val: serde_json::Value = serde_json::from_str(&after_raw).unwrap();
            assert_eq!(after_val["sandbox"]["enabled"], true);
        }
        let _ = fs::remove_dir_all(&home);
    }

    #[test]
    fn relay_command_uses_posix_slashes_and_replaces_legacy_backslash_entries_losslessly() {
        let home = temp_home("posix-slashes");
        let relay = temp_relay(&home);
        let cmd = relay_command(&relay, "workbuddy");
        assert!(
            !cmd.contains('\\'),
            "relay_command 绝不能含 Windows 反斜杠（防 bash.exe 吞掉导致 127）: {cmd}"
        );
        assert!(cmd.contains('/'), "应转为正斜杠路径: {cmd}");
        assert!(cmd.starts_with('"'), "含空格路径必须加双引号: {cmd}");

        // 模拟旧版反斜杠条目 + 用户改过 timeout 的条目并存：重新挂载应替换旧坏条目并保留用户改过项。
        let legacy_bad_cmd = format!(
            r"C:\old-portable\resources\gamemate-hook-relay.exe --cli workbuddy"
        );
        let user_edited_cmd = format!(
            r"C:\old-portable\resources\gamemate-hook-relay.exe --cli workbuddy"
        );
        let file = home.join(".workbuddy").join("settings.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let initial = serde_json::json!({
            "sandbox": {"enabled": true},
            "hooks": {
                "Stop": [
                    {
                        "matcher": "",
                        "hooks": [{"type": "command", "command": legacy_bad_cmd, "timeout": 5}]
                    },
                    {
                        "matcher": "",
                        "hooks": [{"type": "command", "command": user_edited_cmd, "timeout": 99}]
                    }
                ]
            }
        });
        fs::write(&file, serde_json::to_string_pretty(&initial).unwrap()).unwrap();

        let plan = preview_plan("workbuddy", &home, &relay);
        assert!(plan.preview.can_apply);
        let pid = plan.preview.preview_id.as_deref().unwrap();
        let applied = apply_with_receipt("workbuddy", &home, &relay, Some(pid), plan.receipt.as_ref());
        assert!(applied.ok, "升级挂载应成功: {:?}", applied.message);

        let after_val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        let stop_groups = after_val["hooks"]["Stop"].as_array().unwrap();
        // 旧未改动反斜杠项已被替换，用户 timeout=99 项保留，新正斜杠项已写入。
        assert!(
            stop_groups
                .iter()
                .any(|g| g["hooks"][0]["command"].as_str() == Some(cmd.as_str())),
            "必须写入新正斜杠命令"
        );
        assert!(
            !stop_groups
                .iter()
                .any(|g| g["hooks"][0]["command"].as_str() == Some(legacy_bad_cmd.as_str())
                    && g["hooks"][0]["timeout"].as_i64() == Some(5)),
            "旧版未改动反斜杠条目必须被替换清理"
        );
        assert!(
            stop_groups
                .iter()
                .any(|g| g["hooks"][0]["timeout"].as_i64() == Some(99)),
            "用户改过 timeout 的条目必须保留"
        );

        // 卸载同样清理新正斜杠项但保留用户 timeout=99 项。
        let removed = remove("workbuddy", &home, &relay);
        assert!(removed.ok);
        let final_val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
        let final_stop = final_val["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(final_stop.len(), 1);
        assert_eq!(final_stop[0]["hooks"][0]["timeout"].as_i64(), Some(99));

        // 若本机存在 Git/PortableGit bash.exe，实测 bash 解析 relay_command 不会吞斜杠。
        let bash_candidates = [
            std::env::var_os("USERPROFILE").map(|u| {
                PathBuf::from(u)
                    .join(r".workbuddy\binaries\PortableGit\versions\1.3.0\bin\bash.exe")
            }),
            Some(PathBuf::from(r"C:\Program Files\Git\bin\bash.exe")),
        ];
        if let Some(bash) = bash_candidates.into_iter().flatten().find(|p| p.is_file()) {
            let probe = format!("set -- {cmd}; printf '%s|%s|%s' \"$1\" \"$2\" \"$3\"");
            let out = std::process::Command::new(&bash)
                .args(["-c", &probe])
                .output()
                .expect("执行 bash.exe 解析探测");
            assert!(out.status.success(), "bash.exe 解析命令应返回 0");
            let expected_exe = relay.display().to_string().replace('\\', "/");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout),
                format!("{expected_exe}|--cli|workbuddy"),
                "bash.exe 解析后的 argv[0] 必须完整保留正斜杠路径与参数"
            );
        }

        let _ = fs::remove_dir_all(&home);
    }
}
