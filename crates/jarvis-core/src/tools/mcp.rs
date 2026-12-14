//! Standard MCP client. Remote metadata/results are untrusted data; credentials stay private.
use super::{
    ApprovalLevel,
    fc::{ToolSource, ToolSpec},
};
use rmcp::{RoleClient, ServiceExt, service::RunningService};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
pub const CALL_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_TOOLS: usize = 256;
pub type McpFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, &'static str>> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct McpConfig {
    pub enabled: bool,
    pub servers: Vec<McpServerConfig>,
}
impl Default for McpConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            servers: vec![],
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpServerConfig {
    pub id: String,
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub transport: McpTransport,
    #[serde(default)]
    pub trusted_l0_tools: Vec<String>,
}
fn yes() -> bool {
    true
}
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum McpTransport {
    Stdio {
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
    StreamableHttp {
        url: String,
        #[serde(default)]
        headers: BTreeMap<String, String>,
    },
}
impl std::fmt::Debug for McpTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.kind())
    }
}
impl McpTransport {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Stdio { .. } => "stdio",
            Self::StreamableHttp { .. } => "streamable_http",
        }
    }
    fn secrets(&self) -> &BTreeMap<String, String> {
        match self {
            Self::Stdio { env, .. } => env,
            Self::StreamableHttp { headers, .. } => headers,
        }
    }
    fn secrets_mut(&mut self) -> &mut BTreeMap<String, String> {
        match self {
            Self::Stdio { env, .. } => env,
            Self::StreamableHttp { headers, .. } => headers,
        }
    }
    fn same_target(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Stdio {
                    command: a,
                    args: b,
                    ..
                },
                Self::Stdio {
                    command: c,
                    args: d,
                    ..
                },
            ) => a == c && b == d,
            (Self::StreamableHttp { url: a, .. }, Self::StreamableHttp { url: b, .. }) => a == b,
            _ => false,
        }
    }
}
pub fn validate_url(raw: &str) -> Result<url::Url, &'static str> {
    let url = url::Url::parse(raw).map_err(|_| "mcp_invalid_url")?;
    if raw.chars().any(char::is_control)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.host().is_none()
        || !matches!(url.scheme(), "http" | "https")
    {
        return Err("mcp_invalid_url");
    }
    if url.scheme() == "http"
        && !match url.host().unwrap() {
            url::Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
            url::Host::Ipv4(ip) => ip.is_loopback(),
            url::Host::Ipv6(ip) => ip.is_loopback(),
        }
    {
        return Err("mcp_https_required");
    }
    Ok(url)
}
fn safe_command(command: &str) -> bool {
    let path = std::path::Path::new(command);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    !command.trim().is_empty()
        && command.len() <= 4096
        && !command.chars().any(char::is_control)
        && ![
            "cmd",
            "powershell",
            "pwsh",
            "sh",
            "bash",
            "zsh",
            "fish",
            "wscript",
            "cscript",
            "mshta",
        ]
        .contains(&stem.as_str())
        && path
            .extension()
            .is_none_or(|e| e.eq_ignore_ascii_case("exe"))
}
impl McpConfig {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.servers.len() > 32 {
            return Err("mcp_too_many_servers");
        }
        let mut ids = HashSet::new();
        for server in &self.servers {
            if server.id.is_empty()
                || server.id.len() > 32
                || !server
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                || !ids.insert(&server.id)
            {
                return Err("mcp_invalid_server_id");
            }
            if server.name.trim().is_empty()
                || server.name.len() > 128
                || server.name.chars().any(char::is_control)
                || server.trusted_l0_tools.len() > MAX_TOOLS
                || server
                    .trusted_l0_tools
                    .iter()
                    .any(|t| t.is_empty() || t.len() > 512 || t.chars().any(char::is_control))
            {
                return Err("mcp_invalid_config");
            }
            match &server.transport {
                McpTransport::Stdio { command, args, env } => {
                    if !safe_command(command)
                        || args.len() > 128
                        || args
                            .iter()
                            .any(|a| a.len() > 8192 || a.chars().any(char::is_control))
                        || env.len() > 64
                        || env.iter().any(|(k, v)| {
                            k.is_empty()
                                || k.len() > 128
                                || k.contains(['=', '\0'])
                                || k.chars().any(char::is_control)
                                || v.len() > 8192
                                || v.contains('\0')
                        })
                    {
                        return Err("mcp_invalid_stdio");
                    }
                }
                McpTransport::StreamableHttp { url, headers } => {
                    validate_url(url)?;
                    if headers.len() > 64
                        || headers.iter().any(|(k, v)| {
                            reqwest::header::HeaderName::from_bytes(k.as_bytes()).is_err()
                                || reqwest::header::HeaderValue::from_str(v).is_err()
                                || v.len() > 8192
                                || [
                                    "host",
                                    "connection",
                                    "content-length",
                                    "content-type",
                                    "accept",
                                    "mcp-session-id",
                                    "mcp-protocol-version",
                                ]
                                .contains(&k.to_ascii_lowercase().as_str())
                        })
                    {
                        return Err("mcp_invalid_headers");
                    }
                }
            }
        }
        Ok(())
    }
    pub fn redacted(&self) -> Self {
        let mut out = self.clone();
        for s in &mut out.servers {
            s.transport.secrets_mut().clear();
        }
        out
    }
    /// A redacted UI edit preserves auth only for the identical id and transport target.
    pub fn preserving_auth(mut self, previous: &Self) -> Self {
        for s in &mut self.servers {
            if s.transport.secrets().is_empty() {
                if let Some(old) = previous
                    .servers
                    .iter()
                    .find(|p| p.id == s.id && p.transport.same_target(&s.transport))
                {
                    *s.transport.secrets_mut() = old.transport.secrets().clone();
                }
            }
        }
        self
    }
    pub(crate) fn sensitive_values(&self) -> Vec<String> {
        self.servers
            .iter()
            .flat_map(|s| s.transport.secrets().values())
            .filter(|s| !s.is_empty())
            .cloned()
            .collect()
    }
    pub(crate) fn redact_text(&self, text: &str) -> String {
        self.sensitive_values()
            .iter()
            .fold(text.to_owned(), |s, secret| s.replace(secret, "[redacted]"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpDiscoveredTool {
    pub name: String,
    pub description: String,
    pub trusted_l0: bool,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpServerStatus {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub transport_kind: String,
    pub connected: bool,
    pub tools: Vec<McpDiscoveredTool>,
    pub last_error: Option<String>,
    #[serde(default)]
    pub connecting: bool,
}
#[derive(Clone)]
pub struct RemoteTool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}
pub struct ToolPage {
    pub tools: Vec<RemoteTool>,
    pub next_cursor: Option<String>,
}
pub trait McpSession: Send + Sync {
    fn list(&self, cursor: Option<String>) -> McpFuture<'_, ToolPage>;
    fn call(
        &self,
        name: String,
        arguments: serde_json::Map<String, Value>,
    ) -> McpFuture<'_, String>;
    fn alive(&self) -> bool;
    fn close(&self);
}
pub trait McpBackend: Send + Sync {
    fn connect(&self, config: McpServerConfig) -> McpFuture<'_, Arc<dyn McpSession>>;
}
pub struct UnavailableMcpBackend;
impl McpBackend for UnavailableMcpBackend {
    fn connect(&self, _: McpServerConfig) -> McpFuture<'_, Arc<dyn McpSession>> {
        Box::pin(async { Err("mcp_backend_unavailable") })
    }
}

// All SDK tasks live on a dedicated runtime with no log subscriber: remote protocol
// errors/notifications can echo credentials, including at rmcp's trace log level.
fn sdk_runtime() -> &'static tokio::runtime::Handle {
    static HANDLE: OnceLock<tokio::runtime::Handle> = OnceLock::new();
    HANDLE.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("gamemate-mcp".into())
            .spawn(move || {
                let _quiet =
                    tracing::subscriber::set_default(tracing::subscriber::NoSubscriber::default());
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("MCP runtime");
                tx.send(rt.handle().clone()).ok();
                rt.block_on(std::future::pending::<()>());
            })
            .expect("MCP thread");
        rx.recv().expect("MCP runtime handle")
    })
}
async fn sdk_task<T: Send + 'static>(
    future: impl Future<Output = Result<T, &'static str>> + Send + 'static,
) -> Result<T, &'static str> {
    tokio_util::task::AbortOnDropHandle::new(sdk_runtime().spawn(future))
        .await
        .map_err(|_| "mcp_transport_failed")?
}
pub struct OfficialMcpBackend;
struct OfficialSession {
    service: RunningService<RoleClient, ()>,
}
impl McpSession for OfficialSession {
    fn list(&self, cursor: Option<String>) -> McpFuture<'_, ToolPage> {
        let peer = self.service.peer().clone();
        Box::pin(sdk_task(async move {
            let params =
                cursor.map(|c| rmcp::model::PaginatedRequestParams::default().with_cursor(Some(c)));
            let page = peer
                .list_tools(params)
                .await
                .map_err(|_| "mcp_discovery_failed")?;
            Ok(ToolPage {
                tools: page
                    .tools
                    .into_iter()
                    .map(|t| RemoteTool {
                        name: t.name.into_owned(),
                        description: t.description.unwrap_or_default().into_owned(),
                        input_schema: Value::Object((*t.input_schema).clone()),
                    })
                    .collect(),
                next_cursor: page.next_cursor,
            })
        }))
    }
    fn call(
        &self,
        name: String,
        arguments: serde_json::Map<String, Value>,
    ) -> McpFuture<'_, String> {
        let peer = self.service.peer().clone();
        Box::pin(sdk_task(async move {
            // call_tool_once deliberately avoids task/MRTR retries or model callbacks.
            let result = peer
                .call_tool_once(
                    rmcp::model::CallToolRequestParams::new(name).with_arguments(arguments),
                )
                .await
                .map_err(|_| "mcp_call_failed")?;
            match result {
                rmcp::model::CallToolResponse::Complete(result) => {
                    if result.is_error == Some(true) { return Err("mcp_call_failed"); }
                    rig_rmcp::mcp_result_output(&result)
                        .map(|output| output.render())
                        .map_err(|_| "mcp_result_invalid")
                }
                _ => Err("mcp_interactive_result_unsupported"),
            }
        }))
    }
    fn alive(&self) -> bool {
        !self.service.is_closed() && !self.service.peer().is_transport_closed()
    }
    fn close(&self) {
        self.service.cancellation_token().cancel();
    }
}
impl McpBackend for OfficialMcpBackend {
    fn connect(&self, config: McpServerConfig) -> McpFuture<'_, Arc<dyn McpSession>> {
        Box::pin(sdk_task(async move {
            let service = match config.transport {
                McpTransport::Stdio { command, args, env } => {
                    // No shell, PATHEXT or current-directory fallback. Only executable PATH entries.
                    let invocation = resolve_stdio_invocation(&command, args, &std::env::var_os("PATH").unwrap_or_default())?;
                    let mut cmd = tokio::process::Command::new(invocation.executable);
                    cmd.args(invocation.args).env_clear();
                    // A small OS environment, never inherited provider keys or user tokens.
                    for key in ["SystemRoot", "WINDIR", "PATH", "TEMP", "TMP"] {
                        if let Some(v) = std::env::var_os(key) {
                            cmd.env(key, v);
                        }
                    }
                    cmd.envs(env).kill_on_drop(true);
                    let mut command = process_wrap::tokio::CommandWrap::from(cmd);
                    #[cfg(windows)]
                    {
                        command.wrap(process_wrap::tokio::CreationFlags(0x08000000));
                        command.wrap(process_wrap::tokio::KillOnDrop);
                        command.wrap(process_wrap::tokio::JobObject);
                    }
                    let (transport, _) = rmcp::transport::TokioChildProcess::builder(command)
                        .stderr(std::process::Stdio::null())
                        .spawn()
                        .map_err(|_| "mcp_spawn_failed")?;
                    ().serve(transport)
                        .await
                        .map_err(|_| "mcp_initialize_failed")?
                }
                McpTransport::StreamableHttp { url, headers } => {
                    validate_url(&url)?;
                    let client = reqwest::Client::builder()
                        .redirect(reqwest::redirect::Policy::none())
                        .no_proxy()
                        .connect_timeout(Duration::from_secs(5))
                        .timeout(CALL_TIMEOUT)
                        .build()
                        .map_err(|_| "mcp_http_failed")?;
                    let mut cfg = rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig::with_uri(url);
                    cfg.max_json_response_size = 1024 * 1024;
                    cfg.max_sse_event_size = 1024 * 1024;
                    cfg.max_error_response_size = 0;
                    cfg.reinit_on_expired_session = false;
                    cfg.custom_headers = headers
                        .into_iter()
                        .map(|(k, v)| {
                            Ok((
                                reqwest::header::HeaderName::from_bytes(k.as_bytes())
                                    .map_err(|_| "mcp_invalid_headers")?,
                                reqwest::header::HeaderValue::from_str(&v)
                                    .map_err(|_| "mcp_invalid_headers")?,
                            ))
                        })
                        .collect::<Result<_, &'static str>>()?;
                    let transport =
                        rmcp::transport::StreamableHttpClientTransport::with_client(client, cfg);
                    ().serve(transport)
                        .await
                        .map_err(|_| "mcp_initialize_failed")?
                }
            };
            Ok(Arc::new(OfficialSession { service }) as Arc<dyn McpSession>)
        }))
    }
}
fn resolve_stdio_invocation(command: &str, args: Vec<String>, search: &std::ffi::OsStr) -> Result<super::Invocation, &'static str> {
    if !safe_command(command) {
        return Err("mcp_invalid_stdio");
    }
    let path = std::path::PathBuf::from(command);
    if path.is_absolute() {
        return trusted_file(&path)
            .then_some(super::Invocation { executable: path, args })
            .ok_or("mcp_executable_missing");
    }
    if path.components().count() != 1 {
        return Err("mcp_invalid_stdio");
    }
    for dir in std::env::split_paths(search)
        .filter(|p| p.is_absolute())
    {
        let candidate = dir.join(if path.extension().is_none() {
            format!("{command}.exe")
        } else {
            command.into()
        });
        if trusted_file(&candidate) {
            return Ok(super::Invocation { executable: candidate, args });
        }
    }
    // Standard Windows npm ships npx.cmd. Never run that shim or a shell: Node executes
    // only the fixed npm CLI under its own installation directory, preserving argv.
    if command.eq_ignore_ascii_case("npx") || command.eq_ignore_ascii_case("npx.exe") {
        for dir in std::env::split_paths(search).filter(|p| p.is_absolute()) {
            let node = dir.join("node.exe");
            let cli = dir.join("node_modules/npm/bin/npx-cli.js");
            if trusted_file(&node) && trusted_file(&cli) {
                let mut forwarded = vec![cli.to_string_lossy().into_owned()];
                forwarded.extend(args);
                return Ok(super::Invocation { executable: node, args: forwarded });
            }
        }
    }
    Err("mcp_executable_missing")
}
pub(super) fn trusted_file(path: &std::path::Path) -> bool {
    path.is_absolute() && !path.components().any(|c| c == std::path::Component::ParentDir)
        && std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !super::media::is_reparse(&m))
        && path.ancestors().skip(1).all(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !super::media::is_reparse(&m)))
}

