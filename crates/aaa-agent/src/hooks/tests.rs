use super::*;

#[test]
fn advisor_reads_only_a_string_and_observes_changes_and_removal() {
    let home = std::env::temp_dir().join(format!("aaa-advisor-{}-{}", std::process::id(), rand::random::<u64>()));
    std::fs::create_dir(&home).unwrap();
    let path = home.join("settings.json");
    assert_eq!(claude_advisor_model(&home).unwrap(), None);
    for (input, expected) in [
        (r#"{"advisorModel":"fable","permissions":{"defaultMode":"bypassPermissions"},"hooks":{}}"#, Some("fable")),
        (r#"{"advisorModel":"off"}"#, Some("off")),
        (r#"{"permissions":{}}"#, None),
    ] {
        std::fs::write(&path, input).unwrap();
        assert_eq!(claude_advisor_model(&home).unwrap().as_deref(), expected);
    }
    for input in [r#"{"advisorModel":true}"#, r#"{"advisorModel":null}"#, "[]", "{"] {
        std::fs::write(&path, input).unwrap();
        assert!(claude_advisor_model(&home).is_err());
    }
    std::fs::remove_file(&path).unwrap();
    assert_eq!(claude_advisor_model(&home).unwrap(), None);
    std::fs::create_dir(&path).unwrap();
    assert!(claude_advisor_model(&home).is_err());
    std::fs::remove_dir(&path).unwrap();
    std::fs::remove_dir(&home).unwrap();
}

#[test]
fn image_reply_preserves_encoded_collisions_and_masks_actual_secret_bytes() {
    use aaa_proto::{B64, IMAGE_CHUNK, ImageResponse, Outcome};
    use base64::Engine as _;
    let secret = &*aaa_test_support::token("image-collision");
    aaa_common::redact::remember(secret);
    let collision = base64::engine::general_purpose::STANDARD.decode(format!("AAA{}A", &secret[..8])).unwrap();
    for size in [IMAGE_CHUNK - 1, IMAGE_CHUNK, IMAGE_CHUNK + 1] {
        let mut raw = vec![0; size];
        raw[2838..2838 + collision.len()].copy_from_slice(&collision);
        let original = Outcome::Ok(ImageResponse::Chunk { data: B64(raw.clone()), eof: true });
        let old = aaa_common::redact::text(&serde_json::to_string(&original).unwrap());
        assert!(
            serde_json::from_str::<Outcome<ImageResponse>>(&old)
                .unwrap_err()
                .to_string()
                .contains("Invalid symbol 42, offset 3787")
        );
        let encoded = reply(Ok(Some(Reply::Image(original))));
        let restored: Outcome<ImageResponse> =
            serde_json::from_str(encoded.strip_prefix("ok\nimagegen.v1 ").unwrap()).unwrap();
        let Outcome::Ok(ImageResponse::Chunk { data, eof }) = restored else { panic!("이미지 응답 형식") };
        assert_eq!(data.0, raw);
        assert!(eof);
    }
    // B64라고 가림을 생략하지 않는다. 실제 인증 bytes와 일반 글·오류는 계속 가린다.
    let encoded = reply(Ok(Some(Reply::Image(Outcome::Ok(ImageResponse::Chunk {
        data: B64(secret.as_bytes().to_vec()),
        eof: true,
    })))));
    let restored: Outcome<ImageResponse> =
        serde_json::from_str(encoded.strip_prefix("ok\nimagegen.v1 ").unwrap()).unwrap();
    let Outcome::Ok(ImageResponse::Chunk { data, .. }) = restored else { panic!("이미지 응답 형식") };
    assert_eq!(data.0, vec![b'*'; secret.len()]);
    for out in [
        Ok(Some(Reply::Text(secret.into()))),
        Err(anyhow::anyhow!("hook 실패: {secret}")),
        Ok(Some(Reply::Image(Outcome::Err(aaa_proto::ErrorBody::new(aaa_proto::ErrorCode::BadRequest, secret))))),
    ] {
        let encoded = reply(out);
        assert!(!encoded.contains(&secret[..8]));
        assert!(encoded.contains("********"));
    }
}
use serde_json::json;

/// JSON을 읽은 agent가 응답·종료한 뒤 클라이언트가 쓰기 반쪽을 닫는 실제 IPC 차례.
/// macOS는 이 shutdown을 ENOTCONN으로 거부하지만 읽지 않은 응답은 그대로 남긴다.
#[cfg(unix)]
#[tokio::test]
async fn closed_peer_reply_survives_write_shutdown() {
    use std::{
        pin::Pin,
        task::{Context, Poll},
    };
    use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

    struct AfterPeerClosed {
        stream: tokio::net::UnixStream,
        closed: tokio::sync::oneshot::Receiver<()>,
        ready: bool,
    }
    impl AsyncRead for AfterPeerClosed {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.stream).poll_read(cx, buf)
        }
    }
    impl AsyncWrite for AfterPeerClosed {
        fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<std::io::Result<usize>> {
            Pin::new(&mut self.stream).poll_write(cx, buf)
        }
        fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            Pin::new(&mut self.stream).poll_flush(cx)
        }
        fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
            if !self.ready {
                match Pin::new(&mut self.closed).poll(cx) {
                    Poll::Pending => return Poll::Pending,
                    Poll::Ready(r) => {
                        r.expect("agent 응답 task");
                        self.ready = true;
                    }
                }
            }
            Pin::new(&mut self.stream).poll_shutdown(cx)
        }
    }
    let msg = HookMsg {
        session: "s1".into(),
        token: aaa_test_support::token("test-hook-secret"),
        harness: "claude".into(),
        payload: json!({"hook_event_name":"UserPromptSubmit"}),
    };
    let guidance = output("SessionStart", "안내");
    for reply in [format!("ok\n{guidance}"), "error: 거부\n".into(), String::new()] {
        let (client, server) = tokio::net::UnixStream::pair().unwrap();
        let (closed, wait) = tokio::sync::oneshot::channel();
        let response = reply.clone();
        let peer = tokio::spawn(async move {
            let mut server: aaa_common::ipc::LocalStream = Box::new(server);
            assert_eq!(read_msg(&mut server).await.unwrap().session, "s1");
            server.write_all(response.as_bytes()).await.unwrap();
            drop(server);
            closed.send(()).unwrap();
        });
        let mut client: aaa_common::ipc::LocalStream =
            Box::new(AfterPeerClosed { stream: client, closed: wait, ready: false });
        let result = exchange(&mut client, &serde_json::to_vec(&msg).unwrap()).await;
        peer.await.unwrap();
        if reply.starts_with("ok") {
            assert_eq!(result.unwrap(), Some(guidance.clone()));
        } else {
            assert!(result.is_err(), "빈 응답·거부는 성공이 아니다");
        }
    }
}

