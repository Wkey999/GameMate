//! Async WinHTTP transport for streaming response bodies that can be cancelled during a read.

use super::{WinHttpHandle, parse_http_url, shared_winhttp_session_with_flags, to_wide_null};
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::{OnceLock, mpsc};
use std::time::Duration;
use windows::Win32::Networking::WinHttp::*;
use windows::core::PCWSTR;

enum Completion {
    Sent,
    Headers,
    Available(u32),
    Body(Vec<u8>),
    Error(u32),
}

struct RequestBuffers {
    events: mpsc::Sender<Completion>,
    // WinHTTP owns access to these buffers until HANDLE_CLOSING, even after cancellation.
    body: Vec<u8>,
    headers: Vec<u16>,
    read: Box<[u8]>,
}

unsafe extern "system" fn completed(
    _handle: *mut c_void,
    context: usize,
    status: u32,
    info: *mut c_void,
    len: u32,
) {
    let context = context as *mut RequestBuffers;
    if context.is_null() {
        return;
    }
    let event = match status {
        WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING => {
            // This is the final callback. The native operation can no longer use the buffers.
            drop(unsafe { Box::from_raw(context) });
            return;
        }
        WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE => Completion::Sent,
        WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE => Completion::Headers,
        WINHTTP_CALLBACK_STATUS_DATA_AVAILABLE if !info.is_null() && len >= 4 => {
            Completion::Available(unsafe { info.cast::<u32>().read_unaligned() })
        }
        WINHTTP_CALLBACK_STATUS_READ_COMPLETE if len == 0 => Completion::Body(Vec::new()),
        WINHTTP_CALLBACK_STATUS_READ_COMPLETE if !info.is_null() => Completion::Body(
            unsafe { std::slice::from_raw_parts(info.cast(), len as usize) }.to_vec(),
        ),
        WINHTTP_CALLBACK_STATUS_REQUEST_ERROR if !info.is_null() => {
            Completion::Error(unsafe { (*info.cast::<WINHTTP_ASYNC_RESULT>()).dwError })
        }
        _ => return,
    };
    let _ = unsafe { &(*context).events }.send(event);
}

fn wait_for(
    events: &mpsc::Receiver<Completion>,
    cancelled: &impl Fn() -> bool,
) -> Result<Completion, String> {
    loop {
        if cancelled() {
            return Err("stream cancelled".to_string());
        }
        match events.recv_timeout(Duration::from_millis(10)) {
            Ok(Completion::Error(code)) => return Err(format!("WinHTTP stream error {code}")),
            Ok(event) => return Ok(event),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("WinHTTP stream closed".to_string());
            }
        }
    }
}