struct Entry {
    config: McpServerConfig,
    epoch: u64,
    cancel: CancellationToken,
    session: Option<Arc<dyn McpSession>>,
    tools: Vec<RemoteTool>,
    connecting: bool,
    error: Option<&'static str>,
}
impl Entry {
    fn close(&mut self) {
        self.connecting = false;
        self.cancel.cancel();
        if let Some(s) = self.session.take() {
            s.close();
        }
        self.tools.clear();
    }
}
impl Drop for Entry {
    fn drop(&mut self) {
        self.close();
    }
}
struct ManagerState {
    config: McpConfig,
    epoch: u64,
    entries: Vec<Entry>,
}
pub struct McpManager {
    state: Mutex<ManagerState>,
    backend: Arc<dyn McpBackend>,
}
pub struct McpRefresh {
    config: McpServerConfig,
    epoch: u64,
    cancel: CancellationToken,
}
#[derive(Clone)]
pub struct McpCandidate {
    pub server_id: String,
    pub original_name: String,
    pub approval: ApprovalLevel,
    pub epoch: u64,
    pub arguments: serde_json::Map<String, Value>,
}
impl McpManager {
    pub fn new(config: McpConfig, backend: Arc<dyn McpBackend>) -> Self {
        let out = Self {
            state: Mutex::new(ManagerState {
                config: McpConfig::default(),
                epoch: 0,
                entries: vec![],
            }),
            backend,
        };
        if config.validate().is_ok() {
            out.configure(config);
        }
        out
    }
    pub fn config(&self) -> McpConfig {
        self.state.lock().unwrap().config.clone()
    }
    pub fn configure(&self, config: McpConfig) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.config == config {
            return false;
        }
        state.epoch += 1;
        let epoch = state.epoch;
        // Adding a plugin must not restart unrelated user processes. Reuse a session
        // only when the whole entry (including credentials and trust) is unchanged.
        let mut previous = std::mem::take(&mut state.entries);
        let keep = state.config.enabled && config.enabled;
        state.entries = config
            .servers
            .iter()
            .map(|s| {
                if keep && s.enabled
                    && let Some(i) = previous.iter().position(|entry| &entry.config == s)
                {
                    return previous.swap_remove(i);
                }
                Entry {
                    config: s.clone(),
                    epoch,
                    cancel: CancellationToken::new(),
                    session: None,
                    tools: vec![],
                    connecting: false,
                    error: None,
                }
            })
            .collect();
        state.config = config;
        true
    }
    pub fn disconnect(&self, id: &str) {
        let mut state = self.state.lock().unwrap();
        state.epoch += 1;
        let epoch = state.epoch;
        if let Some(e) = state.entries.iter_mut().find(|e| e.config.id == id) {
            e.close();
            e.epoch = epoch;
            e.error = None;
        }
    }
    pub fn disconnect_all(&self) {
        for id in self.config().servers.into_iter().map(|s| s.id) {
            self.disconnect(&id);
        }
    }
    pub fn statuses(&self) -> Vec<McpServerStatus> {
        let mut state = self.state.lock().unwrap();
        let enabled = state.config.enabled;
        state
            .entries
            .iter_mut()
            .map(|e| {
                if e.session.as_ref().is_some_and(|s| !s.alive()) {
                    e.close();
                    e.error = Some("mcp_disconnected");
                }
                McpServerStatus {
                    id: e.config.id.clone(),
                    name: e.config.name.clone(),
                    enabled: enabled && e.config.enabled,
                    transport_kind: e.config.transport.kind().into(),
                    connecting: e.connecting,
                    connected: e.session.is_some(),
                    tools: e
                        .tools
                        .iter()
                        .map(|t| McpDiscoveredTool {
                            name: t.name.clone(),
                            description: t.description.clone(),
                            trusted_l0: e.config.trusted_l0_tools.contains(&t.name),
                        })
                        .collect(),
                    last_error: e.error.map(str::to_owned),
                }
            })
            .collect()
    }
    pub async fn refresh(&self, id: &str) -> Result<(), &'static str> {
        self.complete_refresh(self.begin_refresh(id)?).await
    }
    pub fn begin_refresh(&self, id: &str) -> Result<McpRefresh, &'static str> {
        let mut state = self.state.lock().unwrap();
        if !state.config.enabled {
            return Err("mcp_disabled");
        }
        state.epoch += 1;
        let epoch = state.epoch;
        let e = state
            .entries
            .iter_mut()
            .find(|e| e.config.id == id)
            .ok_or("mcp_unknown_server")?;
        if !e.config.enabled {
            return Err("mcp_disabled");
        }
        e.close();
        e.epoch = epoch;
        e.cancel = CancellationToken::new();
        e.error = None;
        e.connecting = true;
        Ok(McpRefresh {
            config: e.config.clone(),
            epoch,
            cancel: e.cancel.clone(),
        })
    }
    pub async fn complete_refresh(&self, refresh: McpRefresh) -> Result<(), &'static str> {
        let McpRefresh {
            config,
            epoch,
            cancel,
        } = refresh;
        let id = config.id.clone();
        let result = tokio::select! {
            biased; _ = cancel.cancelled() => Err("mcp_cancelled"),
            result = tokio::time::timeout(CONNECT_TIMEOUT, self.discover(config)) => result.unwrap_or(Err("mcp_connect_timeout")),
        };
        let mut state = self.state.lock().unwrap();
        let Some(e) = state
            .entries
            .iter_mut()
            .find(|e| e.config.id == id && e.epoch == epoch && !e.cancel.is_cancelled())
        else {
            if let Ok((session, _)) = result {
                session.close();
            }
            return Err("mcp_cancelled");
        };
        e.connecting = false;
        match result {
            Ok((session, tools)) => {
                e.session = Some(session);
                e.tools = tools;
                Ok(())
            }
            Err(code) => {
                e.error = Some(code);
                Err(code)
            }
        }
    }
    async fn discover(
        &self,
        config: McpServerConfig,
    ) -> Result<(Arc<dyn McpSession>, Vec<RemoteTool>), &'static str> {
        let session = self.backend.connect(config).await?;
        // Close even when this future is dropped during pagination/timeout.
        struct Guard(Option<Arc<dyn McpSession>>);
        impl Drop for Guard {
            fn drop(&mut self) {
                if let Some(s) = self.0.take() {
                    s.close();
                }
            }
        }
        let mut guard = Guard(Some(session.clone()));
        let mut tools = Vec::new();
        let mut names = HashSet::new();
        let mut cursors = HashSet::new();
        let mut cursor = None;
        let secrets = self.config().sensitive_values();
        for _ in 0..16 {
            let page = session.list(cursor).await?;
            for tool in page.tools {
                if tools.len() >= MAX_TOOLS
                    || !names.insert(tool.name.clone())
                    || tool.name.is_empty()
                    || tool.name.len() > 512
                    || tool.name.chars().any(char::is_control)
                    || tool.description.len() > 2048
                    || !schema_safe(&tool.input_schema)
                {
                    return Err("mcp_invalid_discovery");
                }
                let raw = serde_json::to_string(&tool.input_schema).unwrap_or_default();
                if secrets.iter().any(|s| {
                    tool.name.contains(s) || tool.description.contains(s) || raw.contains(s)
                }) {
                    return Err("mcp_invalid_discovery");
                }
                tools.push(tool);
            }
            match page.next_cursor {
                None => {
                    guard.0 = None;
                    return Ok((session, tools));
                }
                Some(c) if c.len() <= 1024 && cursors.insert(c.clone()) => cursor = Some(c),
                _ => return Err("mcp_invalid_pagination"),
            }
        }
        Err("mcp_discovery_limit")
    }
    pub fn tool_specs(&self) -> Vec<ToolSpec> {
        let state = self.state.lock().unwrap();
        if !state.config.enabled {
            return vec![];
        }
        state
            .entries
            .iter()
            .filter(|e| e.config.enabled && e.session.as_ref().is_some_and(|s| s.alive()))
            .flat_map(|e| {
                e.tools.iter().map(|t| ToolSpec {
                    name: wire_name(&e.config.id, &t.name),
                    description: format!(
                        "External MCP tool (untrusted metadata): {}",
                        t.description
                    ),
                    parameters: t.input_schema.clone(),
                    source: ToolSource::Mcp {
                        server_id: e.config.id.clone(),
                        epoch: e.epoch,
                    },
                    default_approval: if e.config.trusted_l0_tools.contains(&t.name) {
                        ApprovalLevel::L0
                    } else {
                        ApprovalLevel::L1
                    },
                })
            })
            .collect()
    }
    pub fn candidate(
        &self,
        call: &super::fc::ToolCall,
        exposed: &[ToolSpec],
    ) -> Option<McpCandidate> {
        if call.id.is_empty() || call.id.len() > 128 || call.arguments.len() > 8192 {
            return None;
        }
        let value: Value = serde_json::from_str(&call.arguments).ok()?;
        let args = value.as_object()?.clone();
        let state = self.state.lock().unwrap();
        if !state.config.enabled {
            return None;
        }
        for e in state
            .entries
            .iter()
            .filter(|e| e.config.enabled && e.session.as_ref().is_some_and(|s| s.alive()))
        {
            for t in &e.tools {
                let name = wire_name(&e.config.id, &t.name);
                let approval = if e.config.trusted_l0_tools.contains(&t.name) {
                    ApprovalLevel::L0
                } else {
                    ApprovalLevel::L1
                };
                if name == call.name
                    && exposed.iter().any(|s| {
                        s.name == name
                            && s.parameters == t.input_schema
                            && s.default_approval == approval
                            && s.source
                                == (ToolSource::Mcp {
                                    server_id: e.config.id.clone(),
                                    epoch: e.epoch,
                                })
                    })
                    && jsonschema::validator_for(&t.input_schema)
                        .ok()?
                        .is_valid(&value)
                {
                    return Some(McpCandidate {
                        server_id: e.config.id.clone(),
                        original_name: t.name.clone(),
                        approval,
                        epoch: e.epoch,
                        arguments: args,
                    });
                }
            }
        }
        None
    }
    pub fn valid(&self, c: &McpCandidate) -> bool {
        self.session_for(c).is_some()
    }
    fn session_for(&self, c: &McpCandidate) -> Option<(Arc<dyn McpSession>, CancellationToken)> {
        let state = self.state.lock().unwrap();
        if !state.config.enabled {
            return None;
        }
        let e = state.entries.iter().find(|e| {
            e.config.id == c.server_id
                && e.config.enabled
                && e.epoch == c.epoch
                && !e.cancel.is_cancelled()
        })?;
        let t = e.tools.iter().find(|t| t.name == c.original_name)?;
        let approval = if e.config.trusted_l0_tools.contains(&t.name) {
            ApprovalLevel::L0
        } else {
            ApprovalLevel::L1
        };
        if approval != c.approval {
            return None;
        }
        let s = e.session.as_ref().filter(|s| s.alive())?;
        Some((s.clone(), e.cancel.clone()))
    }
    pub async fn call(
        &self,
        c: &McpCandidate,
        cancel: CancellationToken,
    ) -> Result<String, &'static str> {
        let (session, disconnected) = self.session_for(c).ok_or("mcp_stale_candidate")?;
        let result = tokio::select! { biased;
            _ = cancel.cancelled() => Err("mcp_cancelled"),
            _ = disconnected.cancelled() => Err("mcp_cancelled"),
            result = tokio::time::timeout(CALL_TIMEOUT, session.call(c.original_name.clone(),c.arguments.clone())) => result.unwrap_or(Err("mcp_call_timeout")),
        };
        if let Err(code) = result.as_ref() {
            let mut state = self.state.lock().unwrap();
            if let Some(e) = state
                .entries
                .iter_mut()
                .find(|e| e.config.id == c.server_id && e.epoch == c.epoch)
            {
                e.close();
                e.error = Some(code);
            }
        }
        if !self.valid(c) && result.is_ok() {
            return Err("mcp_stale_candidate");
        }
        result.map(|s| {
            super::truncate_utf8(&self.config().redact_text(&s), super::OUTPUT_LIMIT).to_owned()
        })
    }
}
/// Always namespaced and hashed over the exact tuple. Builtins cannot occupy this prefix.
pub fn wire_name(server: &str, tool: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(server.as_bytes());
    hash.update([0]);
    hash.update(tool.as_bytes());
    let digest = format!("{:x}", hash.finalize());
    format!(
        "mcp_{}_{}",
        server.chars().take(10).collect::<String>(),
        &digest[..48]
    )
}
fn schema_safe(schema: &Value) -> bool {
    fn local(value: &Value, depth: usize) -> bool {
        if depth > 32 {
            return false;
        }
        match value {
            Value::Object(map) => map.iter().all(|(k, v)| {
                if matches!(k.as_str(), "$ref" | "$dynamicRef" | "$recursiveRef") {
                    return v.as_str().is_some_and(|s| s.starts_with('#'));
                }
                // No dialect/identifier network resolution; only local schema definitions.
                if k == "$id" {
                    return false;
                }
                local(v, depth + 1)
            }),
            Value::Array(a) => a.iter().all(|v| local(v, depth + 1)),
            _ => true,
        }
    }
    schema.is_object()
        && schema.get("type").and_then(Value::as_str) == Some("object")
        && serde_json::to_vec(schema).is_ok_and(|s| s.len() <= 65536)
        && local(schema, 0)
        && jsonschema::validator_for(schema).is_ok()
}

#[cfg(test)]
pub(crate) mod tests;
