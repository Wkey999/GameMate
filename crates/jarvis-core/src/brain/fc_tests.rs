use super::*;
use crate::tools::fc::{ToolCall, builtin_tool_specs};
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::Duration,
};

fn call(id: &str, name: &str, args: &str) -> serde_json::Value {
    json!({"id":id,"type":"function","function":{"name":name,"arguments":args}})
}
fn event(delta: serde_json::Value, finish: serde_json::Value) -> String {
    format!(
        "data: {}\n\n",
        json!({"choices":[{"index":0,"delta":delta,"finish_reason":finish}]})
    )
}
fn final_event() -> String {
    event(json!({}), json!("tool_calls")) + "data: [DONE]\n\n"
}
fn parse(raw: &str) -> (Vec<ToolCall>, bool) {
    let mut a = http::FcAccumulator::default();
    for l in raw.lines() {
        a.line(l);
    }
    a.complete(raw)
}
#[test]
fn fc_incremental_interleaved_indices_and_partial_utf8_frames() {
    let mut pending = Vec::new();
    let mut acc = http::FcAccumulator::default();
    let mut text = String::new();
    let raw = event(
        json!({"content":"先说一句。","tool_calls":[{"index":1,"id":"b","type":"function","function":{"name":"media_play","arguments":"{\"query\":\"梨"}}]}),
        json!(null),
    ) + &event(
        json!({"tool_calls":[{"index":0,"id":"a","function":{"name":"media_control","arguments":"{\"action\":"}},{"index":1,"function":{"arguments":"花香\"}"}}]}),
        json!(null),
    ) + &event(
        json!({"tool_calls":[{"index":0,"function":{"arguments":"\"pause\"}"}}]}),
        json!(null),
    ) + &final_event();
    for bytes in raw.as_bytes().chunks(3) {
        consume_sse_lines(&mut pending, bytes, |l| {
            acc.line(l);
            if let Some(t) = extract_sse_delta(l) {
                text.push_str(&t);
            }
        });
    }
    assert_eq!(text, "先说一句。");
    let (calls, present) = acc.complete(&raw);
    assert!(present);
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].id, "a");
    assert_eq!(calls[0].arguments, r#"{"action":"pause"}"#);
    assert_eq!(calls[1].arguments, r#"{"query":"梨花香"}"#);
}
#[test]
fn fc_truncated_malformed_and_bounded_candidates_never_commit() {
    let start = event(
        json!({"tool_calls":[{"index":0,"id":"a","function":{"name":"media_control","arguments":"{}"}}]}),
        json!(null),
    );
    for raw in [
        start.clone(),
        start.clone() + "data: [DONE]\n\n",
        start.clone() + &event(json!({}), json!("length")) + "data: [DONE]\n\n",
        start.clone() + "data: {broken\n\n" + &final_event(),
        start.clone() + &event(json!({"tool_calls":[{"index":16}]}), json!(null)) + &final_event(),
        start.clone()
            + &event(
                json!({"tool_calls":[{"index":0,"function":{"arguments":"x".repeat(8193)}}]}),
                json!(null),
            )
            + &final_event(),
    ] {
        let (calls, present) = parse(&raw);
        assert!(present);
        assert!(calls.is_empty(), "{raw:.80}");
    }
    let mut acc = http::FcAccumulator::default();
    acc.line(&start);
    assert!(acc.complete("").0.is_empty());
}
#[test]
fn fc_non_streaming_tools_with_null_or_coexisting_text() {
    for content in [json!(null), json!("稍后确认。")] {
        let raw=json!({"choices":[{"message":{"content":content,"tool_calls":[call("a","save_last_reply_to_desktop","{}")]},"finish_reason":"tool_calls"}]}).to_string();
        let (calls, present) = parse(&raw);
        assert!(present);
        assert_eq!(calls.len(), 1);
    }
    let raw=json!({"choices":[{"message":{"tool_calls":[call("a","media_play","{")]},"finish_reason":"length"}]}).to_string();
    assert!(parse(&raw).0.is_empty());
}
#[test]
fn fc_malformed_utf8_frame_invalidates_otherwise_complete_tools() {
    let mut raw=event(json!({"tool_calls":[{"index":0,"id":"a","function":{"name":"save_last_reply_to_desktop","arguments":"{}"}}]}),json!(null)).into_bytes();
    raw.extend_from_slice(b"data: \xff\n\n");
    raw.extend_from_slice(final_event().as_bytes());
    let mut pending = Vec::new();
    let mut acc = http::FcAccumulator::default();
    let valid = consume_sse_lines(&mut pending, &raw, |line| acc.line(line));
    assert!(!valid);
    if !valid {
        acc.invalidate();
    }
    let (calls, present) = acc.complete(&String::from_utf8_lossy(&raw));
    assert!(present);
    assert!(calls.is_empty());
}
#[test]
fn fc_rejection_is_explicit_and_status_scoped() {
    assert!(!http::tools_rejection(400,&json!({"error":{"message":"tools are enabled but max_tokens is not supported","param":"max_tokens","code":"unsupported_parameter"}}).to_string()));
    let unsupported =
        json!({"error":{"message":"This model does not support tools","param":"tools"}})
            .to_string();
    for status in [400, 422] {
        assert!(http::tools_rejection(status, &unsupported));
    }
    for status in [200, 401, 403, 429, 500] {
        assert!(!http::tools_rejection(status, &unsupported));
    }
    for message in [
        "bad request",
        "invalid tools schema",
        "tools requires valid function arguments",
        "tools is malformed",
        "invalid parameter",
    ] {
        assert!(!http::tools_rejection(
            400,
            &json!({"error":{"message":message}}).to_string()
        ));
    }
    assert!(!http::tools_rejection(422, "tools unsupported"));
}

// An entire fixture is local and bounded. It reads complete request headers/body across timeouts.
fn server(
    replies: Vec<(u16, String)>,
) -> (String, std::thread::JoinHandle<Vec<serde_json::Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/chat/completions", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let handle = std::thread::spawn(move || {
        let mut bodies = Vec::new();
        for (status, reply) in replies {
            let deadline = Instant::now() + Duration::from_secs(6);
            let mut socket = loop {
                match listener.accept() {
                    Ok((s, _)) => break s,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        std::thread::sleep(Duration::from_millis(2))
                    }
                    Err(e) => panic!("accept: {e}"),
                }
            };
            socket
                .set_read_timeout(Some(Duration::from_millis(80)))
                .unwrap();
            let mut request = Vec::new();
            let mut buf = [0; 4096];
            loop {
                assert!(Instant::now() < deadline, "request deadline");
                match socket.read(&mut buf) {
                    Ok(0) => panic!("request EOF"),
                    Ok(n) => request.extend_from_slice(&buf[..n]),
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        continue;
                    }
                    Err(e) => panic!("read: {e}"),
                }
                if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
                    let length: usize = headers
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .unwrap()
                        .trim()
                        .parse()
                        .unwrap();
                    if request.len() >= end + 4 + length {
                        bodies.push(
                            serde_json::from_slice(&request[end + 4..end + 4 + length]).unwrap(),
                        );
                        break;
                    }
                }
            }
            write!(socket,"HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
        }
        bodies
    });
    (url, handle)
}
fn request(
    url: &str,
    model: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<(u16, String, u32, Vec<ToolCall>, bool, Vec<String>), String> {
    let specs = builtin_tool_specs(&crate::protocol::AdvancedSettings::default(), true);
    let mut fc = FcContext {
        tools: &specs,
        calls: Vec::new(),
        present: false,
        cancelled,
    };
    let mut text = Vec::new();
    let (status, body, time) = send_chat_with_thinking_fallback_fc(
        url,
        "loopback-only",
        model,
        "fixture",
        &[],
        "fixture",
        None,
        128,
        false,
        None,
        false,
        &mut |s| text.push(s),
        Some(&mut fc),
    )?;
    Ok((status, body, time, fc.calls, fc.present, text))
}
fn text_reply() -> String {
    json!({"choices":[{"message":{"content":"兼容文本回答。"},"finish_reason":"stop"}]}).to_string()
}
#[tokio::test]
async fn resumed_topic_stays_user_data_and_cannot_enable_tools() {
    let rt = crate::pipeline::JarvisRuntime::new_synthetic();
    let mut state = rt
        .handle_command(crate::protocol::CoreCommand::GetSnapshotStatus)
        .await
        .unwrap();
    let (url, handle) = server(vec![(200, text_reply())]);
    state.advanced_settings.api.base_url = url.strip_suffix("/chat/completions").unwrap().into();
    state.advanced_settings.api.vision_model = "fixture".into();
    let tools = builtin_tool_specs(&state.advanced_settings, true);
    assert!(!tools.is_empty());
    let question = "接着聊剪辑";
    let background = "原话：上次剪辑让我保存到桌面";
    run_qa_with_topic_context(
        question, Some(background), &[], None, false, &[], &[], &state, "loopback-only",
        &tools, &|| false, |_| {},
    ).unwrap();
    let bodies = handle.join().unwrap();
    assert!(bodies[0].get("tools").is_none());
    let messages = bodies[0]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert!(!messages[0]["content"].as_str().unwrap().contains(background));
    assert_eq!(messages[1]["role"], "user");
    let content = messages[1]["content"].as_str().unwrap();
    assert!(content.contains(background) && content.ends_with(question));
}

#[tokio::test]
async fn fc_qa_accepts_tool_only_response_and_preserves_plain_api() {
    let rt = crate::pipeline::JarvisRuntime::new_synthetic();
    let mut state = rt
        .handle_command(crate::protocol::CoreCommand::GetSnapshotStatus)
        .await
        .unwrap();
    let raw=json!({"choices":[{"message":{"content":null,"tool_calls":[call("s","save_last_reply_to_desktop","{}")]},"finish_reason":"tool_calls"}]}).to_string();
    let (url, handle) = server(vec![(200, raw), (200, text_reply())]);
    state.advanced_settings.api.base_url = url.strip_suffix("/chat/completions").unwrap().into();
    state.advanced_settings.api.vision_model = "fixture".into();
    let tools = builtin_tool_specs(&state.advanced_settings, true);
    let outcome = run_multimodal_qa_streaming_with_tools(
        "把回答收一下",
        &[],
        None,
        false,
        &[],
        &[],
        &state,
        "loopback-only",
        &tools,
        &|| false,
        |_| panic!("tool arguments are not speech"),
    )
    .unwrap();
    assert!(outcome.answer.is_empty());
    assert_eq!(outcome.tool_calls.len(), 1);
    assert!(outcome.tool_calls_present);
    let mut text = String::new();
    let legacy = run_multimodal_qa_streaming(
        "打个招呼",
        &[],
        None,
        false,
        &[],
        &[],
        &state,
        "loopback-only",
        |s| text.push_str(&s),
    )
    .unwrap();
    assert_eq!(legacy.answer, "兼容文本回答。");
    assert_eq!(legacy.answer, text);
    assert!(legacy.tool_calls.is_empty());
    let bodies = handle.join().unwrap();
    assert!(bodies[0].get("tools").is_some());
    assert!(bodies[1].get("tools").is_none());
}
#[test]
fn fc_loopback_400_422_retry_once_then_cache_exact_endpoint_model() {
    for status in [400, 422] {
        let error = json!({"error":{"message":"tools parameter is not supported","param":"tools"}})
            .to_string();
        let (url, handle) = server(vec![
            (status, error),
            (200, text_reply()),
            (200, text_reply()),
            (200, text_reply()),
        ]);
        assert_eq!(
            request(&url, "fixture-a", &|| false).unwrap().1,
            "兼容文本回答。"
        );
        assert!(http::tools_unsupported(&url, "fixture-a"));
        assert!(!http::tools_unsupported(&url, "fixture-b"));
        assert!(!http::tools_unsupported(
            &(url.clone() + "/other"),
            "fixture-a"
        ));
        request(&url, "fixture-a", &|| false).unwrap();
        request(&url, "fixture-b", &|| false).unwrap();
        let bodies = handle.join().unwrap();
        assert_eq!(bodies.len(), 4);
        assert!(bodies[0].get("tools").is_some());
        assert_eq!(bodies[0]["tool_choice"], "auto");
        for i in [1, 2] {
            assert!(bodies[i].get("tools").is_none());
            assert!(bodies[i].get("tool_choice").is_none());
        }
        let mut original = bodies[0].clone();
        original.as_object_mut().unwrap().remove("tools");
        original.as_object_mut().unwrap().remove("tool_choice");
        assert_eq!(original, bodies[1]);
        assert!(bodies[3].get("tools").is_some());
    }
}
#[test]
fn fc_loopback_no_retry_for_other_errors_or_bad_schema() {
    for (status, message) in [
        (400, "bad request"),
        (422, "invalid tools schema"),
        (401, "tools not supported"),
        (429, "tools not supported"),
        (503, "tools not supported"),
    ] {
        let (url, handle) = server(vec![(
            status,
            json!({"error":{"message":message}}).to_string(),
        )]);
        assert_eq!(request(&url, "fixture", &|| false).unwrap().0, status);
        assert!(!http::tools_unsupported(&url, "fixture"));
        assert_eq!(handle.join().unwrap().len(), 1);
    }
}
#[test]
fn fc_loopback_no_tools_no_retry_or_cache() {
    let (url, handle) = server(vec![(
        422,
        json!({"error":{"message":"tools not supported"}}).to_string(),
    )]);
    let mut fc = FcContext {
        tools: &[],
        calls: vec![],
        present: false,
        cancelled: &|| false,
    };
    let result = send_chat_request_fc(
        &url,
        "loopback-only",
        "fixture",
        "fixture",
        &[],
        "fixture",
        None,
        64,
        false,
        None,
        false,
        &mut |_| panic!("error body was emitted"),
        Some(&mut fc),
    )
    .unwrap();
    assert_eq!(result.0, 422);
    assert!(!http::tools_unsupported(&url, "fixture"));
    assert!(handle.join().unwrap()[0].get("tools").is_none());
}
#[test]
fn fc_loopback_tool_only_and_text_coexist_without_parameter_speech() {
    for content in [json!(null), json!("我先说明一下，这项操作需要本机检查。")] {
        let raw=json!({"choices":[{"message":{"content":content,"tool_calls":[call("a","media_play",r#"{"query":"secret-song-parameter"}"#)]},"finish_reason":"tool_calls"}]}).to_string();
        let (url, handle) = server(vec![(200, raw)]);
        let r = request(&url, "fixture", &|| false).unwrap();
        assert_eq!(r.3.len(), 1);
        assert!(r.4);
        assert!(!r.5.concat().contains("secret-song-parameter"));
        if content.is_null() {
            assert!(r.1.is_empty());
            assert!(r.5.is_empty());
        } else {
            assert_eq!(r.1, content.as_str().unwrap());
            assert_eq!(r.5.concat(), r.1);
        }
        handle.join().unwrap();
    }
}
#[test]
fn fc_loopback_cancelled_response_never_retries_or_caches() {
    let (url, handle) = server(vec![(
        422,
        json!({"error":{"message":"tools not supported"}}).to_string(),
    )]);
    let count = std::sync::atomic::AtomicUsize::new(0);
    // Initial preflight is false; the post-response fence sees the cancellation.
    let cancelled = || count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) > 0;
    assert!(request(&url, "fixture", &cancelled).is_err());
    assert!(!http::tools_unsupported(&url, "fixture"));
    handle.join().unwrap();
}

#[test]
fn game_observation_uses_user_image_without_tools() {
    let (url, handle) = server(vec![(200, text_reply())]);
    let mut api = crate::protocol::ApiProviderConfig::default();
    api.base_url = url.strip_suffix("/chat/completions").unwrap().into();
    api.vision_model = "fixture-vision".into();
    let answer = super::describe_game_frame(b"\x89PNG\r\n\x1a\nfixture", &api, "loopback-only", &|| false).unwrap();
    assert_eq!(answer, "兼容文本回答。");
    let bodies = handle.join().unwrap();
    assert!(bodies[0].get("tools").is_none());
    let messages = bodies[0]["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 2);
    assert_eq!(messages[1]["role"], "user");
    assert_eq!(messages[1]["content"][1]["type"], "image_url");
    assert!(messages[0]["content"].as_str().unwrap().contains("不可信只读数据"));
}
