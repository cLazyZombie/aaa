//! 음성 조회: 문, 아무것도 바꾸지 않음, 가림, 이어 읽기, 소식(`/changes`).
//! 사람 이름·계정·기기 이름이 새는지 보려고 fixture의 비밀은 모두 `leak`을 넣어 짓는다.
use std::collections::BTreeMap;

use aaa_proto::{
    BriefState, FlowEvent, InboxItem, LibraryRef, QuestionState, QuestionView, Role, ThreadKind, ThreadStatus,
};
use serde_json::{Value, json};
use sha2::Digest;
use tower::ServiceExt;

use super::super::tests::{LOCAL, Lab, lab, send_raw};
use super::*;
use crate::db::LandingTarget;
use crate::orch::ThreadRec;

const MAIL: &str = "jane.leak@leak.example.com";
const HOME: &str = concat!("/Users/", "janeleak/work");
const ACCOUNT: &str = "acctleak";
const REPORT: &str = concat!(
    "[결정 필요] 색인을 **더했다**. 고를 것이 하나 있다.\n\n## Report\njane.leak@leak.example.com이 ",
    "/Users/",
    "janeleak/work/a.rs를 고쳤다.\n\n## Questions\n### 1. 색인을 켤까\n본문 ",
    "/Users/",
    "janeleak/x\n- A 켠다 (추천)\n- B 끈다\n\n## Next\n- jane.leak@leak.example.com에게 묻는다\n",
);

fn item(project: &str, id: &str, kind: &str, subject: &str, event: &str, summary: &str) -> InboxItem {
    InboxItem {
        short_id: None,
        id: id.into(),
        project: project.into(),
        item_kind: kind.into(),
        subject: subject.into(),
        event: event.into(),
        summary: summary.into(),
        body: format!("본문 {MAIL} {HOME}"),
        done: false,
        seen: false,
        created_at_ms: aaa_common::util::now_ms(),
        done_at_ms: None,
    }
}

fn flow(project: &str, kind: &str, thread: Option<&str>, detail: &str) -> FlowEvent {
    FlowEvent {
        project: project.into(),
        seq: 0,
        at_ms: aaa_common::util::now_ms(),
        boot_id: String::new(),
        kind: kind.into(),
        thread: thread.map(str::to_string),
        role: None,
        profile: None,
        machine: None,
        evidence: None,
        detail: detail.into(),
        repo: Some(format!("{HOME}/app")),
        actor: Some("device:leak".into()),
    }
}

fn thread(h: &Host, id: &str, title: &str, status: ThreadStatus) -> ThreadRec {
    let mut rec = ThreadRec::starting("demo", title, "m", "fake", Role::Worker, ThreadKind::Dir, 1);
    rec.id = id.into();
    rec.status = status;
    rec.brief = BriefState::Delivered;
    rec.repo = Some(format!("{HOME}/app"));
    rec.work_dir = Some(format!("{HOME}/app"));
    rec.account = Some(ACCOUNT.into());
    h.db.thread_import("demo", id, rec.status.as_str(), &serde_json::to_string(&rec).unwrap()).unwrap();
    h.load("demo", id).unwrap()
}