pub(crate) fn post_stream(
    url: &str,
    token: &str,
    content_type: &str,
    model: &str,
    body: Vec<u8>,
    cancelled: impl Fn() -> bool,
    on_headers: impl FnOnce(u16, &str) -> Result<(), String>,
    mut on_bytes: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    static SESSION: OnceLock<usize> = OnceLock::new();
    if cancelled() {
        return Err("stream cancelled".to_string());
    }
    let parsed = parse_http_url(url)?;
    let host = to_wide_null(&parsed.host);
    let path = to_wide_null(&parsed.path_and_query);
    let post = to_wide_null("POST");
    let mut headers = format!("Content-Type: {content_type}\r\nAccept: */*\r\nmodel: {model}\r\n");
    if !token.is_empty() {
        headers.push_str(&format!("Authorization: Bearer {token}\r\n"));
    }
    let headers: Vec<_> = headers.encode_utf16().collect();
    let session = shared_winhttp_session_with_flags(&SESSION, WINHTTP_FLAG_ASYNC)?;
    let body_len = u32::try_from(body.len()).map_err(|_| "Fish Audio request is too large")?;

    // The worker is the only caller using this request handle. It can close the async
    // request on cancellation without racing a synchronous call on another thread.
    unsafe {
        let connect = WinHttpHandle(WinHttpConnect(
            session,
            PCWSTR(host.as_ptr()),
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
            PCWSTR(post.as_ptr()),
            PCWSTR(path.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            null(),
            flags,
        ));
        if request.0.is_null() {
            return Err("WinHttpOpenRequest failed".to_string());
        }
        let _ = WinHttpSetTimeouts(request.0, 6_000, 6_000, 10_000, 10_000);

        let (sender, receiver) = mpsc::channel();
        let buffers = Box::into_raw(Box::new(RequestBuffers {
            events: sender,
            body,
            headers,
            read: vec![0; 8192].into_boxed_slice(),
        }));
        let context = buffers as usize;
        if let Err(err) = WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_CONTEXT_VALUE,
            Some(&context.to_ne_bytes()),
        ) {
            drop(Box::from_raw(buffers));
            return Err(format!("WinHTTP request context: {err}"));
        }
        let flags = WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING
            | WINHTTP_CALLBACK_FLAG_REQUEST_ERROR
            | WINHTTP_CALLBACK_FLAG_SENDREQUEST_COMPLETE
            | WINHTTP_CALLBACK_FLAG_HEADERS_AVAILABLE
            | WINHTTP_CALLBACK_FLAG_DATA_AVAILABLE
            | WINHTTP_CALLBACK_FLAG_READ_COMPLETE;
        let old = WinHttpSetStatusCallback(request.0, Some(completed), flags, 0);
        if old.is_some_and(|callback| callback as usize == usize::MAX) {
            drop(Box::from_raw(buffers));
            return Err("WinHttpSetStatusCallback failed".to_string());
        }
        // HANDLE_CLOSING now owns the allocation; closing the RAII handle also cancels pending reads.
        let body_ptr = (*buffers).body.as_ptr();
        let read_ptr = (*buffers).read.as_mut_ptr();
        let read_len = (&(*buffers).read).len() as u32;
        crate::voice_timing::mark(crate::voice_timing::Stage::HttpSendStarted);
        WinHttpSendRequest(
            request.0,
            Some(&(*buffers).headers),
            Some(body_ptr.cast()),
            body_len,
            body_len,
            context,
        )
        .map_err(|err| format!("WinHttpSendRequest: {err}"))?;
        if !matches!(wait_for(&receiver, &cancelled)?, Completion::Sent) {
            return Err("unexpected WinHTTP send completion".to_string());
        }
        WinHttpReceiveResponse(request.0, null_mut())
            .map_err(|err| format!("WinHttpReceiveResponse: {err}"))?;
        if !matches!(wait_for(&receiver, &cancelled)?, Completion::Headers) {
            return Err("unexpected WinHTTP headers completion".to_string());
        }
        crate::voice_timing::mark(crate::voice_timing::Stage::HttpHeadersReceived);

        let mut code = 0u32;
        let mut len = std::mem::size_of::<u32>() as u32;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&mut code as *mut u32).cast()),
            &mut len,
            null_mut(),
        )
        .map_err(|err| format!("WinHTTP status: {err}"))?;
        let mut media = [0u16; 256];
        let mut len = (media.len() * 2) as u32;
        let media = if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_CONTENT_TYPE,
            PCWSTR::null(),
            Some(media.as_mut_ptr().cast()),
            &mut len,
            null_mut(),
        )
        .is_ok()
        {
            String::from_utf16_lossy(&media[..len as usize / 2])
        } else {
            String::new()
        };
        on_headers(code as u16, media.trim_end_matches('\0'))?;

        loop {
            if cancelled() {
                return Err("stream cancelled".to_string());
            }
            // A large read by itself can wait for its buffer to fill near a slow boundary.
            // Ask how many bytes are available, then consume those bytes immediately.
            WinHttpQueryDataAvailable(request.0, null_mut())
                .map_err(|err| format!("WinHttpQueryDataAvailable: {err}"))?;
            let Completion::Available(available) = wait_for(&receiver, &cancelled)? else {
                return Err("unexpected WinHTTP data availability completion".to_string());
            };
            if available == 0 {
                return Ok(());
            }
            if cancelled() {
                return Err("stream cancelled".to_string());
            }
            WinHttpReadData(
                request.0,
                read_ptr.cast(),
                available.min(read_len),
                null_mut(),
            )
            .map_err(|err| format!("WinHttpReadData: {err}"))?;
            let Completion::Body(bytes) = wait_for(&receiver, &cancelled)? else {
                return Err("unexpected WinHTTP read completion".to_string());
            };
            if bytes.is_empty() {
                return Ok(());
            }
            on_bytes(&bytes)?;
        }
    }
}
