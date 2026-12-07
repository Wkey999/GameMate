//! Zero-dependency RFC 4648 Base64 encoder, HTTP URL parser, SSE delta parser,
//! and native Windows `WinHTTP` client (auto system proxy + Schannel TLS).

use serde_json::Value;

/// Bounded candidates, committed only after a trustworthy protocol terminator and HTTP EOF.
#[derive(Default)]
pub(crate) struct FcAccumulator {
    calls: std::collections::BTreeMap<u64, crate::tools::fc::ToolCall>,
    bad: bool,
    done: bool,
    finished: bool,
    pub(crate) present: bool,
}
impl FcAccumulator {
    pub(crate) fn invalidate(&mut self) {
        self.bad = true;
    }
    pub(crate) fn line(&mut self, line: &str) {
        let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
            return;
        };
        if data == "[DONE]" {
            self.done = true;
            return;
        }
        if self.done || data.len() > 128 * 1024 {
            self.bad = true;
            return;
        }
        let Ok(v) = serde_json::from_str::<Value>(data) else {
            self.bad = true;
            return;
        };
        let Some(choices) = v["choices"].as_array() else {
            self.bad = true;
            return;
        };
        // Empty choices is the optional final usage chunk.
        for choice in choices {
            if self.finished && choice["delta"].as_object().is_some_and(|d| !d.is_empty()) {
                self.bad = true;
            }
            if choice.get("index").is_some_and(|i| i.as_u64().is_none()) {
                self.bad = true;
            }
            if choice["index"].as_u64().unwrap_or(0) != 0 {
                continue;
            }
            if choice
                .get("finish_reason")
                .is_some_and(|r| !r.is_null() && !r.is_string())
            {
                self.bad = true;
            }
            if let Some(reason) = choice["finish_reason"].as_str() {
                self.finished = matches!(reason, "stop" | "tool_calls");
                if !self.finished {
                    self.bad = true;
                }
            }
            if let Some(calls) = choice["delta"].get("tool_calls") {
                self.present = true;
                let Some(calls) = calls.as_array() else {
                    self.bad = true;
                    continue;
                };
                for call in calls {
                    self.add(call, None);
                }
            }
        }
    }
    fn add(&mut self, value: &Value, index: Option<u64>) {
        let Some(index) = index.or_else(|| value["index"].as_u64()) else {
            self.bad = true;
            return;
        };
        if index >= 16 || value.get("type").is_some_and(|t| t != "function") {
            self.bad = true;
            return;
        }
        let call = self.calls.entry(index).or_default();
        for (key, target) in [("id", &mut call.id), ("name", &mut call.name)] {
            let v = if key == "name" {
                value["function"].get(key)
            } else {
                value.get(key)
            };
            if let Some(v) = v {
                let Some(s) = v.as_str() else {
                    self.bad = true;
                    continue;
                };
                if s.len() > 128 || (!target.is_empty() && target != s) {
                    self.bad = true;
                } else if target.is_empty() {
                    target.push_str(s);
                }
            }
        }
        if let Some(v) = value["function"].get("arguments") {
            if let Some(s) = v.as_str() {
                if call.arguments.len().saturating_add(s.len()) > 8192 {
                    self.bad = true;
                } else {
                    call.arguments.push_str(s);
                }
            } else {
                self.bad = true;
            }
        }
    }
    pub(crate) fn complete(mut self, raw: &str) -> (Vec<crate::tools::fc::ToolCall>, bool) {
        // A non-streaming gateway may ignore stream=true. Require a whole JSON response.
        if let Ok(v) = serde_json::from_str::<Value>(raw) {
            let choice = &v["choices"][0];
            if let Some(calls) = choice["message"].get("tool_calls") {
                self.present = true;
                if let Some(calls) = calls.as_array() {
                    for (i, call) in calls.iter().enumerate() {
                        self.add(call, Some(i as u64));
                    }
                    self.done = true;
                    self.finished = matches!(
                        choice["finish_reason"].as_str(),
                        Some("stop" | "tool_calls")
                    );
                } else {
                    self.bad = true;
                }
            }
        }
        if self.bad || !self.done || !self.finished {
            return (Vec::new(), self.present);
        }
        (
            self.calls
                .into_values()
                .filter(|c| {
                    !c.id.is_empty()
                        && !c.name.is_empty()
                        && serde_json::from_str::<Value>(&c.arguments).is_ok()
                })
                .collect(),
            self.present,
        )
    }
}