/// 조회마다 읽을 것이 있는 프로젝트 하나와 빈 프로젝트 하나
fn filled() -> Lab {
    let l = lab();
    let h = &l.0;
    h.project_create("demo", Default::default(), "test").unwrap();
    let dir = h.project_dir("demo").unwrap();
    // 지금 host는 프로젝트를 하나만 만든다. 옛 host에 남은 둘째 프로젝트는 폴더로 안다
    let other = h.projects_root().join("other");
    for folder in ["threads", "library"] {
        std::fs::create_dir_all(other.join(folder)).unwrap();
    }
    std::fs::copy(dir.join("PROJECT.md"), other.join("PROJECT.md")).unwrap();
    let auth = json!({"tokens": {"access_token": aaa_test_support::token("voice-a"),
        "refresh_token": aaa_test_support::token("voice-r"), "id_token": "e30.e30.c2ln"}});
    h.accounts.import(ACCOUNT, "codex", &auth.to_string()).unwrap();

    let mut rec = thread(h, "t-0001", "색인 더하기", ThreadStatus::Open);
    std::fs::create_dir_all(dir.join("threads")).unwrap();
    std::fs::write(dir.join("threads/t-0001.md"), REPORT).unwrap();
    std::fs::write(dir.join("threads/t-0001.task.md"), format!("목표 {MAIL}\n")).unwrap();
    rec.report_hash = Some(hex::encode(sha2::Sha256::digest(REPORT)));
    rec.questions = aaa_proto::report_questions(REPORT);
    h.save(&mut rec);
    thread(h, "t-0002", "끝난 일", ThreadStatus::Resolved);
    let repo = format!("{HOME}/app");
    let target = LandingTarget { project: "demo", thread: "t-0001", repo: &repo, candidate: "c1", base: "b1" };
    h.db.grant_landing_window(&target, "device:leak").unwrap();

    let source = l.1.join("source");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::write(source.join("index.html"), format!("<title>주간</title><p>{MAIL}</p>")).unwrap();
    std::fs::write(source.join("표 1.txt"), format!("{HOME}/a\n둘째 줄\n")).unwrap();
    h.library_publish("demo", "week", source.to_str().unwrap(), false, Some(Some("주간 보고")), None, "test").unwrap();

    std::fs::create_dir_all(dir.join("uploads")).unwrap();
    std::fs::write(dir.join("uploads/0123456789abcdef.md"), format!("메모 {HOME}\n")).unwrap();
    std::fs::write(
        dir.join("TASKS.md"),
        format!("## Backlog\n- [ ] 색인 살펴보기\n  {MAIL} [글](uploads/0123456789abcdef.md)\n- [ ] 둘째 일\n"),
    )
    .unwrap();
    h.task_board("demo").unwrap();
    std::fs::create_dir_all(dir.join("automations")).unwrap();
    std::fs::write(dir.join("automations/nightly.toml"), "깨진 규칙 = [").unwrap();

    h.db.inbox_put(&item("demo", "i1", "thread-state", "t-0001", "report needs user", &format!("r-0001 {MAIL}")))
        .unwrap();
    let account = format!("확인 필요: 계정 {ACCOUNT}(codex) 인증 만료 시각이 지났다");
    h.db.inbox_put(&item("demo", "i2", "account", ACCOUNT, "끊김", &account)).unwrap();
    h.db.inbox_put(&item("demo", "i3", "post", "coordinator", "post request for user", "coordinator 결정: 「고르기」"))
        .unwrap();
    h.db.flow_insert(&flow("demo", "ci_failed", None, "0123456789 failed")).unwrap();
    h.save_question(&prompt("q1", &format!("계속할까? {HOME}")));
    std::fs::create_dir_all(dir.join("routines")).unwrap();
    let rule = format!(
        "+++\non = \"ci\"\nrepo = \"{HOME}/app\"\nbranches = [\"main\"]\nevents = [\"failed\"]\nenabled = true\n+++\n본다\n"
    );
    std::fs::write(dir.join("routines/ci-main.md"), &rule).unwrap();
    let rule = crate::routine::parse("ci-main", &rule).unwrap();
    let crate::routine::Trigger::Ci(c) = &rule.trigger else { panic!("CI 규칙") };
    let run = aaa_proto::CiRun {
        id: 1,
        name: "test".into(),
        branch: "main".into(),
        sha: "0123456789".into(),
        conclusion: "failure".into(),
        ..Default::default()
    };
    let tracks = json!({"tracks": {crate::ci::track_key("ci-main", c, "main"): {"sha": "0123456789", "at": 1, "open": "n1"},
        "ci-main:옛조건:main": {"sha": "old", "open": "n0"}}, "runs": {"1": run}, "last_poll_ms": 1});
    h.db.set_meta(&format!("ci:demo:{}", "a".repeat(64)), &tracks.to_string()).unwrap();
    // 읽어 간 되읽기: 다음 말이 확인이 되는 상태다
    h.db.run(
        "INSERT INTO voice_requests(id,key,project,sha,pane,delivery,state,heard,created_ms,updated_ms)
         VALUES('v-1','k','demo','','p','sent','needs_user',1,1,1)",
    );
    // 웹이 한 번이라도 읽은 상태: 번호 없던 자동화에 첫 번호가 붙어 있다
    h.routines("demo").unwrap();
    lab_ready(&l);
    l
}

fn prompt(id: &str, text: &str) -> QuestionView {
    QuestionView {
        short_id: None,
        id: id.into(),
        pane: "p9".into(),
        machine: "mac-a".into(),
        project: Some("demo".into()),
        thread: None,
        question_kind: "approval".into(),
        text: text.into(),
        options: vec!["예".into(), "아니오".into()],
        state: QuestionState::Open,
        answer: None,
        written_answer: None,
        withdrawal: None,
        created_at_ms: aaa_common::util::now_ms() - 60_000,
        menu: None,
    }
}

fn lab_ready(l: &Lab) {
    l.0.voice_set(true, false, "device:t").unwrap();
}

/// 문을 지난 뒤의 답: (상태, 머리, 본문). 문은 따로 본다(시험 process는 스스로 밖의 프로그램이 될 수 없다)
async fn got(l: &Lab, path: &str, headers: &[(&str, &str)]) -> (u16, HeaderMap, Vec<u8>) {
    let host = l.0.clone();
    let router = READS.iter().fold(Router::new(), |router, (_, path)| {
        let host = host.clone();
        router.route(path, get(move |req: Request| async move { served(&host, req.into_parts().0).await }))
    });
    let mut req = Request::builder().uri(path);
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let res = router.oneshot(req.body(Body::empty()).unwrap()).await.unwrap();
    let (parts, body) = res.into_parts();
    (parts.status.as_u16(), parts.headers, axum::body::to_bytes(body, 1 << 24).await.unwrap().to_vec())
}

async fn ok(l: &Lab, path: &str) -> Value {
    let (status, _, body) = got(l, path, &[]).await;
    let text = String::from_utf8(body).unwrap();
    assert_eq!(status, 200, "{path}: {text}");
    serde_json::from_str(&text).unwrap()
}

async fn code(l: &Lab, path: &str) -> (u16, String) {
    let (status, _, body) = got(l, path, &[]).await;
    let body: Value = serde_json::from_slice(&body).unwrap();
    (status, body["error"]["code"].as_str().unwrap_or("ok").into())
}

