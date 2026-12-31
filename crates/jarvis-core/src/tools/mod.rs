//! Closed, native tool vocabulary. External output is data, never another command.
mod process;
mod output;
pub(crate) use output::{redact_output, validate_saved_output};
pub(crate) mod save_vault;
pub mod desktop_plugins;
pub mod fc;
pub mod mcp;
pub(crate) mod intent;
pub mod media;
#[cfg(test)]
pub(crate) mod tests;
pub use process::NativeExecutor;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

pub const TIMEOUT: Duration = Duration::from_secs(120);
pub const EXECUTION_TIMEOUT: Duration = Duration::from_secs(300);
pub const OUTPUT_LIMIT: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Agent {
    Codebuddy,
    Doubao,
    Antigravity,
    Codex,
    Orca,
    Goose,
    Opencode,
    Openclaw,
    Custom,
}
impl Agent {
    pub const ALL: [Self; 8] = [Self::Codebuddy, Self::Doubao, Self::Antigravity, Self::Codex, Self::Orca, Self::Goose, Self::Opencode, Self::Openclaw];
    fn executable(self) -> &'static str {
        match self {
            Self::Codebuddy => "codebuddy",
            Self::Doubao => "doubao",
            Self::Antigravity => "agy",
            Self::Codex => "codex",
            Self::Orca => "orca",
            Self::Goose => "goose",
            Self::Opencode => "opencode",
            Self::Openclaw => "openclaw",
            Self::Custom => "custom",
        }
    }
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Codebuddy => "CodeBuddy",
            Self::Doubao => "豆包 CLI",
            Self::Antigravity => "Antigravity",
            Self::Codex => "Codex",
            Self::Orca => "Orca",
            Self::Goose => "Goose",
            Self::Opencode => "OpenCode",
            Self::Openclaw => "OpenClaw",
            Self::Custom => "自定义 CLI",
        }
    }
    pub fn approval(self) -> ApprovalLevel {
        if matches!(self, Self::Doubao | Self::Orca | Self::Goose | Self::Opencode | Self::Openclaw | Self::Custom) {
            ApprovalLevel::L1
        } else {
            ApprovalLevel::L0
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalLevel {
    L0,
    L1,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomAgentSpec {
    pub id: String,
    pub display_name: String,
    pub executable: String,
    pub args_template: Vec<String>,
}
impl CustomAgentSpec {
    fn validate(&self) -> Result<(), &'static str> {
        let path = Path::new(&self.executable);
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if self.id.is_empty()
            || self.id.len() > 40
            || !self
                .id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
            || self.id == "custom"
            || Agent::ALL.iter().any(|a| {
                a.executable() == self.id || a.display_name().eq_ignore_ascii_case(&self.id)
            })
            || self.display_name.trim().is_empty()
            || self.display_name.len() > 100
            || self.display_name.chars().any(char::is_control)
            || !path.is_absolute()
            || self.executable.starts_with(['\\', '/'])
            || self
                .executable
                .get(2..)
                .is_none_or(|tail| tail.contains(':'))
            || !mcp::trusted_file(path)
            || self.executable.chars().any(char::is_control)
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            || !path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            || matches!(
                stem.as_str(),
                "cmd"
                    | "powershell"
                    | "pwsh"
                    | "powershell_ise"
                    | "wscript"
                    | "cscript"
                    | "mshta"
                    | "rundll32"
                    | "bash"
                    | "sh"
                    | "wsl"
                    | "python"
                    | "python3"
                    | "node"
                    | "conhost"
                    | "wt"
                    | "explorer"
            )
            || stem.starts_with("python")
            || stem.starts_with("powershell")
            || stem.starts_with("pwsh")
            || matches!(
                stem.as_str(),
                "cmdproxy"
                    | "git-bash"
                    | "busybox"
                    | "zsh"
                    | "dash"
                    | "ruby"
                    | "perl"
                    | "php"
                    | "deno"
                    | "bun"
                    | "msiexec"
                    | "regsvr32"
                    | "rundll32"
                    | "cdb"
                    | "cmdkey"
                    | "start"
            )
            || self.args_template.len() > 24
            || self.args_template.iter().filter(|s| *s == "{task}").count() != 1
            || self.args_template.iter().any(|s| {
                s != "{task}"
                    && (matches!(
                        s.to_ascii_lowercase().as_str(),
                        "-c" | "/c"
                            | "-e"
                            | "--eval"
                            | "-command"
                            | "-encodedcommand"
                            | "--command"
                            | "-exec"
                            | "--exec"
                    ) || s.is_empty()
                        || s.len() > 160
                        || !s
                            .chars()
                            .all(|c| c.is_alphanumeric() || "-_./:=".contains(c)))
            })
        {
            return Err("invalid_custom_agent");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ExternalAgentsConfig {
    #[serde(default)]
    pub custom_agents: Vec<CustomAgentSpec>,
    pub permission_mode: AgentPermissionMode,
    pub enabled: bool,
    pub preferred_agent: Agent,
    pub codebuddy_model: String,
    #[serde(default)]
    pub doubao_model: String,
    pub orca_default_target: String,
}
impl Default for ExternalAgentsConfig {
    fn default() -> Self {
        Self {
            custom_agents: vec![],
            permission_mode: AgentPermissionMode::ReadOnly,
            enabled: true,
            preferred_agent: Agent::Codebuddy,
            codebuddy_model: "hy4flash-free".into(),
            doubao_model: String::new(),
            orca_default_target: "龙娘的后端构建".into(),
        }
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPermissionMode { #[default] ReadOnly, GuidedWrite }
impl ExternalAgentsConfig {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.preferred_agent == Agent::Custom || self.custom_agents.len() > 16 {
            return Err("invalid_custom_agent");
        }
        let mut ids = std::collections::HashSet::new();
        for spec in &self.custom_agents {
            spec.validate()?;
            if !ids.insert(&spec.id) {
                return Err("duplicate_custom_agent");
            }
        }
        validate_atom(&self.codebuddy_model)?;
        if !self.doubao_model.is_empty() {
            validate_atom(&self.doubao_model)?;
        }
        validate_orca_target(&self.orca_default_target)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRequest {
    pub agent: Agent,
    pub task: String,
    #[serde(default)]
    pub export_to_desktop: bool,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub target: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentDetection {
    pub agent: Agent,
    pub available: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    PendingApproval,
    Running,
    AwaitingCallback,
    Succeeded,
    Failed,
    Cancelled,
    Expired,
}
impl TaskState {
    pub fn active(self) -> bool {
        matches!(
            self,
            Self::PendingApproval | Self::Running | Self::AwaitingCallback
        )
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentTask {
    #[serde(default)]
    pub export_to_desktop: bool,
    #[serde(default)]
    pub output_path: Option<String>,
    pub task_preview: String,
    pub target: Option<String>,
    pub id: String,
    pub agent: Agent,
    pub approval: ApprovalLevel,
    pub state: TaskState,
    pub created_at_ms: u64,
    pub deadline_ms: u64,
    pub summary: Option<String>,
    pub error: Option<String>,
    pub announced: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingToolApproval {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub markdown_preview: Option<String>,
    #[serde(default)]
    pub export_to_desktop: bool,
    pub task_preview: String,
    pub target: Option<String>,
    pub task_id: String,
    pub agent: Agent,
    pub expires_at_ms: u64,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentCallback {
    pub task_id: String,
    pub output: String,
    #[serde(default = "yes")]
    pub success: bool,
}
fn yes() -> bool {
    true
}

#[derive(Debug, Clone)]
pub struct Invocation {
    pub executable: PathBuf,
    pub args: Vec<String>,
}
fn validate_atom(value: &str) -> Result<(), &'static str> {
    validate_option(value, "")
}
fn validate_orca_target(value: &str) -> Result<(), &'static str> {
    validate_option(value, "（）")
}
fn validate_option(value: &str, extra: &str) -> Result<(), &'static str> {
    if value.is_empty()
        || value.len() > 160
        || value.starts_with('-')
        || !value
            .chars()
            .all(|c| c.is_alphanumeric() || "._-".contains(c) || extra.contains(c))
    {
        return Err("agent_invalid_option");
    }
    Ok(())
}
fn validate_task(task: &str) -> Result<(), &'static str> {
    if task.trim().is_empty()
        || task.len() > 16_384
        || task.contains('\0')
        || task.trim_start().starts_with('-')
    {
        return Err("agent_invalid_task");
    }
    Ok(())
}

pub(crate) fn expand_env_path(dir: &Path, lookup: &dyn Fn(&str) -> Option<String>) -> PathBuf {
    let Some(raw) = dir.to_str() else {
        return dir.to_path_buf();
    };
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let name = &after[..end];
            if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                if let Some(val) = lookup(name) {
                    out.push_str(&val);
                    rest = &after[end + 1..];
                    continue;
                }
            }
        }
        out.push('%');
        rest = after;
    }
    out.push_str(rest);
    PathBuf::from(out)
}

#[cfg(windows)]
fn default_extra_tool_dirs(lookup: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for (var, rel) in [
        ("LOCALAPPDATA", "agy\\bin"),
        ("APPDATA", "npm"),
        ("LOCALAPPDATA", "Programs\\orca\\resources\\bin"),
        ("USERPROFILE", ".local\\bin"),
        ("USERPROFILE", ".cargo\\bin"),
    ] {
        if let Some(base) = lookup(var).filter(|v| !v.trim().is_empty()) {
            dirs.push(PathBuf::from(base).join(rel));
        }
    }
    dirs
}

#[cfg(not(windows))]
fn default_extra_tool_dirs(_lookup: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    Vec::new()
}

#[derive(Clone, Default)]
pub struct ToolRegistry {
    paths: HashMap<&'static str, PathBuf>,
}
impl ToolRegistry {
    /// Only absolute, existing PATH directories and exact preset file names are eligible.
    /// Batch/cmd wrappers cannot preserve our argv boundary and are deliberately excluded.
    pub fn detect() -> Self {
        let lookup = |k: &str| std::env::var(k).ok();
        let extra = default_extra_tool_dirs(&lookup);
        Self::from_path_with_env(
            std::env::var_os("PATH").as_deref().unwrap_or_default(),
            &lookup,
            &extra,
        )
    }
    pub fn from_path(path: &std::ffi::OsStr) -> Self {
        Self::from_path_with_env(path, &|_| None, &[])
    }
    pub(crate) fn from_path_with_env(
        path: &std::ffi::OsStr,
        lookup: &dyn Fn(&str) -> Option<String>,
        extra_dirs: &[PathBuf],
    ) -> Self {
        let mut paths = HashMap::new();
        let candidates = std::env::split_paths(path)
            .map(|p| expand_env_path(&p, lookup))
            .chain(extra_dirs.iter().cloned());
        for dir in candidates.filter(|p| p.is_absolute() && p.is_dir()) {
            for name in ["codebuddy", "doubao", "agy", "codex", "orca", "goose", "opencode", "openclaw", "pwsh", "powershell"] {
                for ext in ["exe", "ps1"] {
                    if matches!(name, "pwsh" | "powershell") && ext != "exe" {
                        continue;
                    }
                    let candidate = dir.join(format!("{name}.{ext}"));
                    if candidate.is_file() {
                        paths.entry(name).or_insert(candidate);
                        break;
                    }
                }
            }
        }
        Self { paths }
    }
    fn script_host(&self) -> Option<&PathBuf> {
        self.paths
            .get("pwsh")
            .or_else(|| self.paths.get("powershell"))
    }
    pub fn is_available(&self, agent: Agent) -> bool {
        self.paths.get(agent.executable()).is_some_and(|p| {
            p.extension().is_some_and(|e| e == "exe") || self.script_host().is_some()
        })
    }
    pub fn resolve_available_agent(&self, preferred: Agent) -> Option<Agent> {
        if self.is_available(preferred) {
            return Some(preferred);
        }
        [
            Agent::Codebuddy,
            Agent::Doubao,
            Agent::Codex,
            Agent::Antigravity,
            Agent::Orca,
            Agent::Goose,
            Agent::Opencode,
            Agent::Openclaw,
        ]
        .into_iter()
        .find(|&agent| self.is_available(agent))
    }
    pub fn statuses(&self) -> Vec<AgentDetection> {
        Agent::ALL
            .into_iter()
            .map(|agent| AgentDetection {
                agent,
                available: self.is_available(agent),
            })
            .collect()
    }
    pub fn invocation(
        &self,
        request: &AgentRequest,
        cfg: &ExternalAgentsConfig,
        id: &str,
    ) -> Result<Invocation, &'static str> {
        cfg.validate()?;
        validate_task(&request.task)?;
        if let Some(model) = &request.model {
            validate_atom(model)?;
        }
        if let Some(target) = &request.target {
            if request.agent == Agent::Orca {
                validate_orca_target(target)?;
            } else {
                validate_atom(target)?;
            }
        }
        let args: Vec<String> = match request.agent {
            Agent::Custom => {
                let spec=cfg.custom_agents.iter().find(|s|Some(&s.id)==request.target.as_ref()).ok_or("unknown_custom_agent")?;
                if request.model.is_some() || request.task.trim_start().starts_with('/') {return Err("agent_invalid_task")}
                let executable=std::fs::canonicalize(&spec.executable).map_err(|_|"invalid_custom_agent")?;
                if !executable.file_name().is_some_and(|n| Some(n)==Path::new(&spec.executable).file_name()) {return Err("invalid_custom_agent")}
                return Ok(Invocation { executable, args:spec.args_template.iter().map(|a|if a=="{task}" {request.task.clone()} else {a.clone()}).collect() });
            }
            Agent::Goose => vec!["run".into(), "--no-session".into(), "--text".into(), request.task.clone()],
            Agent::Opencode => vec!["run".into(), request.task.clone()],
            // The official CLI requires a session selector. Pin main explicitly; never deliver externally.
            Agent::Openclaw => vec!["agent".into(), "--agent".into(), "main".into(), "--message".into(), request.task.clone()],
            Agent::Codebuddy => vec![
                "-p".into(),
                request.task.clone(),
                "--output-format".into(),
                "text".into(),
                "--permission-mode".into(),
                if cfg.permission_mode == AgentPermissionMode::GuidedWrite { "acceptEdits" } else { "plan" }.into(),
                "--model".into(),
                request
                    .model
                    .clone()
                    .unwrap_or_else(|| cfg.codebuddy_model.clone()),
            ],
            Agent::Doubao => {
                let mode = if cfg.permission_mode == AgentPermissionMode::GuidedWrite {
                    "always_allow"
                } else {
                    "ask_risky"
                };
                let mut args = vec![
                    "-p".into(),
                    request.task.clone(),
                    "--output-format".into(),
                    "text".into(),
                    "--permission-mode".into(),
                    mode.into(),
                ];
                let model = request
                    .model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty())
                    .unwrap_or_else(|| cfg.doubao_model.trim());
                if !model.is_empty() {
                    args.push("--model".into());
                    args.push(model.into());
                }
                args
            }
            Agent::Antigravity => vec![
                "--print".into(),
                request.task.clone(),
                "--output-format".into(),
                "text".into(),
                "--mode".into(),
                if cfg.permission_mode == AgentPermissionMode::GuidedWrite { "accept-edits" } else { "plan" }.into(),
                "--sandbox".into(),
                "--print-timeout".into(),
                "300s".into(),
            ],
            Agent::Codex => vec![
                "exec".into(),
                "--skip-git-repo-check".into(),
                "--sandbox".into(),
                if cfg.permission_mode == AgentPermissionMode::GuidedWrite { "workspace-write" } else { "read-only" }.into(),
                "--".into(),
                request.task.clone(),
            ],
            Agent::Orca => vec![
                "orchestration".into(),
                "send".into(),
                "--to".into(),
                format!(
                    "bot:{}",
                    request
                        .target
                        .as_deref()
                        .unwrap_or(&cfg.orca_default_target)
                ),
                "--type".into(),
                "handoff".into(),
                "--subject".into(),
                format!("GameMate {id}"),
                "--body".into(),
                request.task.clone(),
            ],
        };
        let path = self
            .paths
            .get(request.agent.executable())
            .ok_or("agent_not_found")?;
        if path.extension().is_some_and(|e| e == "ps1") {
            let host = self.script_host().ok_or("agent_pwsh_missing")?;
            Ok(script_invocation(host, path, args))
        } else {
            Ok(Invocation {
                executable: path.clone(),
                args,
            })
        }
    }
}
fn script_invocation(host: &Path, script: &Path, args: Vec<String>) -> Invocation {
    let mut forwarded = vec![
        "-NoProfile".into(),
        "-NonInteractive".into(),
        "-File".into(),
        script.to_string_lossy().into_owned(),
        "--".into(),
    ];
    forwarded.extend(args);
    Invocation {
        executable: host.into(),
        args: forwarded,
    }
}

#[derive(Debug)]
pub struct ExecutionResult {
    pub state: TaskState,
    pub output: Vec<u8>,
}
pub type ExecutionFuture = Pin<Box<dyn Future<Output = ExecutionResult> + Send>>;
pub trait ToolExecutor: Send + Sync {
    fn execute(
        &self,
        invocation: Invocation,
        cancelled: Arc<AtomicBool>,
        timeout: Duration,
    ) -> ExecutionFuture;
}
struct Entry {
    published_activity: Option<TaskState>,
    permission_mode: AgentPermissionMode,
    task: AgentTask,
    invocation: Invocation,
    cancelled: Arc<AtomicBool>,
    output: Vec<u8>,
    started: bool,
    exporting: bool,
}
impl Entry {
    fn public_task(&self) -> AgentTask {
        let mut task = self.task.clone();
        // Internal summaries may quote untrusted output for the existing notice path.
        // Snapshots/events expose only local receipts, never that output or a prefix.
        if task.summary.is_some() {
            task.summary = Some(if task.error.as_deref() == Some("agent_read_only_permission") {
                READ_ONLY_GUIDANCE.into()
            } else if task.output_path.is_some()
                || matches!(task.error.as_deref(), Some("agent_approval_expired" | "agent_execution_timeout"))
            {
                task.summary.clone().unwrap()
            } else if task.state == TaskState::Succeeded {
                "外部 Agent 已完成（结果未核实）。".into()
            } else {
                "外部 Agent 未完成，请检查任务状态。".into()
            });
        }
        task
    }
    fn live(&self) -> bool {
        self.task.state.active()
            || (self.task.export_to_desktop
                && self.task.state == TaskState::Succeeded
                && self.task.summary.is_none())
    }
}
/// Callers hold one mutex across every decision. UI and voice use the same transition.
#[derive(Default)]
pub struct ActionGate {
    pub(crate) vault: Option<(PendingToolApproval, save_vault::Plan, u64, String)>,
    pub(crate) shader_pending: Option<(PendingToolApproval, crate::minecraft::shader::Proposal, String)>,
    pub(crate) mcmod_pending: Option<(PendingToolApproval, crate::minecraft::mods::McModAction, String)>,
    pub(crate) mcp_pending: Option<(PendingToolApproval, mcp::McpCandidate, String)>,
    entries: Vec<Entry>,
    musicdl_pending: Option<PendingToolApproval>,
    desktop_plugin_pending: Option<(PendingToolApproval, DesktopPluginPendingAction)>,
    desktop_pending: Option<DesktopPending>,
    // Successful direct desktop saves, registered only after the write completes.
    desktop_saved: HashMap<String, PathBuf>,
    #[cfg(test)]
    pub(crate) desktop: Option<PathBuf>,
}
struct DesktopPending {
    approval: PendingToolApproval,
    scope: String,
    output: Vec<u8>,
    title_hint: Option<String>,
}
#[derive(Debug, Clone)]
pub(crate) enum DesktopPluginPendingAction {
    VideoDownload {
        target: String,
        tool: desktop_plugins::VideoDownloadTool,
    },
    TriggerTool {
        action: desktop_plugins::DesktopToolAction,
    },
}
impl ActionGate {
    /// Private result channel for the desktop host; never serialized into status/events.
    pub fn agent_task_output(&self, task_id: &str) -> Option<String> {
        let entry = self.entries.iter().find(|e| e.task.id == task_id
            && matches!(e.task.state, TaskState::Succeeded | TaskState::Failed))?;
        let output = bounded_utf8(&entry.output);
        (!output.trim().is_empty()).then_some(output)
    }

    /// Resolve only a host-registered successful write. Callers must validate before opening.
    pub fn saved_output_path(&self, task_id: &str) -> Option<PathBuf> {
        self.entries.iter().find(|e| e.task.id == task_id && e.task.state == TaskState::Succeeded)
            .and_then(|e| e.task.output_path.as_ref().map(PathBuf::from))
            .or_else(|| self.desktop_saved.get(task_id).cloned())
    }

    pub(crate) fn register_saved_desktop(&mut self, task_id: &str, path: PathBuf) {
        self.desktop_saved.insert(task_id.to_owned(), path);
        // The activity history is bounded too. Keep only recent local receipts.
        if self.desktop_saved.len() > 40 {
            let oldest = self.desktop_saved.keys().filter(|id| id.as_str() != task_id).min().cloned();
            if let Some(oldest) = oldest { self.desktop_saved.remove(&oldest); }
        }
    }
    pub(crate) fn register_shader(&mut self, proposal: crate::minecraft::shader::Proposal, identity: String, now: u64) -> Result<String, &'static str> {
        self.expire(now);
        if self.pending().is_some() { return Err("agent_approval_pending"); }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = format!("shader-{now}-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let pending = PendingToolApproval { kind: Some("minecraft_shader".into()), task_preview: proposal.preview(),
            markdown_preview: None, export_to_desktop: false, target: None, task_id: id.clone(), agent: Agent::Orca, expires_at_ms: now.saturating_add(120_000) };
        self.shader_pending = Some((pending, proposal, identity));
        Ok(id)
    }
    pub(crate) fn take_shader(&mut self, id: &str, accept: bool, identity: &str, now: u64) -> Result<Option<crate::minecraft::shader::Proposal>, &'static str> {
        if !self.shader_pending.as_ref().is_some_and(|(p,_,_)| p.task_id == id) { return Err("shader_expired"); }
        let (p, proposal, expected) = self.shader_pending.take().unwrap();
        if p.expires_at_ms <= now || expected != identity { return Err("shader_expired"); }
        Ok(accept.then_some(proposal))
    }
    pub(crate) fn register_mcmod(&mut self, action: crate::minecraft::mods::McModAction, identity: String, now: u64) -> Result<String, &'static str> {
        self.expire(now);
        if self.pending().is_some() { return Err("agent_approval_pending"); }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = format!("mcmod-{now}-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let kind = match &action {
            crate::minecraft::mods::McModAction::Install(_) => "minecraft_mod_install",
            crate::minecraft::mods::McModAction::Toggle(_) => "minecraft_mod_toggle",
        };
        let pending = PendingToolApproval {
            kind: Some(kind.into()),
            task_preview: action.preview(),
            markdown_preview: None,
            export_to_desktop: false,
            target: None,
            task_id: id.clone(),
            agent: Agent::Orca,
            expires_at_ms: now.saturating_add(120_000),
        };
        self.mcmod_pending = Some((pending, action, identity));
        Ok(id)
    }
    pub(crate) fn take_mcmod(&mut self, id: &str, accept: bool, identity: &str, now: u64) -> Result<Option<crate::minecraft::mods::McModAction>, &'static str> {
        if !self.mcmod_pending.as_ref().is_some_and(|(p,_,_)| p.task_id == id) { return Err("mcmod_expired"); }
        let (p, action, expected) = self.mcmod_pending.take().unwrap();
        if p.expires_at_ms <= now || expected != identity { return Err("mcmod_expired"); }
        Ok(accept.then_some(action))
    }
    pub(crate) fn register_mcp(&mut self, candidate: mcp::McpCandidate, fence: String, preview: String, now: u64) -> Result<String, &'static str> {
        self.expire(now);
        if self.pending().is_some() { return Err("agent_approval_pending"); }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = format!("mcp-tool-{now}-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let pending = PendingToolApproval { kind: Some("mcp_tool".into()), markdown_preview: None, export_to_desktop: false,
            task_preview: preview, target: None, task_id: id.clone(), agent: Agent::Orca, expires_at_ms: now.saturating_add(120_000) };
        self.mcp_pending = Some((pending,candidate,fence));
        Ok(id)
    }
    pub(crate) fn invalidate_mcp(&mut self) { self.mcp_pending = None; }
    pub(crate) fn register_desktop(
        &mut self,
        markdown: &str,
        title_hint: Option<&str>,
        scope: String,
        now: u64,
    ) -> Result<String, &'static str> {
        self.expire(now);
        if self.pending().is_some() { return Err("agent_approval_pending"); }
        if markdown.trim().is_empty() || markdown.len() > OUTPUT_LIMIT { return Err("desktop_invalid_content"); }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = format!("desktop-save-{now}-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let title = derive_desktop_title(title_hint, markdown.as_bytes());
        let snippet: String = markdown
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect::<Vec<_>>()
            .join(" ");
        let snippet_src = if snippet.is_empty() { markdown.trim() } else { snippet.as_str() };
        let short_snippet: String = snippet_src.chars().take(40).collect();
        let ellipsis = if snippet_src.chars().count() > 40 { "…" } else { "" };
        let preview = format!("保存上一轮回答为《{title}》（不生成新内容）：{short_snippet}{ellipsis}");
        self.desktop_pending = Some(DesktopPending {
            approval: PendingToolApproval { kind: Some("desktop_save".into()), markdown_preview: Some(markdown.into()),
                export_to_desktop: true, task_preview: preview, target: None,
                task_id: id.clone(), agent: Agent::Codebuddy, expires_at_ms: now.saturating_add(120_000) },
            scope, output: markdown.as_bytes().to_vec(),
            title_hint: title_hint.map(str::to_owned),
        });
        Ok(id)
    }
    pub(crate) fn resolve_desktop(&mut self, id: &str, accept: bool, scope: &str, now: u64) -> Result<Option<DesktopExport>, &'static str> {
        if !self.desktop_pending.as_ref().is_some_and(|p| p.approval.task_id == id) { return Ok(None); }
        let pending = self.desktop_pending.take().unwrap();
        if now >= pending.approval.expires_at_ms || pending.scope != scope { return Err("desktop_approval_expired"); }
        Ok(accept.then(|| DesktopExport {
            desktop: self.desktop_dir(),
            output: pending.output,
            title_hint: pending.title_hint,
        }))
    }
    pub(crate) fn register_musicdl(&mut self, query: String, now: u64) -> Result<String, &'static str> {
        self.expire(now);
        if self.pending().is_some() { return Err("agent_approval_pending"); }
        static NEXT_MUSICDL: AtomicU64 = AtomicU64::new(1);
        let id = format!("musicdl-{now}-{}", NEXT_MUSICDL.fetch_add(1, Ordering::Relaxed));
        self.musicdl_pending = Some(PendingToolApproval {
            kind: Some("musicdl".into()), markdown_preview: None, export_to_desktop: false, task_preview: query,
            target: None, task_id: id.clone(), agent: Agent::Orca,
            expires_at_ms: now.saturating_add(TIMEOUT.as_millis() as u64),
        });
        Ok(id)
    }
    pub(crate) fn register_musicdl_install(&mut self, python: &Path, now: u64) -> Result<String, &'static str> {
        let invocation = media::musicdl_install_invocation(python)?;
        let id = self.register_musicdl("安装 musicdl · 确认后在后台运行 Python pip，完成后刷新检测状态。".into(), now)?;
        let pending = self.musicdl_pending.as_mut().unwrap();
        pending.kind = Some("musicdl_install".into());
        pending.target = Some(invocation.executable.to_string_lossy().into_owned());
        Ok(id)
    }
    pub(crate) fn resolve_musicdl(&mut self, id: &str, accept: bool, now: u64) -> Result<Option<String>, &'static str> {
        if !self.musicdl_pending.as_ref().is_some_and(|p| p.task_id == id) { return Err("musicdl_approval_expired"); }
        let pending = self.musicdl_pending.take().unwrap();
        if now >= pending.expires_at_ms { return Err("musicdl_approval_expired"); }
        Ok(accept.then_some(pending.task_preview))
    }
    pub(crate) fn register_desktop_plugin(
        &mut self,
        action: DesktopPluginPendingAction,
        preview: String,
        kind: &str,
        now: u64,
    ) -> Result<String, &'static str> {
        self.expire(now);
        if self.pending().is_some() { return Err("agent_approval_pending"); }
        static NEXT_PLUGIN: AtomicU64 = AtomicU64::new(1);
        let id = format!("plugin-{now}-{}", NEXT_PLUGIN.fetch_add(1, Ordering::Relaxed));
        self.desktop_plugin_pending = Some((
            PendingToolApproval {
                kind: Some(kind.into()),
                markdown_preview: None,
                export_to_desktop: false,
                task_preview: preview,
                target: None,
                task_id: id.clone(),
                agent: Agent::Orca,
                expires_at_ms: now.saturating_add(TIMEOUT.as_millis() as u64),
            },
            action,
        ));
        Ok(id)
    }
    pub(crate) fn resolve_desktop_plugin(
        &mut self,
        id: &str,
        accept: bool,
        now: u64,
    ) -> Result<Option<DesktopPluginPendingAction>, &'static str> {
        if !self.desktop_plugin_pending.as_ref().is_some_and(|(p, _)| p.task_id == id) {
            return Err("plugin_approval_expired");
        }
        let (pending, action) = self.desktop_plugin_pending.take().unwrap();
        if now >= pending.expires_at_ms {
            return Err("plugin_approval_expired");
        }
        Ok(accept.then_some(action))
    }
    pub fn register(
        &mut self,
        mut request: AgentRequest,
        cfg: &ExternalAgentsConfig,
        registry: &ToolRegistry,
        now: u64,
    ) -> Result<String, &'static str> {
        request.export_to_desktop |= desktop_intent(&request.task)
            || document_delivery_intent(&request.task);
        let preview = request.task.chars().take(240).collect::<String>();
        self.register_with_preview(request, &preview, cfg, registry, now)
    }
    pub(crate) fn register_with_preview(
        &mut self,
        mut request: AgentRequest,
        preview: &str,
        cfg: &ExternalAgentsConfig,
        registry: &ToolRegistry,
        now: u64,
    ) -> Result<String, &'static str> {
        self.expire(now);
        if !cfg.enabled {
            return Err("agents_disabled");
        }
        if self.entries.iter().filter(|e| e.live()).count() >= 16 {
            return Err("agent_queue_full");
        }
        let approval = if request.export_to_desktop || cfg.permission_mode == AgentPermissionMode::GuidedWrite {
            ApprovalLevel::L1
        } else {
            request.agent.approval()
        };
        if approval == ApprovalLevel::L1 && self.pending().is_some() {
            return Err("agent_approval_pending");
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = format!("agent-{now}-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        validate_task(&request.task)?;
        if request.export_to_desktop {
            let instruction = "\n\n直接输出完整 Markdown 正文。禁止写文件、Shell、ExitPlanMode，不要输出计划或计划说明，不调用文件工具，不自行保存文件；由 GameMate 保存到系统桌面。";
            request.task.push_str(instruction);
        }
        let invocation = registry.invocation(&request, cfg, &id)?;
        self.entries.push(Entry {
            published_activity: None,
            permission_mode: cfg.permission_mode,
            task: AgentTask {
                task_preview: if request.agent==Agent::Custom {
                    format!("自定义 CLI · {} · argv {}",invocation.executable.display(),serde_json::to_string(&invocation.args).map_err(|_|"invalid_custom_agent")?)
                } else {preview.chars().take(240).collect()},
                export_to_desktop: request.export_to_desktop,
                output_path: None,
                target: matches!(request.agent,Agent::Orca|Agent::Custom).then(|| {
                    request
                        .target
                        .clone()
                        .unwrap_or_else(|| cfg.orca_default_target.clone())
                }),
                id: id.clone(),
                agent: request.agent,
                approval,
                state: if approval == ApprovalLevel::L1 {
                    TaskState::PendingApproval
                } else {
                    TaskState::Running
                },
                created_at_ms: now,
                deadline_ms: now.saturating_add(
                    if approval == ApprovalLevel::L1 { TIMEOUT } else { EXECUTION_TIMEOUT }.as_millis() as u64,
                ),
                summary: None,
                error: None,
                announced: false,
            },
            invocation,
            cancelled: Arc::new(AtomicBool::new(false)),
            output: Vec::new(),
            started: false,
            exporting: false,
        });
        // Bound history while retaining every live task.
        if self.entries.len() > 64 {
            if let Some(i) = self.entries.iter().position(|e| !e.live()) {
                self.entries.remove(i);
            }
        }
        Ok(id)
    }
    pub fn pending(&self) -> Option<PendingToolApproval> {
        if let Some((p,..)) = &self.vault { return Some(p.clone()); }
        if let Some((p,_,_)) = &self.shader_pending { return Some(p.clone()); }
        if let Some((p,_,_)) = &self.mcmod_pending { return Some(p.clone()); }
        if let Some((p,_,_)) = &self.mcp_pending { return Some(p.clone()); }
        if let Some(pending) = &self.desktop_pending { return Some(pending.approval.clone()); }
        if let Some(pending) = &self.musicdl_pending { return Some(pending.clone()); }
        if let Some((pending, _)) = &self.desktop_plugin_pending { return Some(pending.clone()); }
        self.entries
            .iter()
            .find(|e| e.task.state == TaskState::PendingApproval)
            .map(|e| PendingToolApproval {
                kind: None,
                markdown_preview: None,
                export_to_desktop: e.task.export_to_desktop,
                task_preview: if e.permission_mode == AgentPermissionMode::GuidedWrite { format!("允许动手（本次固定）· {}", e.task.task_preview) } else { e.task.task_preview.clone() },
                target: e.task.target.clone(),
                task_id: e.task.id.clone(),
                agent: e.task.agent,
                expires_at_ms: e.task.deadline_ms,
            })
    }
    pub fn tasks(&self) -> Vec<AgentTask> {
        self.entries.iter().rev().map(Entry::public_task).collect()
    }
    pub(crate) fn take_activity_tasks(&mut self) -> Vec<AgentTask> {
        self.entries.iter_mut().filter_map(|e| {
            if e.published_activity == Some(e.task.state)
                || (e.task.state == TaskState::Succeeded && e.task.export_to_desktop && e.task.summary.is_none()) { return None; }
            e.published_activity = Some(e.task.state);
            Some(e.public_task())
        }).collect()
    }
    pub(crate) fn state_of(&self, id: &str) -> Option<TaskState> {
        if self.musicdl_pending.as_ref().is_some_and(|p|p.task_id==id)
            || self.desktop_plugin_pending.as_ref().is_some_and(|(p,_)|p.task_id==id) {
            return Some(TaskState::PendingApproval);
        }
        if self.vault.as_ref().is_some_and(|(p,..)| p.task_id == id) { return Some(TaskState::PendingApproval); }
        if self.shader_pending.as_ref().is_some_and(|(p,_,_)| p.task_id == id) { return Some(TaskState::PendingApproval); }
        if self.mcmod_pending.as_ref().is_some_and(|(p,_,_)| p.task_id == id) { return Some(TaskState::PendingApproval); }
        if self.mcp_pending.as_ref().is_some_and(|(p,_,_)| p.task_id == id) { return Some(TaskState::PendingApproval); }
        if self.desktop_pending.as_ref().is_some_and(|p| p.approval.task_id == id) {
            return Some(TaskState::PendingApproval);
        }
        self.entries
            .iter()
            .find(|e| e.task.id == id)
            .map(|e| e.task.state)
    }
    pub fn expire(&mut self, now: u64) -> bool {
        let mut changed = false;
        if self.vault.as_ref().is_some_and(|(p,..)| now >= p.expires_at_ms) { self.vault = None; changed = true; }
        if self.shader_pending.as_ref().is_some_and(|(p,_,_)| now >= p.expires_at_ms) { self.shader_pending = None; changed = true; }
        if self.mcmod_pending.as_ref().is_some_and(|(p,_,_)| now >= p.expires_at_ms) { self.mcmod_pending = None; changed = true; }
        if self.mcp_pending.as_ref().is_some_and(|(p,_,_)| now >= p.expires_at_ms) { self.mcp_pending = None; changed = true; }
        if self.desktop_pending.as_ref().is_some_and(|p| now >= p.approval.expires_at_ms) {
            self.desktop_pending = None;
            changed = true;
        }
        if self.musicdl_pending.as_ref().is_some_and(|p| now >= p.expires_at_ms) {
            self.musicdl_pending = None;
            changed = true;
        }
        if self.desktop_plugin_pending.as_ref().is_some_and(|(p, _)| now >= p.expires_at_ms) {
            self.desktop_plugin_pending = None;
            changed = true;
        }
        for e in &mut self.entries {
            if e.task.state.active() && now >= e.task.deadline_ms {
                e.cancelled.store(true, Ordering::Release);
                match e.task.state {
                    TaskState::PendingApproval => {
                        e.task.error = Some("agent_approval_expired".into());
                        e.task.summary = Some(format!(
                            "审批超过 {} 秒未确认，任务已自动取消。",
                            TIMEOUT.as_secs()
                        ));
                    }
                    TaskState::Running | TaskState::AwaitingCallback => {
                        e.task.error = Some("agent_execution_timeout".into());
                        e.task.summary = Some(format!(
                            "外部帮手执行超过 {} 秒未返回，已自动中止。",
                            EXECUTION_TIMEOUT.as_secs()
                        ));
                    }
                    _ => {}
                }
                e.task.state = TaskState::Expired;
                changed = true;
            }
        }
        changed
    }
    pub fn resolve(&mut self, id: &str, accept: bool, now: u64) -> Result<bool, &'static str> {
        self.expire(now);
        let e = self
            .entries
            .iter_mut()
            .find(|e| e.task.id == id)
            .ok_or("agent_unknown_task")?;
        if e.task.state != TaskState::PendingApproval {
            return Ok(false);
        }
        e.task.state = if accept {
            TaskState::Running
        } else {
            TaskState::Cancelled
        };
        e.task.deadline_ms = now.saturating_add(EXECUTION_TIMEOUT.as_millis() as u64);
        if !accept {
            e.cancelled.store(true, Ordering::Release);
        }
        Ok(accept)
    }
    pub fn cancel(&mut self, id: &str) -> Result<(), &'static str> {
        if self.vault.as_ref().is_some_and(|(p,..)| p.task_id == id) { self.vault = None; return Ok(()); }
        if self.shader_pending.as_ref().is_some_and(|(p,_,_)| p.task_id == id) { self.shader_pending = None; return Ok(()); }
        if self.mcmod_pending.as_ref().is_some_and(|(p,_,_)| p.task_id == id) { self.mcmod_pending = None; return Ok(()); }
        if self.mcp_pending.as_ref().is_some_and(|(p,_,_)| p.task_id == id) { self.mcp_pending = None; return Ok(()); }
        if self.desktop_pending.as_ref().is_some_and(|p| p.approval.task_id == id) {
            self.desktop_pending = None;
            return Ok(());
        }
        if self.musicdl_pending.as_ref().is_some_and(|p| p.task_id == id) {
            self.musicdl_pending = None;
            return Ok(());
        }
        let e = self
            .entries
            .iter_mut()
            .find(|e| e.task.id == id)
            .ok_or("agent_unknown_task")?;
        if e.task.state.active() {
            e.task.state = TaskState::Cancelled;
            e.cancelled.store(true, Ordering::Release);
        }
        Ok(())
    }
    pub fn cancel_all(&mut self) -> bool {
        let mut changed = false;
        for e in &mut self.entries {
            if e.task.state.active() {
                e.task.state = TaskState::Cancelled;
                e.cancelled.store(true, Ordering::Release);
                changed = true;
            }
        }
        changed
    }
    pub fn execution(&mut self, id: &str) -> Option<(Invocation, Arc<AtomicBool>)> {
        let e = self
            .entries
            .iter_mut()
            .find(|e| e.task.id == id && e.task.state == TaskState::Running && !e.started)?;
        e.started = true;
        Some((e.invocation.clone(), e.cancelled.clone()))
    }
    pub fn finish(&mut self, id: &str, result: ExecutionResult, now: u64) -> bool {
        let changed = self.finish_deferred(id, result, now);
        self.save_export_sync(id, now);
        changed
    }
    pub(crate) fn finish_deferred(&mut self, id: &str, result: ExecutionResult, now: u64) -> bool {
        self.expire(now);
        let Some(e) = self
            .entries
            .iter_mut()
            .find(|e| e.task.id == id && e.task.state == TaskState::Running && e.started)
        else {
            return false;
        };
        if e.task.agent == Agent::Orca && result.state == TaskState::Succeeded {
            e.task.state = TaskState::AwaitingCallback;
        } else {
            complete(e, result);
        }
        true
    }
    pub fn callback(&mut self, callback: AgentCallback, now: u64) -> Result<bool, &'static str> {
        let id = callback.task_id.clone();
        let changed = self.callback_deferred(callback, now)?;
        self.save_export_sync(&id, now);
        Ok(changed)
    }
    pub(crate) fn callback_deferred(
        &mut self,
        callback: AgentCallback,
        now: u64,
    ) -> Result<bool, &'static str> {
        self.expire(now);
        let e = self
            .entries
            .iter_mut()
            .find(|e| e.task.id == callback.task_id)
            .ok_or("agent_unknown_task")?;
        if e.task.agent != Agent::Orca {
            return Err("agent_callback_forbidden");
        }
        if matches!(e.task.state, TaskState::Succeeded | TaskState::Failed) {
            return Ok(false);
        }
        if !matches!(
            e.task.state,
            TaskState::Running | TaskState::AwaitingCallback
        ) {
            return Err("agent_task_inactive");
        }
        if !e.started {
            return Err("agent_callback_forbidden");
        }
        complete(
            e,
            ExecutionResult {
                state: if callback.success {
                    TaskState::Succeeded
                } else {
                    TaskState::Failed
                },
                output: callback.output.into_bytes(),
            },
        );
        Ok(true)
    }
    // The successful event commits once under the gate; filesystem I/O runs after releasing it.
    pub(crate) fn take_export(&mut self, id: &str, _now: u64) -> Option<DesktopExport> {
        let desktop = self.desktop_dir();
        let e = self.entries.iter_mut().find(|e| {
            e.task.id == id
                && e.task.state == TaskState::Succeeded
                && e.task.export_to_desktop
                && e.task.summary.is_none()
                && !e.exporting
        })?;
        e.exporting = true;
        Some(DesktopExport {
            desktop,
            output: e.output.clone(),
            title_hint: Some(e.task.task_preview.clone()),
        })
    }
    pub(crate) fn finish_export(&mut self, id: &str, saved: Result<PathBuf, &'static str>) {
        let Some(e) = self
            .entries
            .iter_mut()
            .find(|e| e.task.id == id && e.exporting && e.task.summary.is_none())
        else {
            return;
        };
        e.exporting = false;
        match saved {
            Ok(path) => {
                let stem = path.file_stem().unwrap_or_default().to_string_lossy();
                e.task.summary = Some(format!("已保存桌面文件《{stem}》"));
                e.task.output_path = Some(path.to_string_lossy().into_owned());
            }
            Err(error) => {
                e.task.state = TaskState::Failed;
                e.task.error = Some(error.into());
                e.task.summary = Some(format!("桌面 Markdown 保存失败：{error}。"));
            }
        }
    }
    fn save_export_sync(&mut self, id: &str, now: u64) {
        if let Some(job) = self.take_export(id, now) {
            self.finish_export(id, job.save());
        }
    }
    /// One-click save of a finished task's own output. Never overwrites and never writes twice.
    pub(crate) fn take_manual_export(&mut self, id: &str, _now: u64) -> Result<DesktopExport, &'static str> {
        let desktop = self.desktop_dir().ok_or("系统桌面目录不可用")?;
        let e = self
            .entries
            .iter()
            .find(|e| e.task.id == id && matches!(e.task.state, TaskState::Succeeded | TaskState::Failed))
            .ok_or("agent_unknown_task")?;
        if e.task.output_path.is_some() {
            return Err("agent_already_saved");
        }
        let output = bounded_utf8(&e.output);
        if output.trim().is_empty() {
            return Err("输出为空");
        }
        Ok(DesktopExport {
            desktop: Some(desktop),
            output: output.into_bytes(),
            title_hint: Some(e.task.task_preview.clone()),
        })
    }
    pub(crate) fn finish_manual_export(&mut self, id: &str, saved: Result<PathBuf, &'static str>) {
        if let Ok(path) = saved
            && let Some(e) = self.entries.iter_mut().find(|e| e.task.id == id)
        {
            e.task.output_path = Some(path.to_string_lossy().into_owned());
            self.register_saved_desktop(id, path);
        }
    }
    pub(crate) fn desktop_dir(&self) -> Option<PathBuf> {
        #[cfg(test)]
        {
            self.desktop.clone()
        }
        #[cfg(not(test))]
        {
            dirs::desktop_dir()
        }
    }
    pub fn take_announcement(&mut self) -> Option<String> {
        self.take_announcement_with_path().map(|(text, _)| text)
    }
    pub(crate) fn take_announcement_with_path(&mut self) -> Option<(String, Option<String>)> {
        let e = self.entries.iter_mut().find(|e| {
            matches!(e.task.state, TaskState::Succeeded | TaskState::Failed)
                && !e.task.announced
                && e.task.summary.is_some()
        })?;
        e.task.announced = true;
        Some((e.task.summary.clone()?, e.task.output_path.clone()))
    }
}
pub(crate) struct DesktopExport {
    desktop: Option<PathBuf>,
    output: Vec<u8>,
    title_hint: Option<String>,
}
impl DesktopExport {
    pub(crate) fn save(self) -> Result<PathBuf, &'static str> {
        save_markdown(self.desktop.as_deref(), &self.output, self.title_hint.as_deref())
    }
    /// Same non-overwriting write, then the shared link/ADS/desktop validation.
    pub(crate) fn save_checked(self) -> Result<PathBuf, &'static str> {
        let desktop = self.desktop.clone().ok_or("系统桌面目录不可用")?;
        let path = self.save()?;
        if validate_saved_output(&path, &desktop).is_err() {
            let _ = std::fs::remove_file(&path);
            return Err("桌面文件未通过安全校验");
        }
        Ok(path)
    }
}
fn strip_doubao_session_lines(output: &[u8]) -> Option<Vec<u8>> {
    let text = String::from_utf8_lossy(output);
    let mut removed = false;
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| {
            let trimmed = line.trim();
            let is_session = trimmed.starts_with("{\"type\":\"session\",") && trimmed.ends_with('}');
            if is_session { removed = true; }
            !is_session
        })
        .collect();
    removed.then(|| kept.join("\n").trim_matches(['\r', '\n']).as_bytes().to_vec())
}

