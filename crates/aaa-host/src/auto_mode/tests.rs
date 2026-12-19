use super::*;
use aaa_proto::{DeviceRole, FrontRequest, PostInput, PostResult, PostType, Role, ThreadKind, ThreadStatus};
struct Lab(std::path::PathBuf);
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn coordinator_host() -> (Arc<Host>, Lab) {
    let path = std::env::temp_dir().join(format!("aaa-auto-{}", aaa_common::util::new_id()));
    let mut cfg = aaa_config::HostConfig::default();
    cfg.projects.root = path.join("projects").to_string_lossy().into();
    cfg.notify.web_push = false;
    let h = Host::open(cfg, path.clone()).unwrap();
    let _lab = Lab(path);
    h.project_create("demo", Default::default(), "test").unwrap();
    let (writer, reader) = tokio::io::duplex(65536);
    let conn = crate::AgentConn::new(aaa_common::conn::spawn_writer(writer, aaa_proto::MAX_FRAME), 1);
    let reply_conn = conn.clone();
    tokio::spawn(async move {
        let mut rx = aaa_common::conn::FrameRx::new(reader, aaa_proto::MAX_FRAME);
        let mut screen = "ready> ";
        while let Ok(aaa_proto::LinkMsg::Req { id, body, .. }) = rx.control::<aaa_proto::LinkMsg>().await {
            let reply = match body {
                aaa_proto::AgentRequest::Screen { session } => {
                    aaa_proto::Outcome::Ok(aaa_proto::AgentResponse::Screen(aaa_proto::ScreenText {
                        session,
                        cols: 80,
                        rows: 24,
                        lines: screen.lines().map(str::to_owned).collect(),
                        ansi: screen.into(),
                        cursor_row: 0,
                        cursor_col: 0,
                        cursor_visible: None,
                    }))
                }
                aaa_proto::AgentRequest::Input { data, .. } => {
                    // Enter 뒤의 화면 변화가 수락 증거다. 앞서 붙여넣은 화면과 구별한다.
                    screen = if data.0 == b"\r" { "받음\nready> " } else { "ready> 붙여넣은 글" };
                    aaa_proto::Outcome::Ok(aaa_proto::AgentResponse::Done)
                }
                _ => aaa_proto::Outcome::Ok(aaa_proto::AgentResponse::Done),
            };
            if let Some(tx) = reply_conn.pending.lock().unwrap().remove(&id) {
                let _ = tx.send(reply);
            }
        }
    });
    h.agent_connected(
        &aaa_proto::AgentHello {
            proto: aaa_proto::AGENT_LINK,
            machine_id: "m".into(),
            machine_name: "mac-a".into(),
            boot_id: "boot".into(),
            os: "test".into(),
            arch: "test".into(),
            software: "test".into(),
            features: vec![],
            dev_mode: true,
            sha256: None,
            selfcheck: None,
            sessions: vec![],
            identity: None,
            harness: vec![],
        },
        true,
        conn,
    );
    h.on_session(
        "m",
        aaa_proto::SessionInfo {
            responsibility: None,
            id: "coord".into(),
            name: "coordinator".into(),
            argv: vec!["codex".into()],
            cwd: Some(h.project_dir("demo").unwrap().to_string_lossy().into()),
            pid: Some(std::process::id()),
            started_at_ms: 0,
            boot_id: "boot".into(),
            cols: 80,
            rows: 24,
            state: aaa_proto::SessionState::Running,
            role: Some(Role::Coordinator),
            label: None,
            harness: Some("codex".into()),
        },
        false,
    );
    h.on_session(
        "m",
        aaa_proto::SessionInfo {
            responsibility: None,
            id: "worker-pane".into(),
            name: "worker".into(),
            argv: vec!["codex".into()],
            cwd: Some(h.project_dir("demo").unwrap().to_string_lossy().into()),
            pid: Some(std::process::id()),
            started_at_ms: 0,
            boot_id: "boot".into(),
            cols: 80,
            rows: 24,
            state: aaa_proto::SessionState::Running,
            role: Some(Role::Worker),
            label: None,
            harness: Some("codex".into()),
        },
        false,
    );
    (h, _lab)
}

const COORD: &str = "local:cli@coord";