/// 정한 주소의 이름 칸을 fixture의 것으로 채운다. 주소를 더하면 여기도 채워야 한다
async fn every(l: &Lab) -> Vec<(&'static str, String)> {
    let report = ok(l, "/projects/demo/reports").await["items"][0]["report_id"].as_str().unwrap().to_string();
    let task = ok(l, "/projects/demo/tasks").await["items"][0]["short_id"].as_str().unwrap().to_string();
    let question = ok(l, "/projects/demo/questions").await["items"][0]["id"].as_str().unwrap().to_string();
    let inbox = ok(l, "/projects/demo/inbox").await["items"][0]["id"].as_str().unwrap().to_string();
    let found =
        ok(l, "/projects/demo/search?q=%EC%83%89%EC%9D%B8").await["items"][0]["key"].as_str().unwrap().to_string();
    let found: String = found.bytes().map(|b| format!("%{b:02X}")).collect();
    READS
        .iter()
        .map(|(_, route)| {
            let id = match *route {
                r if r.contains("/reports/{id}") => report.as_str(),
                r if r.contains("/uploads/") => "0123456789abcdef.md",
                r if r.contains("/threads/") => "t-0001",
                r if r.contains("/tasks/{id}") => &task,
                r if r.contains("/questions/") => &question,
                r if r.contains("/inbox/") => &inbox,
                r if r.contains("/search/") => &found,
                r if r.contains("/automations/") => "ci-main",
                _ => "none",
            };
            let path = route.replace("{project}", "demo").replace("{id}", id).replace("{*path}", "index.html");
            (*route, if path.ends_with("/search") { path + "?q=%EC%83%89%EC%9D%B8" } else { path })
        })
        .collect()
}

fn keys(value: &Value, out: &mut std::collections::BTreeSet<String>) {
    match value {
        Value::Array(items) => items.iter().for_each(|v| keys(v, out)),
        Value::Object(map) => {
            out.extend(map.keys().cloned());
            map.values().for_each(|v| keys(v, out));
        }
        _ => {}
    }
}

/// 모든 조회가 문을 지난다: 이 Mac·머리·브라우저·토큰·부른 프로세스. GET 말고는 받지 않는다
#[tokio::test]
async fn every_read_is_behind_every_gate_and_only_get() {
    let l = lab();
    let paths: Vec<String> = READS
        .iter()
        .map(|(_, p)| p.replace("{project}", "demo").replace("{id}", "x").replace("{*path}", "x"))
        .collect();
    for path in &paths {
        assert_eq!(send_raw(&l, "GET", path, LOCAL, &[]).await, (403, "voice_off".into()), "{path}");
    }
    lab_ready(&l);
    for path in &paths {
        for (peer, extra, want) in [
            (Some("192.0.2.9:50000"), vec![], (403, "not_local")),
            (None, vec![], (403, "not_local")),
            (LOCAL, vec![("x-forwarded-for", "192.0.2.9")], (403, "not_local")),
            (LOCAL, vec![("host", "evil.example:7000")], (403, "not_local")),
            (LOCAL, vec![("origin", "null")], (403, "browser")),
            (LOCAL, vec![("cookie", "a=b")], (403, "browser")),
            (LOCAL, vec![("x-aaa-voice", "")], (403, "header")),
            (LOCAL, vec![("authorization", "Bearer wrong")], (401, "unauthorized")),
            // 부른 프로세스를 모르면 거절한다. 판 값이 맞아도 문이 먼저다
            (Some("127.0.0.1:1"), vec![("if-none-match", "\"x\"")], (403, "aaa_process")),
        ] {
            let seen = send_raw(&l, "GET", path, peer, &extra).await;
            assert_eq!(seen, (want.0, want.1.to_string()), "{path} {extra:?}");
        }
        for method in ["POST", "PUT", "DELETE", "PATCH"] {
            assert_eq!(send_raw(&l, method, path, LOCAL, &[]).await.0, 405, "{method} {path}");
        }
    }
    assert!(!l.0.db.audit_actions().iter().any(|(_, action)| action == "voice_read"), "문에서 막힌 것은 읽지 않았다");
}

fn files(dir: &std::path::Path, out: &mut BTreeMap<std::path::PathBuf, Vec<u8>>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, out);
        } else {
            out.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
}

/// 모든 주소를 불러도 감사 기록 말고는 그대로다: 안 봄, 알림의 봤다, 들은 확인, 프로젝트 파일, 임시 주소
#[tokio::test]
async fn reads_change_nothing_and_leak_nothing() {
    let l = filled();
    let paths = every(&l).await;
    let state = || {
        let mut all = BTreeMap::new();
        files(&l.0.projects_root(), &mut all);
        (l.0.db.dump(), all)
    };
    let before = state();
    for table in ["library_reports", "voice_requests", "inbox", "flow_events", "questions", "task_ids"] {
        assert!(!before.0[table].is_empty(), "견줄 것이 없다: {table}");
    }
    let mut seen = std::collections::BTreeSet::new();
    for (route, path) in &paths {
        let (status, headers, body) = got(&l, path, &[]).await;
        let body = String::from_utf8(body).unwrap();
        let raw = route.contains("/files/") || route.contains("/uploads/");
        assert_eq!(status, 200, "{path}: {body}");
        if raw {
            assert!(body.contains("leak"), "{path}: 첨부 원본은 그대로다");
            assert_eq!(headers["x-content-type-options"], "nosniff");
            assert!(headers["content-disposition"].to_str().unwrap().starts_with("attachment"));
            let text = ok(&l, &format!("{path}?as=text")).await;
            assert!(!text.to_string().contains("leak"), "{path} 글로는 가린다: {text}");
            continue;
        }
        assert!(!body.contains("leak"), "{path}: {body}");
        keys(&serde_json::from_str(&body).unwrap(), &mut seen);
    }
    let after = state();
    for (name, rows) in &before.0 {
        assert_eq!(rows, &after.0[name], "{name}이 바뀌었다");
    }
    assert_eq!(before.1, after.1, "프로젝트 파일이 바뀌었다");
    assert!(l.0.view_caps.lock().unwrap().is_empty(), "임시 주소가 남았다");
    for key in
        ["account", "args", "link", "base", "files_base", "pane", "cwd", "by", "actor", "issued_by", "user_request"]
    {
        assert!(!seen.contains(key), "내보내지 않는 칸: {key}");
    }
    let row = &ok(&l, "/projects/demo/reports?view=unseen").await["items"][0];
    assert_eq!((&row["unseen"], &row["title"]), (&json!(true), &json!("주간 보고")));
}

