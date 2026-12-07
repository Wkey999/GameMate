//! Closed, native tool vocabulary. External output is data, never another command.
mod process;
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
pub const OUTPUT_LIMIT: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Agent {
    Codebuddy,
    Antigravity,
    Codex,
    Orca,
}
impl Agent {
    pub const ALL: [Self; 4] = [Self::Codebuddy, Self::Antigravity, Self::Codex, Self::Orca];
    fn executable(self) -> &'static str {
        match self {
            Self::Codebuddy => "codebuddy",
            Self::Antigravity => "agy",
            Self::Codex => "codex",
            Self::Orca => "orca",
        }
    }
    pub fn approval(self) -> ApprovalLevel {
        if self == Self::Orca {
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
#[serde(default)]
pub struct ExternalAgentsConfig {
    pub enabled: bool,
    pub preferred_agent: Agent,
    pub codebuddy_model: String,
    pub orca_default_target: String,
}
impl Default for ExternalAgentsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            preferred_agent: Agent::Codebuddy,
            codebuddy_model: "hy4flash-free".into(),
            orca_default_target: "龙娘的后端构建".into(),
        }
    }
}
impl ExternalAgentsConfig {
    pub fn validate(&self) -> Result<(), &'static str> {
        validate_atom(&self.codebuddy_model)?;
        validate_orca_target(&self.orca_default_target)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRequest {
    pub agent: Agent,
    pub task: String,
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

#[derive(Clone, Default)]
pub struct ToolRegistry {
    paths: HashMap<&'static str, PathBuf>,
}
impl ToolRegistry {
    /// Only absolute, existing PATH directories and exact preset file names are eligible.
    /// Batch/cmd wrappers cannot preserve our argv boundary and are deliberately excluded.
    pub fn detect() -> Self {
        Self::from_path(std::env::var_os("PATH").as_deref().unwrap_or_default())
    }
    pub fn from_path(path: &std::ffi::OsStr) -> Self {
        let mut paths = HashMap::new();
        for dir in std::env::split_paths(path).filter(|p| p.is_absolute() && p.is_dir()) {
            for name in ["codebuddy", "agy", "codex", "orca", "pwsh", "powershell"] {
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
    pub fn statuses(&self) -> Vec<AgentDetection> {
        Agent::ALL
            .into_iter()
            .map(|agent| AgentDetection {
                agent,
                available: self.paths.get(agent.executable()).is_some_and(|p| {
                    p.extension().is_some_and(|e| e == "exe") || self.script_host().is_some()
                }),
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
            Agent::Codebuddy => vec![
                "-p".into(),
                request.task.clone(),
                "--output-format".into(),
                "text".into(),
                "--permission-mode".into(),
                "plan".into(),
                "--model".into(),
                request
                    .model
                    .clone()
                    .unwrap_or_else(|| cfg.codebuddy_model.clone()),
            ],
            Agent::Antigravity => vec![
                "--print".into(),
                request.task.clone(),
                "--output-format".into(),
                "text".into(),
                "--mode".into(),
                "plan".into(),
                "--sandbox".into(),
                "--print-timeout".into(),
                "120s".into(),
            ],
            Agent::Codex => vec![
                "exec".into(),
                "--sandbox".into(),
                "read-only".into(),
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
    task: AgentTask,
    invocation: Invocation,
    cancelled: Arc<AtomicBool>,
    output: Vec<u8>,
    started: bool,
}
/// Callers hold one mutex across every decision. UI and voice use the same transition.
#[derive(Default)]
pub struct ActionGate {
    entries: Vec<Entry>,
}
impl ActionGate {
    pub fn register(
        &mut self,
        request: AgentRequest,
        cfg: &ExternalAgentsConfig,
        registry: &ToolRegistry,
        now: u64,
    ) -> Result<String, &'static str> {
        self.expire(now);
        if !cfg.enabled {
            return Err("agents_disabled");
        }
        if self
            .entries
            .iter()
            .filter(|e| e.task.state.active())
            .count()
            >= 16
        {
            return Err("agent_queue_full");
        }
        if request.agent == Agent::Orca && self.pending().is_some() {
            return Err("agent_approval_pending");
        }
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = format!("agent-{now}-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let invocation = registry.invocation(&request, cfg, &id)?;
        let approval = request.agent.approval();
        self.entries.push(Entry {
            task: AgentTask {
                task_preview: request.task.chars().take(240).collect(),
                target: (request.agent == Agent::Orca).then(|| {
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
                deadline_ms: now.saturating_add(TIMEOUT.as_millis() as u64),
                summary: None,
                error: None,
                announced: false,
            },
            invocation,
            cancelled: Arc::new(AtomicBool::new(false)),
            output: Vec::new(),
            started: false,
        });
        // Bound history while retaining every live task.
        if self.entries.len() > 64 {
            if let Some(i) = self.entries.iter().position(|e| !e.task.state.active()) {
                self.entries.remove(i);
            }
        }
        Ok(id)
    }
    pub fn pending(&self) -> Option<PendingToolApproval> {
        self.entries
            .iter()
            .find(|e| e.task.state == TaskState::PendingApproval)
            .map(|e| PendingToolApproval {
                task_preview: e.task.task_preview.clone(),
                target: e.task.target.clone(),
                task_id: e.task.id.clone(),
                agent: e.task.agent,
                expires_at_ms: e.task.deadline_ms,
            })
    }
    pub fn tasks(&self) -> Vec<AgentTask> {
        self.entries.iter().rev().map(|e| e.task.clone()).collect()
    }
    pub(crate) fn state_of(&self, id: &str) -> Option<TaskState> {
        self.entries
            .iter()
            .find(|e| e.task.id == id)
            .map(|e| e.task.state)
    }
    pub fn expire(&mut self, now: u64) -> bool {
        let mut changed = false;
        for e in &mut self.entries {
            if e.task.state.active() && now >= e.task.deadline_ms {
                e.cancelled.store(true, Ordering::Release);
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
        e.task.deadline_ms = now.saturating_add(TIMEOUT.as_millis() as u64);
        if !accept {
            e.cancelled.store(true, Ordering::Release);
        }
        Ok(accept)
    }
    pub fn cancel(&mut self, id: &str) -> Result<(), &'static str> {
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
        self.expire(now);
        let Some(e) = self
            .entries
            .iter_mut()
            .find(|e| e.task.id == id && e.task.state == TaskState::Running)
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
    pub fn take_announcement(&mut self) -> Option<String> {
        let e = self.entries.iter_mut().find(|e| {
            matches!(e.task.state, TaskState::Succeeded | TaskState::Failed) && !e.task.announced
        })?;
        e.task.announced = true;
        e.task.summary.clone()
    }
}
fn complete(e: &mut Entry, result: ExecutionResult) {
    e.task.state = result.state;
    e.output = bounded_utf8(&result.output).into_bytes();
    e.task.summary = Some(summarize(&e.output, e.task.state));
    if e.task.state == TaskState::Failed {
        e.task.error = Some("agent_execution_failed".into());
    }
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