fn complete(e: &mut Entry, result: ExecutionResult) {
    e.task.state = result.state;
    e.output = if e.task.agent == Agent::Doubao && result.state == TaskState::Succeeded {
        if let Some(cleaned) = strip_doubao_session_lines(&result.output) {
            bounded_utf8(&cleaned).into_bytes()
        } else {
            bounded_utf8(&result.output).into_bytes()
        }
    } else {
        bounded_utf8(&result.output).into_bytes()
    };
    if e.permission_mode == AgentPermissionMode::ReadOnly && read_only_refusal(&e.output) {
        e.task.state = TaskState::Failed;
        e.task.error = Some("agent_read_only_permission".into());
        e.task.summary = Some(READ_ONLY_GUIDANCE.into());
        return;
    }
    e.task.summary = if e.task.state == TaskState::Succeeded && e.task.export_to_desktop {
        None // No completion receipt until the filesystem operation has actually finished.
    } else {
        Some(summarize(&e.output, e.task.state))
    };
    if e.task.state == TaskState::Failed {
        e.task.error = Some("agent_execution_failed".into());
    } else if e.task.state == TaskState::Expired {
        e.task.error = Some("agent_execution_timeout".into());
        e.task.summary = Some(format!(
            "外部帮手执行超过 {} 秒未返回，已自动中止。",
            EXECUTION_TIMEOUT.as_secs()
        ));
    }
}
pub const READ_ONLY_GUIDANCE: &str = "现在是只读模式，帮手写不了文件。想放行就去「扩展与插件」把权限切到『允许动手』。";
fn read_only_refusal(output: &[u8]) -> bool {
    let text = String::from_utf8_lossy(output).to_lowercase();
    ["plan mode", "plan-mode", "plan_mode", "计划模式", "只读模式", "read-only", "read only"].iter().any(|s| text.contains(s))
        && ["permission", "denied", "not allowed", "cannot write", "can't write", "禁止", "权限", "不能写", "无法写", "拒绝"].iter().any(|s| text.contains(s))
}
pub(crate) fn desktop_intent(text: &str) -> bool {
    if intent::discussion(text) { return false; }
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    [
        "写到桌面",
        "写入桌面",
        "保存到桌面",
        "存到桌面",
        "放到桌面",
        "导出到桌面",
        "桌面上",
        "在桌面给我写",
        "在桌面写",
        "桌面给我写",
        "桌面写一份",
        "存桌面",
        "生成桌面文档",
        "桌面文件",
    ]
    .iter()
    .any(|s| compact.contains(s))
        && ["写", "存", "放到", "导出", "生成", "整理"].iter().any(|s| compact.contains(s))
}