fn make_thread(h: &Host, tid: &str, pane: Option<&str>, report_hash: &str, body: &str) -> Vec<String> {
    let mut rec = crate::orch::ThreadRec::starting("demo", "시안", "m", "fake", Role::Worker, ThreadKind::Dir, 1);
    rec.id = tid.into();
    rec.status = ThreadStatus::Open;
    rec.brief = aaa_proto::BriefState::Delivered;
    rec.pane = pane.map(str::to_string);
    rec.report_hash = Some(report_hash.into());
    rec.questions = aaa_proto::report_questions(body);
    let threads_dir = h.project_dir("demo").unwrap().join("threads");
    std::fs::create_dir_all(&threads_dir).unwrap();
    std::fs::write(threads_dir.join(format!("{tid}.md")), body).unwrap();
    h.db.thread_import("demo", tid, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    h.thread_show("demo", tid)
        .unwrap()
        .questions
        .map(|q| q.items.into_iter().map(|q| q.id.unwrap()).collect())
        .unwrap_or_default()
}

fn input(n: u32, body: &str) -> PostInput {
    PostInput {
        post_id: format!("{n:032x}"),
        to: "user".into(),
        post_type: PostType::Request,
        topic: "user-action".into(),
        title: format!("질문 {n}"),
        body: body.into(),
        needs_user: true,
        refs: vec![],
    }
}

async fn answer(h: &Arc<Host>, id: &str, actor: &str) -> Result<FrontResponse, ErrorBody> {
    h.call(
        DeviceRole::Local,
        actor,
        FrontRequest::QuestionAutoAnswer {
            project: "demo".into(),
            id: id.into(),
            choice: Some("B".into()),
            text: None,
            reason: "실측 근거로 추천과 다른 안을 고름".into(),
        },
    )
    .await
}

#[tokio::test]
async fn only_auto_mode_threads_accept_coordinator_auto_answers() {
    let (h, _lab) = coordinator_host();
    let id =
        make_thread(&h, "t-0001", Some("worker-pane"), "h1", "## Questions\n### 1. 배치\n- A 아래 (추천)\n- B 위\n")
            .remove(0);
    let other_id =
        make_thread(&h, "t-0002", Some("worker-pane"), "h2", "## Questions\n### 1. 색\n- A 파랑\n- B 빨강\n").remove(0);
    // 꺼져 있으면 자동 답 거부
    assert!(answer(&h, &id, COORD).await.unwrap_err().message.contains("꺼져"));
    // coordinator 자신의 post 질문은 thread가 아니므로 거부
    assert!(matches!(
        h.front_post("demo", input(1, "## Questions\n### 1. 확인\n- A 진행\n- B 보류\n"), COORD).unwrap(),
        PostResult::Accepted { .. }
    ));
    let post_qid = h.user_requests("demo").unwrap()[0].questions.as_ref().unwrap().items[0].id.clone().unwrap();

    let events = h.asks_changed.subscribe();
    h.thread_auto_mode_set("demo", "t-0001", true, None, "device:phone").unwrap();
    // post 질문과 auto mode 꺼진 t-0002는 여전히 거부
    assert!(answer(&h, &post_qid, COORD).await.unwrap_err().message.contains("thread의 질문에만"));
    assert!(answer(&h, &other_id, COORD).await.unwrap_err().message.contains("꺼져"));

    for actor in ["local:cli", "local:cli@other", "worker:w", "device:phone"] {
        assert!(answer(&h, &id, actor).await.is_err());
    }
    answer(&h, &id, COORD).await.unwrap();
    let records = h.auto_decisions("demo").unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].subject, "t-0001");
    assert_eq!(records[0].decided_by, "coordinator(auto)");
    assert_eq!(records[0].pick, Some(1));
    assert!(records[0].question.choices[0].recommended);
    assert_eq!(records[0].outcome, "answered");
    assert!(answer(&h, &id, COORD).await.is_err());
    assert_eq!(h.auto_decisions("demo").unwrap().len(), 1);
    assert!(events.has_changed().unwrap());
    // 끄고 다시 켜도 이전 결정 기록은 남는다
    h.thread_auto_mode_set("demo", "t-0001", false, None, "local:cli").unwrap();
    assert_eq!(h.auto_decisions("demo").unwrap().len(), 1);
    assert!(h.inbox("demo", true, true).unwrap().items.iter().any(|i| i.event == "auto-mode off"));
}

/// 자동 답도 글자 B를 위치 1로 가정하지 않고 원문의 B를 고른다.
#[tokio::test]
async fn automatic_reply_keeps_the_source_letter_on_reordered_choices() {
    let (h, _lab) = coordinator_host();
    let id =
        make_thread(&h, "t-0001", Some("worker-pane"), "h1", "## Questions\n### 1. 배치\n- B 위 (추천)\n- A 아래\n")
            .remove(0);
    h.thread_auto_mode_set("demo", "t-0001", true, None, "local:cli").unwrap();
    answer(&h, &id, COORD).await.unwrap();
    let records = h.auto_decisions("demo").unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].pick, Some(0));
    assert_eq!(records[0].choice, "B");
    assert_eq!(records[0].question.choices[0].letter.as_deref(), Some("B"));
    assert_eq!(records[0].outcome, "answered");
    let sent = h.db.rec_list("messages", Some("accepted")).unwrap();
    assert_eq!(sent.len(), 1);
    let message: aaa_proto::MessageView = serde_json::from_str(&sent[0]).unwrap();
    assert_eq!(message.text.lines().next(), Some("보고의 질문에 대한 사용자 답(1B)"));
}