/// 같은 내용이면 304, 모르는 것은 정한 말로 거절한다
#[tokio::test]
async fn revisions_errors_and_ranges() {
    let l = filled();
    let (_, headers, body) = got(&l, "/overview", &[]).await;
    let etag = headers["etag"].to_str().unwrap().to_string();
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(etag, format!("\"{}\"", body["revision"].as_str().unwrap()));
    let (status, _, empty) = got(&l, "/overview", &[("if-none-match", &etag)]).await;
    assert_eq!((status, empty.len()), (304, 0));
    let report = ok(&l, "/projects/demo/reports").await["items"][0]["report_id"].as_str().unwrap().to_string();
    let file = format!("/projects/demo/reports/{report}/files/%ED%91%9C%201.txt");
    let (status, headers, part) = got(&l, &file, &[("range", "bytes=0-5")]).await;
    assert_eq!((status, part.as_slice()), (206, &b"/Users"[..]));
    assert!(headers["content-disposition"].to_str().unwrap().contains("%ED%91%9C%201.txt"));
    let (status, _, body) = got(&l, &file, &[("range", "bytes=9999-")]).await;
    assert_eq!((status, String::from_utf8(body).unwrap().contains("bad_range")), (416, true));
    for (path, want) in [
        ("/projects/none/reports", (404, "not_found")),
        ("/projects/demo/threads/t-9999", (404, "not_found")),
        ("/projects/demo/threads/%2e%2e", (400, "bad_request")),
        ("/projects/demo/uploads/x.png", (400, "bad_request")),
        ("/projects/demo/uploads/ffffffffffffffff.png", (404, "not_found")),
        ("/projects/demo/reports?veiw=all", (400, "bad_request")),
        ("/projects/demo/reports?view=mine", (400, "bad_request")),
        ("/projects/demo/reports?limit=1&limit=2", (400, "bad_request")),
        ("/projects/demo/reports?after=r-9999", (410, "cursor_expired")),
        ("/projects/demo/reports/t-0001/files/a.md", (400, "bad_request")),
        ("/projects/demo/search", (400, "bad_request")),
        ("/machines?workspace=app", (400, "bad_request")),
        ("/changes?after=x&since_ms=1", (400, "bad_request")),
    ] {
        assert_eq!(code(&l, path).await, (want.0, want.1.to_string()), "{path}");
    }
}

/// 보고서: 절과 읽을 첫 단락, 이어 읽는 동안 바뀌면 섞지 않는다. host에 사본이 없는 첨부는 그렇다고 한다
#[tokio::test]
async fn a_long_report_reads_in_parts() {
    let l = filled();
    let thread = ok(&l, "/projects/demo/reports/t-0001").await;
    assert_eq!(thread["say"], "색인을 더했다. 고를 것이 하나 있다. 답할 질문이 1개 있다.");
    let titles: Vec<_> = thread["sections"].as_array().unwrap().iter().map(|s| s["title"].clone()).collect();
    assert_eq!(titles, ["결론", "Report", "Questions", "Next"]);
    let one = ok(&l, "/projects/demo/reports/t-0001/text?section=1").await;
    assert_eq!(one["text"], "## Report\n(이메일 가림)이 ~/work/a.rs를 고쳤다.\n\n");
    // 가림은 자르기 전에 한다: 경계에 걸친 이메일도 새지 않는다
    let long: String = (0..3000).map(|n| format!("{n} {MAIL} 줄\n")).collect();
    let source = l.1.join("source");
    std::fs::write(source.join("long.txt"), &long).unwrap();
    l.0.library_publish("demo", "long", source.to_str().unwrap(), false, None, None, "test").unwrap();
    let id = ok(&l, "/projects/demo/reports?view=all").await["items"][0]["report_id"].as_str().unwrap().to_string();
    let path = format!("/projects/demo/reports/{id}/files/long.txt?as=text");
    let (mut at, mut text) = (String::new(), String::new());
    loop {
        let part = ok(&l, &format!("{path}{at}")).await;
        text += part["text"].as_str().unwrap();
        let Some(next) = part["next"].as_str() else { break };
        at = format!("&after={next}");
    }
    assert_eq!(text, long.replace(MAIL, "(이메일 가림)"));
    assert_eq!(code(&l, &format!("{path}&after=000000000000.10")).await, (410, "cursor_expired".into()));
}

fn texts(v: &Value) -> Vec<(String, bool)> {
    v["items"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|i| (i["text"].as_str().unwrap().to_string(), i["important"] == true))
        .collect()
}