fn tools_unsupported_cache()
-> &'static std::sync::Mutex<std::collections::HashSet<(String, String)>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashSet<(String, String)>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}
pub(crate) fn tools_unsupported(endpoint: &str, model: &str) -> bool {
    tools_unsupported_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(&(endpoint.into(), model.into()))
}
pub(crate) fn remember_tools_unsupported(endpoint: &str, model: &str) {
    tools_unsupported_cache()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert((endpoint.into(), model.into()));
}
pub(crate) fn tools_rejection(status: u16, raw: &str) -> bool {
    if !matches!(status, 400 | 422) {
        return false;
    }
    // Read only the structured error message/code; never log upstream text or credentials.
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    let message = v["error"]["message"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase();
    let param = v["error"]["param"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase();
    let code = v["error"]["code"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase();
    let tool_params = ["tools", "tool_choice", "function", "functions", "function_call"];
    if !param.is_empty() && !tool_params.contains(&param.as_str()) { return false; }
    let names_tool = tool_params
        .iter()
        .any(|s| message.contains(s) || param == *s);
    names_tool
        && ([
            "not supported",
            "unsupported",
            "does not support",
            "unknown parameter",
            "unrecognized request argument",
            "unrecognized parameter",
        ]
        .iter()
        .any(|s| message.contains(s))
            || code == "unsupported_parameter")
        && !["invalid", "malformed", "schema", "required", "must be"]
            .iter()
            .any(|s| message.contains(s))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedHttpUrl {
    pub is_https: bool,
    pub host: String,
    pub port: u16,
    pub path_and_query: String,
}

pub fn parse_http_url(raw: &str) -> Result<ParsedHttpUrl, String> {
    let trimmed = raw.trim();
    let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("URL must start with https:// or http://".to_string());
    };

    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };

    if authority.is_empty() {
        return Err("URL host cannot be empty".to_string());
    }

    let (host, port) = if let Some(colon) = authority.rfind(':') {
        let host_part = &authority[..colon];
        let port_part = &authority[colon + 1..];
        let port = port_part
            .parse::<u16>()
            .map_err(|_| format!("Invalid URL port: {port_part}"))?;
        (host_part.to_string(), port)
    } else {
        (
            authority.to_string(),
            if is_https { 443 } else { 80 },
        )
    };

    if host.is_empty() {
        return Err("URL host cannot be empty".to_string());
    }

    Ok(ParsedHttpUrl {
        is_https,
        host,
        port,
        path_and_query,
    })
}

pub(crate) fn is_siliconflow_api_url(url: &str) -> bool {
    parse_http_url(url).is_ok_and(|url| {
        url.is_https && url.port == 443 && url.host.eq_ignore_ascii_case("api.siliconflow.cn")
    })
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn b64_val(b: u8) -> Result<u8, String> {
    match b {
        b'A'..=b'Z' => Ok(b - b'A'),
        b'a'..=b'z' => Ok(b - b'a' + 26),
        b'0'..=b'9' => Ok(b - b'0' + 52),
        b'+' => Ok(62),
        b'/' => Ok(63),
        _ => Err(format!("Invalid Base64 byte: 0x{b:02x}")),
    }
}

/// Pure-Rust RFC 4648 Base64 decoder (ignores ASCII whitespace).
pub fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let cleaned: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    if !cleaned.len().is_multiple_of(4) {
        return Err("Base64 length is not a multiple of 4".to_string());
    }

    let mut out = Vec::with_capacity(cleaned.len() / 4 * 3);
    for (idx, chunk) in cleaned.chunks_exact(4).enumerate() {
        let is_last = idx + 1 == cleaned.len() / 4;
        if chunk[0] == b'=' || chunk[1] == b'=' {
            return Err("Invalid Base64 padding position".to_string());
        }
        let a = b64_val(chunk[0])?;
        let b = b64_val(chunk[1])?;
        let pad2 = chunk[2] == b'=';
        let pad3 = chunk[3] == b'=';
        if pad2 && !pad3 {
            return Err("Malformed Base64 padding".to_string());
        }
        if (pad2 || pad3) && !is_last {
            return Err("Unexpected Base64 padding before end".to_string());
        }

        let c = if pad2 { 0 } else { b64_val(chunk[2])? };
        let d = if pad3 { 0 } else { b64_val(chunk[3])? };
        let triple = ((a as u32) << 18) | ((b as u32) << 12) | ((c as u32) << 6) | (d as u32);

        out.push(((triple >> 16) & 0xFF) as u8);
        if !pad2 {
            out.push(((triple >> 8) & 0xFF) as u8);
        }
        if !pad3 {
            out.push((triple & 0xFF) as u8);
        }
    }
    Ok(out)
}

pub fn extract_sse_delta(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let data = trimmed.strip_prefix("data:")?.trim();
    if data.is_empty() || data == "[DONE]" {
        return None;
    }
    let json: Value = serde_json::from_str(data).ok()?;
    let delta = json
        .get("choices")?
        .get(0)?
        .get("delta")?
        .get("content")?
        .as_str()?;
    if delta.is_empty() {
        None
    } else {
        Some(delta.to_string())
    }
}

pub fn extract_non_stream_message(raw_json: &str) -> Option<String> {
    let json: Value = serde_json::from_str(raw_json).ok()?;
    let content = json
        .get("choices")?
        .get(0)?
        .get("message")?
        .get("content")?
        .as_str()?;
    Some(content.to_string())
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
struct WinHttpHandle(*mut core::ffi::c_void);

#[cfg(windows)]
impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = windows::Win32::Networking::WinHttp::WinHttpCloseHandle(self.0);
            }
        }
    }
}

