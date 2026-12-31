use super::*;
use aaa_proto::{PostInput, PostResult, PostType};
use std::path::PathBuf;

struct Lab {
    h: Arc<Host>,
    path: PathBuf,
}

/// 웹의 묶음 답도 질문별 원문을 DB 사본·질문 목록·coordinator inbox에 같은 번호로 남겨야 한다.
#[test]
fn structured_post_comments_are_persisted_and_delivered_per_question() {
    let lab = Lab::new();
    let (_, request) = lab.post(
        1,
        "## Questions\n### 1. 자리\n- A 오른쪽\n- B 왼쪽\n### 2. 색\n- A 단색\n- B 두 색\n### 3. 모양\n- A 원\n- B 사각형\n",
    );
    let questions = request.questions.as_ref().unwrap();
    let comments = vec![Some("간격 유지\n색만 변경".into()), Some("두 색 사용".into()), None];
    lab.h
        .ask_answer(
            "demo",
            &request.id,
            &questions.report_hash,
            vec![Some(0), None, Some(1)],
            None,
            comments.clone(),
            "device:phone",
        )
        .unwrap();
    let records = lab.h.db.ask_list("demo").unwrap();
    assert_eq!(records[0].answer.as_ref().unwrap().comments, comments);
    assert_eq!(records[0].answer.as_ref().unwrap().summary, "1A+의견 2직접 3B");
    let inbox = lab.h.db.inbox_list(Some("demo"), false).unwrap();
    let notice = inbox.iter().find(|i| i.event == "question answered").unwrap();
    assert!(notice.summary.contains("1A + 의견: 간격 유지\n색만 변경"));
    assert!(notice.summary.contains("2 직접: 두 색 사용"));
    assert!(notice.body.contains("1번 직접 쓴 답(의견): 간격 유지\n색만 변경\n2번 직접 쓴 답: 두 색 사용"));
    let catalog = lab.h.question_catalog(true).unwrap();
    for (item, answer, written) in [
        (&questions.items[0], "A + 의견: 간격 유지\n색만 변경", Some(Some("A"))),
        (&questions.items[1], "직접: 두 색 사용", Some(None)),
        (&questions.items[2], "B", None),
    ] {
        let row = catalog.iter().find(|q| Some(&q.id) == item.id.as_ref()).unwrap();
        assert_eq!(row.answer.as_deref(), Some(answer));
        assert_eq!(row.written_answer.as_ref().map(|w| w.choice.as_deref()), written);
    }
}

