//! CosyVoice Plus duplex WebSocket transport; emits 24 kHz mono signed PCM16 LE.
//!
//! Protocol: https://help.aliyun.com/zh/model-studio/cosyvoice-client-events
//! Endpoint/auth: https://help.aliyun.com/zh/model-studio/cosyvoice-websocket-api
//! Call from a blocking worker. PCM callbacks run on that worker and should remain
//! interruptible (including while applying playback backpressure).

use super::tts::TtsSpeakRequest;
use crate::voice_timing::{Stage, mark};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const PATH: &str = "/api-ws/v1/inference";
const SUFFIX: &str = ".cn-beijing.maas.aliyuncs.com";
const MODEL: &str = "cosyvoice-v3.5-plus";
const POLL: Duration = Duration::from_millis(10);
const IO_TIMEOUT: Duration = Duration::from_secs(15);
const AUDIO_TIMEOUT: Duration = Duration::from_secs(20);
const TASK_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_EVENT_BYTES: usize = 65_536;

/// The API key is already decrypted by the caller, like the other TTS backends.
/// Cancellation returns an error and closes the connection without waiting for
/// the peer; no automatic retry can duplicate already emitted speech.
pub(super) fn stream(
    req: &TtsSpeakRequest,
    cancelled: impl Fn() -> bool,
    on_pcm: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    check_cancel(&cancelled)?;
    if req.text.trim().is_empty() {
        return Ok(());
    }
    let host = endpoint_host(&req.base_url)?;
    let token = req.api_key.as_deref().unwrap_or_default().trim();
    if token.is_empty() || token.bytes().any(|b| b <= 32 || b >= 127) {
        return Err("百炼 API Key 为空或包含非法字符".into());
    }
    if req.model.trim() != MODEL {
        return Err(format!("百炼流式语音仅支持 {MODEL}"));
    }
    if req.voice.trim().is_empty() || req.voice.chars().any(char::is_control) {
        return Err("百炼音色 ID 为空或包含非法字符".into());
    }
    // One continue-task per utterance; reject rather than truncate game facts.
    if req.text.chars().count() > 20_000 {
        return Err("百炼单次播报文本不能超过 20000 字符".into());
    }
    let result = (|| {
        mark(Stage::SocketConnecting);
        let mut socket = native::Socket::open(&host, token, &cancelled)?;
        mark(Stage::SocketReady);
        let task_id = native::task_id()?;
        run_session(&mut socket, req, &task_id, &cancelled, on_pcm)
    })();
    // Service failures and callback errors may include arbitrary remote text.
    result.map_err(|err| err.replace(token, "[redacted]").chars().take(512).collect())
}

fn endpoint_host(raw: &str) -> Result<String, String> {
    let fail = || "百炼地址必须是北京业务空间的完整官方 wss:// 地址".to_string();
    let rest = raw.trim().strip_prefix("wss://").ok_or_else(fail)?;
    let (host, path) = rest.split_once('/').ok_or_else(fail)?;
    if format!("/{path}") != PATH {
        return Err(fail());
    }
    let host = host.to_ascii_lowercase();
    let workspace = host.strip_suffix(SUFFIX).ok_or_else(fail)?;
    if workspace.is_empty()
        || workspace.len() > 63
        || !workspace.as_bytes()[0].is_ascii_alphanumeric()
        || !workspace.as_bytes()[workspace.len() - 1].is_ascii_alphanumeric()
        || !workspace
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(fail());
    }
    Ok(host)
}

fn check_cancel(cancelled: &impl Fn() -> bool) -> Result<(), String> {
    if cancelled() {
        Err("stream cancelled".into())
    } else {
        Ok(())
    }
}

fn event(task: &str, action: &str, payload: Value) -> Value {
    json!({"header": {"action": action, "task_id": task, "streaming": "duplex"},
        "payload": payload})
}

fn run_task(req: &TtsSpeakRequest, task: &str) -> Value {
    // Let the cloned voice carry its reference delivery. Even a generic
    // style instruction can audibly change the clone's pitch and rhythm.
    event(
        task,
        "run-task",
        json!({
            "task_group": "audio", "task": "tts", "function": "SpeechSynthesizer",
            "model": req.model.trim(), "input": {}, "parameters": {
                "text_type": "PlainText", "voice": req.voice.trim(), "format": "pcm",
                "sample_rate": 24000, "volume": 50, "rate": 1.0, "pitch": 1.0,
                "enable_ssml": false
            }
        }),
    )
}

enum Frame {
    Text(Vec<u8>, bool),
    Binary(Vec<u8>, bool),
    Close,
}

trait Wire {
    fn send(&mut self, event: Value, cancelled: &impl Fn() -> bool) -> Result<(), String>;
    fn receive(
        &mut self,
        cancelled: &impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<Frame, String>;
    fn poll(
        &mut self,
        cancelled: &impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<Option<Frame>, String> {
        self.receive(cancelled, deadline).map(Some)
    }
}

enum TextInput {
    Text(String),
    Pending,
    End,
}

/// One duplex task for a whole reply. The bounded input receiver is polled
/// between socket completions, so a pending receive never blocks later text.
pub(super) fn stream_turn(
    req: &TtsSpeakRequest,
    text: tokio::sync::mpsc::Receiver<String>,
    cancelled: impl Fn() -> bool,
    on_pcm: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    stream_turn_with(req, text, cancelled, on_pcm, native::Socket::open)
}

fn stream_turn_with<W: Wire, C: Fn() -> bool>(
    req: &TtsSpeakRequest,
    mut text: tokio::sync::mpsc::Receiver<String>,
    cancelled: C,
    on_pcm: impl FnMut(&[u8]) -> Result<(), String>,
    connect: impl FnOnce(&str, &str, &C) -> Result<W, String>,
) -> Result<(), String> {
    check_cancel(&cancelled)?;
    let host = endpoint_host(&req.base_url)?;
    let token = req.api_key.as_deref().unwrap_or_default().trim();
    if token.is_empty() || token.bytes().any(|b| b <= 32 || b >= 127) {
        return Err("百炼 API Key 为空或包含非法字符".into());
    }
    if req.model.trim() != MODEL
        || req.voice.trim().is_empty()
        || req.voice.chars().any(char::is_control)
    {
        return Err("百炼模型或音色不正确".into());
    }
    let result = (|| {
        mark(Stage::SocketConnecting);
        let mut socket = connect(&host, token, &cancelled)?;
        mark(Stage::SocketReady);
        let task = native::task_id()?;
        run_session_input(
            &mut socket,
            req,
            &task,
            &cancelled,
            || {
                loop {
                    match text.try_recv() {
                        Ok(text) => {
                            let text = super::tts::format_text_for_tts_backend(
                                &text,
                                &req.provider,
                                &req.model,
                            );
                            if !text.is_empty() {
                                return TextInput::Text(text);
                            }
                        }
                        Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                            return TextInput::Pending;
                        }
                        Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                            return TextInput::End;
                        }
                    }
                }
            },
            on_pcm,
        )
    })();
    result.map_err(|err| err.replace(token, "[redacted]").chars().take(512).collect())
}