#[cfg(windows)]
fn shared_winhttp_session() -> Result<*mut core::ffi::c_void, String> {
    static SESSION: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    shared_winhttp_session_with_flags(&SESSION, 0)
}

#[cfg(windows)]
fn shared_winhttp_session_with_flags(
    session: &std::sync::OnceLock<usize>,
    flags: u32,
) -> Result<*mut core::ffi::c_void, String> {
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::{
        WinHttpCloseHandle, WinHttpOpen, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
    };

    if let Some(&handle) = session.get() {
        return Ok(handle as *mut core::ffi::c_void);
    }

    let agent_w = to_wide_null("GameMate/0.1");
    let raw = unsafe {
        WinHttpOpen(
            PCWSTR(agent_w.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            flags,
        )
    };
    if raw.is_null() {
        return Err("WinHttpOpen failed".to_string());
    }

    match session.set(raw as usize) {
        Ok(()) => Ok(raw),
        Err(_) => {
            unsafe {
                let _ = WinHttpCloseHandle(raw);
            }
            Ok(*session
                .get()
                .expect("WinHTTP shared session OnceLock must be initialized")
                as *mut core::ffi::c_void)
        }
    }
}

#[cfg(windows)]
#[path = "http_stream.rs"]
mod http_stream;

#[cfg(windows)]
pub(crate) use http_stream::post_stream;

#[cfg(windows)]
pub fn winhttp_post_bytes(
    url: &str,
    bearer_token: &str,
    content_type: &str,
    body: &[u8],
    on_chunk: impl FnMut(&[u8]),
) -> Result<(u16, Vec<u8>), String> {
    winhttp_post_bytes_with_headers(url, bearer_token, content_type, &[], body, on_chunk)
}

#[cfg(windows)]
pub fn winhttp_post_bytes_with_headers(
    url: &str,
    bearer_token: &str,
    content_type: &str,
    extra_headers: &[(&str, &str)],
    body: &[u8],
    on_chunk: impl FnMut(&[u8]),
) -> Result<(u16, Vec<u8>), String> {
    winhttp_post_inner(url, bearer_token, content_type, extra_headers, body, on_chunk, false)
}

#[cfg(windows)]
fn winhttp_post_inner(
    url: &str, bearer_token: &str, content_type: &str, extra_headers: &[(&str, &str)], body: &[u8],
    mut on_chunk: impl FnMut(&[u8]), capped: bool,
) -> Result<(u16, Vec<u8>), String> {
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::{
        WinHttpAddRequestHeaders, WinHttpConnect, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetTimeouts, WinHttpWriteData, WINHTTP_ADDREQ_FLAG_ADD,
        WINHTTP_ADDREQ_FLAG_REPLACE, WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };

    let parsed = parse_http_url(url)?;
    let host_w = to_wide_null(&parsed.host);
    let verb_w = to_wide_null("POST");
    let path_w = to_wide_null(&parsed.path_and_query);
    let mut headers_raw = if bearer_token.trim().is_empty() {
        format!("Content-Type: {content_type}\r\nAccept: */*\r\n")
    } else {
        format!(
            "Content-Type: {content_type}\r\nAuthorization: Bearer {}\r\nAccept: */*\r\n",
            bearer_token.trim()
        )
    };
    for (k, v) in extra_headers {
        let key = k.trim();
        let val = v.trim();
        if !key.is_empty() && !val.is_empty() {
            headers_raw.push_str(&format!("{key}: {val}\r\n"));
        }
    }
    let headers_w = headers_raw.encode_utf16().collect::<Vec<u16>>();

    let session = shared_winhttp_session()?;
    unsafe {
        let connect = WinHttpHandle(WinHttpConnect(
            session,
            PCWSTR(host_w.as_ptr()),
            parsed.port,
            0,
        ));
        if connect.0.is_null() {
            return Err(format!("WinHttpConnect failed for {}:{}", parsed.host, parsed.port));
        }

        let flags = if parsed.is_https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = WinHttpHandle(WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ));
        if request.0.is_null() {
            return Err("WinHttpOpenRequest failed".to_string());
        }

        if capped {
            WinHttpSetTimeouts(request.0, 2_500, 2_500, 2_500, 2_500)
                .map_err(|e| format!("Classifier timeout setup failed: {e}"))?;
        } else {
            let _ = WinHttpSetTimeouts(request.0, 15_000, 15_000, 30_000, 45_000);
        }

        WinHttpAddRequestHeaders(
            request.0,
            &headers_w,
            WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
        )
        .map_err(|e| format!("WinHttpAddRequestHeaders failed: {e}"))?;

        WinHttpSendRequest(request.0, None, None, 0, body.len() as u32, 0)
            .map_err(|e| format!("WinHttpSendRequest failed: {e}"))?;

        let mut offset = 0usize;
        while offset < body.len() {
            let chunk_end = (offset + 65_536).min(body.len());
            let slice = &body[offset..chunk_end];
            let mut written: u32 = 0;
            WinHttpWriteData(
                request.0,
                Some(slice.as_ptr().cast()),
                slice.len() as u32,
                &mut written,
            )
            .map_err(|e| format!("WinHttpWriteData failed: {e}"))?;
            if written == 0 {
                return Err("WinHttpWriteData wrote zero bytes".to_string());
            }
            offset += written as usize;
        }

        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| format!("WinHttpReceiveResponse failed: {e}"))?;

        let mut status_code: u32 = 0;
        let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
        let mut idx: u32 = 0;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_len,
            &mut idx,
        )
        .map_err(|e| format!("WinHttpQueryHeaders failed: {e}"))?;

        let mut full_body = Vec::new();
        loop {
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(request.0, &mut avail)
                .map_err(|e| format!("WinHttpQueryDataAvailable failed: {e}"))?;
            if avail == 0 {
                break;
            }
            if capped && full_body.len().saturating_add(avail as usize) > 8192 {
                return Err("Classifier response too large".into());
            }
            let mut chunk = vec![0u8; avail as usize];
            let mut read: u32 = 0;
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                avail,
                &mut read,
            )
            .map_err(|e| format!("WinHttpReadData failed: {e}"))?;
            if read == 0 {
                break;
            }
            let slice = &chunk[..read as usize];
            if (200..300).contains(&status_code) { on_chunk(slice); }
            full_body.extend_from_slice(slice);
        }

        Ok((status_code as u16, full_body))
    }
}