#[test]
fn legacy_shared_text_marks_each_row_with_its_own_choice() {
    let lab = Lab::new();
    let (_, request) = lab.post(1, BODY);
    let questions = request.questions.unwrap();
    lab.h
        .ask_answer(
            "demo",
            &request.id,
            &questions.report_hash,
            vec![Some(1), None],
            Some("카드 전체 의견".into()),
            vec![],
            "device:phone",
        )
        .unwrap();
    let catalog = lab.h.question_catalog(true).unwrap();
    for (item, choice) in questions.items.iter().zip([Some("B"), None]) {
        let row = catalog.iter().find(|q| Some(&q.id) == item.id.as_ref()).unwrap();
        assert_eq!(row.state, QuestionState::Answered);
        assert_eq!(row.answer.as_deref(), choice);
        assert_eq!(row.written_answer.as_ref().unwrap().choice.as_deref(), choice);
    }
}
impl Lab {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("aaa-qids-{}", aaa_common::util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = path.join("projects").to_string_lossy().into();
        cfg.notify.web_push = false;
        let h = Host::open(cfg, path.clone()).unwrap();
        h.project_create("demo", Default::default(), "test").unwrap();
        Self { h, path }
    }
    fn post(&self, n: u32, body: &str) -> (String, aaa_proto::UserRequestView) {
        self.post_title(n, &format!("진행 안 {n}"), body)
    }
    fn legacy_post(&self, n: u32, body: &str) -> (String, aaa_proto::UserRequestView) {
        self.post_fixture(n, &format!("진행 안 {n}"), body, true)
    }
    fn post_title(&self, n: u32, title: &str, body: &str) -> (String, aaa_proto::UserRequestView) {
        self.post_fixture(n, title, body, false)
    }
    fn post_fixture(&self, n: u32, title: &str, body: &str, legacy: bool) -> (String, aaa_proto::UserRequestView) {
        // 확인 필요 post는 가리키는 프로젝트 library 파일이 있어야 받는다.
        let dir = self.h.project_dir("demo").unwrap().join("library");
        for rel in aaa_proto::library_paths(body) {
            let path = dir.join(&rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            if !path.exists() {
                std::fs::write(path, b"png").unwrap();
            }
        }
        let input = PostInput {
            post_id: format!("{n:032x}"),
            to: "user".into(),
            post_type: PostType::Request,
            topic: "user-action".into(),
            title: title.into(),
            body: body.into(),
            needs_user: true,
            refs: vec![],
        };
        let result = if legacy {
            self.h.seed_legacy_user_post("demo", input)
        } else {
            self.h.front_post("demo", input, "local:cli@coord").unwrap()
        };
        let PostResult::Accepted { id } = result else { panic!("{result:?}") };
        let item = self.h.db.post_inbox("demo", &id).unwrap().unwrap();
        let r = self.h.user_requests("demo").unwrap().into_iter().find(|r| r.id == item.id).unwrap();
        (id, r)
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
const BODY: &str = "## Questions\n### 1. 자리\n![시안](library/preview/a.png)\n\n| 안 | 위치 |\n| --- | --- |\n| A | 아래 |\n\n- A 아래 (추천) — 손에 닿음\n- B 위 — 지금과 같음\n### 2. 색\n- A 파랑 (추천)\n- B 회색\n";

/// q-1372: 과거 답만 있고 열린 thread 카드가 없는 접미사는 독립 요청으로 남아야 한다.
#[test]
fn orphan_thread_reference_stays_a_coordinator_question_across_reports_and_reconcile() {
    use aaa_proto::{QuestionState, Role, ThreadKind};
    let lab = Lab::new();
    let h = &lab.h;
    let mut rec = crate::orch::ThreadRec::starting("demo", "시안", "m", "fake", Role::Worker, ThreadKind::Dir, 1);
    rec.id = "t-0001".into();
    rec.report_hash = Some("old".into());
    rec.questions = aaa_proto::report_questions(BODY);
    let answer = QuestionAnswerView {
        delivery: None,
        delivery_reason: None,
        implementation_model: None,
        comments: Vec::new(),
        picks: vec![Some(0), Some(1)],
        text: None,
        summary: "1A 2B".into(),
        by: "웹".into(),
        at_ms: 2,
    };
    h.record_answer(&rec, &answer);
    rec.questions.clear();
    rec.report_hash = Some("no-questions".into());
    rec.report_changed_ms = Some(3);
    h.db.thread_import("demo", &rec.id, rec.status.as_str(), &serde_json::to_string(&rec).unwrap()).unwrap();
    let (post, request) = lab.post_fixture(1, "실제 확인 aaa:question/t-0001", BODY, true);
    let ids: Vec<_> = request.questions.as_ref().unwrap().items.iter().map(|q| q.id.clone().unwrap()).collect();
    h.reconcile_question_requests("demo").unwrap();
    assert!(!h.db.post_inbox("demo", &post).unwrap().unwrap().done, "과거 답이 새 요청을 닫으면 안 된다");
    assert!(request.title.contains(&format!("aaa:question/{}", ids[0])), "카드·알림 링크도 독립 질문을 연다");
    assert!(h.db.post_inbox("demo", &post).unwrap().unwrap().summary.contains(&format!("aaa:question/{}", ids[0])));
    for questions in [aaa_proto::report_questions(BODY), Vec::new()] {
        rec.questions = questions;
        rec.report_hash = Some("next".into());
        rec.report_changed_ms = Some(request.created_ms + 1);
        h.save(&mut rec);
        h.reconcile_question_requests("demo").unwrap();
        let current = h.user_requests("demo").unwrap().remove(0);
        assert_eq!(current.question_id, Some(ids[0].clone()));
        assert!(current.questions.is_some(), "나중에 생긴 thread 카드에 독립 요청이 흡수되면 안 된다");
        for id in &ids {
            let q = h.question_catalog(false).unwrap().into_iter().find(|q| &q.id == id).unwrap();
            assert!(q.pane.is_empty());
            assert_eq!((q.state, q.answer), (QuestionState::Open, None));
        }
    }
    h.post_handled("demo", &ids[0], "local:cli").unwrap();
    assert!(h.db.post_inbox("demo", &post).unwrap().unwrap().done, "명시적 처리는 유지한다");
}

/// q-1373: 일반 inbox 정리는 사용자에게 묻고 있는 post의 답이나 철회가 아니다.
#[test]
fn inbox_cleanup_preserves_unanswered_coordinator_questions_until_explicit_handling() {
    use aaa_proto::QuestionState;
    let lab = Lab::new();
    let h = &lab.h;
    let (structured_post, structured) = lab.post(1, BODY);
    let (plain_post, plain) = lab.legacy_post(2, "직접 확인해 주세요");
    h.inbox_add("demo", "thread-state", "t-0001", "new report", "새 보고");
    let (n, remaining) = h.inbox_done("demo", &[], true, "local:cli").unwrap();
    assert_eq!(n, 1, "일반 알림만 정리한다");
    assert_eq!(remaining.items.len(), 2);
    assert!(h.db.ask_list("demo").unwrap().is_empty(), "정리가 답 기록을 만들면 안 된다");
    assert!(h.inbox_done("demo", std::slice::from_ref(&structured.id), false, "local:cli").is_err());
    assert_eq!(h.user_requests("demo").unwrap().len(), 2);
    for q in h.question_catalog(false).unwrap() {
        assert_eq!((q.state, q.answer), (QuestionState::Open, None));
    }
    h.ask_answer(
        "demo",
        &structured.id,
        &structured.questions.unwrap().report_hash,
        vec![Some(0), Some(1)],
        None,
        Vec::new(),
        "device:phone",
    )
    .unwrap();
    assert!(h.db.post_inbox("demo", &structured_post).unwrap().unwrap().done);
    assert!(!h.db.post_inbox("demo", &plain_post).unwrap().unwrap().done);
    h.post_handled("demo", &plain.question_id.unwrap(), "local:cli").unwrap();
    assert!(h.user_requests("demo").unwrap().is_empty());
    assert!(h.db.post_inbox("demo", &plain_post).unwrap().unwrap().done);
}

#[test]
fn ids_are_project_local_persistent_and_not_reused_after_history_deletion() {
    let lab = Lab::new();
    let h = &lab.h;
    let mut joins = Vec::new();
    let gate = Arc::new(std::sync::Barrier::new(8));
    for _ in 0..8 {
        let h = h.clone();
        let gate = gate.clone();
        joins.push(std::thread::spawn(move || {
            gate.wait();
            h.db.question_id("demo", "thread", "t-0001", "first", 0).unwrap()
        }));
    }
    for join in joins {
        assert_eq!(join.join().unwrap(), "q-1000");
    }
    assert_eq!(h.db.question_id("demo", "thread", "t-0001", "next", 0).unwrap(), "q-1001");
    assert_eq!(h.db.question_id("other", "post", "post", "", 0).unwrap(), "q-1000");
    // 답한 기록을 실제로 남긴 뒤 지운다. 그 기록의 번호도 다시 쓰지 않는다.
    let (_, request) = lab.post(1, "## Questions\n### 1. 자리\n- A 오른쪽\n- B 왼쪽\n");
    let asked = request.questions.as_ref().unwrap();
    assert_eq!(asked.items[0].id.as_deref(), Some("q-1002"));
    h.ask_answer("demo", &request.id, &asked.report_hash, vec![Some(0)], None, Vec::new(), "device:phone").unwrap();
    assert_eq!(h.db.ask_list("demo").unwrap().len(), 1);
    h.ask_forget("demo", &[], true, "local:cli").unwrap();
    assert!(h.db.ask_list("demo").unwrap().is_empty());
    let db = crate::db::Db::open(&lab.path.join("reopen.sqlite")).unwrap();
    assert_eq!(db.question_id("demo", "post", "p1", "", 0).unwrap(), "q-1000");
    drop(db);
    let db = crate::db::Db::open(&lab.path.join("reopen.sqlite")).unwrap();
    assert_eq!(db.question_id("demo", "post", "p1", "", 0).unwrap(), "q-1000");
    assert_eq!(db.question_id("demo", "post", "p2", "", 0).unwrap(), "q-1001");
    assert_eq!(h.db.question_id("demo", "post", "p2", "", 0).unwrap(), "q-1003");
}

#[tokio::test]
async fn structured_post_answers_by_id_keep_each_question_and_close_once_with_full_text() {
    let lab = Lab::new();
    let h = &lab.h;
    let dir = h.project_dir("demo").unwrap();
    std::fs::create_dir_all(dir.join("library/preview")).unwrap();
    std::fs::write(dir.join("library/preview/a.png"), b"png").unwrap();
    let (post, r) = lab.post(1, BODY);
    let q = r.questions.unwrap();
    let item = h.db.post_inbox("demo", &post).unwrap().unwrap();
    let alert = crate::notify::alert_text("demo", &[item]);
    assert_eq!(alert.title, "demo · q-1000 q-1001");
    assert_eq!(alert.url, "/#question=q-1000");
    assert_eq!(q.items[0].id.as_deref(), Some("q-1000"));
    assert_eq!(q.items[1].id.as_deref(), Some("q-1001"));
    assert_eq!(q.items[0].choices[0].description.as_deref(), Some("손에 닿음"));
    assert!(h.ask_answer("demo", &r.id, "stale", vec![Some(0), Some(1)], None, Vec::new(), "device:phone").is_err());
    assert!(
        h.ask_answer("demo", &r.id, &q.report_hash, vec![Some(99), Some(1)], None, Vec::new(), "device:phone").is_err()
    );
    assert!(h.request_file("demo", &r.id, &q.report_hash, "library/preview/a.png").is_ok());
    std::fs::create_dir_all(dir.join("library/unrelated")).unwrap();
    std::fs::write(dir.join("library/unrelated/a.mp4"), b"private report").unwrap();
    assert!(h.request_file("demo", &r.id, &q.report_hash, "library/unrelated/a.mp4").is_err());
    for path in ["report.md", "library/../brief.md", "library/.env"] {
        assert!(h.request_file("demo", &r.id, &q.report_hash, path).is_err());
    }
    assert!(matches!(
        h.reply_by_id("demo", "q-1000", Some("B"), None, "device:phone").await.unwrap(),
        FrontResponse::Done
    ));
    assert!(h.reply_by_id("demo", "q-1000", Some("A"), None, "device:phone").await.is_err());
    assert_eq!(
        h.user_requests("demo").unwrap()[0].questions.as_ref().unwrap().draft.as_ref().unwrap().picks,
        vec![Some(1), None]
    );
    assert!(h.db.ask_list("demo").unwrap().is_empty());
    let text = "사용자 답 끝까지 보존 ".repeat(80);
    h.reply_by_id("demo", "q-1001", None, Some(text.clone()), "device:phone").await.unwrap();
    assert!(h.user_requests("demo").unwrap().is_empty());
    let done = h.db.ask_list("demo").unwrap();
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].answer.as_ref().unwrap().picks, vec![Some(1), None]);
    assert_eq!(done[0].answer.as_ref().unwrap().comments, vec![None, Some(text.trim().to_string())]);
    assert!(done[0].answer.as_ref().unwrap().text.is_none());
    assert_eq!(done[0].items, q.items);
    assert!(h.db.question_target(Some("demo"), "q-1000").unwrap().unwrap().draft.is_none());
    assert!(h.db.question_target(Some("demo"), "q-1001").unwrap().unwrap().draft.is_none());
    std::fs::remove_file(dir.join("library/preview/a.png")).unwrap();
    assert_eq!(std::fs::read(h.ask_file("demo", &done[0].id, "library/preview/a.png").unwrap()).unwrap(), b"png");
    let inbox = h.db.inbox_list(Some("demo"), false).unwrap();
    let answer = inbox.iter().find(|i| i.event == "question answered" && i.body.contains(text.trim())).unwrap();
    assert!(answer.summary.contains("q-1000 q-1001"));
    assert!(answer.body.contains("q-1000 자리 — 위"));
    assert!(matches!(
        h.post_status_view("demo", &post, "local:cli").unwrap(),
        FrontResponse::Post { handled: Some(true), .. }
    ));
    assert!(h.reply_by_id("demo", "q-1001", Some("A"), None, "device:phone").await.is_err());
}

#[test]
fn two_devices_submit_one_answer_and_plain_chat_handling_keeps_the_alias() {
    let lab = Lab::new();
    let h = &lab.h;
    let (post, r) = lab.post(1, BODY);
    let stale = h.db.post_inbox("demo", &post).unwrap().unwrap();
    let hash = r.questions.as_ref().unwrap().report_hash.clone();
    let gate = Arc::new(std::sync::Barrier::new(2));
    let joins: Vec<_> = (0..2)
        .map(|n| {
            let h = h.clone();
            let id = r.id.clone();
            let hash = hash.clone();
            let gate = gate.clone();
            std::thread::spawn(move || {
                gate.wait();
                h.ask_answer("demo", &id, &hash, vec![Some(n), Some(0)], None, Vec::new(), "device:phone").is_ok()
            })
        })
        .collect();
    assert_eq!(joins.into_iter().filter_map(|j| j.join().ok()).filter(|v| *v).count(), 1);
    assert_eq!(h.db.ask_list("demo").unwrap().len(), 1);
    // 두 요청이 같은 열린 항목을 이미 읽은 경우도 DB 종료 조건으로 막는다.
    let mut duplicate = h.db.ask_list("demo").unwrap()[0].clone();
    duplicate.id = "duplicate-record".into();
    let mut notice =
        h.db.inbox_list(Some("demo"), false).unwrap().into_iter().find(|i| i.event == "question answered").unwrap();
    notice.id = "duplicate-notice".into();
    assert!(!h.db.request_answer(&stale, &duplicate, &notice).unwrap());
    assert_eq!(
        h.db.inbox_list(Some("demo"), false).unwrap().iter().filter(|i| i.event == "question answered").count(),
        1
    );
    assert!(matches!(
        h.post_status_view("demo", &post, "local:cli").unwrap(),
        FrontResponse::Post { handled: Some(true), .. }
    ));
    let (plain, r) = lab.legacy_post(2, "평문 요청");
    assert!(r.questions.is_none());
    assert_eq!(r.question_id.as_deref(), Some("q-1002"));
    h.post_handled("demo", "q-1002", "local:cli").unwrap();
    assert!(h.question_catalog(true).unwrap().iter().any(|q| q.id == "q-1002" && q.state == QuestionState::Gone));
    assert!(matches!(
        h.post_status_view("demo", &plain, "local:cli").unwrap(),
        FrontResponse::Post { handled: Some(true), .. }
    ));
    assert_eq!(
        h.db.ask_list("demo").unwrap().iter().find(|r| r.title == "진행 안 2").unwrap().question_id.as_deref(),
        Some("q-1002")
    );
}

#[tokio::test]
async fn numeric_question_aliases_share_drafts_and_the_completed_record() {
    let lab = Lab::new();
    let (_, request) =
        lab.post(1, "## Questions\n### 1. 첫째\n- A 진행 (추천)\n- B 보류\n### 2. 둘째\n- A 진행 (추천)\n- B 보류\n");
    let questions = request.questions.unwrap();
    assert_eq!(questions.items[0].id.as_deref(), Some("q-1000"));
    lab.h.reply_by_id("demo", "q-01000", Some("A"), None, "device:c").await.unwrap();
    let target = lab.h.db.question_target(Some("demo"), "q-001000").unwrap().unwrap();
    assert_eq!(target.id, "q-1000");
    assert!(target.draft.is_some());
    assert!(lab.h.reply_by_id("demo", "q-1000", Some("B"), None, "device:c").await.is_err());
    lab.h.reply_by_id("demo", "q-01001", Some("B"), None, "device:c").await.unwrap();
    let records = lab.h.db.ask_list("demo").unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].items.iter().map(|q| q.id.as_deref().unwrap()).collect::<Vec<_>>(), ["q-1000", "q-1001"]);
}