fn run_session(
    wire: &mut impl Wire,
    req: &TtsSpeakRequest,
    task: &str,
    cancelled: &impl Fn() -> bool,
    on_pcm: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    let mut first = Some(req.text.clone());
    run_session_input(
        wire,
        req,
        task,
        cancelled,
        || first.take().map(TextInput::Text).unwrap_or(TextInput::End),
        on_pcm,
    )
}

fn run_session_input(
    wire: &mut impl Wire,
    req: &TtsSpeakRequest,
    task: &str,
    cancelled: &impl Fn() -> bool,
    mut next_text: impl FnMut() -> TextInput,
    mut on_pcm: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    check_cancel(cancelled)?;
    let total_deadline = Instant::now() + TASK_TIMEOUT;
    let mut deadline = Instant::now() + IO_TIMEOUT;
    wire.send(run_task(req, task), cancelled)?;
    mark(Stage::RunTaskSent);
    let mut started = false;
    let mut text = Vec::new();
    let mut text_open = false;
    let mut binary_open = false;
    let mut tail = None;
    let mut received_pcm = false;
    let mut received_audio_bytes = false;
    let mut input_finished = false;
    let mut text_chars = 0usize;
    loop {
        check_cancel(cancelled)?;
        if Instant::now() >= deadline.min(total_deadline) {
            return Err("百炼语音流超时".into());
        }
        if started && !input_finished {
            // Limit each batch to keep receiving PCM even with queued text.
            for _ in 0..4 {
                match next_text() {
                    TextInput::Text(text) => {
                        let count = text.chars().count();
                        text_chars = text_chars.saturating_add(count);
                        if count > 20_000 || text_chars > 200_000 {
                            return Err("百炼播报文本超过单段或整轮限制".into());
                        }
                        wire.send(
                            event(task, "continue-task", json!({"input": {"text": text}})),
                            cancelled,
                        )?;
                        mark(Stage::TextSent);
                        deadline = Instant::now() + AUDIO_TIMEOUT;
                    }
                    TextInput::Pending => break,
                    TextInput::End => {
                        wire.send(event(task, "finish-task", json!({"input": {}})), cancelled)?;
                        mark(Stage::FinishTaskSent);
                        input_finished = true;
                        break;
                    }
                }
            }
        }
        let Some(frame) = wire.poll(cancelled, deadline.min(total_deadline))? else {
            continue;
        };
        check_cancel(cancelled)?;
        match frame {
            Frame::Close => return Err("百炼连接在 task-finished 前断开".into()),
            Frame::Binary(bytes, last) => {
                if !started || text_open {
                    return Err("百炼 PCM 分片顺序错误".into());
                }
                binary_open = !last;
                if !bytes.is_empty() {
                    if !received_audio_bytes {
                        mark(Stage::FirstAudioBytes);
                        received_audio_bytes = true;
                    }
                    deadline = Instant::now() + AUDIO_TIMEOUT;
                }
                let mut offset = 0;
                if let Some(first) = tail.take() {
                    if let Some(&second) = bytes.first() {
                        on_pcm(&[first, second])?;
                        received_pcm = true;
                        offset = 1;
                    } else {
                        tail = Some(first);
                    }
                }
                check_cancel(cancelled)?;
                let end = offset + (bytes.len() - offset) / 2 * 2;
                if end > offset {
                    on_pcm(&bytes[offset..end])?;
                    received_pcm = true;
                }
                if end < bytes.len() {
                    tail = Some(bytes[end]);
                }
            }
            Frame::Text(bytes, last) => {
                if binary_open || text.len().saturating_add(bytes.len()) > MAX_EVENT_BYTES {
                    return Err("百炼事件分片顺序错误或事件过大".into());
                }
                text.extend_from_slice(&bytes);
                text_open = !last;
                if !last {
                    continue;
                }
                let value: Value = serde_json::from_slice(&text)
                    .map_err(|_| "百炼返回了无效 JSON 事件".to_string())?;
                text.clear();
                let header = &value["header"];
                if header["task_id"].as_str() != Some(task) {
                    return Err("百炼返回的 task_id 不匹配".into());
                }
                match header["event"].as_str() {
                    Some("task-started") if !started => {
                        started = true;
                        mark(Stage::TaskStarted);
                        deadline = Instant::now() + AUDIO_TIMEOUT;
                    }
                    Some("task-finished") if started && input_finished => {
                        if tail.is_some() {
                            return Err("百炼 PCM16 流末尾存在不完整采样".into());
                        }
                        if !received_pcm {
                            return Err("百炼任务完成但未返回 PCM 音频".into());
                        }
                        return Ok(());
                    }
                    Some("task-failed") => {
                        return Err(format!(
                            "百炼语音任务失败：{} {}",
                            header["error_code"].as_str().unwrap_or("unknown"),
                            header["error_message"].as_str().unwrap_or("")
                        ));
                    }
                    Some("result-generated") if started => {}
                    _ => return Err("百炼返回了未知或顺序错误的任务事件".into()),
                }
            }
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use std::cell::UnsafeCell;
    use std::ffi::c_void;
    use std::sync::{Arc, Mutex, mpsc};
    use windows::Win32::Networking::WinHttp::*;
    use windows::core::PCWSTR;

    const BUFFER_SIZE: usize = 16_384;

    enum Notice {
        Complete(u32),
        Read(Vec<u8>, WINHTTP_WEB_SOCKET_BUFFER_TYPE),
        Error(u32),
    }

    struct Context {
        tx: mpsc::Sender<Notice>,
        receive: UnsafeCell<[u8; BUFFER_SIZE]>,
        send: Mutex<Vec<u8>>,
    }

    // One outstanding receive per handle. Only WinHTTP writes the receive
    // buffer; its completion callback copies it before another read is issued.
    // Send storage is changed only after WRITE_COMPLETE. A native-owned Arc
    // keeps both buffers alive until HANDLE_CLOSING, even after cancellation.
    unsafe impl Sync for Context {}

    unsafe extern "system" fn callback(
        _: *mut c_void,
        context: usize,
        status: u32,
        info: *mut c_void,
        size: u32,
    ) {
        if context == 0 {
            return;
        }
        if status == WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING {
            // This is the final callback; all native buffer access has ended.
            drop(unsafe { Arc::from_raw(context as *const Context) });
            return;
        }
        let state = unsafe { &*(context as *const Context) };
        let notice = match status {
            WINHTTP_CALLBACK_STATUS_REQUEST_ERROR
                if !info.is_null() && size as usize >= size_of::<WINHTTP_ASYNC_RESULT>() =>
            {
                Notice::Error(unsafe { (*(info as *const WINHTTP_ASYNC_RESULT)).dwError })
            }
            WINHTTP_CALLBACK_STATUS_READ_COMPLETE
                if !info.is_null() && size as usize >= size_of::<WINHTTP_WEB_SOCKET_STATUS>() =>
            {
                let read = unsafe { *(info as *const WINHTTP_WEB_SOCKET_STATUS) };
                if read.dwBytesTransferred as usize > BUFFER_SIZE {
                    Notice::Error(13)
                } else {
                    let bytes = unsafe {
                        std::slice::from_raw_parts(
                            state.receive.get().cast::<u8>(),
                            read.dwBytesTransferred as usize,
                        )
                    };
                    Notice::Read(bytes.to_vec(), read.eBufferType)
                }
            }
            WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE
            | WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE
            | WINHTTP_CALLBACK_STATUS_WRITE_COMPLETE => Notice::Complete(status),
            _ => return,
        };
        let _ = state.tx.send(notice);
    }

    struct Handle(*mut c_void);

    impl Handle {
        fn checked(raw: *mut c_void, action: &str) -> Result<Self, String> {
            if raw.is_null() {
                Err(format!("{action}: {}", windows::core::Error::from_thread()))
            } else {
                Ok(Self(raw))
            }
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    fn state() -> (Arc<Context>, mpsc::Receiver<Notice>) {
        let (tx, rx) = mpsc::channel();
        (
            Arc::new(Context {
                tx,
                receive: UnsafeCell::new([0; BUFFER_SIZE]),
                send: Mutex::new(Vec::new()),
            }),
            rx,
        )
    }

    fn wait(
        rx: &mpsc::Receiver<Notice>,
        cancelled: &impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<Notice, String> {
        loop {
            check_cancel(cancelled)?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("百炼 WinHTTP 操作超时".into());
            }
            match rx.recv_timeout(POLL.min(remaining)) {
                Ok(Notice::Error(code)) => return Err(format!("百炼 WinHTTP 传输失败 ({code})")),
                Ok(notice) => return Ok(notice),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => return Err("百炼 WinHTTP 回调通道断开".into()),
            }
        }
    }

    #[cfg(test)]
    pub(super) fn wait_error_for_test(cancelled: &impl Fn() -> bool, deadline: Instant) -> String {
        let (_tx, rx) = mpsc::channel();
        wait(&rx, cancelled, deadline).err().unwrap()
    }

    fn complete(
        rx: &mpsc::Receiver<Notice>,
        expected: u32,
        cancelled: &impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<(), String> {
        match wait(rx, cancelled, deadline)? {
            Notice::Complete(actual) if actual == expected => Ok(()),
            _ => Err("百炼 WinHTTP 完成事件顺序错误".into()),
        }
    }

    fn os_result(result: windows::core::Result<()>, action: &str) -> Result<(), String> {
        result.map_err(|err| format!("{action}: {err}"))
    }

    fn install_callback(handle: *mut c_void) -> Result<(), String> {
        let previous = unsafe {
            WinHttpSetStatusCallback(
                handle,
                Some(callback),
                WINHTTP_CALLBACK_FLAG_ALL_NOTIFICATIONS,
                0,
            )
        };
        // WINHTTP_INVALID_STATUS_CALLBACK is the sentinel function pointer -1.
        if previous.is_some_and(|value| value as usize == usize::MAX) {
            Err(format!(
                "WinHttpSetStatusCallback: {}",
                windows::core::Error::from_thread()
            ))
        } else {
            Ok(())
        }
    }

    pub(super) struct Socket {
        // Children must close before their parents; Rust drops in field order.
        socket: Handle,
        context: Arc<Context>,
        rx: mpsc::Receiver<Notice>,
        pending_read: bool,
        ready: Option<Frame>,
        _connect: Handle,
        _session: Handle,
    }

    impl Socket {
        fn wait_write(
            &mut self,
            cancelled: &impl Fn() -> bool,
            deadline: Instant,
        ) -> Result<(), String> {
            loop {
                match wait(&self.rx, cancelled, deadline)? {
                    Notice::Complete(WINHTTP_CALLBACK_STATUS_WRITE_COMPLETE) => return Ok(()),
                    Notice::Read(bytes, kind) if self.pending_read && self.ready.is_none() => {
                        self.pending_read = false;
                        self.ready = Some(read_frame(bytes, kind)?);
                    }
                    _ => return Err("百炼 WinHTTP 发送事件顺序错误".into()),
                }
            }
        }

        pub(super) fn open(
            host: &str,
            token: &str,
            cancelled: &impl Fn() -> bool,
        ) -> Result<Self, String> {
            check_cancel(cancelled)?;
            let deadline = Instant::now() + IO_TIMEOUT;
            unsafe {
                let session = Handle::checked(
                    WinHttpOpen(
                        PCWSTR(wide("GameMate/CosyVoice").as_ptr()),
                        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                        PCWSTR::null(),
                        PCWSTR::null(),
                        WINHTTP_FLAG_ASYNC,
                    ),
                    "WinHttpOpen",
                )?;
                os_result(
                    WinHttpSetTimeouts(session.0, 5000, 5000, 15000, 20000),
                    "WinHttpSetTimeouts",
                )?;
                let connect = Handle::checked(
                    WinHttpConnect(session.0, PCWSTR(wide(host).as_ptr()), 443, 0),
                    "WinHttpConnect",
                )?;
                let request = Handle::checked(
                    WinHttpOpenRequest(
                        connect.0,
                        PCWSTR(wide("GET").as_ptr()),
                        PCWSTR(wide(PATH).as_ptr()),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        std::ptr::null(),
                        WINHTTP_FLAG_SECURE,
                    ),
                    "WinHttpOpenRequest",
                )?;
                // Never forward the Bearer key to a redirect target, even an
                // otherwise trusted TLS host. Schannel certificate checks stay on.
                os_result(
                    WinHttpSetOption(
                        Some(request.0),
                        WINHTTP_OPTION_REDIRECT_POLICY,
                        Some(&WINHTTP_OPTION_REDIRECT_POLICY_NEVER.to_ne_bytes()),
                    ),
                    "disable redirects",
                )?;
                os_result(
                    WinHttpSetOption(Some(request.0), WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, None),
                    "WebSocket upgrade option",
                )?;
                let (request_state, request_rx) = state();
                install_callback(request.0)?;
                let request_context = Arc::into_raw(Arc::clone(&request_state)) as usize;
                if let Err(err) = WinHttpSetOption(
                    Some(request.0),
                    WINHTTP_OPTION_CONTEXT_VALUE,
                    Some(&request_context.to_ne_bytes()),
                ) {
                    drop(Arc::from_raw(request_context as *const Context));
                    return Err(format!("WinHTTP request context: {err}"));
                }
                let headers = wide(&format!("Authorization: Bearer {token}\r\n"));
                os_result(
                    WinHttpSendRequest(
                        request.0,
                        Some(&headers[..headers.len() - 1]),
                        None,
                        0,
                        0,
                        request_context,
                    ),
                    "WebSocket handshake send",
                )?;
                complete(
                    &request_rx,
                    WINHTTP_CALLBACK_STATUS_SENDREQUEST_COMPLETE,
                    cancelled,
                    deadline,
                )?;
                os_result(
                    WinHttpReceiveResponse(request.0, std::ptr::null_mut()),
                    "WebSocket handshake receive",
                )?;
                complete(
                    &request_rx,
                    WINHTTP_CALLBACK_STATUS_HEADERS_AVAILABLE,
                    cancelled,
                    deadline,
                )?;
                let mut status = 0u32;
                let mut len = size_of::<u32>() as u32;
                os_result(
                    WinHttpQueryHeaders(
                        request.0,
                        WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                        PCWSTR::null(),
                        Some((&mut status as *mut u32).cast()),
                        &mut len,
                        std::ptr::null_mut(),
                    ),
                    "WebSocket handshake status",
                )?;
                if status != 101 {
                    return Err(format!("百炼 WebSocket 握手失败 (HTTP {status})"));
                }
                let (context, rx) = state();
                let socket_context = Arc::into_raw(Arc::clone(&context)) as usize;
                let raw = WinHttpWebSocketCompleteUpgrade(request.0, Some(socket_context));
                if raw.is_null() {
                    drop(Arc::from_raw(socket_context as *const Context));
                    return Err(format!(
                        "WinHttpWebSocketCompleteUpgrade: {}",
                        windows::core::Error::from_thread()
                    ));
                }
                let socket = Handle(raw);
                // WinHTTP inherits the request callback on upgrade.
                install_callback(raw)?;
                drop(request);
                check_cancel(cancelled)?;
                Ok(Self {
                    socket,
                    context,
                    rx,
                    pending_read: false,
                    ready: None,
                    _connect: connect,
                    _session: session,
                })
            }
        }
    }

    impl Wire for Socket {
        fn send(&mut self, event: Value, cancelled: &impl Fn() -> bool) -> Result<(), String> {
            check_cancel(cancelled)?;
            {
                let mut storage = self
                    .context
                    .send
                    .lock()
                    .map_err(|_| "WinHTTP send lock poisoned")?;
                *storage = serde_json::to_vec(&event).map_err(|_| "百炼事件序列化失败")?;
                let code = unsafe {
                    WinHttpWebSocketSend(
                        self.socket.0,
                        WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE,
                        Some(&storage),
                    )
                };
                if code != 0 {
                    return Err(format!("WinHttpWebSocketSend failed ({code})"));
                }
            }
            let deadline = Instant::now() + IO_TIMEOUT;
            self.wait_write(cancelled, deadline)
        }

        fn receive(
            &mut self,
            cancelled: &impl Fn() -> bool,
            deadline: Instant,
        ) -> Result<Frame, String> {
            loop {
                if let Some(frame) = self.poll(cancelled, deadline)? {
                    return Ok(frame);
                }
            }
        }

        fn poll(
            &mut self,
            cancelled: &impl Fn() -> bool,
            deadline: Instant,
        ) -> Result<Option<Frame>, String> {
            check_cancel(cancelled)?;
            if let Some(frame) = self.ready.take() {
                return Ok(Some(frame));
            }
            if Instant::now() >= deadline {
                return Err("百炼 WinHTTP 操作超时".into());
            }
            if !self.pending_read {
                let code = unsafe {
                    WinHttpWebSocketReceive(
                        self.socket.0,
                        self.context.receive.get().cast(),
                        BUFFER_SIZE as u32,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    )
                };
                if code != 0 {
                    return Err(format!("WinHttpWebSocketReceive failed ({code})"));
                }
                self.pending_read = true;
            }
            // Leave the native receive outstanding on a poll timeout. The same
            // worker can send subsequent text while that receive is in flight.
            match self
                .rx
                .recv_timeout(POLL.min(deadline.saturating_duration_since(Instant::now())))
            {
                Ok(Notice::Read(bytes, kind)) => {
                    self.pending_read = false;
                    read_frame(bytes, kind).map(Some)
                }
                Ok(Notice::Error(code)) => Err(format!("百炼 WinHTTP 传输失败 ({code})")),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    check_cancel(cancelled)?;
                    Ok(None)
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    Err("百炼 WinHTTP 回调通道断开".into())
                }
                _ => Err("百炼 WinHTTP 接收事件顺序错误".into()),
            }
        }
    }

    fn read_frame(bytes: Vec<u8>, kind: WINHTTP_WEB_SOCKET_BUFFER_TYPE) -> Result<Frame, String> {
        match kind {
            WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE => Ok(Frame::Text(bytes, true)),
            WINHTTP_WEB_SOCKET_UTF8_FRAGMENT_BUFFER_TYPE => Ok(Frame::Text(bytes, false)),
            WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE => Ok(Frame::Binary(bytes, true)),
            WINHTTP_WEB_SOCKET_BINARY_FRAGMENT_BUFFER_TYPE => Ok(Frame::Binary(bytes, false)),
            WINHTTP_WEB_SOCKET_CLOSE_BUFFER_TYPE => Ok(Frame::Close),
            _ => Err("百炼返回未知 WebSocket 分片类型".into()),
        }
    }

    pub(super) fn task_id() -> Result<String, String> {
        // Use the OS CSPRNG, already enabled for the existing DPAPI code.
        use windows_sys::Win32::Security::Cryptography::{
            BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
        };
        let mut bytes = [0u8; 16];
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status != 0 {
            return Err(format!("百炼 task_id 随机数生成失败 ({status})"));
        }
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Ok(format!(
            "{}-{}-{}-{}-{}",
            &hex[..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..]
        ))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn receive_completion_during_send_is_retained_for_the_next_poll() {
            let (context, rx) = state();
            context
                .tx
                .send(Notice::Read(
                    vec![1, 2],
                    WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE,
                ))
                .unwrap();
            context
                .tx
                .send(Notice::Complete(WINHTTP_CALLBACK_STATUS_WRITE_COMPLETE))
                .unwrap();
            let mut socket = Socket {
                socket: Handle(std::ptr::null_mut()),
                context,
                rx,
                pending_read: true,
                ready: None,
                _connect: Handle(std::ptr::null_mut()),
                _session: Handle(std::ptr::null_mut()),
            };
            socket
                .wait_write(&|| false, Instant::now() + IO_TIMEOUT)
                .unwrap();
            assert!(!socket.pending_read);
            assert!(
                matches!(socket.poll(&|| false, Instant::now() + IO_TIMEOUT).unwrap(),
                Some(Frame::Binary(bytes, true)) if bytes == [1, 2])
            );
            assert!(socket.ready.is_none());
        }

        #[test]
        fn callback_registration_rejects_invalid_status_callback() {
            // Exercise WinHTTP's actual INVALID_STATUS_CALLBACK return path;
            // a null handle cannot open a connection or access credentials.
            let error = install_callback(std::ptr::null_mut()).unwrap_err();
            assert!(error.contains("WinHttpSetStatusCallback"));
        }

        #[test]
        fn callback_copies_receive_data_and_retains_buffers_until_handle_closing() {
            let (state, rx) = state();
            let weak = Arc::downgrade(&state);
            let context = Arc::into_raw(Arc::clone(&state)) as usize;
            unsafe {
                (&mut *state.receive.get())[..4].copy_from_slice(&[0, 1, 2, 3]);
                let mut info = WINHTTP_WEB_SOCKET_STATUS {
                    dwBytesTransferred: 4,
                    eBufferType: WINHTTP_WEB_SOCKET_BINARY_FRAGMENT_BUFFER_TYPE,
                };
                callback(
                    std::ptr::null_mut(),
                    context,
                    WINHTTP_CALLBACK_STATUS_READ_COMPLETE,
                    (&mut info as *mut WINHTTP_WEB_SOCKET_STATUS).cast(),
                    size_of::<WINHTTP_WEB_SOCKET_STATUS>() as u32,
                );
                (&mut *state.receive.get())[..4].fill(9);
            }
            match rx.try_recv().unwrap() {
                Notice::Read(bytes, kind) => {
                    assert_eq!(bytes, [0, 1, 2, 3]);
                    assert_eq!(kind, WINHTTP_WEB_SOCKET_BINARY_FRAGMENT_BUFFER_TYPE);
                }
                _ => panic!("expected a copied PCM fragment"),
            }
            drop(state);
            assert!(weak.upgrade().is_some());
            unsafe {
                callback(
                    std::ptr::null_mut(),
                    context,
                    WINHTTP_CALLBACK_STATUS_HANDLE_CLOSING,
                    std::ptr::null_mut(),
                    0,
                );
            }
            assert!(weak.upgrade().is_none());
        }

        #[test]
        fn real_winhttp_request_releases_its_callback_context_without_network() {
            unsafe {
                let session = Handle::checked(
                    WinHttpOpen(
                        PCWSTR(wide("GameMate offline test").as_ptr()),
                        WINHTTP_ACCESS_TYPE_NO_PROXY,
                        PCWSTR::null(),
                        PCWSTR::null(),
                        WINHTTP_FLAG_ASYNC,
                    ),
                    "test session",
                )
                .unwrap();
                let connect = Handle::checked(
                    WinHttpConnect(session.0, PCWSTR(wide("127.0.0.1").as_ptr()), 443, 0),
                    "test connect",
                )
                .unwrap();
                let request = Handle::checked(
                    WinHttpOpenRequest(
                        connect.0,
                        PCWSTR(wide("GET").as_ptr()),
                        PCWSTR(wide("/").as_ptr()),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        std::ptr::null(),
                        WINHTTP_FLAG_SECURE,
                    ),
                    "test request",
                )
                .unwrap();
                let (state, _rx) = state();
                let weak = Arc::downgrade(&state);
                install_callback(request.0).unwrap();
                let context = Arc::into_raw(Arc::clone(&state)) as usize;
                WinHttpSetOption(
                    Some(request.0),
                    WINHTTP_OPTION_CONTEXT_VALUE,
                    Some(&context.to_ne_bytes()),
                )
                .unwrap();
                drop(state);
                assert!(weak.upgrade().is_some());
                drop(request);
                let deadline = Instant::now() + Duration::from_secs(2);
                while weak.upgrade().is_some() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(1));
                }
                assert!(
                    weak.upgrade().is_none(),
                    "HANDLE_CLOSING must release native ownership"
                );
            }
        }
    }
}

#[cfg(not(windows))]
mod native {
    use super::*;
    pub(super) struct Socket;
    impl Socket {
        pub(super) fn open(_: &str, _: &str, _: &impl Fn() -> bool) -> Result<Self, String> {
            Err("百炼流式语音需要 Windows WinHTTP".into())
        }
    }
    pub(super) fn task_id() -> Result<String, String> {
        Err("需要 Windows".into())
    }
    impl Wire for Socket {
        fn send(&mut self, _: Value, _: &impl Fn() -> bool) -> Result<(), String> {
            Err("需要 Windows".into())
        }
        fn receive(&mut self, _: &impl Fn() -> bool, _: Instant) -> Result<Frame, String> {
            Err("需要 Windows".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    fn request() -> TtsSpeakRequest {
        TtsSpeakRequest {
            text: "保持距离，等待机会。".into(),
            provider: "bailian-tts".into(),
            voice: "cosyvoice-v3.5-plus-test".into(),
            base_url: "wss://workspace-123.cn-beijing.maas.aliyuncs.com/api-ws/v1/inference".into(),
            model: MODEL.into(),
            api_key: Some("offline-key".into()),
            tone: crate::protocol::PersonaTone::GentleBuddy,
            persistent_cache: false,
        }
    }

    #[test]
    fn companion_clones_use_reference_delivery_without_an_instruction() {
        let mut req = request();
        for tone in crate::audio::masters::ALL_PERSONA_TONES {
            req.tone = tone.clone();
            let event = run_task(&req, "test");
            let params = &event["payload"]["parameters"];
            assert_eq!(event["payload"]["model"], MODEL);
            assert_eq!(params["voice"], req.voice);
            assert!(params.get("instruction").is_none(), "{tone:?}");
        }
    }

    fn server(name: &str) -> Frame {
        Frame::Text(
            serde_json::to_vec(&json!({"header": {"task_id": "test", "event": name}})).unwrap(),
            true,
        )
    }

    #[derive(Default)]
    struct Fake {
        incoming: VecDeque<Frame>,
        sent: Vec<Value>,
        reads: usize,
    }
    impl Wire for Fake {
        fn send(&mut self, event: Value, cancelled: &impl Fn() -> bool) -> Result<(), String> {
            check_cancel(cancelled)?;
            if event["header"]["action"] != "run-task" {
                assert!(self.reads > 0);
            }
            self.sent.push(event);
            Ok(())
        }
        fn receive(
            &mut self,
            cancelled: &impl Fn() -> bool,
            deadline: Instant,
        ) -> Result<Frame, String> {
            check_cancel(cancelled)?;
            assert!(deadline > Instant::now());
            self.reads += 1;
            self.incoming
                .pop_front()
                .ok_or_else(|| "mock timeout".into())
        }
    }

    #[test]
    fn official_beijing_workspace_only() {
        assert!(endpoint_host(&request().base_url).is_ok());
        for url in [
            "ws://workspace.cn-beijing.maas.aliyuncs.com/api-ws/v1/inference",
            "wss://cn-beijing.maas.aliyuncs.com/api-ws/v1/inference",
            "wss://a.b.cn-beijing.maas.aliyuncs.com/api-ws/v1/inference",
            "wss://a.cn-beijing.maas.aliyuncs.com.evil.com/api-ws/v1/inference",
            "wss://a@b.cn-beijing.maas.aliyuncs.com/api-ws/v1/inference",
            "wss://a.cn-beijing.maas.aliyuncs.com:443/api-ws/v1/inference",
            "wss://a.cn-beijing.maas.aliyuncs.com/api-ws/v1/inference?x=1",
            "wss://a.ap-southeast-1.maas.aliyuncs.com/api-ws/v1/inference",
        ] {
            assert!(endpoint_host(url).is_err(), "{url}");
        }
    }

    #[test]
    fn duplex_order_and_pcm_fragments_preserve_samples_and_text() {
        let req = request();
        let mut fake = Fake {
            incoming: [
                server("task-started"),
                Frame::Binary(vec![0, 1, 2], false),
                Frame::Binary(vec![3, 4, 5], true),
                server("result-generated"),
                server("task-finished"),
            ]
            .into(),
            ..Default::default()
        };
        let mut pcm = Vec::new();
        run_session(&mut fake, &req, "test", &|| false, |bytes| {
            assert_eq!(bytes.len() % 2, 0);
            pcm.extend_from_slice(bytes);
            Ok(())
        })
        .unwrap();
        assert_eq!(pcm, [0, 1, 2, 3, 4, 5]);
        assert_eq!(
            fake.sent
                .iter()
                .map(|v| v["header"]["action"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["run-task", "continue-task", "finish-task"]
        );
        assert!(fake.sent.iter().all(|v| v["header"]["task_id"] == "test"));
        assert_eq!(fake.sent[0]["payload"]["parameters"]["format"], "pcm");
        assert_eq!(fake.sent[0]["payload"]["parameters"]["sample_rate"], 24000);
        assert_eq!(fake.sent[0]["payload"]["parameters"]["enable_ssml"], false);
        assert_eq!(fake.sent[1]["payload"]["input"]["text"], req.text);
        assert_eq!(fake.sent[2]["payload"]["input"], json!({}));
    }

    #[test]
    fn conversational_opener_is_sent_as_plain_text() {
        let mut req = request();
        req.text = "忙完啦？来，姐姐陪你聊聊。".to_string();
        let mut fake = Fake {
            incoming: [
                server("task-started"),
                Frame::Binary(vec![0, 0], true),
                server("task-finished"),
            ]
            .into(),
            ..Fake::default()
        };
        run_session(&mut fake, &req, "test", &|| false, |_| Ok(())).unwrap();
        assert_eq!(fake.sent.len(), 3);
        assert_eq!(fake.sent[0]["payload"]["parameters"]["enable_ssml"], false);
        assert_eq!(fake.sent[1]["payload"]["input"]["text"], req.text);
    }

    #[test]
    fn timed_fake_session_separates_task_start_from_audio_without_waiting_for_eof() {
        use crate::voice_timing::VoiceTrace;
        use std::cell::Cell;
        use std::rc::Rc;
        struct Paced {
            fake: Fake,
            reads: Rc<Cell<usize>>,
        }
        impl Wire for Paced {
            fn send(&mut self, event: Value, cancel: &impl Fn() -> bool) -> Result<(), String> {
                self.fake.send(event, cancel)
            }
            fn receive(
                &mut self,
                cancel: &impl Fn() -> bool,
                deadline: Instant,
            ) -> Result<Frame, String> {
                self.reads.set(self.reads.get() + 1);
                if self.reads.get() == 1 || self.reads.get() == 3 {
                    std::thread::sleep(Duration::from_millis(30));
                }
                self.fake.receive(cancel, deadline)
            }
        }
        let reads = Rc::new(Cell::new(0));
        let mut wire = Paced {
            fake: Fake {
                incoming: [
                    server("task-started"),
                    Frame::Binary(vec![], true),
                    Frame::Binary(vec![1, 2, 3, 4], true),
                    server("task-finished"),
                ]
                .into(),
                ..Default::default()
            },
            reads: reads.clone(),
        };
        let (trace, path) = VoiceTrace::capture(Instant::now());
        let trace = trace.provider("bailian-tts");
        let mut pcm = Vec::new();
        trace
            .scope(|| {
                run_session(&mut wire, &request(), "test", &|| false, |bytes| {
                    assert_eq!(
                        reads.get(),
                        3,
                        "first PCM must reach the consumer before task-finished"
                    );
                    pcm.extend_from_slice(bytes);
                    Ok(())
                })
            })
            .unwrap();
        let entries: Vec<Value> = std::fs::read_to_string(&path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(
            entries
                .iter()
                .map(|v| v["stage"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [
                "RunTaskSent",
                "TaskStarted",
                "TextSent",
                "FinishTaskSent",
                "FirstAudioBytes"
            ]
        );
        assert!(entries[1]["elapsed_ms"].as_u64().unwrap() >= 20);
        assert!(
            entries[4]["elapsed_ms"].as_u64().unwrap()
                >= entries[2]["elapsed_ms"].as_u64().unwrap() + 20
        );
        assert!(
            entries
                .iter()
                .all(|v| v["provider"] == "bailian" && v.as_object().unwrap().len() == 5)
        );
        assert_eq!(pcm, [1, 2, 3, 4]);
        drop(trace);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn whole_reply_uses_one_connection_and_task_and_accepts_text_after_first_pcm() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};
        #[derive(Default)]
        struct Log {
            sent: Vec<Value>,
            closed: usize,
            clock_ms: u64,
            pcm_at: Vec<u64>,
        }
        struct Duplex {
            log: Arc<Mutex<Log>>,
            incoming: VecDeque<Frame>,
        }
        impl Drop for Duplex {
            fn drop(&mut self) {
                self.log.lock().unwrap().closed += 1;
            }
        }
        impl Wire for Duplex {
            fn send(&mut self, value: Value, stop: &impl Fn() -> bool) -> Result<(), String> {
                check_cancel(stop)?;
                let task = value["header"]["task_id"].as_str().unwrap();
                match value["header"]["action"].as_str().unwrap() {
                    "run-task" => {
                        self.log.lock().unwrap().clock_ms += 400;
                        self.incoming.push_back(Frame::Text(
                            serde_json::to_vec(
                                &json!({"header":{"event":"task-started","task_id":task}}),
                            )
                            .unwrap(),
                            true,
                        ));
                    }
                    "continue-task" => self.incoming.push_back(Frame::Binary(vec![0; 1920], true)),
                    "finish-task" => self.incoming.push_back(Frame::Text(
                        serde_json::to_vec(
                            &json!({"header":{"event":"task-finished","task_id":task}}),
                        )
                        .unwrap(),
                        true,
                    )),
                    _ => panic!("unexpected event"),
                }
                self.log.lock().unwrap().sent.push(value);
                Ok(())
            }
            fn receive(&mut self, _: &impl Fn() -> bool, _: Instant) -> Result<Frame, String> {
                panic!("duplex driver must poll rather than block waiting for audio")
            }
            fn poll(
                &mut self,
                stop: &impl Fn() -> bool,
                _: Instant,
            ) -> Result<Option<Frame>, String> {
                check_cancel(stop)?;
                Ok(self.incoming.pop_front())
            }
        }
        let log = Arc::new(Mutex::new(Log::default()));
        let opens = AtomicUsize::new(0);
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tx.try_send("保持距离，等待机会。".into()).unwrap();
        let mut later_text = Some(tx);
        let mut frames = 0;
        stream_turn_with(
            &request(),
            rx,
            || false,
            |_| {
                frames += 1;
                {
                    let mut log = log.lock().unwrap();
                    log.clock_ms += 40;
                    let at = log.clock_ms;
                    log.pcm_at.push(at);
                }
                if let Some(tx) = later_text.take() {
                    let guard = log.lock().unwrap();
                    assert_eq!(
                        guard.sent.len(),
                        2,
                        "first PCM precedes finish-task and the later text"
                    );
                    drop(guard);
                    tx.try_send("看到破绽之后再行动。".into()).unwrap();
                    // Closing input now must send exactly one finish-task.
                }
                Ok(())
            },
            |_, _, _| {
                opens.fetch_add(1, Ordering::SeqCst);
                log.lock().unwrap().clock_ms += 300;
                Ok(Duplex {
                    log: log.clone(),
                    incoming: VecDeque::new(),
                })
            },
        )
        .unwrap();
        let log = log.lock().unwrap();
        assert_eq!(opens.load(Ordering::SeqCst), 1);
        assert_eq!(log.closed, 1);
        assert_eq!(frames, 2);
        assert_eq!(
            log.sent
                .iter()
                .map(|v| v["header"]["action"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["run-task", "continue-task", "continue-task", "finish-task"]
        );
        let id = &log.sent[0]["header"]["task_id"];
        assert!(log.sent.iter().all(|v| &v["header"]["task_id"] == id));
        let texts: String = log
            .sent
            .iter()
            .filter_map(|v| v["payload"]["input"]["text"].as_str())
            .collect();
        assert_eq!(texts, "保持距离，等待机会。看到破绽之后再行动。");
        let continuous_pcm_at = log.pcm_at.clone();
        drop(log);

        // Reproduce the old speech.rs policy: invoke the transport separately
        // for each sentence. This is a lifecycle comparison, not a cloud benchmark.
        let baseline = Arc::new(Mutex::new(Log::default()));
        let baseline_opens = AtomicUsize::new(0);
        for sentence in ["保持距离，等待机会。", "看到破绽之后再行动。"] {
            let (tx, rx) = tokio::sync::mpsc::channel(4);
            tx.try_send(sentence.to_string()).unwrap();
            drop(tx);
            stream_turn_with(
                &request(),
                rx,
                || false,
                |_| {
                    let mut log = baseline.lock().unwrap();
                    log.clock_ms += 40;
                    let at = log.clock_ms;
                    log.pcm_at.push(at);
                    Ok(())
                },
                |_, _, _| {
                    baseline_opens.fetch_add(1, Ordering::SeqCst);
                    baseline.lock().unwrap().clock_ms += 300;
                    Ok(Duplex {
                        log: baseline.clone(),
                        incoming: VecDeque::new(),
                    })
                },
            )
            .unwrap();
        }
        let baseline = baseline.lock().unwrap();
        assert_eq!(baseline_opens.load(Ordering::SeqCst), 2);
        assert_eq!(baseline.closed, 2);
        assert_eq!(
            baseline
                .sent
                .iter()
                .filter(|v| v["header"]["action"] == "run-task")
                .count(),
            2
        );
        // Controlled logical time: 300 ms connection + 400 ms task startup +
        // 40 ms first PCM. These are injected fixture costs, never live metrics.
        assert_eq!(baseline.pcm_at, [740, 1480]);
        assert_eq!(continuous_pcm_at, [740, 780]);
    }

    #[test]
    fn pending_text_does_not_finish_the_task_and_can_be_cancelled() {
        let stop = std::cell::Cell::new(false);
        struct Idle<'a> {
            stop: &'a std::cell::Cell<bool>,
            sent: Vec<Value>,
            polls: usize,
        }
        impl Wire for Idle<'_> {
            fn send(&mut self, value: Value, _: &impl Fn() -> bool) -> Result<(), String> {
                self.sent.push(value);
                Ok(())
            }
            fn receive(&mut self, _: &impl Fn() -> bool, _: Instant) -> Result<Frame, String> {
                panic!()
            }
            fn poll(&mut self, _: &impl Fn() -> bool, _: Instant) -> Result<Option<Frame>, String> {
                self.polls += 1;
                if self.polls == 1 {
                    return Ok(Some(server("task-started")));
                }
                self.stop.set(true);
                Ok(None)
            }
        }
        let mut wire = Idle {
            stop: &stop,
            sent: Vec::new(),
            polls: 0,
        };
        let error = run_session_input(
            &mut wire,
            &request(),
            "test",
            &|| stop.get(),
            || TextInput::Pending,
            |_| panic!(),
        )
        .unwrap_err();
        assert_eq!(error, "stream cancelled");
        assert_eq!(
            wire.sent.len(),
            1,
            "pending input must never be mistaken for EOF"
        );
    }

    #[test]
    fn fragmented_json_is_reassembled() {
        let Frame::Text(bytes, _) = server("task-started") else {
            unreachable!()
        };
        let mut fake = Fake {
            incoming: [
                Frame::Text(bytes[..9].to_vec(), false),
                Frame::Text(bytes[9..].to_vec(), true),
                Frame::Binary(vec![0, 0], true),
                server("task-finished"),
            ]
            .into(),
            ..Default::default()
        };
        run_session(&mut fake, &request(), "test", &|| false, |_| Ok(())).unwrap();
    }

    #[test]
    fn rejects_disconnect_empty_or_truncated_audio_and_bad_events() {
        for frames in [
            vec![Frame::Close],
            vec![server("task-finished")],
            vec![Frame::Binary(vec![0, 1], true)],
            vec![server("task-started"), server("task-finished")],
            vec![
                server("task-started"),
                Frame::Binary(vec![0], true),
                server("task-finished"),
            ],
            vec![Frame::Text(b"bad-json".to_vec(), true)],
            vec![Frame::Text(vec![b' '; MAX_EVENT_BYTES + 1], true)],
            vec![server("task-started"), server("task-started")],
            vec![server("task-failed")],
        ] {
            let mut fake = Fake {
                incoming: frames.into(),
                ..Default::default()
            };
            assert!(run_session(&mut fake, &request(), "test", &|| false, |_| Ok(())).is_err());
        }
        let mut fake = Fake {
            incoming: [server("task-started")].into(),
            ..Default::default()
        };
        assert!(
            run_session(&mut fake, &request(), "different-id", &|| false, |_| Ok(()))
                .unwrap_err()
                .contains("task_id")
        );
    }

    #[test]
    fn cancellation_callback_failure_and_timeout_propagate() {
        let mut fake = Fake::default();
        assert!(
            run_session(&mut fake, &request(), "test", &|| true, |_| panic!())
                .unwrap_err()
                .contains("cancelled")
        );
        assert!(fake.sent.is_empty());
        let mut fake = Fake {
            incoming: [server("task-started"), Frame::Binary(vec![0, 1], true)].into(),
            ..Default::default()
        };
        assert_eq!(
            run_session(&mut fake, &request(), "test", &|| false, |_| Err(
                "sink stopped".into()
            ))
            .unwrap_err(),
            "sink stopped"
        );
        let mut fake = Fake::default();
        assert!(
            run_session(&mut fake, &request(), "test", &|| false, |_| Ok(()))
                .unwrap_err()
                .contains("timeout")
        );
    }

    #[test]
    fn cancellation_during_pcm_callback_stops_the_remaining_samples() {
        let stopped = std::cell::Cell::new(false);
        let mut fake = Fake {
            incoming: [
                server("task-started"),
                Frame::Binary(vec![0], true),
                Frame::Binary(vec![1, 2, 3], true),
                server("task-finished"),
            ]
            .into(),
            ..Default::default()
        };
        let mut pcm = Vec::new();
        let result = run_session(&mut fake, &request(), "test", &|| stopped.get(), |bytes| {
            pcm.extend_from_slice(bytes);
            stopped.set(true);
            Ok(())
        });
        assert!(result.unwrap_err().contains("cancelled"));
        assert_eq!(pcm, [0, 1]);
        assert_eq!(fake.incoming.len(), 1);
    }

    #[test]
    fn rejects_bad_requests_without_network_access() {
        let mut req = request();
        req.api_key = Some("injected\r\nheader".into());
        assert!(stream(&req, || false, |_| panic!()).is_err());
        req.api_key = Some("valid-key".into());
        req.model = "wrong-model".into();
        assert!(stream(&req, || false, |_| panic!()).is_err());
        req.model = MODEL.into();
        req.text = "中".repeat(20_001);
        assert!(stream(&req, || false, |_| panic!()).is_err());
        req.text.clear();
        assert!(stream(&req, || false, |_| panic!()).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn task_id_is_a_fresh_uuid_v4() {
        let a = native::task_id().unwrap();
        let b = native::task_id().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert!(matches!(&a[19..20], "8" | "9" | "a" | "b"));
    }

    #[cfg(windows)]
    #[test]
    fn native_wait_checks_cancel_and_deadline_without_a_server() {
        assert!(
            native::wait_error_for_test(&|| true, Instant::now() + IO_TIMEOUT)
                .contains("cancelled")
        );
        assert!(native::wait_error_for_test(&|| false, Instant::now()).contains("超时"));
        let start = Instant::now();
        assert!(
            native::wait_error_for_test(
                &|| start.elapsed() >= Duration::from_millis(15),
                start + IO_TIMEOUT
            )
            .contains("cancelled")
        );
        assert!(start.elapsed() < Duration::from_millis(500));
    }
}
