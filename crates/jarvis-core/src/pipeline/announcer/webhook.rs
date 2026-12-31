//! 本机回环 Webhook：仅绑定 127.0.0.1，强随机 Bearer 凭据，严格校验 Host/Origin、
//! 请求体上限、event_id/nonce 防重放与限流，禁止传文件路径或执行动作。
//! 受总开关 `enabled` 联动控制、支持按代次停服/热更新令牌、bind_failed 指数退避防忙等。
use super::*;
use crate::pipeline::JarvisRuntime;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use std::collections::{HashMap, VecDeque};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

pub const WEBHOOK_PATH: &str = "/v1/announcer/event";
pub const MAX_BODY_BYTES: usize = 16 * 1024;
const REPLAY_TTL_MS: i64 = 300_000;
const RATE_WINDOW_MS: i64 = 10_000;
const RATE_MAX: usize = 30;
const MAX_SEEN: usize = 2048;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct WebhookPayload {
    event_id: String,
    source_id: String,
    category: String,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    turn_id: Option<String>,
    #[serde(default)]
    approval_id: Option<String>,
    #[serde(default)]
    project_hint: Option<String>,
    #[serde(default)]
    snippet: Option<String>,
    #[serde(default)]
    simulated: bool,
    #[serde(default)]
    nonce: Option<String>,
    #[serde(default)]
    expires_in_secs: Option<u32>,
}

/// 共享实时鉴权状态：由 `announcer_update_config` 提交时同步刷新，零 400ms 延迟窗口。
#[derive(Debug, Clone)]
pub(crate) struct LiveWebhookAuth {
    pub enabled: bool,
    pub token: String,
}

impl LiveWebhookAuth {
    pub(crate) fn from_config(cfg: &AnnouncerConfig) -> Self {
        Self {
            enabled: cfg.enabled && cfg.webhook_enabled,
            token: cfg.webhook_token.trim().to_string(),
        }
    }
}

struct WebhookShared {
    runtime: JarvisRuntime,
    live_auth: Arc<RwLock<LiveWebhookAuth>>,
    port: u16,
    seen: Mutex<HashMap<String, i64>>,
    rate: Mutex<VecDeque<i64>>,
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

fn valid_ident(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.chars().count() <= max
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

const FORBIDDEN_KEYS: &[&str] = &[
    "path", "file", "files", "file_path", "filepath", "action", "actions", "command", "cmd",
    "exec", "execute", "script", "shell", "url", "uri", "args", "arguments", "program", "open",
];

fn has_forbidden_keys(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(map) => map.iter().any(|(k, v)| {
            FORBIDDEN_KEYS.contains(&k.to_ascii_lowercase().as_str()) || has_forbidden_keys(v)
        }),
        serde_json::Value::Array(items) => items.iter().any(has_forbidden_keys),
        _ => false,
    }
}

fn text(status: StatusCode, body: &'static str) -> Response {
    (status, body).into_response()
}

fn check_host_and_origin(headers: &HeaderMap, port: u16) -> Result<(), &'static str> {
    let hosts: Vec<_> = headers.get_all(axum::http::header::HOST).iter().collect();
    if hosts.len() != 1 {
        return Err("bad_host");
    }
    let Ok(host_raw) = hosts[0].to_str() else {
        return Err("bad_host");
    };
    let host = host_raw.trim().to_ascii_lowercase();
    if host != format!("127.0.0.1:{port}") && host != format!("localhost:{port}") {
        return Err("bad_host");
    }

    let origins: Vec<_> = headers.get_all(axum::http::header::ORIGIN).iter().collect();
    if origins.len() > 1 {
        return Err("bad_origin");
    }
    if let Some(origin_hdr) = origins.first() {
        // 含非 ASCII/无效 UTF-8 字节的异常 Origin 必须直接拒绝，绝不可跳过校验。
        let Ok(origin_raw) = origin_hdr.to_str() else {
            return Err("bad_origin");
        };
        let origin = origin_raw.trim().to_ascii_lowercase();
        if origin != format!("http://127.0.0.1:{port}")
            && origin != format!("http://localhost:{port}")
        {
            return Err("bad_origin");
        }
    }
    Ok(())
}