/// 답 전달은 끝났는데 이력을 응답에 붙여 1MiB frame에서 실패하던 경계를 실제 직렬화로 본다.
#[tokio::test]
async fn automatic_reply_returns_a_small_ack_with_large_answer_history() {
    let (h, _lab) = coordinator_host();
    let first =
        make_thread(&h, "t-0001", Some("worker-pane"), "h1", "## Questions\n### 1. 자리\n- A 아래\n- B 위\n").remove(0);
    h.thread_auto_mode_set("demo", "t-0001", true, None, "local:cli").unwrap();
    answer(&h, &first, COORD).await.unwrap();
    let mut record = h.db.ask_list("demo").unwrap().remove(0);
    record.body = Some("지난 질문의 근거\n".repeat(2048));
    for n in 0..40 {
        record.id = format!("history-{n}");
        h.db.ask_put("demo", &record).unwrap();
    }
    assert!(serde_json::to_vec(&h.asks_view_mode("demo", false).unwrap()).unwrap().len() > aaa_proto::MAX_FRAME);
    let ids = make_thread(
        &h,
        "t-0002",
        Some("worker-pane"),
        "h2",
        "## Questions\n### 1. 자리\n- A 아래\n- B 위\n### 2. 색\n- A 파랑\n- B 회색\n",
    );
    h.thread_auto_mode_set("demo", "t-0002", true, None, "local:cli").unwrap();
    for (n, id) in ids.iter().enumerate() {
        let result = answer(&h, id, COORD).await;
        let bytes = crate::front::res_frame(format!("reply-{n}"), result);
        assert!(bytes.len() < 1024, "이력 크기와 무관한 처리 결과만 보낸다");
        let aaa_proto::FrontMsg::Res { result, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!() };
        let response = result.into_result().unwrap();
        assert_eq!(
            serde_json::to_value(response).unwrap(),
            serde_json::json!({
                "kind": "question_answered", "id": id, "complete": n == 1,
            })
        );
        assert_eq!(h.auto_decisions("demo").unwrap()[0].outcome, "answered");
        assert!(answer(&h, id, COORD).await.is_err(), "성공한 답을 다시 보내지 않는다");
    }
    assert_eq!(h.db.ask_list("demo").unwrap().len(), 42);
    let FrontResponse::Asks { done_index, done_next, .. } = h.asks_view_mode("demo", true).unwrap() else { panic!() };
    assert_eq!(done_index.unwrap().len(), 42);
    assert!(done_next.is_some());
}

/// 실제 전달 거절은 작은 성공 응답으로 바꾸지 않고 원장에도 같은 오류로 남긴다.
#[tokio::test]
async fn automatic_reply_preserves_delivery_failure_and_releases_the_draft() {
    let (h, _lab) = coordinator_host();
    let id = make_thread(&h, "t-0001", None, "hash", "## Questions\n### 1. 자리\n- A 아래\n- B 위\n").remove(0);
    h.thread_auto_mode_set("demo", "t-0001", true, None, "local:cli").unwrap();
    let bytes = crate::front::res_frame("failure".into(), answer(&h, &id, COORD).await);
    let aaa_proto::FrontMsg::Res { result, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!() };
    let error = result.into_result().unwrap_err();
    assert!(error.message.contains("thread 세션이 없다"));
    let decisions = h.auto_decisions("demo").unwrap();
    assert_eq!(decisions[0].outcome, "failed");
    assert_eq!(decisions[0].error.as_deref(), Some(error.message.as_str()));
    assert!(h.db.question_target(Some("demo"), &id).unwrap().unwrap().draft.is_none());
    assert!(h.load("demo", "t-0001").unwrap().question_answer.is_none());
    assert!(h.db.ask_list("demo").unwrap().is_empty());
    assert!(answer(&h, &id, COORD).await.unwrap_err().message.contains("이미 자동 답을 시도"));
}

#[tokio::test]
async fn mixed_questions_keep_human_exceptions_open_and_harness_aliases_cannot_be_auto_answered() {
    let (h, _lab) = coordinator_host();
    let ids = make_thread(
        &h,
        "t-0001",
        Some("worker-pane"),
        "h1",
        "## Questions\n### 1. 배치\n- A 아래 (추천)\n- B 위\n### 2. [사람] 권한 확인\n- A 허용\n- B 거부\n",
    );
    h.thread_auto_mode_set("demo", "t-0001", true, None, "local:cli").unwrap();
    answer(&h, &ids[0], COORD).await.unwrap();
    assert!(answer(&h, &ids[1], COORD).await.unwrap_err().message.contains("사용자 전용"));
    assert_eq!(h.auto_exception_count("demo").unwrap(), 1);
    let harness = h.db.question_id("demo", "harness", "permission", "", 0).unwrap();
    assert!(answer(&h, &harness, COORD).await.unwrap_err().message.contains("확인창"));
    assert!(h.db.question_target(Some("demo"), &harness).unwrap().unwrap().draft.is_none());
    h.reply_by_id("demo", &ids[1], Some("A"), None, "device:phone").await.unwrap();
    assert_eq!(h.auto_decisions("demo").unwrap().len(), 1);
    let text = std::fs::read_to_string(h.ask_file("demo", &format!("auto-{}", ids[0]), "report.md").unwrap()).unwrap();
    assert!(text.contains("[사람]"));
}

