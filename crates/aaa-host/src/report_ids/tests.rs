use super::*;
use aaa_proto::{DeviceRole, FrontRequest, FrontResponse, LibraryRef, Role, ThreadKind};
use std::{path::PathBuf, sync::Arc};
struct Lab {
    h: Arc<Host>,
    root: PathBuf,
}
impl Lab {
    fn new() -> Self {
        Self::with_limit(20 * 1024)
    }
    fn with_limit(mb: u64) -> Self {
        let root = std::env::temp_dir().join(format!("aaa-rids-{}", aaa_common::util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = root.join("projects").to_string_lossy().into();
        cfg.projects.library_max_mb = mb;
        cfg.notify.web_push = false;
        let h = Host::open(cfg, root.join("state")).unwrap();
        h.project_create("demo", Default::default(), "test").unwrap();
        Self { h, root }
    }
    fn publish(&self, name: &str, text: &str, live: bool) -> String {
        let source = self.root.join("source");
        std::fs::create_dir_all(&source).unwrap();
        for path in ["index.html", "picture.svg"] {
            std::fs::write(source.join(path), text).unwrap();
        }
        let FrontResponse::LibraryLink(v) =
            self.h.library_publish("demo", name, source.to_str().unwrap(), live, None, None, "test").unwrap()
        else {
            panic!()
        };
        v.report_id.unwrap()
    }
    async fn file(&self, name: &str, path: &str) -> Vec<u8> {
        use futures_util::TryStreamExt;
        let v = self.h.report_library("demo", name, None, false).unwrap();
        let cap = v.base.trim_start_matches("/v/").trim_end_matches('/');
        let source = self.h.view_source(cap, path).await.unwrap().source;
        let size = source.size();
        source.open(0, size).await.unwrap().try_concat().await.unwrap()
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(reaper) = self.h.library_reaper.get() {
            reaper.flush();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn republish_keeps_exact_old_files_restart_aliases_and_deletion_tombstones() {
    let lab = Lab::new();
    let h = &lab.h;
    let first = lab.publish("week", "first", false);
    assert_eq!(first, "r-0001");
    assert!(
        h.library_publish("demo", &first, lab.root.join("source").to_str().unwrap(), false, None, None, "test")
            .is_err(),
        "발급한 판은 publish로 덮어쓰지 못한다"
    );
    let second = lab.publish("week", "second", false);
    assert_eq!(second, "r-0002");
    assert_eq!(lab.file(&first, "index.html").await, b"first");
    assert_eq!(lab.file(&first, "picture.svg").await, b"first");
    assert_eq!(lab.file("week", "index.html").await, b"second");
    let rows = h.library_reports(None, true).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].report_id.as_deref(), Some(second.as_str()));
    assert_eq!(rows[0].versions, vec![second.clone(), first.clone()]);
    assert_eq!(rows[0].history_size, 22);
    let reopened = Host::open(h.cfg.clone(), lab.root.join("state")).unwrap();
    assert_eq!(reopened.report_version_names("demo", "week"), vec![second, first.clone()]);
    assert!(reopened.report_library("demo", &first, None, false).is_ok());
    let link = h.library_link("demo", &first, None, "test").unwrap();
    assert!(
        h.call(
            DeviceRole::Reader,
            "device:r",
            FrontRequest::LibraryDelete { reports: vec![LibraryRef { project: "demo".into(), name: first.clone() }] }
        )
        .await
        .is_err()
    );
    assert!(h.report_library("demo", &first, None, false).is_ok());
    h.library_delete(&[LibraryRef { project: "demo".into(), name: first.clone() }], "test").unwrap();
    assert!(h.report_library("demo", &first, None, false).is_err());
    assert!(
        h.signed_library_at(link.base.trim_start_matches("/v/").trim_end_matches('/'), aaa_common::util::now_ms())
            .is_err()
    );
    assert_eq!(lab.publish("week", "third", false), "r-0003");
    assert!(h.report_library("demo", &first, None, false).is_err());
}

#[tokio::test]
async fn live_name_remains_live_while_its_r_id_is_frozen_and_accounted() {
    let lab = Lab::new();
    let first = lab.publish("live", "before", true);
    std::fs::write(lab.root.join("source/index.html"), b"after").unwrap();
    assert_eq!(lab.file("live", "index.html").await, b"after");
    assert_eq!(lab.file(&first, "index.html").await, b"before");
    let FrontResponse::LibraryUsage { size, protected_size, .. } = lab.h.library_usage().unwrap() else { panic!() };
    assert_eq!((size, protected_size), (12, 12));
}

#[test]
fn allocator_is_project_local_atomic_and_preserves_q_and_r_on_project_rename() {
    let lab = Lab::new();
    let gate = Arc::new(std::sync::Barrier::new(8));
    let joins = (0..8)
        .map(|_| {
            let h = lab.h.clone();
            let gate = gate.clone();
            std::thread::spawn(move || {
                gate.wait();
                h.db.report_reserve("demo", "week", "rev", 0).unwrap()
            })
        })
        .collect::<Vec<_>>();
    let mut ids = joins.into_iter().map(|t| t.join().unwrap()).collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 8);
    assert_eq!(lab.h.db.report_reserve("other", "week", "rev", 0).unwrap(), "r-0001");
    assert_eq!(lab.h.db.question_id("demo", "thread", "t-0001", "rev", 0).unwrap(), "q-1000");
    let export = lab.h.db.project_export("demo").unwrap();
    assert_eq!(export["report_ids"].as_array().unwrap().len(), 8);
    assert_eq!(export["question_ids"].as_array().unwrap().len(), 1);
    lab.h.db.project_rename("demo", "renamed", str::to_string).unwrap();
    assert_eq!(lab.h.db.report_reserve("renamed", "week", "rev", 0).unwrap(), "r-0009");
    assert_eq!(lab.h.db.question_id("renamed", "thread", "t-0001", "rev2", 0).unwrap(), "q-1001");
}

#[tokio::test]
async fn thread_versions_keep_markdown_and_uncopied_files_never_read_latest_agent_bytes() {
    let lab = Lab::new();
    let h = &lab.h;
    let dir = h.project_dir("demo").unwrap();
    let root = lab.root.join("thread-files");
    std::fs::create_dir(&root).unwrap();
    let mut rec = crate::orch::ThreadRec::starting("demo", "원문", "mac-a", "fake", Role::Worker, ThreadKind::Dir, 1);
    rec.id = "t-0001".into();
    h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    let mut ids = vec![];
    for (revision, text) in [("first", "첫 보고"), ("second", "둘째 보고")] {
        std::fs::write(root.join("picture.svg"), text).unwrap();
        let files = vec![
            LibraryFile {
                path: "picture.svg".into(),
                size: text.len() as u64,
                on_agent: false,
                mime: String::new(),
                kind: Default::default(),
            },
            LibraryFile {
                path: "large.bin".into(),
                size: 999,
                on_agent: true,
                mime: String::new(),
                kind: Default::default(),
            },
        ];
        let meta = LibraryReportRow {
            project: "demo".into(),
            name: rec.id.clone(),
            from_thread: Some(rec.id.clone()),
            ..Default::default()
        };
        ids.push(
            h.snapshot_report_version("demo", &rec.id, revision, &root, &files, Some(text.as_bytes()), &meta).unwrap(),
        );
        rec.report_hash = Some(revision.into());
        h.db.thread_save("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
        std::fs::write(dir.join("threads/t-0001.md"), text).unwrap();
    }
    assert_eq!(h.thread_show("demo", &rec.id).unwrap().report_id.as_deref(), Some(ids[1].as_str()));
    rec.status = aaa_proto::ThreadStatus::Open;
    rec.last_group = Some(aaa_proto::ThreadGroup::ReadyForReview);
    h.db.thread_save("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    assert!(h.new_report_item("demo", &rec));
    assert!(
        h.db.inbox_list(Some("demo"), true)
            .unwrap()
            .iter()
            .any(|i| i.event == "new report" && i.summary.contains(&ids[1]))
    );
    let old = h.thread_show("demo", &ids[0]).unwrap();
    assert_eq!(old.report_hash.as_deref(), Some("first"));
    assert_eq!(old.report_id.as_deref(), Some(ids[0].as_str()));
    let view = h.thread_library("demo", &ids[0], None, false).unwrap();
    assert_eq!(view.report.as_deref(), Some("첫 보고"));
    assert_eq!(lab.file(&ids[0], "picture.svg").await, "첫 보고".as_bytes());
    let cap = view.base.trim_start_matches("/v/").trim_end_matches('/');
    assert!(h.view_source(cap, "large.bin").await.is_err());
}

#[test]
fn legacy_names_and_latest_thread_copy_get_ids_once_at_startup() {
    let lab = Lab::new();
    let h = &lab.h;
    let dir = h.project_dir("demo").unwrap();
    let legacy = "r-0042";
    std::fs::create_dir_all(dir.join("library").join(legacy)).unwrap();
    std::fs::write(dir.join("library").join(legacy).join("index.html"), "legacy").unwrap();
    std::fs::write(
        manifest_path(&dir, legacy),
        serde_json::to_vec(&vec![LibraryFile {
            path: "index.html".into(),
            size: 6,
            on_agent: false,
            mime: String::new(),
            kind: Default::default(),
        }])
        .unwrap(),
    )
    .unwrap();
    h.db.library_report_put(&LibraryReportRow { project: "demo".into(), name: legacy.into(), ..Default::default() })
        .unwrap();
    let reopened = Host::open(h.cfg.clone(), lab.root.join("state")).unwrap();
    assert!(reopened.report_id("demo", legacy).is_none(), "일반 Host::open은 프로젝트 파일을 등록하지 않는다");
    reopened.backfill_report_ids().unwrap();
    assert_eq!(reopened.report_id("demo", legacy).as_deref(), Some("r-0043"));
    let again = Host::open(h.cfg.clone(), lab.root.join("state")).unwrap();
    again.backfill_report_ids().unwrap();
    assert_eq!(again.report_version_names("demo", legacy), vec!["r-0043"]);
}

#[test]
fn snapshot_keeps_path_and_size_checks_and_does_not_limit_directory_depth() {
    let lab = Lab::new();
    let root = lab.root.join("files");
    let path = "one/two/three/four/five/six/seven/eight/test.txt";
    std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
    std::fs::write(root.join(path), "current").unwrap();
    let file =
        LibraryFile { path: path.into(), size: 7, on_agent: false, mime: String::new(), kind: Default::default() };
    let meta = LibraryReportRow { project: "demo".into(), name: "thread".into(), ..Default::default() };
    for (path, size, reason) in [
        ("lab/.claude/commands/deploy.md", 7, "보존할 보고 파일 경로가 안전하지 않다"),
        ("capture/.reports/view.json", 7, "보존할 보고 파일 경로가 안전하지 않다"),
        (path, 3, "보고 판 보존 중 파일 크기가 바뀌었다"),
    ] {
        let files = [LibraryFile { path: path.into(), size, ..file.clone() }];
        let error =
            lab.h.snapshot_report_version("demo", "thread", "old", &root, &files, Some(b"body"), &meta).unwrap_err();
        assert_eq!(error.message, reason);
        assert!(lab.h.report_id("demo", "thread").is_none());
    }
    let id = lab.h.snapshot_report_version("demo", "thread", "new", &root, &[file], Some(b"body"), &meta).unwrap();
    assert_eq!(
        std::fs::read(lab.h.project_dir("demo").unwrap().join("library").join(id).join(path)).unwrap(),
        b"current"
    );
}

#[cfg(unix)]
#[test]
fn snapshot_rejects_symlink_components_separately_from_hidden_paths() {
    let lab = Lab::new();
    let root = lab.root.join("files");
    std::fs::create_dir_all(root.join("plain")).unwrap();
    std::fs::write(root.join("plain/test.txt"), b"data").unwrap();
    std::os::unix::fs::symlink(root.join("plain"), root.join("linked")).unwrap();
    let file = LibraryFile {
        path: "linked/test.txt".into(),
        size: 4,
        on_agent: false,
        mime: String::new(),
        kind: Default::default(),
    };
    let meta = LibraryReportRow { project: "demo".into(), name: "thread".into(), ..Default::default() };
    let error =
        lab.h.snapshot_report_version("demo", "thread", "one", &root, &[file], Some(b"body"), &meta).unwrap_err();
    assert!(error.message.contains("symlink"));
    assert!(lab.h.report_id("demo", "thread").is_none());
}

#[test]
fn failed_snapshot_reservation_is_hidden_and_never_reissued() {
    let lab = Lab::new();
    let root = lab.root.join("broken");
    std::fs::create_dir(&root).unwrap();
    let files = vec![LibraryFile {
        path: "missing.svg".into(),
        size: 5,
        on_agent: false,
        mime: String::new(),
        kind: Default::default(),
    }];
    let meta = LibraryReportRow { project: "demo".into(), name: "broken".into(), ..Default::default() };
    assert!(lab.h.snapshot_report_version("demo", "broken", "one", &root, &files, None, &meta).is_err());
    assert!(lab.h.report_id("demo", "broken").is_none());
    assert!(lab.h.db.library_report("demo", "r-0001").unwrap().is_none());
    assert!(lab.h.library_reports(None, false).unwrap().is_empty());
    assert_eq!(lab.publish("fixed", "good", false), "r-0002");
}

#[test]
fn backfill_does_not_adopt_files_owned_by_a_different_state_database() {
    let lab = Lab::new();
    let dir = lab.h.project_dir("demo").unwrap();
    std::fs::create_dir_all(dir.join("library/foreign")).unwrap();
    std::fs::write(dir.join("library/foreign/index.html"), "다른 state의 원문").unwrap();
    std::fs::write(manifest_path(&dir, "foreign"), b"[]").unwrap();
    let before = lab.h.db.project_export("demo").unwrap();
    lab.h.backfill_report_ids().unwrap();
    assert_eq!(lab.h.db.project_export("demo").unwrap(), before);
    assert!(lab.h.report_id("demo", "foreign").is_none());
    assert!(!dir.join("library/r-0001").exists());
}

#[tokio::test]
async fn existing_review_gets_one_question_and_feedback_without_text_is_rejected_without_claiming_it() {
    use sha2::{Digest, Sha256};
    let lab = Lab::new();
    let h = &lab.h;
    let dir = h.project_dir("demo").unwrap();
    let body = "[검수 대기] 시안\n\n## Report\n검토할 결과\n";
    let mut rec = crate::orch::ThreadRec::starting("demo", "시안", "mac-a", "fake", Role::Worker, ThreadKind::Dir, 1);
    rec.id = "t-0001".into();
    rec.status = aaa_proto::ThreadStatus::Open;
    rec.report_hash = Some(hex::encode(Sha256::digest(body)));
    h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    std::fs::write(dir.join("threads/t-0001.md"), body).unwrap();
    let frozen = lab.root.join("frozen-review");
    std::fs::create_dir(&frozen).unwrap();
    h.snapshot_report_version(
        "demo",
        &rec.id,
        rec.report_hash.as_deref().unwrap(),
        &frozen,
        &[],
        Some(body.as_bytes()),
        &LibraryReportRow {
            project: "demo".into(),
            name: rec.id.clone(),
            from_thread: Some(rec.id.clone()),
            ..Default::default()
        },
    )
    .unwrap();
    h.backfill_review_questions().unwrap();
    h.backfill_review_questions().unwrap();
    let q = h.thread_show("demo", &rec.id).unwrap().questions.unwrap();
    assert!(q.review);
    assert_eq!(q.items.len(), 1);
    assert_eq!(q.items[0].id.as_deref(), Some("q-1000"));
    // 새 파일 사본과 rec 갱신 사이에도 지금 답하는 불변 판의 검수 조건을 적용한다.
    std::fs::write(dir.join("threads/t-0001.md"), "[완료] 다음 판을 받는 중").unwrap();
    assert_eq!(
        h.reply_by_id("demo", "q-1000", Some("B"), None, "test").await.unwrap_err().message,
        "고칠 점을 글로 적어 답한다"
    );
    assert!(h.question_draft("demo", &q.items).is_none(), "거절한 선택은 질문을 선점하지 않는다");
    assert!(h.load("demo", &rec.id).unwrap().question_answer.is_none());
}

#[tokio::test]
async fn default_review_uses_referenced_media_from_the_card_version() {
    use sha2::{Digest, Sha256};
    let lab = Lab::new();
    let h = &lab.h;
    let dir = h.project_dir("demo").unwrap();
    let mut rec = crate::orch::ThreadRec::starting("demo", "시안", "mac-a", "fake", Role::Worker, ThreadKind::Dir, 1);
    rec.id = "t-0001".into();
    rec.status = aaa_proto::ThreadStatus::Open;
    let root = dir.join("library").join(&rec.id);
    std::fs::create_dir(&root).unwrap();
    let meta = LibraryReportRow {
        project: "demo".into(),
        name: rec.id.clone(),
        from_thread: Some(rec.id.clone()),
        ..Default::default()
    };
    let file = |path: &str, on_agent| LibraryFile {
        path: path.into(),
        size: 3,
        on_agent,
        mime: String::new(),
        kind: Default::default(),
    };
    std::fs::write(root.join("old.png"), b"old").unwrap();
    let old = h
        .snapshot_report_version(
            "demo",
            &rec.id,
            "old",
            &root,
            &[file("old.png", false)],
            Some("[진행 중] 앞 판".as_bytes()),
            &meta,
        )
        .unwrap();
    let body = "[검수 대기] 시안\n\n`![예시](library/extra.png)`\n\n![앞 판](library/old.png)\n\n\
                ![지도](library/map%20view.png?test=1)\n\n![둘째 그림](library/extra.png)\n\n\
                [영상][clip]\n\n[clip]: ./library/clip.mp4#preview\n";
    let hash = hex::encode(Sha256::digest(body));
    rec.report_hash = Some(hash.clone());
    rec.questions = crate::report_mark::questions(body);
    h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    std::fs::write(dir.join("threads/t-0001.md"), body).unwrap();
    for path in ["aaa-unrelated.png", "map view.png", "extra.png", "clip.mp4"] {
        std::fs::write(root.join(path), b"one").unwrap();
    }
    let files = [
        file("aaa-unrelated.png", false),
        file("old.png", true),
        file("map view.png", false),
        file("extra.png", false),
        file("clip.mp4", false),
    ];
    let first = h.snapshot_report_version("demo", &rec.id, &hash, &root, &files, Some(body.as_bytes()), &meta).unwrap();
    let q = h.thread_show("demo", &rec.id).unwrap().questions.unwrap();
    let media = q.items[0].body.as_deref().unwrap();
    assert!(media.ends_with("![대표 그림](library/map%20view.png)\n\n![대표 영상](library/clip.mp4)"));
    assert!(!media.contains("old.png") && !media.contains("extra.png") && !media.contains("aaa-unrelated.png"));
    assert!(q.files_base.as_deref().unwrap().ends_with(&format!("/{hash}~{first}/")));
    assert!(h.question_file("demo", &rec.id, &format!("{hash}~{old}"), "report.md").is_err());

    // 마지막 회수에서 같은 글의 자료가 바뀌어도 이미 받은 카드 주소는 당시 바이트를 연다.
    std::fs::write(root.join("map view.png"), b"two").unwrap();
    let second =
        h.snapshot_report_version("demo", &rec.id, &hash, &root, &files, Some(body.as_bytes()), &meta).unwrap();
    let read = |version| {
        let path = h.question_file("demo", &rec.id, &format!("{hash}~{version}"), "library/map view.png").unwrap();
        std::fs::read(path).unwrap()
    };
    assert_eq!(read(&first), b"one");
    assert_eq!(read(&second), b"two");
    let now = h.thread_show("demo", &rec.id).unwrap().questions.unwrap();
    assert_eq!(now.items[0].id, q.items[0].id);
    assert!(now.files_base.as_deref().unwrap().ends_with(&format!("/{hash}~{second}/")));
    assert_ne!(q.report_hash, now.report_hash);
    let error =
        h.thread_answer("demo", &rec.id, &q.report_hash, vec![Some(0)], None, Vec::new(), "test").await.unwrap_err();
    assert_eq!(error.message, "질문이 바뀌었다(새 보고가 왔다). 다시 읽고 답한다");
    let id = q.items[0].id.as_deref().unwrap();
    let error = h.reply_by_id_inner("demo", id, Some("A"), None, "test", Some(&q.report_hash)).await.unwrap_err();
    assert_eq!(error.message, "자동 결정 뒤 질문의 보고 판이 바뀌었다");
    assert!(h.question_draft("demo", &q.items).is_none());

    let answer = aaa_proto::QuestionAnswerView {
        delivery: None,
        delivery_reason: None,
        implementation_model: None,
        comments: Vec::new(),
        picks: vec![Some(0)],
        text: None,
        summary: "1A".into(),
        by: "test".into(),
        at_ms: 1,
    };
    h.record_answer_at(&rec, &answer, Some(first.clone()));
    let record = h.db.ask_list("demo").unwrap().remove(0);
    assert_eq!(record.items, q.items);
    assert_eq!(record.report_id.as_deref(), Some(first.as_str()));
    let image = h.ask_file("demo", &record.id, "library/map view.png").unwrap();
    assert_eq!(std::fs::read(image).unwrap(), b"one");
    assert!(h.ask_file("demo", &record.id, "library/extra.png").is_err());

    h.update_rec("demo", &rec.id, |current| {
        current.copy = Some("failed".into());
        current.copy_notes = vec!["보고 판 보존 실패: fixture".into()];
    })
    .unwrap();
    let view = h.thread_show("demo", &rec.id).unwrap();
    assert!(view.report_id.is_none());
    assert!(h.question_file("demo", &rec.id, &format!("{hash}~{second}"), "library/map view.png").is_err());
    let failed = view.questions.unwrap();
    assert!(failed.review);
    assert_eq!(failed.items[0].body, rec.questions[0].body);
    assert_ne!(failed.report_hash, now.report_hash);
}

#[tokio::test]
async fn archived_r_attachment_protects_exact_version_and_latest_but_prunes_unreferenced_history() {
    let lab = Lab::new();
    let first = lab.publish("week", "first", false);
    let unused = lab.publish("week", "unused", false);
    let second = lab.publish("week", "next", false);
    let row:aaa_proto::ArchivedTask=serde_json::from_value(serde_json::json!({
        "task_id":"fixture-task","task":{"id":"fixture-task","list":"Backlog","title":"완료","owner":null,"thread":null,"notes":[],"done":true},
        "body":format!("- [x] 완료\n  [결과](library/{first}/index.html)"),"reason":"완료","report":null,"completed_ms":1,"restored":false,"committed":true,"removed_sha256":"","history":[]
    })).unwrap();
    lab.h.db.archive_save("demo", &row).unwrap();
    let report = lab.h.library_reports(None, false).unwrap().into_iter().find(|r| r.name == "week").unwrap();
    assert!(report.busy, "전체 삭제는 참조한 판까지 지우므로 계속 막는다");
    assert!(lab.h.library_delete(&[LibraryRef { project: "demo".into(), name: first.clone() }], "test").is_err());
    let FrontResponse::LibraryPruned { removed } = lab.h.library_prune_at(Some("demo"), 1, u64::MAX, "test").unwrap()
    else {
        panic!()
    };
    assert_eq!(removed, vec![format!("demo/{unused}")]);
    assert_eq!(lab.file(&first, "index.html").await, b"first");
    assert_eq!(lab.file(&second, "index.html").await, b"next");
    assert!(lab.h.report_library("demo", &unused, None, false).is_err());
    // 최신 manifest가 없어도 참조한 판과 최신 판을 보호한다.
    std::fs::remove_file(manifest_path(&lab.h.project_dir("demo").unwrap(), "week")).unwrap();
    assert!(lab.h.library_prune_preview(None, Some(1), u64::MAX).unwrap().candidates.is_empty());
}

#[tokio::test]
async fn completed_thread_prunes_old_versions_below_capacity_and_preserves_history_refs_after_restart() {
    let lab = Lab::with_limit(1);
    let h = &lab.h;
    let dir = h.project_dir("demo").unwrap();
    let source = dir.join("library/t-0001");
    std::fs::create_dir_all(&source).unwrap();
    let mut rec = crate::orch::ThreadRec::starting("demo", "결과", "mac-a", "fake", Role::Worker, ThreadKind::Dir, 1);
    rec.id = "t-0001".into();
    h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    let files = vec![LibraryFile {
        path: "result.md".into(),
        size: 300_000,
        on_agent: false,
        mime: String::new(),
        kind: Default::default(),
    }];
    let mut ids = Vec::new();
    for (revision, byte) in [("first", b'A'), ("unused", b'B'), ("latest", b'C')] {
        std::fs::write(source.join("result.md"), vec![byte; 300_000]).unwrap();
        ids.push(
            h.snapshot_report_version(
                "demo",
                &rec.id,
                revision,
                &source,
                &files,
                Some(b"done"),
                &LibraryReportRow {
                    project: "demo".into(),
                    name: rec.id.clone(),
                    updated: 1,
                    from_thread: Some(rec.id.clone()),
                    ..Default::default()
                },
            )
            .unwrap(),
        );
    }
    std::fs::write(manifest_path(&dir, &rec.id), serde_json::to_vec(&files).unwrap()).unwrap();
    std::fs::write(dir.join("threads/t-0001.md"), b"done").unwrap();
    rec.report_hash = Some("latest".into());
    h.db.thread_save("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    let active = h.library_prune_preview(None, None, 2).unwrap();
    assert!(active.candidates.is_empty(), "미완료 작업은 과거 판도 보호한다");
    assert_eq!(active.protected_size, active.size);
    rec.status = aaa_proto::ThreadStatus::Resolved;
    rec.resolve_pending = Some(crate::orch::ResolveOpts::default());
    h.db.thread_save("demo", &rec.id, "resolved", &serde_json::to_string(&rec).unwrap()).unwrap();
    let closing = h.library_prune_preview(None, Some(1), u64::MAX).unwrap();
    assert_eq!(closing.protected_size, closing.size, "마지막 정리가 끝날 때까지 이전 판도 보호한다");
    rec.resolve_pending = None;
    h.db.thread_save("demo", &rec.id, "resolved", &serde_json::to_string(&rec).unwrap()).unwrap();
    let unreferenced = h.library_prune_preview(None, Some(1), u64::MAX).unwrap();
    let expected = vec![&ids[0], &ids[1], &rec.id, &ids[2]];
    assert_eq!(unreferenced.candidates.iter().map(|r| &r.name).collect::<Vec<_>>(), expected);
    let mut row: aaa_proto::ArchivedTask = serde_json::from_value(serde_json::json!({
        "task_id":"fixture-task", "task":{"id":"fixture-task","list":"Backlog","title":"완료","notes":[],"done":true,
            "thread":"t-0001"},
        "body":"완료", "reason":"완료", "report":"threads/t-0001.md", "completed_ms":1,
        "restored":true,"committed":true,"removed_sha256":"",
        "history":[{"id":1,"at_ms":1,"actor":"test","by":"시험","action":"completed","list":"Backlog","title":"완료",
            "thread":"t-0001", "before":null, "after":null}]
    }))
    .unwrap();
    h.db.archive_save("demo", &row).unwrap();
    let linked = h.library_prune_preview(None, Some(1), u64::MAX).unwrap();
    assert_eq!(linked.candidates.iter().map(|r| &r.name).collect::<Vec<_>>(), expected);
    let report = h.library_reports(None, false).unwrap().into_iter().find(|r| r.name == rec.id).unwrap();
    assert!(!report.busy, "완료 기록의 thread 연결만으로 사본을 보호하지 않는다");
    assert!(!h.report_view_without_repo("demo", &ids[2], false).unwrap().busy);

    row.history[0].before = Some(format!("[근거](library/{}/result.md)", ids[0]));
    h.db.archive_save("demo", &row).unwrap();
    let preview = h.library_prune_preview(None, None, 2).unwrap();
    assert!(preview.size > preview.max_size);
    assert!(preview.protected_size < preview.max_size, "완료 참조가 과거 판 전체로 전파되지 않는다");
    assert_eq!(preview.candidates.len(), 1);
    assert_eq!(preview.candidates[0].name, ids[1]);
    assert_eq!(preview.candidates[0].reason, "용량");
    let FrontResponse::LibraryUsage { size, protected_size, .. } = h.library_usage().unwrap() else { panic!() };
    assert_eq!((size, protected_size), (preview.size, preview.protected_size), "화면 집계와 정리 판정이 같다");
    let expected = vec![format!("demo/{}", ids[1])];
    let FrontResponse::LibraryPruned { removed } = h.library_prune_apply(None, None, &expected, 2, "test").unwrap()
    else {
        panic!()
    };
    assert_eq!(removed, expected);
    assert!(h.report_library("demo", &ids[1], None, false).is_err());
    assert_eq!(lab.file(&ids[0], "result.md").await, vec![b'A'; 300_000]);
    assert_eq!(lab.file(&ids[2], "result.md").await, vec![b'C'; 300_000]);
    assert_eq!(lab.file(&rec.id, "result.md").await, vec![b'C'; 300_000]);
    let reopened = Host::open(h.cfg.clone(), lab.root.join("state")).unwrap();
    let remaining = reopened.library_prune_preview(None, Some(1), u64::MAX).unwrap();
    assert!(remaining.candidates.is_empty(), "복원된 완료 기록의 첨부와 연결된 최신 결과는 기한 뒤에도 남는다");
    assert!(remaining.size <= remaining.max_size);
    assert_eq!(reopened.report_id("demo", &rec.id).as_deref(), Some(ids[2].as_str()));
}

#[tokio::test]
async fn archive_pins_one_version_outside_capacity_and_survives_prune_restart_and_explicit_delete() {
    let lab = Lab::new();
    let first = lab.publish("week", "first", false);
    lab.h.library_archive(&[LibraryRef { project: "demo".into(), name: "week".into() }], true, "test").unwrap();
    let second = lab.publish("week", "second", false);
    let rows = lab.h.library_reports(None, false).unwrap();
    assert_eq!(rows.iter().filter(|r| r.archived).map(|r| r.name.as_str()).collect::<Vec<_>>(), vec![first.as_str()]);
    let FrontResponse::LibraryUsage { size, archived_size, .. } = lab.h.library_usage().unwrap() else { panic!() };
    assert_eq!((size, archived_size), (24, 10), "선택한 판만 상한 밖이다. 새 판을 자동으로 보관하지 않는다");
    let preview = lab.h.library_prune_preview(None, Some(1), u64::MAX).unwrap();
    assert_eq!(preview.archived_size, 10);
    assert!(preview.candidates.iter().any(|c| c.name == second));
    assert!(!preview.candidates.iter().any(|c| c.name == first));
    lab.h.library_prune_at(None, 1, u64::MAX, "test").unwrap();
    assert_eq!(lab.file(&first, "index.html").await, b"first");
    assert!(lab.h.report_library("demo", &second, None, false).is_err());
    let reopened = Host::open(lab.h.cfg.clone(), lab.root.join("state")).unwrap();
    assert_eq!(reopened.library_reports(None, false).unwrap().iter().filter(|r| r.archived).count(), 1);
    assert!(reopened.library_prune_preview(None, Some(1), u64::MAX).unwrap().candidates.is_empty());
    // 최신 이름이 정리된 뒤에도 보관 판을 사용자가 명시 삭제할 수 있다.
    reopened.library_delete(&[LibraryRef { project: "demo".into(), name: first.clone() }], "test").unwrap();
    assert!(reopened.report_library("demo", &first, None, false).is_err());
    assert!(!reopened.db.library_archived("demo", &first).unwrap());
}

#[tokio::test]
async fn archive_validates_batch_permissions_and_invalidates_prune_preview() {
    let lab = Lab::new();
    let first = lab.publish("week", "first", false);
    let refs = vec![LibraryRef { project: "demo".into(), name: first.clone() }];
    let request = FrontRequest::LibraryArchive { reports: refs.clone(), archived: true, page: None };
    assert_eq!(
        lab.h.call(DeviceRole::Reader, "device:r", request).await.unwrap_err().code,
        aaa_proto::ErrorCode::Forbidden
    );
    let mut invalid = refs.clone();
    invalid.push(LibraryRef { project: "demo".into(), name: "missing".into() });
    assert!(lab.h.library_archive(&invalid, true, "test").is_err());
    assert!(!lab.h.db.library_archived("demo", &first).unwrap());
    let plan = lab.h.library_prune_preview(None, Some(1), u64::MAX).unwrap();
    let expected = plan.candidates.iter().map(|r| format!("{}/{}", r.project, r.name)).collect::<Vec<_>>();
    lab.h
        .call(
            DeviceRole::Controller,
            "device:c",
            FrontRequest::LibraryArchive { reports: refs.clone(), archived: true, page: None },
        )
        .await
        .unwrap();
    assert_eq!(
        lab.h.library_prune_apply(None, Some(1), &expected, u64::MAX, "test").unwrap_err().code,
        aaa_proto::ErrorCode::Conflict
    );
    assert_eq!(lab.file(&first, "index.html").await, b"first");
    lab.h.library_archive(&refs, false, "test").unwrap();
    assert!(lab.h.library_prune_preview(None, Some(1), u64::MAX).unwrap().candidates.iter().any(|c| c.name == first));
}

// 필요: 보고서가 수천이어도 보관 명령의 답이 상한을 넘지 않는다. 답은 바뀐 보고서만 싣고, 값은 목록이 보이는 것과 같다.
#[test]
fn archive_answers_only_the_changed_reports() {
    let lab = Lab::new();
    let first = lab.publish("week", "first", false);
    lab.publish("other", "other", false);
    let named = |name: &str| vec![LibraryRef { project: "demo".into(), name: name.into() }];
    let answer = |refs: &[LibraryRef], archived: bool| {
        let FrontResponse::LibraryReports { reports } = lab.h.library_archive(refs, archived, "test").unwrap() else {
            panic!("보관 답의 종류가 다르다")
        };
        let listed = lab.h.library_reports(None, true).unwrap();
        for row in &reports {
            let same = listed.iter().find(|r| r.name == row.name).unwrap();
            assert_eq!(serde_json::to_value(row).unwrap(), serde_json::to_value(same).unwrap());
        }
        reports.into_iter().map(|r| (r.name, r.archived)).collect::<std::collections::BTreeSet<_>>()
    };
    let (week, version) = (("week".to_string(), false), (first.clone(), true));
    assert_eq!(answer(&named("week"), true), [week.clone(), version.clone()].into());
    assert_eq!(answer(&named(&first), true), [version].into(), "판 번호로 보관하면 그 판만 답한다");
    assert_eq!(answer(&named("week"), false), [week].into(), "풀면 판의 행은 없어진다");
    assert!(answer(&named(&first), false).is_empty());
}

// 필요: 보고서가 늘어도 CLI가 목록을 끝까지 받는다. 받는 동안 새 보고가 올라와도 첫 페이지를 낸 판 그대로 이어진다.
#[tokio::test]
async fn long_library_lists_are_read_in_pages_of_one_version() {
    let lab = Lab::new();
    lab.publish("week", "first", false);
    let row = lab.h.library_reports(None, true).unwrap().remove(0);
    let reports: Vec<_> = (0..4000)
        .map(|n| aaa_proto::LibraryReport {
            name: format!("week-{n}"),
            title: Some("\"긴\" 제목 ".repeat(20)),
            ..row.clone()
        })
        .collect();
    let whole = FrontResponse::LibraryReports { reports };
    assert!(serde_json::to_vec(&whole).unwrap().len() > aaa_proto::MAX_FRAME);
    let page = |cursor: Option<String>, reveal: bool| {
        let answer = whole.clone();
        let first = cursor.is_none();
        lab.h.library_paged(Some(aaa_proto::JsonPageQuery { cursor }), reveal, "보고서 목록", async move {
            assert!(first, "이어지는 페이지는 다시 셈하지 않는다");
            Ok(answer)
        })
    };
    let (mut text, mut cursor, mut pages) = (String::new(), None, 0);
    loop {
        let FrontResponse::JsonPage { json, next } = page(cursor.take(), true).await.unwrap() else { panic!() };
        let frame =
            crate::front::res_frame("1".into(), Ok(FrontResponse::JsonPage { json: json.clone(), next: next.clone() }));
        assert!(String::from_utf8(frame).unwrap().contains("json_page"), "페이지가 상한을 넘었다");
        text.push_str(&json);
        pages += 1;
        let Some(next) = next else { break };
        assert_eq!(
            page(Some(next.clone()), false).await.unwrap_err().code,
            aaa_proto::ErrorCode::Conflict,
            "다른 권한"
        );
        cursor = Some(next);
    }
    assert!(pages > 2);
    assert_eq!(serde_json::from_str::<serde_json::Value>(&text).unwrap(), serde_json::to_value(&whole).unwrap());
    // 같은 판을 여럿이 나란히 읽어도 먼저 끝난 읽기가 남의 판을 지우지 않는다
    let mut readers = Vec::new();
    for _ in 0..9 {
        let FrontResponse::JsonPage { next, .. } = page(None, true).await.unwrap() else { panic!() };
        readers.push(next);
    }
    while readers.iter().any(Option::is_some) {
        for cursor in &mut readers {
            if cursor.is_some() {
                let FrontResponse::JsonPage { next, .. } = page(cursor.take(), true).await.unwrap() else { panic!() };
                *cursor = next;
            }
        }
    }
    // 버려진 읽기는 오래된 것부터 밀려나고, 그 커서는 첫 페이지부터 다시 읽으라고 답한다
    let mut cursors = Vec::new();
    for n in 0..5 {
        let reports = vec![aaa_proto::LibraryReport { title: Some(format!("{n}").repeat(1 << 20)), ..row.clone() }];
        let FrontResponse::JsonPage { next, .. } = lab
            .h
            .library_paged(Some(aaa_proto::JsonPageQuery { cursor: None }), true, "보고서 목록", async {
                Ok(FrontResponse::LibraryReports { reports })
            })
            .await
            .unwrap()
        else {
            panic!()
        };
        cursors.push(next.unwrap());
    }
    assert_eq!(page(Some(cursors[0].clone()), true).await.unwrap_err().code, aaa_proto::ErrorCode::Conflict);
    page(Some(cursors[1].clone()), true).await.unwrap();
}

#[test]
fn actual_inventory_includes_unlisted_and_orphan_bytes_without_following_symlinks() {
    let lab = Lab::new();
    lab.publish("week", "first", false);
    let dir = lab.h.project_dir("demo").unwrap();
    std::fs::write(dir.join("library/week/unlisted.bin"), b"leftover").unwrap();
    std::fs::create_dir(dir.join("library/orphan")).unwrap();
    std::fs::write(dir.join("library/orphan/file.bin"), b"orphan").unwrap();
    std::fs::create_dir(dir.join("library/.collecting")).unwrap();
    std::fs::write(dir.join("library/.collecting/file.bin"), b"active").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&lab.root, dir.join("library/week/outside")).unwrap();
    let FrontResponse::LibraryUsage { size, protected_size, .. } = lab.h.library_usage().unwrap() else { panic!() };
    assert_eq!((size, protected_size), (40, 6));
    let plan = lab.h.library_prune_preview(None, Some(1), u64::MAX).unwrap();
    assert!(plan.candidates.iter().any(|c| c.name == "week" && c.size == 18));
    assert!(plan.candidates.iter().any(|c| c.name == "orphan" && c.size == 6));
    assert!(!plan.candidates.iter().any(|c| c.name == ".collecting"));
    lab.h.library_prune_at(None, 1, u64::MAX, "test").unwrap();
    assert!(!dir.join("library/orphan").exists());
    assert!(dir.join("library/.collecting/file.bin").exists());
    assert!(lab.root.join("source/index.html").exists());
}

#[test]
fn archive_batch_and_completion_ledgers_follow_project_export_and_rename() {
    let lab = Lab::new();
    let first = lab.publish("one", "first", false);
    let second = lab.publish("two", "second", false);
    let refs = [first.clone(), second.clone()].map(|name| LibraryRef { project: "demo".into(), name });
    lab.h.library_archive(&refs, true, "test").unwrap();
    assert_eq!(lab.h.library_reports(None, false).unwrap().iter().filter(|r| r.archived).count(), 2);
    lab.h.db.library_complete("demo", "one", "revision", "제목", 10).unwrap();
    let exported = lab.h.db.project_export("demo").unwrap();
    assert_eq!(exported["library_archives"].as_array().unwrap().len(), 2);
    assert_eq!(exported["library_completion"].as_array().unwrap().len(), 1);
    lab.h.db.project_rename("demo", "renamed", str::to_string).unwrap();
    assert!(lab.h.db.library_archived("renamed", &first).unwrap());
    assert!(!lab.h.db.library_archived("demo", &first).unwrap());
    assert!(!lab.h.db.library_complete("renamed", "one", "revision", "제목", 20).unwrap());
    lab.h.db.library_archive_set(&[("renamed".into(), first), ("renamed".into(), second.clone())], false).unwrap();
    assert!(!lab.h.db.library_archived("renamed", &second).unwrap());
}

#[tokio::test]
async fn report_versions_and_alias_requests_cross_9999_without_reordering_files() {
    let lab = Lab::new();
    let h = &lab.h;
    h.db.report_reserve("demo", "seed", "seed", 9997).unwrap();
    let mut ids = Vec::new();
    for n in [9999, 10000, 10001] {
        let id = lab.publish("week", &format!("판 {n}"), false);
        assert_eq!(id, format!("r-{n}"));
        ids.push(id);
    }
    assert_eq!(h.report_version_names("demo", "week"), ["r-10001", "r-10000", "r-9999"]);
    for id in ["r-10000", "r-010000", "r-0010000"] {
        let r = h
            .call(DeviceRole::Reader, "device:r", FrontRequest::LibraryOpen { project: "demo".into(), name: id.into() })
            .await
            .unwrap();
        assert!(matches!(r, FrontResponse::Library(_)));
    }
    assert_eq!(lab.file("r-10000", "index.html").await, "판 10000".as_bytes());
    assert_eq!(lab.file("r-9999", "index.html").await, "판 9999".as_bytes());
    // 번호 별칭은 기존 권한과 프로젝트 경계를 넘지 않는다.
    assert!(
        h.call(
            DeviceRole::Reader,
            "device:r",
            FrontRequest::LibraryDelete {
                reports: vec![LibraryRef { project: "demo".into(), name: "r-010000".into() }]
            }
        )
        .await
        .is_err()
    );
    assert!(
        h.call(
            DeviceRole::Reader,
            "device:r",
            FrontRequest::LibraryOpen { project: "other".into(), name: "r-010000".into() }
        )
        .await
        .is_err()
    );
    let reopened = Host::open(h.cfg.clone(), lab.root.join("state")).unwrap();
    assert_eq!(reopened.report_version_names("demo", "week"), ["r-10001", "r-10000", "r-9999"]);
    let preview = reopened.library_prune_preview(None, Some(1), u64::MAX).unwrap();
    let versions: Vec<_> =
        preview.candidates.iter().filter(|r| r.name.starts_with("r-")).map(|r| r.name.as_str()).collect();
    assert_eq!(versions, ["r-9999", "r-10000", "r-10001"]);
    // 최신 별칭과 판은 함께 지우고 원장 순번은 재사용하지 않는다.
    let expected: Vec<_> = preview.candidates.iter().map(|r| format!("{}/{}", r.project, r.name)).collect();
    reopened.library_prune_apply(None, Some(1), &expected, u64::MAX, "test").unwrap();
    assert_eq!(lab.publish("next", "다음", false), "r-10002");
}

#[test]
fn report_numeric_aliases_do_not_shadow_existing_legacy_names() {
    let lab = Lab::new();
    for name in ["r-0965", "r-00965"] {
        lab.h
            .db
            .library_report_put(&LibraryReportRow { project: "demo".into(), name: name.into(), ..Default::default() })
            .unwrap();
    }
    let mut request = FrontRequest::LibraryOpen { project: "demo".into(), name: "r-00965".into() };
    assert!(lab.h.normalize_short_ids(&mut request).is_err());
    assert!(
        lab.h.library_publish("demo", "r-1", lab.root.to_str().unwrap(), false, None, None, "test").is_err(),
        "새 보고서가 짧은 번호 별칭을 이름으로 가리지 못한다"
    );
}

#[test]
fn batch_delete_validates_every_family_before_revoking_or_removing_any_copy() {
    let lab = Lab::new();
    let id = lab.publish("week", "keep", false);
    let link = lab.h.library_link("demo", &id, None, "test").unwrap();
    let reports = ["week", "missing"].map(|name| LibraryRef { project: "demo".into(), name: name.into() });
    assert_eq!(lab.h.library_delete(&reports, "test").unwrap_err().code, aaa_proto::ErrorCode::NotFound);
    assert!(lab.h.db.library_report("demo", "week").unwrap().is_some());
    assert!(lab.h.project_dir("demo").unwrap().join("library/week/index.html").is_file());
    assert!(
        lab.h
            .signed_library_at(link.base.trim_start_matches("/v/").trim_end_matches('/'), aaa_common::util::now_ms())
            .is_ok()
    );
}

#[test]
fn batch_delete_deduplicates_aliases_keeps_live_source_and_other_project() {
    let lab = Lab::new();
    let first = lab.publish("week", "first", false);
    let second = lab.publish("week", "second", false);
    lab.publish("live", "live", true);
    // 신규 host는 단일 프로젝트이므로 옛 다중 프로젝트 폴더를 fixture로 직접 준비한다.
    let other = lab.h.projects_root().join("other");
    std::fs::create_dir_all(other.join("threads")).unwrap();
    std::fs::create_dir(other.join("library")).unwrap();
    std::fs::write(other.join("PROJECT.md"), "# other\n").unwrap();
    lab.h
        .library_publish("other", "week", lab.root.join("source").to_str().unwrap(), false, None, None, "test")
        .unwrap();
    let reports = [first.as_str(), "week", second.as_str(), "live"]
        .map(|name| LibraryRef { project: "demo".into(), name: name.into() });
    let FrontResponse::LibraryPruned { removed } = lab.h.library_delete(&reports, "test").unwrap() else { panic!() };
    assert_eq!(removed, ["demo/week", "demo/live"]);
    assert!(lab.h.db.report_target("demo", &first).unwrap().is_none());
    assert!(lab.h.db.report_target("demo", &second).unwrap().is_none());
    assert!(lab.h.db.report_target("other", &first).unwrap().is_some());
    assert!(lab.h.db.library_report("other", "week").unwrap().is_some());
    assert!(lab.root.join("source/index.html").is_file(), "실시간 원본은 남긴다");
    let dir = lab.h.project_dir("demo").unwrap();
    assert_eq!(std::fs::read_dir(dir.join("library")).unwrap().count(), 0);
    assert_eq!(lab.h.db.audit_actions().iter().filter(|(_, action)| action == "library_delete").count(), 2);
}

#[test]
fn batch_file_failure_revokes_all_links_and_finishes_only_completed_copies() {
    let lab = Lab::new();
    let done = lab.publish("done", "done", false);
    let old = lab.publish("broken", "old", false);
    let broken = lab.publish("broken", "broken", false);
    let later = lab.publish("later", "later", false);
    let ids = [&done, &old, &broken, &later];
    let links: Vec<_> = ids.iter().map(|id| lab.h.library_link("demo", id, None, "test").unwrap()).collect();
    let cap = lab.h.report_library("demo", &broken, None, false).unwrap().base;
    let dir = lab.h.project_dir("demo").unwrap();
    // 목록 자리에 폴더를 둬 remove_file이 모든 OS에서 실제 오류를 내게 한다.
    let blocked = manifest_path(&dir, &old);
    std::fs::remove_file(&blocked).unwrap();
    std::fs::create_dir(&blocked).unwrap();
    let reports = ["done", "broken", "later"].map(|name| LibraryRef { project: "demo".into(), name: name.into() });
    let error = lab.h.library_delete(&reports, "test").unwrap_err();
    assert!(error.message.contains("목록 삭제 실패") && error.message.contains("3개 중 1개 완료, 2개 남음"), "{error}");
    for link in links {
        assert!(
            lab.h
                .signed_library_at(
                    link.base.trim_start_matches("/v/").trim_end_matches('/'),
                    aaa_common::util::now_ms()
                )
                .is_err()
        );
    }
    assert!(!lab.h.view_caps.lock().unwrap().contains_key(cap.trim_start_matches("/v/").trim_end_matches('/')));
    assert!(lab.h.db.report_target("demo", &done).unwrap().is_none());
    assert!(lab.h.db.library_report("demo", "done").unwrap().is_none());
    assert!(lab.h.db.report_target("demo", &broken).unwrap().is_none(), "먼저 지운 새 판만 확정한다");
    for id in [&old, &later] {
        assert!(lab.h.db.report_target("demo", id).unwrap().is_some());
    }
    assert!(dir.join("library/later/index.html").is_file(), "뒤의 파일에는 도달하지 않는다");
    std::fs::remove_dir(&blocked).unwrap();
    let FrontResponse::LibraryPruned { removed } = lab.h.library_delete(&reports[1..], "test").unwrap() else {
        panic!()
    };
    assert_eq!(removed, ["demo/broken", "demo/later"]);
    assert!(lab.h.library_reports(None, false).unwrap().is_empty());
    assert_eq!(
        lab.h.db.audit_actions().iter().filter(|(_, action)| action == "library_delete").count(),
        3,
        "성공한 보고의 감사 기록은 중복하지 않는다"
    );
}

#[test]
fn batch_db_failures_keep_revoke_before_files_and_allow_finalization_recovery() {
    let lab = Lab::new();
    let id = lab.publish("week", "body", false);
    let link = lab.h.library_link("demo", &id, None, "test").unwrap();
    let db = rusqlite::Connection::open(lab.root.join("state/host.db")).unwrap();
    db.execute_batch("CREATE TRIGGER fail_delete_revoke BEFORE UPDATE ON library_links BEGIN SELECT RAISE(ABORT,'revoke denied'); END;").unwrap();
    let reports = [LibraryRef { project: "demo".into(), name: "week".into() }];
    assert!(lab.h.library_delete(&reports, "test").unwrap_err().message.contains("revoke denied"));
    let dir = lab.h.project_dir("demo").unwrap();
    assert!(dir.join("library/week/index.html").is_file());
    assert!(
        lab.h
            .signed_library_at(link.base.trim_start_matches("/v/").trim_end_matches('/'), aaa_common::util::now_ms())
            .is_ok()
    );
    db.execute_batch("DROP TRIGGER fail_delete_revoke;
        CREATE TRIGGER fail_delete_finish BEFORE INSERT ON audit WHEN NEW.action='library_delete' BEGIN SELECT RAISE(ABORT,'finish denied'); END;").unwrap();
    assert!(lab.h.library_delete(&reports, "test").unwrap_err().message.contains("finish denied"));
    assert!(!dir.join("library/week").exists(), "링크 폐기가 확정된 다음에만 파일을 지운다");
    assert!(
        lab.h
            .signed_library_at(link.base.trim_start_matches("/v/").trim_end_matches('/'), aaa_common::util::now_ms())
            .is_err()
    );
    assert!(lab.h.db.library_report("demo", "week").unwrap().is_some());
    assert!(lab.h.db.report_target("demo", &id).unwrap().is_some());
    db.execute_batch("DROP TRIGGER fail_delete_finish").unwrap();
    lab.h.library_delete(&reports, "test").unwrap();
    assert!(lab.h.db.report_target("demo", &id).unwrap().is_none());
    assert_eq!(lab.h.db.audit_actions().iter().filter(|(_, action)| action == "library_delete").count(), 1);
}

#[test]
fn batch_delete_returns_while_cleanup_is_blocked_and_republish_is_independent() {
    use std::sync::mpsc;
    struct Release(Option<mpsc::Sender<()>>);
    impl Drop for Release {
        fn drop(&mut self) {
            if let Some(tx) = self.0.take() {
                let _ = tx.send(());
            }
        }
    }
    let lab = Lab::new();
    let old = lab.publish("week", "old", false);
    let link = lab.h.library_link("demo", &old, None, "test").unwrap();
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let mut release = Release(Some(release_tx));
    let worker = crate::library_delete::Reaper::with_remove(move |path| {
        started_tx.send(path.to_path_buf()).unwrap();
        release_rx.recv().unwrap();
        std::fs::remove_dir_all(path)
    })
    .unwrap();
    assert!(lab.h.library_reaper.set(worker).is_ok());
    // 삭제 작업자를 막은 상태에서 요청의 완료 사건을 별도로 확인한다.
    let reports = [LibraryRef { project: "demo".into(), name: "week".into() }];
    let h = lab.h.clone();
    let (done_tx, done_rx) = mpsc::channel();
    let request = std::thread::spawn(move || {
        done_tx.send(h.library_delete(&reports, "test")).unwrap();
    });
    let result = done_rx.recv_timeout(std::time::Duration::from_secs(10));
    if result.is_err() {
        release.0.take().unwrap().send(()).unwrap();
    }
    request.join().unwrap();
    result.expect("파일 제거를 기다리지 않고 요청을 완료한다").unwrap();
    let pending = started_rx.recv_timeout(std::time::Duration::from_secs(10)).expect("삭제 작업자가 대기를 받는다");
    assert!(pending.is_dir());
    assert!(!lab.h.project_dir("demo").unwrap().join("library/week").exists());
    assert!(lab.h.db.report_target("demo", &old).unwrap().is_none());
    assert!(
        lab.h
            .signed_library_at(link.base.trim_start_matches("/v/").trim_end_matches('/'), aaa_common::util::now_ms())
            .is_err()
    );
    let new = lab.publish("week", "new", false);
    release.0.take().unwrap().send(()).unwrap();
    lab.h.library_reaper.get().unwrap().flush();
    assert!(!pending.exists());
    let dir = lab.h.project_dir("demo").unwrap();
    assert_eq!(std::fs::read(dir.join("library/week/index.html")).unwrap(), b"new");
    assert!(lab.h.db.report_target("demo", &new).unwrap().is_some());
}

#[test]
fn batch_cleanup_failure_is_retained_for_startup_without_touching_new_files() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let lab = Lab::new();
    lab.publish("week", "old", false);
    let calls = Arc::new(AtomicUsize::new(0));
    let worker_calls = calls.clone();
    let worker = crate::library_delete::Reaper::with_remove(move |_| {
        worker_calls.fetch_add(1, Ordering::SeqCst);
        Err(std::io::Error::other("실험실 배경 제거 거부"))
    })
    .unwrap();
    assert!(lab.h.library_reaper.set(worker).is_ok());
    lab.h.library_delete(&[LibraryRef { project: "demo".into(), name: "week".into() }], "test").unwrap();
    lab.h.library_reaper.get().unwrap().flush();
    assert_eq!(calls.load(Ordering::SeqCst), 1, "실패한 배경 작업을 즉시 반복하지 않는다");
    let dir = lab.h.project_dir("demo").unwrap();
    let root = lab.h.report_delete_root(&dir);
    let pending = std::fs::read_dir(&root).unwrap().next().unwrap().unwrap().path();
    assert!(pending.join("0/0-files/index.html").is_file());
    let new = lab.publish("week", "new", false);
    let unknown = root.join("unowned");
    std::fs::create_dir(&unknown).unwrap();
    std::fs::write(unknown.join("keep"), b"keep").unwrap();
    let foreign = Host::open(lab.h.cfg.clone(), lab.root.join("foreign-state")).unwrap();
    assert!(foreign.library_reaper.get().is_none(), "다른 host DB의 삭제 대기는 건드리지 않는다");
    assert!(pending.exists());
    let reopened = Host::open(lab.h.cfg.clone(), lab.root.join("state")).unwrap();
    reopened.library_reaper.get().unwrap().flush();
    assert!(!pending.exists(), "기동 시 남은 삭제 대기를 회수한다");
    assert_eq!(std::fs::read(unknown.join("keep")).unwrap(), b"keep");
    assert_eq!(std::fs::read(dir.join("library/week/index.html")).unwrap(), b"new");
    assert!(reopened.db.report_target("demo", &new).unwrap().is_some());
}

#[cfg(unix)]
#[test]
fn batch_pending_symlink_cannot_move_or_remove_external_files() {
    let lab = Lab::new();
    let id = lab.publish("week", "keep", false);
    let dir = lab.h.project_dir("demo").unwrap();
    let outside = lab.root.join("outside");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("keep"), b"keep").unwrap();
    std::os::unix::fs::symlink(&outside, lab.h.report_delete_root(&dir)).unwrap();
    let error =
        lab.h.library_delete(&[LibraryRef { project: "demo".into(), name: "week".into() }], "test").unwrap_err();
    assert!(error.message.contains("일반 디렉터리가 아니다") && error.message.contains("1개 중 0개 완료"), "{error}");
    assert!(dir.join("library/week/index.html").is_file());
    assert!(lab.h.db.report_target("demo", &id).unwrap().is_some());
    let reopened = Host::open(lab.h.cfg.clone(), lab.root.join("state")).unwrap();
    assert!(reopened.library_reaper.get().is_none());
    assert_eq!(std::fs::read(outside.join("keep")).unwrap(), b"keep");
}
