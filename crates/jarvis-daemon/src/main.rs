use jarvis_core::{CoreCommand, JarvisRuntime, SnapshotStatus};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing::{info, warn};

const MAX_HTTP_REQ_BYTES: usize = 64 * 1024;

fn command_response(result: Result<SnapshotStatus, &'static str>) -> (u16, &'static str, String) {
    let body = result
        .and_then(|mut status| {
            status.pending_reminders.clear();
            status.continuity = None; status.dice=None;
            status.recent_qa.retain(|r| !r.id.starts_with("reminder-"));
            serde_json::to_string(&status).map_err(|_| "serialization_failed")
        });
    match body {
        Ok(json) => (200, "200 OK", json),
        Err(code) => (
            500,
            "500 Internal Server Error",
            serde_json::json!({ "error": code }).to_string(),
        ),
    }
}

pub async fn route_http_request(
    runtime: &JarvisRuntime,
    method: &str,
    path: &str,
    body: &str,
) -> (u16, &'static str, String) {
    let token = std::env::var("JARVIS_DAEMON_TOKEN")
        .ok()
        .filter(|t| !t.is_empty());
    route_authenticated(runtime, method, path, body, None, token.as_deref()).await
}

fn authorized(path: &str, authorization: Option<&str>, token: Option<&str>) -> bool {
    if path == "/health" {
        return true;
    }
    let Some(token) = token.filter(|t| !t.is_empty()) else {
        return true;
    };
    let Some(provided) = authorization.and_then(|a| a.strip_prefix("Bearer ")) else {
        return false;
    };
    // Compare without short-circuiting on token bytes. Never log credentials.
    let diff = provided
        .bytes()
        .zip(token.bytes())
        .fold(provided.len() ^ token.len(), |d, (a, b)| {
            d | (a ^ b) as usize
        });
    diff == 0
}