#[tokio::test]
async fn auto_post_requires_auto_mode_thread_and_reconsideration_notifies_coordinator() {
    let (h, _lab) = coordinator_host();
    make_thread(&h, "t-0001", Some("worker-pane"), "h1", "# 보고\n");
    let (tx, mut queue) = tokio::sync::mpsc::unbounded_channel();
    *h.notify_tx.lock().unwrap() = Some(tx);
    let mut post = input(
        3,
        r#"{"thread":"t-0001","question":"색을 고르기","answer":"청록","reason":"시인성","action":"배치 지시함","reversible":true}"#,
    );
    post.topic = "auto-decision".into();
    post.post_type = PostType::Data;
    post.needs_user = false;
    // 꺼진 thread는 거부
    assert!(matches!(h.front_post("demo", post.clone(), COORD).unwrap(), PostResult::Refused { .. }));
    h.thread_auto_mode_set("demo", "t-0001", true, None, "local:cli").unwrap();
    post.post_id = "3".repeat(32);
    assert!(matches!(h.front_post("demo", post.clone(), "local:cli").unwrap(), PostResult::Refused { .. }));
    post.post_id = "4".repeat(32);
    let first = h.front_post("demo", post.clone(), COORD).unwrap();
    let PostResult::Accepted { id } = &first else { panic!("{first:?}") };
    assert_eq!(h.front_post("demo", post, COORD).unwrap(), first);
    assert!(queue.try_recv().is_err());
    assert_eq!(h.auto_decisions("demo").unwrap().len(), 1);
    assert_eq!(h.auto_decisions("demo").unwrap()[0].subject, "t-0001");
    h.call(
        DeviceRole::Controller,
        "device:phone",
        FrontRequest::AutoDecisionReview {
            project: "demo".into(),
            id: id.clone(),
            answer: Some("보라로 바꿔라".into()),
        },
    )
    .await
    .unwrap();
    assert_eq!(h.auto_decisions("demo").unwrap()[0].choice, "청록");
    assert_eq!(h.auto_decisions("demo").unwrap()[0].reconsideration.as_deref(), Some("보라로 바꿔라"));
    assert!(h.inbox("demo", false, true).unwrap().items.iter().any(|i| i.event == "auto decision reconsider"));
    assert!(queue.try_recv().is_err());
    assert!(
        h.call(
            DeviceRole::Local,
            COORD,
            FrontRequest::AutoDecisionReview { project: "demo".into(), id: id.clone(), answer: None }
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn thread_auto_mode_survives_host_reopen_and_project_rename() {
    let (h, lab) = coordinator_host();
    make_thread(&h, "t-0001", Some("worker-pane"), "h1", "# 보고\n");
    h.thread_auto_mode_set("demo", "t-0001", true, None, "local:cli").unwrap();
    let cfg = h.cfg.clone();
    drop(h);
    let h = Host::open(cfg, lab.0.clone()).unwrap();
    assert!(h.thread_show("demo", "t-0001").unwrap().auto_mode);
    h.db.project_rename("demo", "next", |s| s.into()).unwrap();
    assert!(h.db.thread_auto_mode("next", "thread:t-0001").unwrap());
    assert!(!h.db.thread_auto_mode("demo", "thread:t-0001").unwrap());
}

#[tokio::test]
async fn long_running_mode_pages_records_and_can_review_an_older_decision() {
    let (h, _lab) = coordinator_host();
    let d = Document {
        decisions: (0..75)
            .map(|n| AutoDecision {
                id: format!("auto-q-{n:04}"),
                run: 0,
                subject: "t-0001".into(),
                question: ThreadQuestion {
                    source_number: None,
                    id: Some(format!("q-{n:04}")),
                    text: "질문".into(),
                    body: Some("자료".repeat(4000)),
                    choices: vec![],
                    after: None,
                },
                choice: "A".into(),
                pick: None,
                reason: "근거".into(),
                action: "기록".into(),
                reversible: Some(true),
                decided_by: "coordinator(auto)".into(),
                at_ms: n,
                outcome: "answered".into(),
                error: None,
                reviewed: false,
                reconsideration: None,
                files_base: None,
                report_id: None,
                title: None,
                review: false,
            })
            .collect(),
        forgotten: vec![],
    };
    h.db.set_meta(&key("demo"), &serde_json::to_string(&d).unwrap()).unwrap();
    let mut before = None;
    let mut seen = std::collections::BTreeSet::new();
    loop {
        let (page, next) = h.auto_decision_page("demo", before.as_deref(), None).unwrap();
        assert!(serde_json::to_vec(&page).unwrap().len() < 130 * 1024);
        for d in page {
            assert!(seen.insert(d.id));
        }
        if next.is_none() {
            break;
        }
        before = next;
    }
    assert_eq!(seen.len(), 75);
    assert!(serde_json::to_vec(&h.asks_view_mode("demo", false).unwrap()).unwrap().len() < aaa_proto::MAX_FRAME);
    let r = h.auto_decision_review("demo", "auto-q-0000", Some("B".into()), "device:phone").unwrap();
    let FrontResponse::AutoDecisions { decisions, .. } = r else { panic!() };
    assert_eq!(decisions.len(), 1);
    assert_eq!(decisions[0].reconsideration.as_deref(), Some("B"));
}

/// 지우기는 원장·질문 사본과 자동 답만으로 된 「답한 것」 기록을 함께 지운다. 전달을 모르는 기록은 지워도 다시 자동 답하지 않는다.
#[tokio::test]
async fn forgetting_decisions_clears_every_list_but_never_reopens_an_auto_resend() {
    let (h, _lab) = coordinator_host();
    let first =
        make_thread(&h, "t-0001", Some("worker-pane"), "h1", "## Questions\n### 1. 배치\n- A 아래 (추천)\n- B 위\n")
            .remove(0);
    let second =
        make_thread(&h, "t-0002", Some("worker-pane"), "h2", "## Questions\n### 1. 색\n- A 파랑\n- B 빨강\n").remove(0);
    h.thread_auto_mode_set("demo", "t-0001", true, None, "local:cli").unwrap();
    h.thread_auto_mode_set("demo", "t-0002", true, None, "local:cli").unwrap();
    answer(&h, &first, COORD).await.unwrap();
    answer(&h, &second, COORD).await.unwrap();
    let dir = h.project_dir("demo").unwrap().join("asks");
    let auto_only = |h: &Host| {
        h.db.ask_list("demo")
            .unwrap()
            .into_iter()
            .filter(|a| a.items.iter().any(|q| q.id.as_deref() == Some(first.as_str())))
            .count()
    };
    assert_eq!(auto_only(&h), 1);
    assert!(dir.join(format!("auto-{first}")).is_dir());
    let forget = |ids: Vec<String>, all: bool| FrontRequest::AutoDecisionForget { project: "demo".into(), ids, all };
    for (role, actor) in
        [(DeviceRole::Reader, "device:reader"), (DeviceRole::Local, COORD), (DeviceRole::Local, "worker:w")]
    {
        assert!(h.call(role, actor, forget(vec![format!("auto-{first}")], false)).await.is_err());
    }
    assert!(h.call(DeviceRole::Controller, "device:phone", forget(vec![], false)).await.is_err());
    let events = h.asks_changed.subscribe();
    let r = h.call(DeviceRole::Controller, "device:phone", forget(vec![format!("auto-{first}")], false)).await.unwrap();
    let FrontResponse::Asks { auto_decisions, done, .. } = r else { panic!() };
    assert_eq!(
        auto_decisions.iter().map(|d| d.question.id.clone().unwrap()).collect::<Vec<_>>(),
        std::slice::from_ref(&second)
    );
    assert!(done.iter().all(|a| a.items.iter().all(|q| q.id.as_deref() != Some(first.as_str()))));
    assert!(events.has_changed().unwrap());
    assert!(!dir.join(format!("auto-{first}")).exists());
    assert_eq!(auto_only(&h), 0);
    assert!(answer(&h, &first, COORD).await.is_err());
    let rec = h.load("demo", "t-0001").unwrap();
    let pending = |id: &str| AutoDecision {
        id: id.into(),
        run: 0,
        subject: "t-0001".into(),
        question: ThreadQuestion {
            source_number: None,
            id: None,
            text: "q".into(),
            body: None,
            after: None,
            choices: vec![],
        },
        choice: "A".into(),
        pick: None,
        reason: "r".into(),
        action: "a".into(),
        reversible: None,
        decided_by: "coordinator(auto)".into(),
        at_ms: 1,
        outcome: "pending".into(),
        error: None,
        reviewed: false,
        reconsideration: None,
        files_base: None,
        report_id: None,
        title: None,
        review: false,
    };
    h.auto_reserve("demo", &rec, pending("auto-q-9999")).unwrap();
    h.call(DeviceRole::Controller, "device:phone", forget(vec![], true)).await.unwrap();
    assert!(h.auto_decisions("demo").unwrap().is_empty());
    assert!(h.auto_reserve("demo", &rec, pending("auto-q-9999")).is_err());
    assert!(
        h.db.ask_list("demo").unwrap().iter().all(|a| a.items.iter().all(|q| q.id.as_deref() != Some(second.as_str())))
    );
}

/// 자동 결정은 「답한 것」과 같은 14일이 지나면 ticker가 지운다. 전달을 모르는 결정은 질문이 열려 있는 동안 계속 자동 답을 막는다.
#[tokio::test]
async fn old_decisions_expire_like_answered_records_but_never_reopen_an_auto_resend() {
    let (h, _lab) = coordinator_host();
    let old =
        make_thread(&h, "t-0001", Some("worker-pane"), "h1", "## Questions\n### 1. 배치\n- A 아래 (추천)\n- B 위\n")
            .remove(0);
    let recent =
        make_thread(&h, "t-0002", Some("worker-pane"), "h2", "## Questions\n### 1. 색\n- A 파랑\n- B 빨강\n").remove(0);
    let open =
        make_thread(&h, "t-0003", Some("worker-pane"), "h3", "## Questions\n### 1. 폭\n- A 좁게\n- B 넓게\n").remove(0);
    for tid in ["t-0001", "t-0002", "t-0003"] {
        h.thread_auto_mode_set("demo", tid, true, None, "local:cli").unwrap();
    }
    answer(&h, &old, COORD).await.unwrap();
    answer(&h, &recent, COORD).await.unwrap();
    let now = now_ms();
    let record = |id: &str, outcome: &str| {
        let mut r = h.auto_decisions("demo").unwrap()[0].clone();
        r.question.id = id.strip_prefix("auto-").map(Into::into);
        AutoDecision { id: id.into(), outcome: outcome.into(), at_ms: 1, ..r }
    };
    let mut d = h.auto_document("demo").unwrap();
    d.decisions.iter_mut().filter(|r| r.id == format!("auto-{old}")).for_each(|r| r.at_ms = 1);
    d.decisions.push(record(&format!("auto-{open}"), "failed"));
    d.decisions.push(record("auto-q-9999", "pending"));
    d.forgotten.push("p-00000001".into());
    h.db.set_meta(&key("demo"), &serde_json::to_string(&d).unwrap()).unwrap();
    let dir = h.project_dir("demo").unwrap().join("asks");
    let asked = |h: &Host, q: &str| {
        h.db.ask_list("demo").unwrap().iter().filter(|a| a.items.iter().any(|i| i.id.as_deref() == Some(q))).count()
    };
    assert_eq!((asked(&h, &old), asked(&h, &recent)), (1, 1));
    let events = h.asks_changed.subscribe();
    h.ask_prune_pass(now);
    h.auto_prune_pass(now);
    let d = h.auto_document("demo").unwrap();
    assert_eq!(d.decisions.iter().map(|r| r.id.clone()).collect::<Vec<_>>(), [format!("auto-{recent}")]);
    assert_eq!(d.forgotten, [format!("auto-{open}")]);
    assert!(events.has_changed().unwrap());
    assert!(!dir.join(format!("auto-{old}")).exists() && dir.join(format!("auto-{recent}")).is_dir());
    assert_eq!((asked(&h, &old), asked(&h, &recent)), (0, 1));
    assert!(answer(&h, &open, COORD).await.unwrap_err().message.contains("이미 자동 답"));
    h.call(
        DeviceRole::Controller,
        "device:phone",
        FrontRequest::QuestionReply { project: "demo".into(), id: open.clone(), choice: Some("A".into()), text: None },
    )
    .await
    .unwrap();
    h.auto_prune_pass(now);
    assert!(h.auto_document("demo").unwrap().forgotten.is_empty());
    assert!(answer(&h, &open, COORD).await.is_err());
}

/// 기본 검수 카드 자동 답(t-3114): 그때 보고 판·thread 제목·기본 검수 표지를 원장에 남기고 보고 사본을 떠 둔다. 그 판은 판 정리에서 남는다.
#[tokio::test]
async fn automatic_review_answer_keeps_the_report_version_and_title_for_the_card() {
    let (h, _lab) = coordinator_host();
    let body = "[검수 대기] 시안을 다듬었다\n\n가장자리를 다듬고 스크롤을 유지했다.\n";
    let mut rec = crate::orch::ThreadRec::starting("demo", "글자 시안", "m", "fake", Role::Worker, ThreadKind::Dir, 1);
    rec.id = "t-0001".into();
    rec.status = ThreadStatus::Open;
    rec.brief = aaa_proto::BriefState::Delivered;
    rec.pane = Some("worker-pane".into());
    rec.report_hash = Some("h1".into());
    rec.questions = crate::report_mark::questions(body);
    let threads_dir = h.project_dir("demo").unwrap().join("threads");
    std::fs::create_dir_all(&threads_dir).unwrap();
    std::fs::write(threads_dir.join("t-0001.md"), body).unwrap();
    let source = h.project_dir("demo").unwrap().join("report-source");
    std::fs::create_dir_all(&source).unwrap();
    let meta =
        crate::db::LibraryReportRow { project: "demo".into(), name: "t-0001".into(), updated: 1, ..Default::default() };
    let version =
        h.snapshot_report_version("demo", "t-0001", "h1", &source, &[], Some(body.as_bytes()), &meta).unwrap();
    assert_eq!(version, "r-0001");
    h.db.thread_import("demo", "t-0001", "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    let shown = h.thread_show("demo", "t-0001").unwrap();
    assert_eq!(shown.report_id.as_deref(), Some("r-0001"));
    let q = shown.questions.unwrap();
    assert!(q.review);
    let id = q.items[0].id.clone().unwrap();
    h.thread_auto_mode_set("demo", "t-0001", true, None, "local:cli").unwrap();
    h.call(
        DeviceRole::Local,
        COORD,
        FrontRequest::QuestionAutoAnswer {
            project: "demo".into(),
            id: id.clone(),
            choice: Some("A".into()),
            text: None,
            reason: "보고의 결과가 할 일과 맞다".into(),
        },
    )
    .await
    .unwrap();
    let d = h.auto_decisions("demo").unwrap().remove(0);
    assert_eq!(d.outcome, "answered");
    assert_eq!(d.report_id.as_deref(), Some("r-0001"));
    assert_eq!(d.title.as_deref(), Some("글자 시안"));
    // 답 기록에서 채운 값이 아니라 원장에 저장한 값이다.
    assert!(h.db.meta(&key("demo")).unwrap().unwrap().contains(r#""report_id":"r-0001""#));
    assert!(d.review);
    let copy = h.project_dir("demo").unwrap().join("asks").join(&d.id).join("report.md");
    assert_eq!(std::fs::read_to_string(copy).unwrap(), body);
    assert_eq!(d.files_base.as_deref(), Some(format!("/api/v1/projects/demo/asks/{}/", d.id).as_str()));
    // 답 기록을 지워도(묶음 일부만 자동 답한 경우처럼) 자동 결정이 가리키는 판은 남긴다.
    h.db.ask_delete("demo", None).unwrap();
    let kept = crate::library_inventory::referenced_versions(&h, "demo", now_ms()).unwrap();
    assert!(kept.contains("r-0001"), "{kept:?}");
    // 원장을 읽지 못해도 판 정리의 다른 보호(판 수 상한)는 계속 돈다.
    h.db.set_meta(&key("demo"), "{").unwrap();
    assert!(crate::library_inventory::referenced_versions(&h, "demo", now_ms()).is_ok());
}

/// 보고 판을 기록하기 전 모양의 원장도 그대로 읽고, 같은 질문 ID의 답 기록에서 판·제목을 채운다(원장은 그대로).
#[tokio::test]
async fn old_ledger_without_report_fields_decodes_and_fills_from_answer_records() {
    let (h, _lab) = coordinator_host();
    let decision = |id: &str, q: &str| {
        serde_json::json!({
            "id": id, "run": 0, "subject": "t-0001",
            "question": { "id": q, "text": "검수", "body": "보고서 열기에서 결과를 확인하고 답한다.", "after": null, "choices": [] },
            "choice": "A", "pick": null, "reason": "근거", "action": "질문 답을 기록함", "reversible": null,
            "decided_by": "coordinator(auto)", "at_ms": 1, "outcome": "answered", "error": null, "reviewed": false,
            "reconsideration": null, "files_base": null
        })
    };
    let raw =
        serde_json::json!({ "decisions": [decision("auto-q-0007", "q-0007"), decision("auto-q-0008", "q-0008")] });
    h.db.set_meta(&key("demo"), &raw.to_string()).unwrap();
    let record: aaa_proto::AskRecord = serde_json::from_value(serde_json::json!({
        "id": "a-1", "kind": "question", "subject": "t-0001", "title": "옛 제목", "report_id": "r-0007",
        "asked_ms": 1, "done_ms": 2, "by": "coordinator", "summary": "1A",
        "items": [{ "id": "q-0007", "text": "검수", "body": null, "after": null, "choices": [] }]
    }))
    .unwrap();
    h.db.ask_put("demo", &record).unwrap();
    let records = h.auto_decisions("demo").unwrap();
    let filled = records.iter().find(|d| d.id == "auto-q-0007").unwrap();
    assert_eq!(filled.report_id.as_deref(), Some("r-0007"));
    assert_eq!(filled.title.as_deref(), Some("옛 제목"));
    assert!(!filled.review);
    let other = records.iter().find(|d| d.id == "auto-q-0008").unwrap();
    assert_eq!(other.report_id, None);
    assert_eq!(other.title, None);
    // 원장 자체는 고치지 않는다.
    assert!(!h.db.meta(&key("demo")).unwrap().unwrap().contains("r-0007"));
}

/// auto-decision post(착지 창 같은 coordinator 자체 결정)도 그때 thread 보고 사본과 `detail`을 남긴다. 사본 없이 저장한 옛 결정은
/// 읽을 때 같은 판 원문에서 사본을 떠 두고 주소를 채운다(원장은 그대로, t-3168).
#[tokio::test]
async fn auto_decision_post_keeps_the_report_copy_and_detail_and_old_posts_refill() {
    let (h, _lab) = coordinator_host();
    let body = "[병합 준비됨] 후보 1a2b3c4d\n\n후보는 main 위 3커밋이다.\n";
    make_thread(&h, "t-0001", Some("worker-pane"), "h1", body);
    h.thread_auto_mode_set("demo", "t-0001", true, None, "local:cli").unwrap();
    let post = |n: u32, detail: &str| {
        let note = serde_json::json!({
            "thread": "t-0001", "question": "후보 1a2b3c4d를 main에 착지할까", "detail": detail,
            "answer": "착지 창 발급", "reason": "시험 통과 확인", "action": "착지 창 메시지 전송", "reversible": true
        });
        let mut p = input(n, &note.to_string());
        p.topic = "auto-decision".into();
        p.post_type = PostType::Data;
        p.needs_user = false;
        h.front_post("demo", p, COORD).unwrap()
    };
    let PostResult::Accepted { id } = post(5, "- 기준 main `5e6f7a8b`\n- 고를 수 있던 안: 발급 · 보류")
    else {
        panic!()
    };
    let PostResult::Accepted { id: blank } = post(6, "  \n") else { panic!() };
    assert!(matches!(post(7, &"가".repeat(6000)), PostResult::Refused { .. }), "자세히는 16KiB까지");
    // 결정 뒤 새 보고가 와도 사본은 결정할 때의 보고다.
    let threads = h.project_dir("demo").unwrap().join("threads");
    std::fs::write(threads.join("t-0001.md"), "[진행 중] 다음 일\n").unwrap();
    let records = h.auto_decisions("demo").unwrap();
    let d = records.iter().find(|d| d.id == *id).unwrap();
    assert_eq!(d.question.body.as_deref(), Some("- 기준 main `5e6f7a8b`\n- 고를 수 있던 안: 발급 · 보류"));
    assert_eq!(d.files_base.as_deref(), Some(format!("/api/v1/projects/demo/asks/{id}/").as_str()));
    let asks = h.project_dir("demo").unwrap().join("asks");
    assert_eq!(std::fs::read_to_string(asks.join(&id).join("report.md")).unwrap(), body);
    assert_eq!(records.iter().find(|d| d.id == *blank).unwrap().question.body, None);

    // 옛 꼴: 사본·주소 없이 판만 가리킨다. 판 원문이 있으면 채우고, 없거나 ID가 경로 밖이면 비워 둔다.
    let old = |id: &str, report: &str| {
        serde_json::json!({
            "id": id, "run": 0, "subject": "t-0001",
            "question": { "id": null, "text": "옛 착지", "body": null, "after": null, "choices": [] },
            "choice": "착지 창 발급", "pick": null, "reason": "근거", "action": "착지 창 메시지 전송", "reversible": true,
            "decided_by": "coordinator(auto)", "at_ms": 1, "outcome": "answered", "error": null, "reviewed": false,
            "reconsideration": null, "files_base": null, "report_id": report
        })
    };
    let raw = serde_json::json!({ "decisions": [old("p-00000009", "r-0009"), old("p-00000010", "r-0010"), old("../x", "r-0009")] });
    h.db.set_meta(&key("demo"), &raw.to_string()).unwrap();
    std::fs::write(threads.join("r-0009.md"), "[병합 준비됨] 옛 후보\n").unwrap();
    for _ in 0..2 {
        let records = h.auto_decisions("demo").unwrap();
        let base = |id: &str| records.iter().find(|d| d.id == id).unwrap().files_base.clone();
        assert_eq!(base("p-00000009").as_deref(), Some("/api/v1/projects/demo/asks/p-00000009/"));
        assert_eq!(base("p-00000010"), None);
        assert_eq!(base("../x"), None);
        assert_eq!(std::fs::read_to_string(asks.join("p-00000009/report.md")).unwrap(), "[병합 준비됨] 옛 후보\n");
    }
    assert!(!asks.join("p-00000010").exists());
    assert!(!h.db.meta(&key("demo")).unwrap().unwrap().contains("asks/p-00000009"), "원장은 그대로");
    // 지우면 떠 둔 사본도 지운다.
    h.auto_decision_forget("demo", &["p-00000009".into()], false, "local:cli").unwrap();
    assert!(!asks.join("p-00000009").exists());
    // post 원장 저장 실패로 번호가 다시 쓰여도 이미 원장에 있는 결정의 사본을 덮거나 지우지 않는다.
    let next = h.db.post_next_id().unwrap();
    let raw = serde_json::json!({ "decisions": [old(&next, "r-0009")] });
    h.db.set_meta(&key("demo"), &raw.to_string()).unwrap();
    std::fs::create_dir_all(asks.join(&next)).unwrap();
    std::fs::write(asks.join(&next).join("report.md"), "그때 보고\n").unwrap();
    assert!(matches!(post(8, "- 다시"), PostResult::Refused { .. }));
    assert_eq!(std::fs::read_to_string(asks.join(&next).join("report.md")).unwrap(), "그때 보고\n");
}
