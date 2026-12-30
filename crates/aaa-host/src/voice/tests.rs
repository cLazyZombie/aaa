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
        message(ChatRole::User, "[음성 v-2 · 들은 확인 v-1 · 먼저 `aaa guide voice`] 둘째 말", true),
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
    let token = aaa_common::util::new_id();
    l.0.db.set_meta(TOKEN_KEY, &token_hash(&token)).unwrap();
    for (project, text, key, status, code) in [
        ("demo", "말", "k", 503, "coordinator_off"),
        ("other", "말", "k", 404, "not_found"),
        ("demo", "말\u{1b}[201~\r", "k", 400, "bad_request"),
        ("demo", "  ", "k", 400, "bad_request"),
        ("demo", "그림 @../other/uploads/0123456789abcdef.PNG", "k", 400, "bad_request"),
        ("demo", "말", "", 400, "bad_request"),
    ] {
        let e = l.0.voice_send(project, text, key, &[], vec![], &token).await.unwrap_err();
        assert_eq!((e.status, e.code), (status, code), "{project} {text:?}");
    }
    assert!(l.0.db.voice_by_key("k").unwrap().is_none());
    let sha = hex::encode(sha2::Sha256::digest("demo\0말".as_bytes()));
    let new = NewVoice { id: "v-1", key: "k", project: "demo", sha: &sha, pane: "p", now: 1 };
    l.0.db.voice_insert(&new, &[]).unwrap();
    let (again, duplicate) = l.0.voice_send("demo", "말", "k", &[], vec![], &token).await.unwrap();
    assert!(duplicate && again["request_id"] == "v-1", "같은 key·같은 글은 다시 치지 않는다");
    assert_eq!(
        l.0.voice_send("demo", "다른 말", "k", &[], vec![], &token).await.unwrap_err().code,
        "idempotency_conflict"
    );
    for actor in ["local:cli", "worker:p", "voice", "device:phone"] {
        assert_eq!(
            l.0.voice_reply("v-1", VoiceReplyState::Done, "답", None, actor).unwrap_err().code,
            ErrorCode::Forbidden
        );
    }
    assert_eq!(l.0.voice_request("v-9").await.unwrap_err().status, 404);
}

/// 「맞다」는 되읽은 글을 읽어 간 뒤의 바로 다음 말일 때만 확인이다: 줄에 미리 서 있던 말·그다음 말에는 표시가 없고,
/// 다시 읽어도 되살아나지 않는다
#[tokio::test]
async fn only_the_next_message_after_a_read_question_can_confirm() {
    let l = lab();
    let db = &l.0.db;
    let waiting = || db.voice_awaiting().unwrap();
    let send = |id: &str, asked: &[(String, u64)]| {
        db.voice_insert(&NewVoice { id, key: id, project: "demo", sha: "", pane: "p", now: 1 }, asked).unwrap()
    };
    let ask = |id: &str, text: &str, at| db.voice_answer(id, "needs_user", text, None, at).unwrap();
    assert!(send("v-1", &[]).is_empty() && !db.voice_versed("p").unwrap());
    assert!(ask("v-1", "지울까요?", 5));
    assert!(db.voice_versed("p").unwrap() && waiting().is_empty(), "아직 읽어 가지 않았다");
    assert_eq!(l.0.voice_request("v-1").await.unwrap()["answer"], "지울까요?");
    let first = waiting();
    assert_eq!(first, [("v-1".to_string(), 5)]);
    assert!(ask("v-1", "다른 것도 지울까요?", 9));
    assert!(waiting().is_empty() && send("v-2", &first).is_empty(), "되읽은 글이 바뀌었다");
    db.voice_heard("v-1", 5).unwrap();
    assert!(waiting().is_empty(), "옛 글을 읽은 것");
    l.0.voice_request("v-1").await.unwrap();
    let spent = send("v-3", &waiting());
    assert_eq!(mark("v-3", &spent, true), "[음성 v-3 · 들은 확인 v-1]");
    db.voice_forget("v-3", &spent).unwrap();
    assert!(db.voice_by_id("v-3").unwrap().is_none());
    let asked = waiting();
    assert_eq!(send("v-3", &asked), ["v-1"], "치지 못한 말은 표시를 쓰지 않는다");
    assert!(send("v-4", &asked).is_empty(), "같은 때 온 두 말 가운데 하나만 쓴다");
    l.0.voice_request("v-1").await.unwrap();
    assert!(waiting().is_empty(), "다시 읽어도 그다음 말은 확인이 아니다");
    // 나간 표시의 번호에는 새 되읽기를 적지 못한다. 버리려던 앞 글도 되돌아와 확인이 되지 않는다
    assert!(!ask("v-1", "셋째도 지울까요?", 11));
    assert_eq!(db.voice_by_id("v-1").unwrap().unwrap().answer.unwrap(), "다른 것도 지울까요?");
    db.voice_forget("v-3", &["v-1".into()]).unwrap();
    assert!(waiting().is_empty());
    assert!(db.voice_answer("v-1", "done", "지웠다", None, 12).unwrap());
    assert!(!ask("v-1", "또 지울까요?", 13), "끝난 뒤에도 같다");
    // 읽어 간 되읽기가 둘이면 「맞다」가 어느 것인지 모른다: 둘 다 쓰되 표시를 붙이지 않는다
    for id in ["v-5", "v-6"] {
        send(id, &[]);
        ask(id, "?", 20);
        l.0.voice_request(id).await.unwrap();
    }
    let both = send("v-7", &waiting());
    assert_eq!((both.len(), mark("v-7", &both, true).as_str()), (2, "[음성 v-7]"));
    assert!(waiting().is_empty());
}