async fn route_authenticated(
    runtime: &JarvisRuntime,
    method: &str,
    path: &str,
    body: &str,
    authorization: Option<&str>,
    token: Option<&str>,
) -> (u16, &'static str, String) {
    if !authorized(path, authorization, token) {
        return (
            401,
            "401 Unauthorized",
            r#"{"error":"unauthorized"}"#.into(),
        );
    }
    if method.eq_ignore_ascii_case("OPTIONS") {
        return (204, "204 No Content", String::new());
    }

    match (method, path) {
        ("GET", "/health") => (
            200,
            "200 OK",
            r#"{"ok":true,"service":"jarvis-daemon","vram_mb":0}"#.to_string(),
        ),
        ("GET", "/status") => {
            command_response(runtime.handle_command(CoreCommand::GetSnapshotStatus).await)
        }
        ("POST", "/command") => match serde_json::from_str::<CoreCommand>(body) {
            Ok(CoreCommand::Dice(_) | CoreCommand::Continuity { .. }) => (403, "403 Forbidden", r#"{"error":"desktop_only"}"#.into()),
            Ok(cmd) => command_response(runtime.handle_command(cmd).await),
            Err(_) => (
                400,
                "400 Bad Request",
                r#"{"error":"invalid_command"}"#.into(),
            ),
        },
        ("POST", "/callback/agent-result") => {
            let callback = match serde_json::from_str::<jarvis_core::tools::AgentCallback>(body) {
                Ok(callback) => callback,
                Err(_) => {
                    return (
                        400,
                        "400 Bad Request",
                        r#"{"error":"invalid_callback"}"#.into(),
                    );
                }
            };
            match runtime.accept_agent_callback(callback).await {
                Ok(accepted) => (
                    200,
                    "200 OK",
                    serde_json::json!({"accepted": accepted}).to_string(),
                ),
                Err(code) => (
                    409,
                    "409 Conflict",
                    serde_json::json!({"error": code}).to_string(),
                ),
            }
        }
        _ => (404, "404 Not Found", r#"{"error":"not found"}"#.to_string()),
    }
}

fn parse_http_frame(raw: &[u8]) -> Option<(&str, &str, &str, Option<&str>)> {
    let text = std::str::from_utf8(raw).ok()?;
    let (head, body) = match text.find("\r\n\r\n") {
        Some(idx) => (&text[..idx], &text[idx + 4..]),
        None => (text, ""),
    };
    let first_line = head.lines().next()?;
    let mut parts = first_line.split_whitespace();
    let method = parts.next()?;
    let path = parts.next()?.split('?').next()?;
    let mut authorization = None;
    for line in head.lines().skip(1) {
        let (key, value) = line.split_once(':')?;
        if key.eq_ignore_ascii_case("authorization") {
            if authorization.is_some() {
                return None;
            }
            authorization = Some(value.trim());
        }
    }
    Some((method, path, body, authorization))
}

async fn read_http_frame<R: tokio::io::AsyncRead + Unpin>(stream: &mut R) -> Option<Vec<u8>> {
    let mut raw = Vec::new();
    loop {
        let mut chunk = [0u8; 4096];
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&chunk[..n]);
        if raw.len() > MAX_HTTP_REQ_BYTES {
            return None;
        }
        if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = std::str::from_utf8(&raw[..end]).ok()?;
            let mut length = None;
            for line in head.lines().skip(1) {
                let (name, value) = line.split_once(':')?;
                if name.eq_ignore_ascii_case("transfer-encoding") {
                    return None;
                }
                if name.eq_ignore_ascii_case("content-length") {
                    if length.is_some() {
                        return None;
                    }
                    length = Some(value.trim().parse::<usize>().ok()?);
                }
            }
            let expected = (end + 4).checked_add(length.unwrap_or(0))?;
            if expected > MAX_HTTP_REQ_BYTES {
                return None;
            }
            if raw.len() >= expected {
                raw.truncate(expected);
                return Some(raw);
            }
        }
    }
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt::init();
    let runtime = JarvisRuntime::new();
    runtime.spawn_background_tasks().await;
    let token = std::env::var("JARVIS_DAEMON_TOKEN")
        .ok()
        .filter(|t| !t.is_empty());

    let addr =
        std::env::var("JARVIS_DAEMON_ADDR").unwrap_or_else(|_| "127.0.0.1:17420".to_string());
    let listener = match TcpListener::bind(&addr).await {
        Ok(l) => l,
        Err(err) => {
            warn!("failed to bind {addr}: {err}");
            return;
        }
    };

    info!(
        listen_addr = %addr,
        "jarvis-daemon headless HTTP JSON plugin host listening (GET /health, GET /status, POST /command)"
    );

    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            continue;
        };
        let rt = runtime.clone();
        let token = token.clone();
        tokio::spawn(async move {
            let raw = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                read_http_frame(&mut stream),
            )
            .await
            .ok()
            .flatten();
            let (status_line, body) = match raw.as_deref().and_then(parse_http_frame) {
                Some((method, path, req_body, authorization)) => {
                    let (_, line, resp) = route_authenticated(
                        &rt,
                        method,
                        path,
                        req_body,
                        authorization,
                        token.as_deref(),
                    )
                    .await;
                    (line, resp)
                }
                None => (
                    "400 Bad Request",
                    r#"{"error":"malformed HTTP"}"#.to_string(),
                ),
            };
            let reply = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json; charset=utf-8\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type, Authorization\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes()).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reminder_data_is_local_to_the_desktop() {
        let rt = JarvisRuntime::new_synthetic();
        let mut snapshot = rt.handle_command(CoreCommand::GetSnapshotStatus).await.unwrap();
        snapshot.pending_reminders.push(jarvis_core::protocol::PendingReminder {
            id: "private-id".into(), kind: "user_promise".into(),
            text: "private-text".into(), due_at_ms: 60_000,
        });
        snapshot.recent_qa.push(serde_json::from_value(serde_json::json!({
            "id":"reminder-request-1","timestamp_ms":1,"question":"本地提醒请求",
            "answer":"private-text","evidence_sources":[],"first_token_ms":0,"refused":false
        })).unwrap());
        let (code, _, body) = command_response(Ok(snapshot));
        assert_eq!(code, 200);
        assert!(!body.contains("private-text") && !body.contains("private-id"));
    }

    #[tokio::test]
    async fn routes_health_and_command_requests() {
        let rt = JarvisRuntime::new_synthetic();
        let (code, _, health) = route_authenticated(&rt, "GET", "/health", "", None, None).await;
        assert_eq!(code, 200);
        assert!(health.contains("jarvis-daemon"));

        let (code, _, status) = route_authenticated(
            &rt,
            "POST",
            "/command",
            r#"{"cmd":"list_agent_tasks"}"#,
            None,
            None,
        )
        .await;
        assert_eq!(code, 200);
        assert!(status.contains(r#""running":false"#));
        let (_, _, failure) = command_response(Err("mic_unavailable"));
        assert_eq!(failure, r#"{"error":"mic_unavailable"}"#);
    }

    #[tokio::test]
    async fn token_guards_every_sensitive_route_and_callback_is_controlled() {
        let rt = JarvisRuntime::new_synthetic();
        for path in [
            "/status",
            "/command",
            "/callback/agent-result",
            "/callback/unknown",
        ] {
            for auth in [None, Some("Bearer wrong"), Some("Basic secret")] {
                assert_eq!(
                    route_authenticated(&rt, "POST", path, "{}", auth, Some("secret"))
                        .await
                        .0,
                    401
                );
            }
        }
        assert_eq!(
            route_authenticated(&rt, "GET", "/health", "", None, Some("secret"))
                .await
                .0,
            200
        );
        assert!(authorized("/status", Some("Bearer secret"), Some("secret")));
        let result = route_authenticated(
            &rt,
            "POST",
            "/callback/agent-result",
            r#"{"task_id":"unknown","output":"private raw output"}"#,
            Some("Bearer secret"),
            Some("secret"),
        )
        .await;
        assert_eq!(result.0, 409);
        assert!(!result.2.contains("private"));
        assert_eq!(
            route_authenticated(
                &rt,
                "POST",
                "/callback/agent-result",
                r#"{"task_id":"a","output":"x","cmd":"start_session"}"#,
                None,
                None
            )
            .await
            .0,
            400
        );
    }

    #[tokio::test]
    async fn split_frames_and_duplicate_auth_are_rejected_safely() {
        let (mut write, mut read) = tokio::io::duplex(4096);
        let task = tokio::spawn(async move {
            write.write_all(b"POST /command HTTP/1.1\r\nContent-Length: 2\r\nAuthorization: Bearer secret\r\n\r\n{").await.unwrap();
            tokio::task::yield_now().await;
            write.write_all(b"}").await.unwrap();
        });
        let raw = read_http_frame(&mut read).await.unwrap();
        task.await.unwrap();
        let (_, _, body, auth) = parse_http_frame(&raw).unwrap();
        assert_eq!(body, "{}");
        assert_eq!(auth, Some("Bearer secret"));
        assert!(
            parse_http_frame(
                b"GET /status HTTP/1.1\r\nAuthorization: a\r\nauthorization: b\r\n\r\n"
            )
            .is_none()
        );
    }

    #[tokio::test]
    async fn approved_existing_task_accepts_one_callback_without_output_in_status() {
        use jarvis_core::tools::*;
        use std::sync::{Arc, atomic::AtomicBool};
        struct Fake;
        impl ToolExecutor for Fake {
            fn execute(
                &self,
                _: Invocation,
                _: Arc<AtomicBool>,
                _: std::time::Duration,
            ) -> ExecutionFuture {
                Box::pin(async {
                    ExecutionResult {
                        state: TaskState::Succeeded,
                        output: b"synthetic send receipt".to_vec(),
                    }
                })
            }
        }
        let dir = std::env::temp_dir().join(format!(
            "gamemate-daemon-fixture-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("orca.exe"), []).unwrap();
        let registry = ToolRegistry::from_path(&std::env::join_paths([&dir]).unwrap());
        let rt = JarvisRuntime::with_synthetic_tools(registry, Arc::new(Fake));
        let (_, _, body) = route_authenticated(
            &rt,
            "POST",
            "/command",
            r#"{"cmd":"dispatch_external_agent","payload":{"agent":"orca","task":"检查合成任务"}}"#,
            Some("Bearer fixture"),
            Some("fixture"),
        )
        .await;
        let snapshot: SnapshotStatus = serde_json::from_str(&body).unwrap();
        let id = snapshot.pending_tool_approval.unwrap().task_id;
        // A callback cannot approve a pending task.
        let callback = serde_json::json!({"task_id":id,"output":"RAW_SECRET_SENTINEL ".repeat(100),"success":true}).to_string();
        assert_eq!(
            route_authenticated(
                &rt,
                "POST",
                "/callback/agent-result",
                &callback,
                Some("Bearer fixture"),
                Some("fixture")
            )
            .await
            .0,
            409
        );
        rt.handle_command(CoreCommand::ResolveToolApproval {
            task_id: id.clone(),
            accept: true,
        })
        .await
        .unwrap();
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
        let first = route_authenticated(
            &rt,
            "POST",
            "/callback/agent-result",
            &callback,
            Some("Bearer fixture"),
            Some("fixture"),
        )
        .await;
        assert_eq!(first.0, 200);
        assert!(first.2.contains("true"));
        let second = route_authenticated(
            &rt,
            "POST",
            "/callback/agent-result",
            &callback,
            Some("Bearer fixture"),
            Some("fixture"),
        )
        .await;
        assert!(second.2.contains("false"));
        let (_, _, status) = route_authenticated(
            &rt,
            "GET",
            "/status",
            "",
            Some("Bearer fixture"),
            Some("fixture"),
        )
        .await;
        assert!(!status.contains("RAW_SECRET_SENTINEL ".repeat(100).as_str()));
        assert!(!status.contains("synthetic send receipt"));
        std::fs::remove_file(dir.join("orca.exe")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