#[cfg(not(windows))]
pub fn winhttp_post_bytes(
    _url: &str,
    _bearer_token: &str,
    _content_type: &str,
    _body: &[u8],
    _on_chunk: impl FnMut(&[u8]),
) -> Result<(u16, Vec<u8>), String> {
    Err("WinHTTP is only available on Windows".to_string())
}

#[cfg(not(windows))]
pub fn winhttp_post_bytes_with_headers(
    _url: &str,
    _bearer_token: &str,
    _content_type: &str,
    _extra_headers: &[(&str, &str)],
    _body: &[u8],
    _on_chunk: impl FnMut(&[u8]),
) -> Result<(u16, Vec<u8>), String> {
    Err("WinHTTP is only available on Windows".to_string())
}

#[cfg(windows)]
pub fn winhttp_get_text(url: &str) -> Result<String, String> {
    winhttp_get_text_inner(url, None)
}

/// A per-stage ceiling for the explicit media lookup, not a total request deadline.
/// Keep the public GET defaults unchanged for existing search/update callers.
#[cfg(windows)]
pub(crate) fn winhttp_get_text_capped(url: &str, cap_ms: u32) -> Result<String, String> {
    winhttp_get_text_inner(url, Some(cap_ms))
}

#[cfg(any(windows, test))]
fn get_text_timeouts(cap_ms: Option<u32>) -> [i32; 4] {
    let defaults = [2_000, 2_500, 2_500, 3_000];
    match cap_ms {
        Some(cap) => defaults.map(|timeout| timeout.min(cap.clamp(1, 2_500) as i32)),
        None => defaults,
    }
}