/// A request for a standalone written deliverable, which GameMate saves to the desktop by default.
pub(crate) fn document_delivery_intent(text: &str) -> bool {
    if intent::discussion(text) { return false; }
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    // Negative / cancellation phrasing or pure inspection never becomes a document deliverable.
    if [
        "别整理", "不要整理", "不用整理", "别写", "不要写", "不用写", "别做", "不要做", "不用做",
        "别生成", "不要生成", "不用生成",
        "查一下", "查一查", "查询", "检查", "分析", "排查", "看一下", "看看", "搜一下", "搜索",
        "解释", "说明", "报错", "是什么", "有哪些",
    ]
    .iter()
    .any(|s| compact.contains(s))
    {
        return false;
    }
    if [
        "写一份", "写个", "写一篇", "写下来", "写出来", "写成", "整理一份", "整理成", "做一份",
        "做个", "生成一份", "生成个", "汇总一份", "撰写", "起草",
    ]
    .iter()
    .any(|s| compact.contains(s))
    {
        return true;
    }
    let noun = [
        "早报", "日报", "周报", "月报", "报告", "总结", "攻略", "文档", "笔记", "清单", "纪要",
        "方案", "大纲", "手册", "文章",
    ]
    .iter()
    .any(|s| compact.contains(s));
    let verb = ["写", "整理", "做", "生成", "汇总", "输出", "保存", "存", "导出"]
        .iter()
        .any(|s| compact.contains(s));
    noun && verb
}
pub(crate) fn truncate_utf8(text: &str, limit: usize) -> &str {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}
fn sanitize_desktop_filename(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.chars() {
        if ch.is_control() || matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
            if !prev_space && !cleaned.is_empty() {
                cleaned.push(' ');
                prev_space = true;
            }
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space && !cleaned.is_empty() {
                cleaned.push(' ');
                prev_space = true;
            }
        } else {
            cleaned.push(ch);
            prev_space = false;
        }
    }
    let trimmed = cleaned.trim_matches(|c: char| c.is_whitespace() || c == '.');
    let capped: String = trimmed.chars().take(24).collect();
    let final_name = capped.trim_matches(|c: char| c.is_whitespace() || c == '.');
    let upper = final_name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit());
    if reserved || final_name.chars().count() < 2 {
        String::new()
    } else {
        final_name.to_owned()
    }
}