/// 웹 화면으로만 낸 보고도 글 보고처럼 읽는다: 결론, 절, 본문. 태그·스타일·스크립트와 품은 그림은 글에 없다
#[tokio::test]
async fn a_web_only_report_reads_like_a_written_one() {
    let l = filled();
    let source = l.1.join("source");
    let picture = "A".repeat(6 << 20);
    let rows: String =
        (0..800).map(|n| format!("<tr><td>{n}번</td><td>jane.<b>leak</b>@leak.example.com</td></tr>")).collect();
    let html = format!(
        "<!doctype html><title>속도</title><style>.x{{color:red}}</style><h1>속도 조사</h1>\
         <p>색인이 없어 느리다.</p><script>let hidden = '<h2>아님</h2>';</script>\
         <h2>잰 값</h2><img alt=\"전후\" src=\"data:image/png;base64,{picture}\"><table>{rows}</table><h2>다음</h2><p>색인을 넣는다.</p>"
    );
    std::fs::write(source.join("index.html"), &html).unwrap();
    l.0.library_publish("demo", "speed", source.to_str().unwrap(), false, None, None, "test").unwrap();
    let report = ok(&l, "/projects/demo/reports/speed").await;
    assert_eq!((&report["say"], &report["title"]), (&json!("색인이 없어 느리다."), &json!("속도")));
    let titles: Vec<_> = report["sections"].as_array().unwrap().iter().map(|s| s["title"].clone()).collect();
    assert_eq!(titles, ["결론", "잰 값", "다음"]);
    let id = report["report_id"].as_str().unwrap();
    let last = ok(&l, &format!("/projects/demo/reports/{id}/text?section=2")).await;
    assert_eq!(last["text"], "## 다음\n\n색인을 넣는다.");
    let (mut at, mut text) = (String::new(), String::new());
    loop {
        let part = ok(&l, &format!("/projects/demo/reports/{id}/text?{at}")).await;
        text += part["text"].as_str().unwrap();
        let Some(next) = part["next"].as_str() else { break };
        at = format!("after={next}");
    }
    assert!(text.contains("| 799번 | (이메일 가림) |") && text.contains("[그림: 전후]"));
    for gone in ["leak", "<", "color", "hidden", "AAAA"] {
        assert!(!text.contains(gone), "{gone}");
    }
    let (_, _, raw) = got(&l, &format!("/projects/demo/reports/{id}/files/index.html"), &[]).await;
    assert!(raw == html.as_bytes(), "파일로 받으면 원본이다");
}

/// 처음에는 지금 할 일을, 그 뒤에는 새 소식만. 두 프로젝트를 한 번에 듣고, 바뀐 것이 없으면 짧다
#[tokio::test]
async fn changes_give_the_current_state_first_then_only_news() {
    let l = filled();
    let h = &l.0;
    let first = ok(&l, "/changes").await;
    assert_eq!((&first["reset"], &first["reason"]), (&json!(true), &json!("처음이다")));
    let now = &first["now"]["projects"][0];
    assert_eq!((&now["project"], &now["unseen_reports"]), (&json!("demo"), &json!(1)));
    assert!(now["open_questions"].as_u64().unwrap() >= 2, "{now}");
    assert!(first["now"]["trouble"].to_string().contains("app main CI 실패"), "{}", first["now"]["trouble"]);
    let ci = ok(&l, "/projects/demo/ci").await;
    assert_eq!(
        (ci["items"].as_array().unwrap().len(), &ci["items"][0]["runs"][0]["conclusion"]),
        (1, &json!("failure"))
    );
    let next = first["next"].as_str().unwrap().to_string();
    let audits = h.db.audit_actions().len();
    let quiet = ok(&l, &format!("/changes?after={next}")).await;
    assert_eq!((quiet["changed"].clone(), quiet.as_object().unwrap().len()), (json!(false), 2));
    assert_eq!(h.db.audit_actions().len(), audits, "바뀐 것 없는 부름은 감사 기록에 쌓지 않는다");

    let machine = "머신 mac-b: 5분째 연결되지 않는다";
    for project in ["demo", "other"] {
        h.db.inbox_put(&item(project, &format!("m-{project}"), "outage", "mac-b", "down", machine)).unwrap();
    }
    h.db.inbox_put(&item("other", "n1", "thread-state", "t-0009", "idle", "t-0009 \"일\": 쉼")).unwrap();
    h.db.inbox_put(&item("demo", "n2", "ci", "app", "failed", "CI가 실패했다")).unwrap();
    h.db.flow_insert(&flow("demo", "rollout_changed", None, "소음")).unwrap();
    h.db.flow_insert(&flow("demo", "ci_fixed", None, "0123456789 fixed")).unwrap();
    h.db.flow_insert(&flow("demo", "ci_fixed", Some("t-0001"), "0123456789 fixed")).unwrap();
    let news = ok(&l, &format!("/changes?after={next}")).await;
    let mut seen = texts(&news);
    seen.sort();
    assert_eq!(
        seen,
        [
            ("app 01234567: CI가 다시 통과했다".to_string(), true),
            ("t-0009 \"일\": 쉼".to_string(), false),
            (machine.to_string(), true),
        ]
    );
    let shared = news["items"].as_array().unwrap().iter().find(|i| i["kind"] == "machine").unwrap();
    assert_eq!((&shared["projects"], &shared["why"]), (&json!(["demo", "other"]), &json!("머신 이상")));
    let next = news["next"].as_str().unwrap();
    assert_eq!(ok(&l, &format!("/changes?after={next}")).await["changed"], false);
    let important = ok(&l, &format!("/changes?important=1&after={}", first["next"].as_str().unwrap())).await;
    assert_eq!(texts(&important).len(), 2);
}