#[cfg(windows)]
fn winhttp_get_text_inner(url: &str, cap_ms: Option<u32>) -> Result<String, String> {
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::{
        WinHttpConnect, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
        WINHTTP_FLAG_SECURE, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE,
    };

    let parsed = parse_http_url(url)?;
    let host_w = to_wide_null(&parsed.host);
    let verb_w = to_wide_null("GET");
    let path_w = to_wide_null(&parsed.path_and_query);

    let session = shared_winhttp_session()?;
    unsafe {
        let connect = WinHttpHandle(WinHttpConnect(
            session,
            PCWSTR(host_w.as_ptr()),
            parsed.port,
            0,
        ));
        if connect.0.is_null() {
            return Err("WinHttpConnect failed".to_string());
        }
        let flags = if parsed.is_https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = WinHttpHandle(WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ));
        if request.0.is_null() {
            return Err("WinHttpOpenRequest failed".to_string());
        }

        let [resolve, connect_timeout, send, receive] = get_text_timeouts(cap_ms);
        let configured = WinHttpSetTimeouts(request.0, resolve, connect_timeout, send, receive);
        // A capped lookup must not silently continue with inherited timeouts on failure.
        // The existing public GET retains its previous best-effort configuration behavior.
        if cap_ms.is_some() {
            configured.map_err(|e| format!("WinHttpSetTimeouts GET failed: {e}"))?;
        }

        WinHttpSendRequest(request.0, None, None, 0, 0, 0)
            .map_err(|e| format!("WinHttpSendRequest GET failed: {e}"))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| format!("WinHttpReceiveResponse GET failed: {e}"))?;

        let mut status_code: u32 = 0;
        let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
        let mut idx: u32 = 0;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_len,
            &mut idx,
        )
        .map_err(|e| format!("WinHttpQueryHeaders GET failed: {e}"))?;

        if !(200..300).contains(&status_code) {
            return Err(format!("GET HTTP {status_code}"));
        }

        let mut full = Vec::new();
        loop {
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(request.0, &mut avail).map_err(|e| e.to_string())?;
            if avail == 0 || full.len() > 512 * 1024 {
                break;
            }
            let mut chunk = vec![0u8; avail as usize];
            let mut read: u32 = 0;
            WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), avail, &mut read)
                .map_err(|e| e.to_string())?;
            if read == 0 {
                break;
            }
            full.extend_from_slice(&chunk[..read as usize]);
        }

        Ok(String::from_utf8_lossy(&full).to_string())
    }
}