/// agent를 갱신해 묶음이 바뀌어도 앞 묶음을 잊지 않는다. 다른 부팅의 묶음 번호는 버린다
#[test]
fn seen_jobs_last_until_reboot() {
    let l = lab();
    l.0.db.set_meta("voice_jobs", r#"["다른 부팅",["9"]]"#).unwrap();
    assert_eq!(l.0.remember_jobs(vec!["1".into(), "2".into()]).unwrap(), ["1", "2"]);
    assert_eq!(l.0.remember_jobs(vec!["1".into(), "3".into()]).unwrap(), ["1", "2", "3"]);
}

/// 요청이 도착했을 때 읽힌 확인은 본문을 받은 뒤 같은 프로젝트에서만 쓸 수 있다.
#[test]
fn another_project_cannot_spend_a_readback() {
    let l = lab();
    let db = &l.0.db;
    let send = |id, project| {
        db.voice_insert(&NewVoice { id, key: id, project, sha: "", pane: "p", now: 10 }, &db.voice_awaiting().unwrap())
            .unwrap()
    };
    send("v-1", "demo");
    db.voice_answer("v-1", "needs_user", "맞을까요?", None, 11).unwrap();
    db.voice_heard("v-1", 11).unwrap();
    assert!(send("v-2", "other").is_empty());
    assert_eq!(send("v-3", "demo"), ["v-1"]);
}

/// 뒤 파일의 저장이 거절되면 묶음 앞의 새 파일은 거두고 이미 있던 공유 파일은 보존한다.
#[test]
fn failed_batch_preserves_only_existing_uploads() {
    let l = lab();
    let h = &l.0;
    let dir = h.project_dir("demo").unwrap();
    let saved = |bytes: &[u8]| h.task_file_save(DeviceRole::Controller, "voice", "demo", None, bytes).unwrap();
    let old = b"GIF89a-old";
    let conflict = b"GIF89a-conflict";
    let existing = dir.join(saved(old));
    let other = dir.join(saved(conflict));
    std::fs::write(&other, b"changed").unwrap();
    let files: &[&[u8]] = &[old, b"GIF89a-new", conflict];
    assert_eq!(h.save_voice_images("demo", files).unwrap_err().code, ErrorCode::BadRequest);
    assert_eq!(std::fs::read_dir(dir.join("uploads")).unwrap().count(), 2);
    assert_eq!(std::fs::read(existing).unwrap(), old);
    assert_eq!(std::fs::read(other).unwrap(), b"changed");
}