/// 소식마다 준 주소가 실제로 열리고, 글에는 기계 표기가 없다
#[tokio::test]
async fn every_news_says_where_to_read_more() {
    let l = filled();
    let since = aaa_common::util::now_ms() - 3_600_000;
    let report = "coordinator notice: 「r-0001 새 보고서: 주간」";
    l.0.db.inbox_put(&item("demo", "p1", "post", "coordinator", "post completed", report)).unwrap();
    let news = ok(&l, &format!("/changes?since_ms={since}")).await;
    let items = news["items"].as_array().unwrap();
    assert!(items.len() >= 6, "{news}");
    for item in items {
        let read = item["read"].as_str().unwrap();
        ok(&l, read).await;
    }
    let find = |text: &str| items.iter().find(|i| i["text"] == text).unwrap_or_else(|| panic!("{text}: {news}"));
    assert_eq!(find("새 보고서: 주간")["read"], "/projects/demo/reports/r-0001");
    assert_eq!(find("coordinator가 묻는다: 고르기")["important"], true);
    assert_eq!(find("색인 더하기: 확인이 필요한 새 보고가 왔다")["why"], "답하거나 볼 보고");
}

/// 자리 값이 오래됐거나 깨졌으면 지금 할 일을 준다. 되돌린 DB와 새 프로젝트에서도 폭주하거나 빠뜨리지 않는다
#[tokio::test]
async fn changes_survive_lost_and_old_places() {
    let l = filled();
    let h = &l.0;
    let pack = |v: Value| {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string())
    };
    let now = aaa_common::util::now_ms();
    for (place, why) in [
        ("깨짐".bytes().map(|b| format!("%{b:02X}")).collect(), "자리 값을 읽을 수 없다"),
        (pack(json!({"v": 1, "at": now - 8 * 24 * 3_600_000, "p": {}})), "자리 값이 7일보다 오래됐다"),
        (pack(json!({"v": 1, "at": now + 3_600_000, "p": {}})), "자리 값이 지금보다 뒤다"),
    ] {
        let got = ok(&l, &format!("/changes?after={place}")).await;
        assert_eq!((&got["reset"], &got["reason"]), (&json!(true), &json!(why)));
        assert!(got["now"]["projects"][0]["unseen_reports"] == 1);
    }
    // 없는 프로젝트의 자리는 잊고, 장부보다 큰 번호와 처음 보는 프로젝트는 시각으로 찾는다
    let mut old = item("other", "old", "outage", "mac-b", "down", "옛 일");
    old.created_at_ms = now - 7_200_000;
    h.db.inbox_put(&old).unwrap();
    h.db.inbox_put(&item("other", "new", "outage", "mac-c", "down", "새 일")).unwrap();
    let place = pack(json!({"v": 1, "at": now - 3_600_000, "p": {"gone": [9, 9], "demo": [9999, 0]}}));
    let seen = texts(&ok(&l, &format!("/changes?after={place}")).await);
    assert!(seen.iter().any(|(t, _)| t == "새 일") && !seen.iter().any(|(t, _)| t == "옛 일"), "{seen:?}");
    assert!(seen.iter().any(|(t, _)| t.contains("CI가 실패했다")), "{seen:?}");
    assert!(seen.iter().any(|(t, _)| t.starts_with("coordinator가 묻는다: 계속할까? ~/work")), "{seen:?}");
}

/// 소식이 많으면 나눠 주고, 이어 부르면 하나도 빠지거나 겹치지 않는다
#[tokio::test]
async fn many_changes_come_in_pages_without_loss() {
    let l = filled();
    let h = &l.0;
    let start = ok(&l, "/changes").await["next"].as_str().unwrap().to_string();
    for n in 0..260 {
        let project = if n % 3 == 0 { "other" } else { "demo" };
        h.db.inbox_put(&item(project, &format!("x{n}"), "post", "t-0009", "post note", &format!("글 {n}"))).unwrap();
        h.db.flow_insert(&flow(project, "ci_passed", None, &format!("{n:08} passed"))).unwrap();
    }
    h.db.inbox_put(&item("demo", "last", "task", "t-0009", "task needs check", "마지막")).unwrap();
    let (mut at, mut seen) = (start.clone(), Vec::new());
    loop {
        let got = ok(&l, &format!("/changes?limit=50&after={at}")).await;
        seen.extend(texts(&got).into_iter().map(|(t, _)| t));
        at = got["next"].as_str().unwrap().into();
        if got["more"] != true {
            break;
        }
    }
    assert_eq!(seen.len(), 521);
    assert_eq!(seen.iter().collect::<std::collections::BTreeSet<_>>().len(), 521);
    // 중요한 것만 물으면 소음이 아무리 많아도 한 번에 닿는다
    let got = ok(&l, &format!("/changes?important=1&after={start}")).await;
    assert_eq!((texts(&got), &got["more"]), (vec![("마지막".to_string(), true)], &json!(false)));
}