#[cfg(not(windows))]
pub fn winhttp_get_text(_url: &str) -> Result<String, String> {
    Err("WinHTTP is only available on Windows".to_string())
}

/// 大文件下载结果：`interrupted` 表示被调用方主动暂停/取消（`.part` 保留可续传）。
#[derive(Debug, Clone, Copy)]
pub struct DownloadOutcome {
    /// 本次请求实际落盘的字节数（不含续传前已有的部分）。
    pub written: u64,
    /// 服务端声明的总长度（Content-Length 或 Content-Range 的 total）。
    pub total: u64,
    /// 服务端是否接受了 Range 续传（206）。
    pub resumed: bool,
}

/// 分块下载到文件，支持 `Range` 续传与进度回调。
///
/// - `resume_from > 0` 时先发 `Range: bytes=N-`；服务端回 206 才追加写，回 200 则从头覆盖。
/// - `on_progress(received_total, total)` 返回 `false` 表示暂停：函数立即返回 `interrupted`，
///   已写入的字节保留在 `dest` 里，下次用 `metadata().len()` 续传。
/// - 不引入 reqwest/ureq：全部走 WinHTTP，沿用系统代理。
#[cfg(windows)]
pub fn winhttp_get_to_file(
    url: &str,
    dest: &std::path::Path,
    resume_from: u64,
    mut on_progress: impl FnMut(u64, u64) -> bool,
) -> Result<DownloadOutcome, String> {
    use std::io::Write;
    use windows::core::PCWSTR;
    use windows::Win32::Networking::WinHttp::{
        WinHttpAddRequestHeaders, WinHttpConnect, WinHttpOpenRequest, WinHttpQueryDataAvailable,
        WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
        WinHttpSetTimeouts, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_FLAG_SECURE,
        WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
        WINHTTP_QUERY_STATUS_CODE,
    };

    const CHUNK: usize = 64 * 1024;

    let parsed = parse_http_url(url)?;
    let host_w = to_wide_null(&parsed.host);
    let verb_w = to_wide_null("GET");
    let path_w = to_wide_null(&parsed.path_and_query);
    let range_header = (resume_from > 0).then(|| format!("Range: bytes={resume_from}-\r\n"));

    let session = shared_winhttp_session()?;
    unsafe {
        let connect = WinHttpHandle(WinHttpConnect(
            session,
            PCWSTR(host_w.as_ptr()),
            parsed.port,
            0,
        ));
        if connect.0.is_null() {
            return Err("WinHttpConnect failed".to_string());
        }
        let flags = if parsed.is_https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let request = WinHttpHandle(WinHttpOpenRequest(
            connect.0,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        ));
        if request.0.is_null() {
            return Err("WinHttpOpenRequest failed".to_string());
        }

        // 大文件：连接/发送短超时，收数据给足 30 秒。
        let _ = WinHttpSetTimeouts(request.0, 15_000, 15_000, 30_000, 60_000);

        if let Some(range) = range_header.as_deref() {
            let wide: Vec<u16> = range.encode_utf16().collect();
            let _ = WinHttpAddRequestHeaders(request.0, &wide, WINHTTP_ADDREQ_FLAG_ADD);
        }

        WinHttpSendRequest(request.0, None, None, 0, 0, 0)
            .map_err(|e| format!("下载请求发送失败：{e}"))?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut())
            .map_err(|e| format!("下载响应失败：{e}"))?;

        let mut status_code: u32 = 0;
        let mut status_len: u32 = std::mem::size_of::<u32>() as u32;
        let mut idx: u32 = 0;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut status_code as *mut u32).cast()),
            &mut status_len,
            &mut idx,
        )
        .map_err(|e| format!("读取下载状态码失败：{e}"))?;

        if status_code != 200 && status_code != 206 {
            return Err(format!("下载服务返回 HTTP {status_code}"));
        }

        let resumed = status_code == 206 && resume_from > 0;

        let mut content_len: u64 = 0;
        let mut len_size: u32 = std::mem::size_of::<u64>() as u32;
        let mut len_idx: u32 = 0;
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut content_len as *mut u64).cast()),
            &mut len_size,
            &mut len_idx,
        )
        .is_err()
        {
            content_len = 0;
        }
        let total = if resumed {
            resume_from + content_len
        } else {
            content_len
        };

        let mut file = if resumed {
            std::fs::OpenOptions::new()
                .append(true)
                .open(dest)
                .map_err(|e| format!("无法续写临时文件：{e}"))?
        } else {
            std::fs::File::create(dest).map_err(|e| format!("无法创建临时文件：{e}"))?
        };
        let mut received = if resumed { resume_from } else { 0 };
        let mut written: u64 = 0;

        loop {
            let mut avail: u32 = 0;
            WinHttpQueryDataAvailable(request.0, &mut avail)
                .map_err(|e| format!("读取下载数据失败：{e}"))?;
            if avail == 0 {
                break;
            }
            let mut chunk = vec![0u8; CHUNK.min(avail as usize)];
            let mut read: u32 = 0;
            WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            )
            .map_err(|e| format!("下载数据块失败：{e}"))?;
            if read == 0 {
                break;
            }
            file.write_all(&chunk[..read as usize])
                .map_err(|e| format!("写入下载文件失败：{e}"))?;
            received += read as u64;
            written += read as u64;
            if !on_progress(received, total) {
                let _ = file.flush();
                return Ok(DownloadOutcome {
                    written,
                    total,
                    resumed,
                });
            }
        }
        let _ = file.flush();
        Ok(DownloadOutcome {
            written,
            total,
            resumed,
        })
    }
}