#[tokio::test]
async fn hook_json_completion_and_errors_do_not_need_eof() {
    let payload = json!({"body": "한글\"\\\n".repeat(20)});
    let valid = serde_json::to_vec(&HookMsg {
        session: "s1".into(),
        token: aaa_test_support::token("test-hook-secret"),
        harness: "post".into(),
        payload: payload.clone(),
    })
    .unwrap();
    // 작은 버퍼가 JSON·UTF-8을 여러 read로 나눈다. writer는 응답을 기다리듯 열린 채로 남긴다.
    for (bytes, close, expected) in [
        (valid.clone(), false, "완성"),
        (valid, true, "완성"),
        (b"{!".to_vec(), false, "문법"),
        ([b"{\"payload\":\"".as_slice(), &vec![b'x'; MAX_RELAY_MSG]].concat(), false, "한도"),
        (b"{\"session\":".to_vec(), true, "미완성"),
    ] {
        let capacity = if expected == "완성" { 7 } else { MAX_RELAY_MSG + 64 };
        let (mut writer, reader) = tokio::io::duplex(capacity);
        let writing = tokio::spawn(async move {
            writer.write_all(&bytes).await.unwrap();
            if close {
                writer.shutdown().await.unwrap();
            }
            writer
        });
        let mut reader: aaa_common::ipc::LocalStream = Box::new(reader);
        let result = read_msg(&mut reader).await;
        // join 결과의 writer를 여기까지 보존하므로 EOF로 거짓 통과할 수 없다.
        let _writer = writing.await.unwrap();
        match expected {
            "완성" => {
                let msg = result.unwrap();
                assert_eq!((msg.session.as_str(), msg.harness.as_str(), msg.payload), ("s1", "post", payload.clone()));
            }
            "한도" => assert!(result.unwrap_err().to_string().contains("사건이 너무 크다")),
            _ => assert!(result.unwrap_err().downcast_ref::<serde_json::Error>().is_some(), "{expected}"),
        }
    }
}