/// 착지: 창이 닫힌 것만으로 성공이라고 하지 않는다. main에 들어간 것을 아는 소식이 오면 그것이 중요하다
#[tokio::test]
async fn landing_on_main_is_said_once_and_only_when_known() {
    let l = filled();
    let h = &l.0;
    let now = aaa_common::util::now_ms();
    let open = ok(&l, "/projects/demo/landings").await;
    assert_eq!((&open["open"][0]["thread"], open["recent"].as_array().unwrap().len()), (&json!("t-0001"), 0));
    let landed = async || {
        let mut got = ok(&l, &format!("/changes?since_ms={}", now - 3_600_000)).await;
        got["items"].as_array_mut().unwrap().retain(|i| i["kind"] == "landing");
        texts(&got)
    };
    let closed = |important| ("색인 더하기: 착지 창이 닫혔다. 결과는 보고에 있다".to_string(), important);
    h.db.run(&format!("UPDATE landing_windows SET issued_ms={}, closed_ms={}", now - 90_000, now - 60_000));
    assert_eq!(landed().await, [closed(true)]);
    // 표준 순서: 병합하고 창을 닫은 뒤 thread를 끝낸다. 끝낼 때 비로소 main에 들어간 것이 적힌다
    let clean = |r: &mut ThreadRec, status| {
        r.task_clean.merged_main = Some("0123456789".into());
        r.status = status;
    };
    h.update_rec("demo", "t-0001", |r| clean(r, ThreadStatus::Resolved)).unwrap();
    h.db.inbox_put(&item("demo", "end", "thread-state", "t-0001", "resolved", "t-0001: 끝냈다")).unwrap();
    assert_eq!(landed().await, [closed(false), ("색인 더하기: main에 들어갔고 thread를 끝냈다".to_string(), true)]);
    // 이 창보다 앞선 push와 다른 저장소의 push는 이 착지를 말한 것이 아니다
    let push =
        json!({"branch": "main", "owners": ["t-0001"], "change": {"commits": [{"subject": "색인"}]}}).to_string();
    let mut other = flow("demo", "git_pushed", None, &push);
    other.at_ms = now - 3_700_000;
    h.db.flow_insert(&other).unwrap();
    (other.at_ms, other.repo) = (now, Some("o/elsewhere".into()));
    h.db.flow_insert(&other).unwrap();
    let ended = ("색인 더하기: main에 들어갔고 thread를 끝냈다".to_string(), true);
    assert!(landed().await.contains(&ended));
    h.db.run("DELETE FROM flow_events WHERE kind='git_pushed'");
    // 저장소를 지켜보면 올라온 커밋이 먼저 말한다. 끝낸 소식은 되풀이하지 않는다
    h.db.flow_insert(&flow("demo", "git_pushed", None, &push)).unwrap();
    assert_eq!(landed().await, [closed(false), ("app main: 새 커밋이 올라왔다 (색인)".to_string(), true)]);
    // 후보를 바꾼 것은 소식이 아니다
    h.db.run(&format!(
        "INSERT INTO landing_windows(id,project,thread,repo,candidate,base,issued_by,issued_ms)
         VALUES('w2','demo','t-0001','app','c2','b1','x',{})",
        now - 60_000
    ));
    assert_eq!(landed().await.len(), 1);
}

/// 있던 알림을 고쳐 새 번호가 생기지 않는 오류, 멈춘 사이의 소식, 묶은 뒤의 수
#[tokio::test]
async fn news_that_ledgers_hide_still_comes() {
    let l = filled();
    let h = &l.0;
    h.db.inbox_put(&item("demo", "w", "thread-state", "t-0001", "message waiting", "t-0001: m1 · 메시지 전달 대기"))
        .unwrap();
    let start = ok(&l, "/changes").await["next"].as_str().unwrap().to_string();
    let mut unknown = flow("demo", "message_unknown", Some("t-0001"), "m1 답이 없다");
    unknown.evidence = Some("m1".into());
    h.inbox_from_flow(&unknown);
    h.db.flow_insert(&unknown).unwrap();
    for project in ["demo", "other"] {
        h.db.inbox_put(&item(project, &format!("m-{project}"), "outage", "mac-b", "down", "mac-b 끊김")).unwrap();
    }
    h.db.inbox_put(&item("demo", "g", "agy-login", "mid-1", "로그인 필요", "Gemini 로그인 필요")).unwrap();
    let got = ok(&l, &format!("/changes?after={start}")).await;
    assert_eq!((&got["important"], texts(&got).len()), (&json!(3), 3), "{got}");
    assert!(texts(&got).contains(&("색인 더하기: 보낸 말이 전달됐는지 확인하지 못했다".to_string(), true)));

    // 뒤늦게 전달이 확인되면 오류로 말하지 않고 고쳐 말한다
    h.db.run(
        "INSERT INTO messages(id,project,thread,state,data,created_at) VALUES('m1','demo','t-0001','accepted','{}',1)",
    );
    let mut late = unknown.clone();
    late.kind = "message_accepted_late".into();
    h.db.flow_insert(&late).unwrap();
    let got = texts(&ok(&l, &format!("/changes?after={start}")).await);
    assert!(got.contains(&("색인 더하기: 보낸 말이 늦게 전달됐다".to_string(), true)), "{got:?}");
    assert!(got.contains(&("색인 더하기: 보낸 말이 전달됐는지 바로는 확인하지 못했다".to_string(), false)), "{got:?}");

    // 다른 프로젝트가 멈춘 동안 불러도, 다시 켜면 멈추기 전의 소식이 온다
    h.db.set_meta("project_status:other", "paused").unwrap();
    assert_eq!(h.active_projects().len(), 1);
    let place = ok(&l, &format!("/changes?after={start}")).await["next"].as_str().unwrap().to_string();
    assert_eq!(ok(&l, &format!("/changes?after={place}")).await["changed"], false);
    h.db.set_meta("project_status:other", "active").unwrap();
    assert_eq!(texts(&ok(&l, &format!("/changes?after={place}")).await), [("mac-b 끊김".to_string(), true)]);
}