#[cfg(not(windows))]
pub fn winhttp_get_to_file(
    _url: &str,
    _dest: &std::path::Path,
    _resume_from: u64,
    _on_progress: impl FnMut(u64, u64) -> bool,
) -> Result<DownloadOutcome, String> {
    Err("WinHTTP is only available on Windows".to_string())
}

pub fn build_asr_multipart_body(boundary: &str, model: &str, wav_bytes: &[u8]) -> Vec<u8> {
    let effective_model = if model.trim().is_empty() {
        "whisper-1"
    } else {
        model.trim()
    };
    let mut multipart = Vec::with_capacity(wav_bytes.len() + 512);

    multipart.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\n{effective_model}\r\n"
        )
        .as_bytes(),
    );
    if !effective_model.to_ascii_lowercase().contains("sensevoice") {
        multipart.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\nzh\r\n"
            )
            .as_bytes(),
        );
    }
    multipart.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"utterance.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    multipart.extend_from_slice(wav_bytes);
    multipart.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    multipart
}

pub fn winhttp_post_audio_transcription(
    base_url: &str,
    bearer_token: &str,
    model: &str,
    wav_bytes: &[u8],
) -> Result<String, String> {
    let trimmed_base = base_url.trim().trim_end_matches('/');
    let endpoint = if trimmed_base.ends_with("/audio/transcriptions") {
        trimmed_base.to_string()
    } else {
        format!("{trimmed_base}/audio/transcriptions")
    };
    let boundary = "----GameJarvisBoundary7f9a2b1c";
    let multipart = build_asr_multipart_body(boundary, model, wav_bytes);

    let content_type = format!("multipart/form-data; boundary={boundary}");
    let (status, raw) = winhttp_post_bytes(&endpoint, bearer_token, &content_type, &multipart, |_| {})?;
    let text = String::from_utf8_lossy(&raw).to_string();
    if !(200..300).contains(&status) {
        return Err(format!("ASR HTTP {status}: {text}"));
    }
    let json: Value =
        serde_json::from_str(&text).map_err(|e| format!("Invalid ASR JSON: {e}"))?;
    Ok(json
        .get("text")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_get_timeout_ceiling_preserves_public_defaults_and_never_uses_infinite_zero() {
        assert_eq!(get_text_timeouts(None), [2_000, 2_500, 2_500, 3_000]);
        assert_eq!(get_text_timeouts(Some(2_500)), [2_000, 2_500, 2_500, 2_500]);
        assert_eq!(get_text_timeouts(Some(100)), [100; 4]);
        assert_eq!(get_text_timeouts(Some(0)), [1; 4]);
        assert_eq!(get_text_timeouts(Some(u32::MAX)), [2_000, 2_500, 2_500, 2_500]);
    }

    #[test]
    fn base64_encodes_standard_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn base64_decode_roundtrips_standard_vectors_and_whitespace() {
        assert_eq!(base64_decode("").unwrap(), b"");
        assert_eq!(base64_decode("Zg==").unwrap(), b"f");
        assert_eq!(base64_decode("Zm8=").unwrap(), b"fo");
        assert_eq!(base64_decode("Zm9v").unwrap(), b"foo");
        assert_eq!(base64_decode(" Zm9v\r\nYmFy ").unwrap(), b"foobar");
        assert!(base64_decode("abc").is_err());
    }

    #[test]
    fn parses_http_and_https_urls() {
        let u1 = parse_http_url("https://api.openai.com/v1/chat/completions").unwrap();
        assert_eq!(
            u1,
            ParsedHttpUrl {
                is_https: true,
                host: "api.openai.com".to_string(),
                port: 443,
                path_and_query: "/v1/chat/completions".to_string(),
            }
        );

        let u2 = parse_http_url("http://127.0.0.1:8080/v1/chat/completions").unwrap();
        assert_eq!(
            u2,
            ParsedHttpUrl {
                is_https: false,
                host: "127.0.0.1".to_string(),
                port: 8080,
                path_and_query: "/v1/chat/completions".to_string(),
            }
        );
    }

    #[test]
    fn extracts_sse_delta_and_ignores_done() {
        assert_eq!(extract_sse_delta("data: [DONE]"), None);
        let line = r#"data: {"choices":[{"delta":{"content":"别喝"}}]}"#;
        assert_eq!(extract_sse_delta(line), Some("别喝".to_string()));
    }

    #[test]
    fn builds_asr_multipart_body_for_sensevoice_and_whisper() {
        let wav = b"RIFFdemo";
        let sv = build_asr_multipart_body("BOUND", "FunAudioLLM/SenseVoiceSmall", wav);
        let sv_text = String::from_utf8_lossy(&sv);
        assert!(sv_text.contains("FunAudioLLM/SenseVoiceSmall"));
        assert!(!sv_text.contains("name=\"language\""));

        let wh = build_asr_multipart_body("BOUND", "whisper-1", wav);
        let wh_text = String::from_utf8_lossy(&wh);
        assert!(wh_text.contains("whisper-1"));
        assert!(wh_text.contains("name=\"language\""));
    }
}