async fn handle_event(
    State(shared): State<Arc<WebhookShared>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    if let Err(code) = check_host_and_origin(&headers, shared.port) {
        return text(StatusCode::FORBIDDEN, code);
    }
    let auth = shared
        .live_auth
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if !auth.enabled {
        return text(StatusCode::FORBIDDEN, "webhook_disabled");
    }
    if !config::is_valid_webhook_token(&auth.token) {
        return text(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let expected = format!("Bearer {}", auth.token);
    let auth_headers: Vec<_> = headers
        .get_all(axum::http::header::AUTHORIZATION)
        .iter()
        .collect();
    let authorized = auth_headers.len() == 1
        && auth_headers[0]
            .to_str()
            .ok()
            .is_some_and(|got| constant_time_eq(got.as_bytes(), expected.as_bytes()));
    if !authorized {
        return text(StatusCode::UNAUTHORIZED, "unauthorized");
    }
    let now = now_ms();
    // 限流。
    {
        let mut rate = shared.rate.lock().unwrap_or_else(|e| e.into_inner());
        while rate
            .front()
            .is_some_and(|t| now.saturating_sub(*t) > RATE_WINDOW_MS)
        {
            rate.pop_front();
        }
        if rate.len() >= RATE_MAX {
            return text(StatusCode::TOO_MANY_REQUESTS, "rate_limited");
        }
        rate.push_back(now);
    }
    let raw: serde_json::Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(_) => return text(StatusCode::BAD_REQUEST, "bad_json"),
    };
    if has_forbidden_keys(&raw) {
        return text(StatusCode::BAD_REQUEST, "forbidden_field");
    }
    let payload: WebhookPayload = match serde_json::from_value(raw) {
        Ok(p) => p,
        Err(_) => return text(StatusCode::BAD_REQUEST, "bad_payload"),
    };
    if !valid_ident(&payload.event_id, 96) || !valid_ident(&payload.source_id, 32) {
        return text(StatusCode::BAD_REQUEST, "bad_ident");
    }
    if payload.nonce.as_deref().is_some_and(|n| !valid_ident(n, 96)) {
        return text(StatusCode::BAD_REQUEST, "bad_nonce");
    }
    let Some(category) = AnnouncerCategory::parse(&payload.category) else {
        return text(StatusCode::BAD_REQUEST, "bad_category");
    };
    // 防重放：event_id + nonce 在 5 分钟内只能使用一次。
    {
        let mut seen = shared.seen.lock().unwrap_or_else(|e| e.into_inner());
        seen.retain(|_, exp| *exp > now);
        if seen.len() >= MAX_SEEN {
            return text(StatusCode::TOO_MANY_REQUESTS, "replay_cache_full");
        }
        let key = format!(
            "{}|{}",
            payload.event_id,
            payload.nonce.as_deref().unwrap_or("")
        );
        if seen.contains_key(&key) {
            return text(StatusCode::CONFLICT, "replay");
        }
        seen.insert(key, now.saturating_add(REPLAY_TTL_MS));
    }
    let ttl_ms = shared.runtime.announcer_ttl_ms();
    let expire_cap = payload
        .expires_in_secs
        .map(|s| i64::from(s.clamp(10, 600)) * 1000)
        .unwrap_or(ttl_ms);
    let event = AnnouncerEvent {
        source_kind: "webhook".into(),
        source_id: payload.source_id.clone(),
        event_id: payload.event_id.clone(),
        session_id: payload.session_id.filter(|s| !s.is_empty()),
        turn_id: payload.turn_id.filter(|s| !s.is_empty()),
        approval_id: payload.approval_id.filter(|s| !s.is_empty()),
        category,
        created_at_ms: now,
        expires_at_ms: now.saturating_add(ttl_ms.min(expire_cap)),
        project_hint: payload
            .project_hint
            .and_then(|p| phrase::sanitize_snippet(&p, 24)),
        sanitized_snippet: payload
            .snippet
            .as_deref()
            .and_then(|s| phrase::sanitize_snippet(s, phrase::MAX_SNIPPET_CHARS)),
        simulated: payload.simulated,
    };
    let queued = shared.runtime.ingest_announcer_event(event).await;
    (
        StatusCode::OK,
        Json(serde_json::json!({"ok": true, "queued": queued})),
    )
        .into_response()
}

/// 启动一个绑定 127.0.0.1 的 Webhook 服务，直接挂接共享实时鉴权槽（提交即生效，零 400ms 延迟）。
pub(crate) async fn start_with_live_auth(
    port: u16,
    live_auth: Arc<RwLock<LiveWebhookAuth>>,
    runtime: JarvisRuntime,
) -> Result<(u16, tokio::sync::oneshot::Sender<()>), String> {
    {
        let auth = live_auth.read().unwrap_or_else(|e| e.into_inner());
        if !config::is_valid_webhook_token(&auth.token) {
            return Err("weak_token".into());
        }
    }
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|e| format!("bind_failed: {e}"))?;
    let actual_port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let shared = Arc::new(WebhookShared {
        runtime,
        live_auth,
        port: actual_port,
        seen: Mutex::new(HashMap::new()),
        rate: Mutex::new(VecDeque::new()),
    });
    let app = Router::new()
        .route(WEBHOOK_PATH, post(handle_event))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(shared);
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async move {
                let _ = rx.await;
            })
            .await;
    });
    Ok((actual_port, tx))
}