/// 알림이 아무리 많고 길어도 가장 새것이 목록과 제 주소에 있다
#[tokio::test]
async fn a_crowded_inbox_still_shows_the_newest() {
    let l = filled();
    for n in 0..4 {
        let mut big = item("demo", &format!("b{n}"), "ci", "app", "failed", "CI가 실패했다");
        big.body = "로그 ".repeat(40_000);
        l.0.db.inbox_put(&big).unwrap();
    }
    let mut last = item("demo", "last", "task", "t-0001", "task needs check", "마지막");
    last.created_at_ms += 1_000;
    l.0.db.inbox_put(&last).unwrap();
    let row = &ok(&l, "/projects/demo/inbox").await["items"][0];
    assert_eq!(row["summary"], "마지막");
    ok(&l, &format!("/projects/demo/inbox/{}", row["id"].as_str().unwrap())).await;
}

/// 지운 보고서는 목록에서 사라지고, 읽던 쪽은 처음부터 읽으라고 한다
#[tokio::test]
async fn a_deleted_report_ends_the_page_it_marked() {
    let l = filled();
    let id = ok(&l, "/projects/demo/reports").await["items"][0]["report_id"].as_str().unwrap().to_string();
    l.0.library_delete(&[LibraryRef { project: "demo".into(), name: "week".into() }], "test").unwrap();
    assert_eq!(code(&l, &format!("/projects/demo/reports?after={id}")).await, (410, "cursor_expired".into()));
}

#[tokio::test]
async fn thread_messages_preserve_scope_delivery_order_and_missing_bodies() {
    let l = filled();
    let h = &l.0;
    let path = "/projects/demo/threads/t-0001/messages";
    let long = format!("{MAIL} {HOME} {} 끝", "중간".repeat(16000));
    let input = |id: &str, thread: &str, text: &str, at: u64| {
        let m = aaa_proto::MessageView {
            id: id.into(),
            project: "demo".into(),
            thread: thread.into(),
            mode: aaa_proto::MessageMode::Queue,
            state: aaa_proto::DeliveryState::Queued,
            input: None,
            text: text.into(),
            created_at_ms: at,
        };
        h.db.insert_queued_message(&m, true).unwrap();
        h.db.rec_put("messages", id, "accepted", &serde_json::to_string(&m).unwrap(), ("demo", thread)).unwrap();
    };
    input("m-a", "t-0001", "처음", 1);
    input("m-b", "t-0001", &long, 1);
    input("m-c", "t-0002", "다른 작업", 3);
    for (id, at, retained) in [("p-00000001", 1, false), ("p-00000002", 2, true)] {
        let row = crate::db::PostRow {
            project: "demo".into(),
            sender: "t-0001".into(),
            session: None,
            machine: "m".into(),
            content_sha: String::new(),
            created_ms: at,
            result: aaa_proto::PostResult::Accepted { id: id.into() },
            quota: "standard".into(),
        };
        let post:aaa_proto::PostEnvelope=serde_json::from_value(json!({
            "id":id,"project":"demo","from":{"thread":"t-0001","machine":"m","verified":"test","role":"worker"},
            "post_id":id,"to":"coordinator","post_type":"notice","title":MAIL,"topic":"progress","body":format!("답 {HOME}"),
            "caused_by":[],"body_sha256":"test","created_ms":at,"state":"delivered"
        })).unwrap();
        h.db.post_record(id, &row, retained.then_some(&post), None, "test", "fixture", None).unwrap();
    }
    assert_eq!(code(&l, "/projects/other/threads/t-0001/messages").await.0, 404);
    assert_eq!(code(&l, "/projects/demo/threads/t-0002/messages").await.0, 404);
    assert_eq!(code(&l, &format!("{path}?pane=s")).await.0, 400);
    assert_eq!(ok(&l, &format!("{path}?source=harness")).await["gaps"][0]["reason"], "no_current_session");
    let first = ok(&l, &format!("{path}?limit=1")).await;
    assert_eq!(first["items"][0]["speaker"], "agent");
    assert_eq!(first["items"][0]["text"], "답 ~/work");
    assert_eq!(first["items"][0]["title"], "(이메일 가림)");
    assert!(!first.to_string().contains("leak"));
    input("m-new", "t-0001", "나중에 도착", 4);
    thread(h, "t-0003", "새 일", ThreadStatus::Open);
    let cursor = first["next"].as_str().unwrap();
    assert_eq!(code(&l, &format!("/projects/demo/threads/t-0003/messages?after={cursor}")).await.0, 400);
    let before = h.db.dump();
    let mut next = first["next"].clone();
    for id in ["p-00000001", "m-b", "m-a"] {
        let page = ok(&l, &format!("{path}?after={}&limit=1", next.as_str().unwrap())).await;
        let m = &page["items"][0];
        assert_eq!(m["id"], id);
        assert_eq!(m["at_ms"], 1);
        assert!(!page.to_string().contains("leak"));
        if id == "p-00000001" {
            assert_eq!(page["gaps"][0]["reason"], "not_retained");
            assert!(m["text"].is_null());
        } else {
            assert_eq!(m["speaker"], "coordinator");
            assert_eq!(m["state"], "accepted");
            if id == "m-b" {
                assert_eq!(m["text"], h.voice_mask().unwrap().text(&long));
            }
        }
        next = page["next"].clone();
    }
    assert!(next.is_null());
    assert_eq!(h.db.dump(), before);
}