/// 원격 전달은 기획 문서 저장(512KiB 글)을 싣고, 다른 hook 사건은 예전 한도(256KiB)를 지킨다
#[tokio::test]
async fn relay_messages_carry_design_documents_but_other_hooks_keep_the_old_limit() {
    for (harness, size, ok) in
        [("thread_read", 600 * 1024, true), ("post", 600 * 1024, false), ("thread_read", MAX_RELAY_MSG, false)]
    {
        let body = serde_json::to_vec(&HookMsg {
            session: "s1".into(),
            token: aaa_test_support::token("test-hook-secret"),
            harness: harness.into(),
            payload: json!({ "text": "가".repeat(size / 3) }),
        })
        .unwrap();
        let (mut writer, reader) = tokio::io::duplex(body.len() + 64);
        let writing = tokio::spawn(async move {
            writer.write_all(&body).await.unwrap();
            writer
        });
        let mut reader: aaa_common::ipc::LocalStream = Box::new(reader);
        let result = read_msg(&mut reader).await;
        let _writer = writing.await.unwrap();
        match result {
            Ok(msg) => assert!(ok && msg.harness == harness, "{harness} {size}"),
            Err(e) => assert!(!ok && e.to_string().contains("사건이 너무 크다"), "{harness} {size}: {e}"),
        }
    }
    assert!(aaa_proto::DESIGN_MAX_TEXT as usize * 3 / 2 < MAX_RELAY_MSG, "기획 글 한도와 JSON 감쌈이 들어간다");
}

#[test]
fn subagent_and_foreign_session_events_are_dropped() {
    // herdr-projects progress.rs eligible·foreign_session 시험과 같은 경우
    let n = |p: Value| normalize("S", "claude", &p, 1);
    assert!(n(json!({"hook_event_name":"UserPromptSubmit","session_id":"0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b","agent_id":"x"})).is_none());
    assert!(
        n(json!({"hook_event_name":"UserPromptSubmit","session_id":"0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b","transcript_path":"/p/subagents/x.jsonl"}))
            .is_none()
    );
    assert!(n(json!({"hook_event_name":"UserPromptSubmit","session_id":"0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b","agent_id":null})).is_some());
    let other =
        n(json!({"hook_event_name":"UserPromptSubmit","session_id":"7d0c9b8a-6f5e-4d3c-8b2a-1f0e9d8c7b6a"})).unwrap();
    assert!(foreign_session(Some("0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b"), &other));
    assert!(!foreign_session(Some("7d0c9b8a-6f5e-4d3c-8b2a-1f0e9d8c7b6a"), &other));
    assert!(!foreign_session(None, &other));
    let start =
        n(json!({"hook_event_name":"SessionStart","session_id":"7d0c9b8a-6f5e-4d3c-8b2a-1f0e9d8c7b6a"})).unwrap();
    assert!(!foreign_session(Some("0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b"), &start));
}

