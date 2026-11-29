use jarvis_core::{CoreCommand, JarvisRuntime, SnapshotStatus};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing::{info, warn};

const MAX_HTTP_REQ_BYTES: usize = 64 * 1024;

fn command_response(result: Result<SnapshotStatus, &'static str>) -> (u16, &'static str, String) {
    let body = result.and_then(|status| serde_json::to_string(&status).map_err(|_| "serialization_failed"));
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
    if method.eq_ignore_ascii_case("OPTIONS") {
        return (204, "204 No Content", String::new());
    }

    match (method, path) {
        ("GET", "/health") => (
            200,
            "200 OK",
            r#"{"ok":true,"service":"jarvis-daemon","vram_mb":0}"#.to_string(),
        ),
        ("GET", "/status") => command_response(runtime.handle_command(CoreCommand::GetSnapshotStatus).await),
        ("POST", "/command") => match serde_json::from_str::<CoreCommand>(body) {
            Ok(cmd) => command_response(runtime.handle_command(cmd).await),
            Err(e) => (
                400,
                "400 Bad Request",
                serde_json::json!({ "error": format!("invalid CoreCommand: {e}") }).to_string(),
            ),
        },
        _ => (404, "404 Not Found", r#"{"error":"not found"}"#.to_string()),
    }
}

fn parse_http_frame(raw: &[u8]) -> Option<(&str, &str, &str)> {
    let text = std::str::from_utf8(raw).ok()?;
    let (head, body) = match text.find("\r\n\r\n") {
        Some(idx) => (&text[..idx], &text[idx + 4..]),
        None => (text, ""),
    };
    let first_line = head.lines().next()?;
    let mut parts = first_line.split_whitespace();
    let method = parts.next()?;
    let path = parts.next()?.split('?').next()?;
    Some((method, path, body))
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt::init();
    let runtime = JarvisRuntime::new();
    runtime.spawn_background_tasks().await;

    let addr = std::env::var("JARVIS_DAEMON_ADDR").unwrap_or_else(|_| "127.0.0.1:17420".to_string());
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
        tokio::spawn(async move {
            let mut buf = vec![0u8; MAX_HTTP_REQ_BYTES];
            let Ok(n) = stream.read(&mut buf).await else {
                return;
            };
            if n == 0 {
                return;
            }
            let (status_line, body) = match parse_http_frame(&buf[..n]) {
                Some((method, path, req_body)) => {
                    let (_, line, resp) = route_http_request(&rt, method, path, req_body).await;
                    (line, resp)
                }
                None => ("400 Bad Request", r#"{"error":"malformed HTTP"}"#.to_string()),
            };
            let reply = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json; charset=utf-8\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Content-Type\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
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
    async fn routes_health_and_command_requests() {
        let rt = JarvisRuntime::new();
        let (code, _, health) = route_http_request(&rt, "GET", "/health", "").await;
        assert_eq!(code, 200);
        assert!(health.contains("jarvis-daemon"));

        let (code, _, status) =
            route_http_request(&rt, "POST", "/command", r#"{"cmd":"get_snapshot_status"}"#).await;
        assert_eq!(code, 200);
        assert!(status.contains(r#""running":false"#));
        let (_, _, failure) = command_response(Err("mic_unavailable"));
        assert_eq!(failure, r#"{"error":"mic_unavailable"}"#);
    }
}