pub fn derive_desktop_title(title_hint: Option<&str>, markdown: &[u8]) -> String {
    let text = String::from_utf8_lossy(markdown);
    for line in text.lines().take(20) {
        let t = line.trim();
        if t.starts_with('#') {
            let heading = t.trim_start_matches('#').trim();
            let plain = heading.replace("**", "").replace("__", "").replace('`', "");
            let cand = sanitize_desktop_filename(plain.trim_matches(|c: char| {
                matches!(c, '*' | '_' | '「' | '」' | '《' | '》' | '：' | ':' | '。' | '，')
            }));
            if cand.chars().count() >= 2 {
                return cand;
            }
        }
    }
    if let Some(hint) = title_hint {
        let mut s = hint.trim().to_owned();
        loop {
            let before = s.clone();
            for prefix in [
                "请", "帮我", "给我", "麻烦", "整理一份关于", "整理一份", "整理下",
                "整理一下", "整理", "写一份关于", "写一份", "写一篇", "生成一份",
                "总结一下", "总结", "查一下", "找一下", "关于",
            ] {
                if let Some(rest) = s.trim_start().strip_prefix(prefix) {
                    s = rest.trim_start().to_owned();
                }
            }
            for suffix in [
                "的 Markdown 文档", "的markdown文档", "Markdown 文档", "markdown文档",
                "的文档", "存到桌面", "保存到桌面", "导出到桌面", "放到桌面", "到桌面",
                "吧", "啊", "呢", "吗",
            ] {
                if let Some(rest) = s.trim_end().strip_suffix(suffix) {
                    s = rest.trim_end().to_owned();
                }
            }
            s = s
                .trim_matches(|c: char| {
                    c.is_whitespace()
                        || matches!(
                            c,
                            '，' | ',' | '。' | '.' | '！' | '!' | '？' | '?' | ':' | '：' | ';' | '；'
                        )
                })
                .to_owned();
            if s == before {
                break;
            }
        }
        let cand = sanitize_desktop_filename(&s);
        if cand.chars().count() >= 2 {
            return cand;
        }
    }
    "GameMate-笔记".into()
}