#[test]
fn hooks_only_link_sessions_and_never_set_state() {
    let n = |h: &str, p: Value| normalize("S", h, &p, 1);
    let e = n("claude", json!({"hook_event_name":"SessionStart","session_id":"0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b","transcript_path":"/t.jsonl"}))
        .unwrap();
    assert_eq!(
        (e.kind.as_str(), e.harness_session.as_deref()),
        ("session_start", Some("0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b"))
    );
    assert_eq!(e.transcript.as_deref(), Some("/t.jsonl"));
    let p = n(
        "claude",
        json!({"hook_event_name":"UserPromptSubmit","session_id":"0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b","prompt":"x"}),
    )
    .unwrap();
    assert_eq!(p.kind, "prompt_submit");
    // Claude가 배경 작업 알림으로 스스로 연 입력은 새 말이 아니다(2.1.358이 실제로 보낸 꼴). 사람이 옮겨 적었거나 다른 글이
    // 섞였으면 새 말이다
    let done = "<task-notification>\n<task-id>b211z26no</task-id>\n<tool-use-id>toolu_1</tool-use-id>\n\
                <status>completed</status>\n<summary>Background command \"wait\" completed (exit code 0)</summary>\n\
                </task-notification>";
    let kind =
        |harness, prompt: &str| n(harness, json!({"hook_event_name":"UserPromptSubmit","prompt":prompt})).unwrap().kind;
    assert_eq!(kind("claude", done), "background_notice");
    assert_eq!(kind("claude", &format!("{done}\n{done}\n")), "background_notice");
    for typed in [
        "",
        "계속해 줘",
        "coordinator: 1번은 A로 한다",
        &format!("{done}\n이 알림이 뭐야?"),
        &format!("이 알림이 뭐야?\n{done}"),
        &format!("{done}\n사이에 친 말\n{done}"),
        "<task-notification> 이 표지는 언제 와?",
        &format!("<pasted_content id=\"a\">\n{done}\n</pasted_content>"),
    ] {
        assert_eq!(kind("claude", typed), "prompt_submit", "{typed}");
    }
    assert_eq!(kind("codex", done), "prompt_submit", "Claude만 이 꼴로 알린다");
    // UUID 꼴이 아닌 세션 ID는 버린다(보안 감사 t-0340: `--resume` 인자가 된다). 사건은 그대로 받는다
    for bad in ["--dangerously-skip-permissions", "x; touch pwned", "abc"] {
        let e = n("claude", json!({"hook_event_name":"SessionStart","session_id":bad})).unwrap();
        assert_eq!((e.kind.as_str(), e.harness_session.as_deref()), ("session_start", None), "{bad}");
    }
    // 옛 agent가 띄운 세션의 상태 hook은 버린다: 상태는 화면 감지가 정한다
    for old in [
        json!({"hook_event_name":"Stop","session_id":"0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b"}),
        json!({"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"rm x"}}),
        json!({"hook_event_name":"Notification","notification_type":"permission_prompt","message":"m"}),
        json!({"hook_event_name":"Notification","notification_type":"idle_prompt"}),
        json!({"hook_event_name":"PostToolUse","session_id":"0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b"}),
        json!({"hook_event_name":"SessionEnd","session_id":"0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b"}),
        json!({"x":1}),
    ] {
        assert!(n("claude", old.clone()).is_none(), "{old}");
    }
    let c =
        n("codex", json!({"type":"agent-turn-complete","thread-id":"019a4c5e-1f2b-7c3d-8e4f-a5b6c7d8e9f0","last-assistant-message":"done"})).unwrap();
    assert_eq!(
        (c.kind.as_str(), c.harness_session.as_deref(), c.message),
        ("session", Some("019a4c5e-1f2b-7c3d-8e4f-a5b6c7d8e9f0"), None)
    );
}

/// herdr `tests/cli/hooks.rs`의 Codex 세션 시험과 같은 경우들
#[test]
fn codex_events_of_nested_threads_are_not_sent() {
    let notify = |id: &str| json!({"type":"agent-turn-complete","thread-id":id});
    assert!(!nested_codex(None, &notify("a")));
    assert!(!nested_codex(Some(""), &notify("a")));
    assert!(!nested_codex(Some("a"), &notify("a")));
    assert!(nested_codex(Some("parent"), &notify("nested")));
    assert!(!nested_codex(Some("s"), &json!({"hook_event_name":"SessionStart","session_id":"s"})));
    assert!(nested_codex(Some("s"), &json!({"type":"agent-turn-complete"})));
}

#[test]
fn settings_quote_exe_and_register_session_and_guidance_hooks() {
    let v = claude_settings(Path::new("/A b/it's/aaa"));
    let cmd = v["hooks"]["SessionStart"][0]["hooks"][0]["command"].as_str().unwrap();
    assert_eq!(cmd, "'/A b/it'\\''s/aaa' hook --agent claude");
    assert_eq!(v["hooks"]["SessionStart"][0]["matcher"], "^(startup|resume|clear|compact|fork)$");
    let mut events: Vec<&str> = v["hooks"].as_object().unwrap().keys().map(String::as_str).collect();
    events.sort();
    // 상태 hook(Stop·PermissionRequest·Notification)은 없다. PostToolUse는 생각 수준과 coordinator inbox에 쓴다
    assert_eq!(events, ["PostToolUse", "SessionStart", "UserPromptSubmit"]);
    // 다음 입력 예측은 끈다(q-4042 1A): 빠지거나 true면 Claude가 예측을 그린다
    assert_eq!(v["promptSuggestionEnabled"], serde_json::Value::Bool(false));
}

/// SessionStart에만 넣는다: thread는 묻는 길 한 줄, 자동화는 재독 안내를 잇는다. coordinator·하위 agent·다른 사건은 없다(plan §8.578)
#[test]
fn session_start_carries_the_ask_rule_and_the_automation_reentry() {
    let start = json!({"hook_event_name":"SessionStart","source":"compact"});
    let reentry = "자동화 기억 재독: /work/.aaa/demo-t-0001/memory/memory.md";
    let thread = session_guidance(&start, true, None).unwrap();
    assert!(thread.contains("`## Questions`") && thread.contains("대화로만 묻지 않고"), "{thread}");
    assert_eq!(session_guidance(&start, true, Some(reentry)).unwrap(), format!("{thread}\n\n{reentry}"));
    assert_eq!(session_guidance(&start, false, None), None);
    for other in [
        json!({"hook_event_name":"SessionStart","agent_id":"child"}),
        json!({"hook_event_name":"UserPromptSubmit","prompt":"배포해 줘"}),
        json!({"hook_event_name":"PostToolUse"}),
        json!({"hook_event_name":"Stop"}),
    ] {
        assert_eq!(session_guidance(&other, true, Some(reentry)), None, "{other}");
    }
    let out: Value = serde_json::from_str(&output("PostToolUse", "hi")).unwrap();
    assert_eq!(out, json!({"hookSpecificOutput":{"hookEventName":"PostToolUse","additionalContext":"hi"}}));
}
