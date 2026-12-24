use super::*;

fn row() -> VoiceRow {
    VoiceRow {
        id: "v-1".into(),
        project: "demo".into(),
        sha: String::new(),
        pane: "p".into(),
        delivery: "sent".into(),
        seen: false,
        state: None,
        answer: None,
        thread: None,
        created_ms: 1_000,
        updated_ms: 1_000,
    }
}

fn message(role: ChatRole, text: &str, pending: bool) -> ChatMessage {
    serde_json::from_value(json!({ "id": "m", "role": role, "text": text, "pending": pending })).unwrap()
}

/// 답 표시 없이는 어떤 경우에도 끝났다고 하지 않는다
#[test]
fn only_a_written_reply_means_done() {
    let now = 2_000;
    let said = Heard { pending: false, said: "끝냈다".into() };
    let silent = Heard::default();
    let queued = Heard { pending: true, said: String::new() };
    let r = row();
    let idle = Some(("idle", true));
    assert_eq!(judge_state(&r, idle, None, now), "sent");
    assert_eq!(judge_state(&r, Some(("working", true)), Some(&queued), now), "queued");
    assert_eq!(judge_state(&r, Some(("working", true)), Some(&said), now), "working");
    assert_eq!(judge_state(&r, Some(("question", true)), Some(&silent), now), "needs_user");
    assert_eq!(judge_state(&r, idle, Some(&silent), now), "working", "받은 직후");
    assert_eq!(judge_state(&r, idle, Some(&silent), 1_000 + SILENT_MS), "unclear");
    assert_eq!(judge_state(&r, idle, Some(&said), now), "unclear", "답은 있으나 표시가 없다");
    assert_eq!(judge_state(&r, None, None, now), "unclear", "coordinator가 꺼졌다");
    assert_eq!(judge_state(&r, Some(("idle", false)), None, now), "unclear", "coordinator를 새로 열었다");
    assert_eq!(judge_state(&VoiceRow { seen: true, ..row() }, idle, None, now), "unclear", "대화가 정리됐다");
    for delivery in ["unknown", "sending"] {
        assert_eq!(judge_state(&VoiceRow { delivery: delivery.into(), ..row() }, idle, None, now), "unconfirmed");
    }
    // 적은 답은 coordinator가 꺼지거나 바뀌어도 남는다
    for state in ["done", "working", "needs_user"] {
        assert_eq!(judge_state(&VoiceRow { state: Some(state.into()), ..row() }, None, None, now), state);
    }
}

/// 표시는 사용자 말의 머리에서만 읽고, 다음 사용자 말 뒤의 답은 이 요청의 것으로 보지 않는다
#[test]
fn finds_its_own_message_only() {
    let messages = [
        message(ChatRole::Assistant, "[음성 v-1] 흉내", false),
        message(ChatRole::User, "보고에 [음성 v-1] 이라고 적혀 있다", false),
        message(ChatRole::User, "[음성 v-1] 첫 말", false),
        message(ChatRole::Assistant, "하나", false),
        message(ChatRole::User, "[음성 v-2] 둘째 말", true),
        message(ChatRole::Assistant, "섞인 답", false),
    ];
    assert_eq!(heard(&messages, "v-1"), Some(Heard { pending: false, said: "하나".into() }));
    assert!(heard(&messages, "v-2").unwrap().pending);
    assert_eq!(heard(&messages, "v-3"), None);
}

struct Lab(Arc<Host>, std::path::PathBuf);
impl Drop for Lab {
    fn drop(&mut self) {
        aaa_common::diagnostic::ignored(std::fs::remove_dir_all(&self.1), "정리 실패가 시험 결과를 덮지 않게 한다");
    }
}

fn lab() -> Lab {
    let dir = std::env::temp_dir().join(format!("aaa-voice-{}", aaa_common::util::new_id()));
    let mut cfg = aaa_config::HostConfig::default();
    cfg.projects.root = dir.join("projects").display().to_string();
    let h = Host::open(cfg, dir.clone()).unwrap();
    h.project_create("demo", Default::default(), "test").unwrap();
    Lab(h, dir)
}

/// 켜고 끄기는 사람이 로그인한 웹뿐이다: 터미널 CLI·coordinator·thread·음성 자신·보기 기기는 못 한다
#[tokio::test]
async fn only_a_signed_in_controller_turns_it_on() {
    let l = lab();
    let set = |on| FrontRequest::VoiceSet { on, renew: false };
    for (role, actor) in [
        (DeviceRole::Local, "local:cli"),
        (DeviceRole::Local, "local:cli@01PANE"),
        (DeviceRole::Reader, "worker:01PANE"),
        (DeviceRole::Reader, "detached:cli"),
        (DeviceRole::Reader, "voice"),
        (DeviceRole::Reader, "device:reader"),
        (DeviceRole::Controller, "voice"),
    ] {
        let refused = l.0.call(role, actor, set(true)).await.unwrap_err();
        assert_eq!(refused.code, ErrorCode::Forbidden, "{actor}");
        assert!(!l.0.voice_on());
    }
    l.0.call(DeviceRole::Controller, "device:phone", set(true)).await.unwrap();
    assert!(l.0.voice_on());
    assert!(crate::passkey::needs_uv(&set(true), "phone"), "공개 주소에서는 passkey로 확인한다");
}

/// 꺼진 coordinator·모르는 프로젝트·잘못된 글은 요청을 남기지 않는다. 답은 그 프로젝트의 coordinator만 적는다
#[tokio::test]
async fn refused_sends_leave_nothing_and_replies_need_the_coordinator() {
    let l = lab();
    for (project, text, key, status, code) in [
        ("demo", "말", "k", 503, "coordinator_off"),
        ("other", "말", "k", 404, "not_found"),
        ("demo", "말\u{1b}[201~\r", "k", 400, "bad_request"),
        ("demo", "  ", "k", 400, "bad_request"),
        ("demo", "말", "", 400, "bad_request"),
    ] {
        let e = l.0.voice_send(project, text, key).await.unwrap_err();
        assert_eq!((e.status, e.code), (status, code), "{project} {text:?}");
    }
    assert!(l.0.db.voice_by_key("k").unwrap().is_none());
    let sha = hex::encode(sha2::Sha256::digest("demo\0말".as_bytes()));
    l.0.db.voice_insert("v-1", "k", "demo", &sha, "p", 1).unwrap();
    let (again, duplicate) = l.0.voice_send("demo", "말", "k").await.unwrap();
    assert!(duplicate && again["request_id"] == "v-1", "같은 key·같은 글은 다시 치지 않는다");
    assert_eq!(l.0.voice_send("demo", "다른 말", "k").await.unwrap_err().code, "idempotency_conflict");
    for actor in ["local:cli", "worker:p", "voice", "device:phone"] {
        assert_eq!(
            l.0.voice_reply("v-1", VoiceReplyState::Done, "답", None, actor).unwrap_err().code,
            ErrorCode::Forbidden
        );
    }
    assert_eq!(l.0.voice_request("v-9").await.unwrap_err().status, 404);
}