/// 兼容便捷启动入口（直接共享 runtime 的实时鉴权槽）。
pub async fn start(
    port: u16,
    token: String,
    runtime: JarvisRuntime,
) -> Result<(u16, tokio::sync::oneshot::Sender<()>), String> {
    let live_auth = runtime.announcer_webhook_live_auth();
    {
        let mut guard = live_auth.write().unwrap_or_else(|e| e.into_inner());
        guard.enabled = true;
        guard.token = token;
    }
    start_with_live_auth(port, live_auth, runtime).await
}

fn stopped_status(
    master_enabled: bool,
    webhook_enabled: bool,
    port: u16,
    token: &str,
    bind_err: Option<String>,
) -> WebhookStatus {
    let token_trimmed = token.trim();
    let token_configured = !token_trimmed.is_empty();
    let last_error = if let Some(err) = bind_err {
        Some(err)
    } else if master_enabled && webhook_enabled {
        if !token_configured {
            Some("missing_token".into())
        } else if !config::is_valid_webhook_token(token_trimmed) {
            Some("weak_token".into())
        } else if port == 0 {
            Some("invalid_port".into())
        } else {
            None
        }
    } else {
        None
    };
    WebhookStatus {
        enabled: webhook_enabled,
        running: false,
        port,
        url: if port != 0 {
            format!("http://127.0.0.1:{port}{WEBHOOK_PATH}")
        } else {
            String::new()
        },
        token_configured,
        last_error,
    }
}

struct RunningServer {
    port: u16,
    actual_port: u16,
    shutdown: tokio::sync::oneshot::Sender<()>,
}

struct BindFailureBackoff {
    port: u16,
    revision: u64,
    attempts: u32,
    next_retry: Instant,
    last_error: String,
}