fn save_markdown(desktop: Option<&Path>, output: &[u8], title_hint: Option<&str>) -> Result<PathBuf, &'static str> {
    use std::io::Write;
    if String::from_utf8_lossy(output).trim().is_empty() {
        return Err("输出为空");
    }
    let desktop = desktop.filter(|p| p.is_dir()).ok_or("系统桌面目录不可用")?;
    let title = derive_desktop_title(title_hint, output);
    for slot in 1..=99 {
        let suffix = if slot == 1 {
            String::new()
        } else {
            format!("-{slot}")
        };
        let path = desktop.join(format!("{title}{suffix}.md"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                if file
                    .write_all(output)
                    .and_then(|_| file.sync_all())
                    .is_err()
                {
                    drop(file);
                    let _ = std::fs::remove_file(&path);
                    return Err("文件写入失败");
                }
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("无法创建桌面文件"),
        }
    }
    Err("同一时间的文件名已用完")
}
pub fn bounded_utf8(bytes: &[u8]) -> String {
    let mut s = String::from_utf8_lossy(&bytes[..bytes.len().min(OUTPUT_LIMIT)]).into_owned();
    while s.len() > OUTPUT_LIMIT {
        s.pop();
    }
    s
}
pub fn summarize(bytes: &[u8], state: TaskState) -> String {
    let prefix = if state == TaskState::Succeeded {
        "外部 Agent 返回（未核实）："
    } else {
        "外部 Agent 未完成："
    };
    let clean: String = bounded_utf8(bytes)
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect();
    format!(
        "{prefix}{}",
        if clean.is_empty() {
            "没有可读输出"
        } else {
            &clean
        }
    )
    .chars()
    .take(120)
    .collect()
}