/// 열린 목록·배지 조회는 화면에서 제외한 끝난 보고의 질문 번호를 발급하지 않는다.
#[test]
fn closed_report_queries_do_not_allocate_question_numbers() {
    use aaa_proto::{Role, ThreadKind, ThreadStatus};
    for badge in [false, true] {
        let lab = Lab::new();
        let mut rec =
            crate::orch::ThreadRec::starting("demo", "끝난 보고", "m", "fake", Role::Worker, ThreadKind::Dir, 1);
        rec.id = "t-0001".into();
        rec.status = ThreadStatus::Resolved;
        rec.report_hash = Some("closed-report".into());
        rec.questions = crate::report_mark::questions(
            "[결정 필요] 지난 보고\n\n## Questions\n### 1. 지난 질문\n- A 확인\n- B 보류\n",
        );
        assert_eq!(rec.questions.len(), 1, "실제 보고 규칙으로 만든 질문 fixture");
        lab.h.db.thread_import("demo", &rec.id, "resolved", &serde_json::to_string(&rec).unwrap()).unwrap();
        if badge {
            assert_eq!(lab.h.app_badge_count().unwrap(), 0);
        } else {
            assert!(lab.h.question_catalog(false).unwrap().is_empty());
        }
        assert!(
            lab.h.db.question_target(Some("demo"), "q-1000").unwrap().is_none(),
            "열린 조회가 숨긴 보고의 질문 번호를 먼저 발급했다: badge={badge}"
        );
        let all = lab.h.question_catalog(true).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, "q-1000", "전체 질문 조회에서는 끝난 보고를 같은 번호로 읽는다");
        assert_eq!(all[0].state, QuestionState::Gone, "끝난 보고는 이력으로만 읽는다");
    }
}