/// 监督 Webhook：
/// - 联动播报官总开关 `enabled` 与 `webhook_enabled`；
/// - 无论是否启服，配置变更时始终同步刷新 `enabled`/`port`/`token_configured`/缺凭据提示 `last_error`；
/// - 同端口仅换凭据时原地热更新令牌；端口或开关变化时按代次优雅停服；
/// - `bind_failed` 采用指数退避（2s -> 30s），端口或配置变化立即重试，消除 400ms 忙等死循环。
pub(super) fn spawn_supervisor(rt: JarvisRuntime) {
    tokio::spawn(async move {
        let mut running: Option<RunningServer> = None;
        let mut failure: Option<BindFailureBackoff> = None;
        let mut last_status: Option<WebhookStatus> = None;
        let mut tick = tokio::time::interval(Duration::from_millis(400));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tick.tick().await;
            let (master_enabled, webhook_enabled, port, token, revision) =
                rt.announcer_webhook_config();
            let token_trimmed = token.trim().to_string();
            let want = master_enabled
                && webhook_enabled
                && port != 0
                && config::is_valid_webhook_token(&token_trimmed);

            if !want {
                if let Some(srv) = running.take() {
                    let _ = srv.shutdown.send(());
                }
                failure = None;
                let status =
                    stopped_status(master_enabled, webhook_enabled, port, &token_trimmed, None);
                if last_status.as_ref() != Some(&status) {
                    last_status = Some(status.clone());
                    rt.announcer_set_webhook_status(status).await;
                }
                continue;
            }

            // 已在目标端口运行：实时鉴权槽已由 announcer_update_config 同步更新，无需停服重绑。
            if let Some(srv) = running.as_ref() {
                if srv.port == port {
                    let status = WebhookStatus {
                        enabled: true,
                        running: true,
                        port: srv.actual_port,
                        url: format!("http://127.0.0.1:{}{WEBHOOK_PATH}", srv.actual_port),
                        token_configured: true,
                        last_error: None,
                    };
                    if last_status.as_ref() != Some(&status) {
                        last_status = Some(status.clone());
                        rt.announcer_set_webhook_status(status).await;
                    }
                    continue;
                } else {
                    let old = running.take().unwrap();
                    let _ = old.shutdown.send(());
                    failure = None;
                }
            }

            // 失败退避：同端口同 revision 下等待退避到期，绝不每 400ms 忙等重绑。
            if let Some(ref f) = failure {
                if f.port == port && f.revision == revision && Instant::now() < f.next_retry {
                    let status = stopped_status(
                        master_enabled,
                        webhook_enabled,
                        port,
                        &token_trimmed,
                        Some(f.last_error.clone()),
                    );
                    if last_status.as_ref() != Some(&status) {
                        last_status = Some(status.clone());
                        rt.announcer_set_webhook_status(status).await;
                    }
                    continue;
                }
            }

            match start_with_live_auth(port, rt.announcer_webhook_live_auth(), rt.clone()).await {
                Ok((actual_port, shutdown)) => {
                    failure = None;
                    let status = WebhookStatus {
                        enabled: true,
                        running: true,
                        port: actual_port,
                        url: format!("http://127.0.0.1:{actual_port}{WEBHOOK_PATH}"),
                        token_configured: true,
                        last_error: None,
                    };
                    running = Some(RunningServer {
                        port,
                        actual_port,
                        shutdown,
                    });
                    if last_status.as_ref() != Some(&status) {
                        last_status = Some(status.clone());
                        rt.announcer_set_webhook_status(status).await;
                    }
                }
                Err(err) => {
                    let attempts = failure
                        .as_ref()
                        .filter(|f| f.port == port && f.revision == revision)
                        .map_or(1, |f| f.attempts.saturating_add(1));
                    let delay_secs = (2u64 << attempts.saturating_sub(1).min(4)).min(30);
                    failure = Some(BindFailureBackoff {
                        port,
                        revision,
                        attempts,
                        next_retry: Instant::now() + Duration::from_secs(delay_secs),
                        last_error: err.clone(),
                    });
                    let status = stopped_status(
                        master_enabled,
                        webhook_enabled,
                        port,
                        &token_trimmed,
                        Some(err),
                    );
                    if last_status.as_ref() != Some(&status) {
                        last_status = Some(status.clone());
                        rt.announcer_set_webhook_status(status).await;
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn fixture() -> (
        JarvisRuntime,
        u16,
        String,
        tokio::sync::oneshot::Sender<()>,
    ) {
        let rt = JarvisRuntime::new_synthetic();
        {
            let mut s = rt.state.write().await;
            s.running = true;
        }
        let token = "test-webhook-token-123456".to_string();
        rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
            expected_revision: 0,
            patch: serde_json::json!({
                "enabled": true,
                "desktop_mode_enabled": true,
                "webhook_enabled": true,
                "webhook_token": token,
            }),
        })
        .await
        .unwrap();
        let (port, tx) = start_with_live_auth(0, rt.announcer_webhook_live_auth(), rt.clone())
            .await
            .unwrap();
        (rt, port, token, tx)
    }

    async fn post(port: u16, token: &str, body: &str) -> (reqwest::StatusCode, String) {
        let client = reqwest::Client::new();
        let resp = client
            .post(format!("http://127.0.0.1:{port}{WEBHOOK_PATH}"))
            .bearer_auth(token)
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        let status = resp.status();
        (status, resp.text().await.unwrap_or_default())
    }

    #[tokio::test]
    async fn webhook_rejects_bad_auth_origin_fields_replay_rate_and_syncs_token_immediately() {
        let (rt, port, token, tx) = fixture().await;
        let good = serde_json::json!({
            "event_id":"evt-1","source_id":"dsh","category":"task_done","snippet":"任务完成 验证码 123456"
        })
        .to_string();
        // 弱令牌无法启服。
        assert!(start(0, "too-short".into(), JarvisRuntime::new_synthetic()).await.is_err());
        // 错误凭据。
        let (status, _) = post(port, "wrong-token-12345678", &good).await;
        assert_eq!(status, reqwest::StatusCode::UNAUTHORIZED);
        // 恶意字段：文件路径 / 执行动作。
        let malicious = serde_json::json!({"event_id":"evt-2","source_id":"dsh","category":"task_done","path":"C:\\Windows\\System32"}).to_string();
        let (status, body) = post(port, &token, &malicious).await;
        assert_eq!(status, reqwest::StatusCode::BAD_REQUEST);
        assert!(body.contains("forbidden_field"));
        let exec = serde_json::json!({"event_id":"evt-3","source_id":"dsh","category":"task_done","action":"run"}).to_string();
        let (status, _) = post(port, &token, &exec).await;
        assert_eq!(status, reqwest::StatusCode::BAD_REQUEST);
        // 非回环 Origin 拒绝。
        let client = reqwest::Client::new();
        let resp = client
            .post(format!("http://127.0.0.1:{port}{WEBHOOK_PATH}"))
            .bearer_auth(&token)
            .header("origin", "https://evil.example")
            .body(good.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), reqwest::StatusCode::FORBIDDEN);
        // 异常非 ASCII Origin 拒绝（不能跳过校验）。
        let mut bad_headers = HeaderMap::new();
        bad_headers.insert(
            axum::http::header::HOST,
            axum::http::HeaderValue::from_str(&format!("127.0.0.1:{port}")).unwrap(),
        );
        bad_headers.insert(
            axum::http::header::ORIGIN,
            axum::http::HeaderValue::from_bytes(&[0xFF, 0xFE]).unwrap(),
        );
        assert_eq!(check_host_and_origin(&bad_headers, port), Err("bad_origin"));

        // 正常入队，重放 409。
        let (status, body) = post(port, &token, &good).await;
        assert_eq!(status, reqwest::StatusCode::OK, "{body}");
        assert!(body.contains("\"queued\":true"));
        let (status, body) = post(port, &token, &good).await;
        assert_eq!(status, reqwest::StatusCode::CONFLICT);
        assert!(body.contains("replay"));
        // 入库事件已脱敏且不带原文验证码。
        let history = rt.announcer_history_snapshot();
        let item = history.first().unwrap();
        assert!(!item.summary.contains("123456"), "{}", item.summary);

        // P1-5：通过 AnnouncerUpdateConfig 提交新令牌后零延迟立即生效，无 400ms 窗口！
        let rotated = "rotated-webhook-token-987654321".to_string();
        rt.handle_command(CoreCommand::AnnouncerUpdateConfig {
            expected_revision: 1,
            patch: serde_json::json!({"webhook_token": rotated}),
        })
        .await
        .unwrap();
        let next_ev = serde_json::json!({"event_id":"evt-rot","source_id":"dsh","category":"task_done"}).to_string();
        // 不 sleep，提交完成立刻发旧令牌必须 401。
        let (status, _) = post(port, &token, &next_ev).await;
        assert_eq!(status, reqwest::StatusCode::UNAUTHORIZED, "旧令牌在配置提交后必须零延迟失效");
        let (status, _) = post(port, &rotated, &next_ev).await;
        assert_eq!(status, reqwest::StatusCode::OK);

        // 限流：超过 30 次/10s 返回 429。
        let mut got_429 = false;
        for i in 0..40 {
            let body = serde_json::json!({"event_id":format!("evt-rate-{i}"),"source_id":"dsh","category":"system_notice"}).to_string();
            let (status, _) = post(port, &rotated, &body).await;
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                got_429 = true;
                break;
            }
        }
        assert!(got_429, "应当触发限流");
        let _ = tx.send(());
    }

    #[test]
    fn stopped_status_reports_missing_or_weak_token_when_enabled() {
        let missing = stopped_status(true, true, 18765, "", None);
        assert!(missing.enabled);
        assert!(!missing.running);
        assert!(!missing.token_configured);
        assert_eq!(missing.last_error.as_deref(), Some("missing_token"));

        let weak = stopped_status(true, true, 18765, "short", None);
        assert!(weak.token_configured);
        assert_eq!(weak.last_error.as_deref(), Some("weak_token"));

        // 总开关关闭时不报缺令牌错误。
        let master_off = stopped_status(false, true, 18765, "", None);
        assert!(!master_off.running);
        assert!(master_off.last_error.is_none());
    }
}
