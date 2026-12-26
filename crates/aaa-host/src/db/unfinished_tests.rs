use super::*;
use crate::orch::ThreadRec;
use aaa_proto::{Role, ThreadKind, ThreadStage, ThreadStatus};

/// 색인 없이 모든 기록을 읽어 거른 옛 방식
fn by_full_scan(db: &Db, project: Option<&str>) -> Vec<String> {
    db.threads(project)
        .unwrap()
        .into_iter()
        .filter(|text| {
            serde_json::from_str::<ThreadRec>(text)
                .map_or(true, |r| r.status != ThreadStatus::Resolved || r.resolve_pending.is_some())
        })
        .collect()
}

fn assert_same(db: &Db, after: &str) {
    for project in [None, Some("a"), Some("b"), Some("c"), Some("none")] {
        assert_eq!(db.threads_unfinished(project).unwrap(), by_full_scan(db, project), "{after}: {project:?}");
    }
    let recs: Vec<ThreadRec> =
        db.threads(None).unwrap().iter().filter_map(|text| serde_json::from_str(text).ok()).collect();
    let mut slots: std::collections::HashMap<String, u32> = Default::default();
    for machine in ["m1", "m2"] {
        let held: Vec<_> = recs.iter().filter(|r| r.machine_id == machine && r.holds_worker_slot()).collect();
        let landing = held.iter().any(|r| r.execution_stage() == Some(ThreadStage::Landing));
        if !held.is_empty() {
            slots.insert(machine.into(), held.len() as u32 - u32::from(landing));
        }
    }
    match db.all_machine_worker_slots() {
        Ok(counted) => assert_eq!(counted, slots, "{after}: 머신 자리"),
        // 읽을 수 없는 기록이 하나라도 있으면 전처럼 세지 않는다
        Err(_) => assert_ne!(recs.len(), db.threads(None).unwrap().len(), "{after}: 깨진 기록 없이 실패했다"),
    }
}

fn rec(project: &str, n: usize, status: ThreadStatus, pending: bool) -> (String, String) {
    let machine = if n % 2 == 0 { "m1" } else { "m2" };
    let role = if n % 5 == 4 { Role::Evaluator } else { Role::Worker };
    let mut r = ThreadRec::starting(project, "일", machine, "fake", role, ThreadKind::Dir, 1);
    r.id = format!("t-{n:04}");
    r.status = status;
    r.automation = (n % 7 == 3).then(|| "daily".into());
    r.report_hash = Some("hash".into());
    r.report_stage = [None, Some(ThreadStage::Landing), Some(ThreadStage::MergeReady)][n % 3];
    r.resolve_pending = pending.then(Default::default);
    let text = serde_json::to_string(&r).unwrap();
    (r.id, text)
}

fn plan(db: &Db, project: Option<&str>) -> String {
    let c = db.conn.lock().unwrap();
    let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {}", threads::unfinished_sql())).unwrap();
    let steps: Vec<String> = st.query_map([project], |r| r.get(3)).unwrap().map(Result::unwrap).collect();
    steps.join("\n")
}

// 필요: 끝나지 않은 thread만 읽는 목록이 어떤 쓰기 뒤에도 전체를 읽어 거른 것과 같다. 하나라도 빠지면 화면이 낡거나 실행 한도가 풀린다.
#[test]
fn unfinished_threads_match_a_full_scan_after_every_kind_of_write() {
    use ThreadStatus::*;
    let root = std::env::temp_dir().join(format!("aaa-unfinished-{}", aaa_common::util::new_id()));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("host.db");
    let db = Db::open(&path).unwrap();
    assert_same(&db, "빈 원장");
    let states = [Starting, Open, Parked, Failed, Resolved];
    for project in ["a", "b"] {
        for n in 1..=40 {
            let status = states[n % states.len()];
            let (id, text) = rec(project, n, status, n % 4 == 0);
            assert!(db.thread_import(project, &id, status.as_str(), &text).unwrap());
        }
    }
    assert_same(&db, "가져오기");
    let (id, _) = db
        .try_thread_insert_admitted("a", None, None, None, None, |id| {
            let mut r = ThreadRec::starting("a", "새 일", "m1", "fake", Role::Worker, ThreadKind::Dir, 1);
            r.id = id.into();
            Ok(serde_json::to_string(&r)?)
        })
        .unwrap();
    assert_same(&db, "새 thread");
    let n: usize = id[2..].parse().unwrap();
    // 한 thread가 거치는 모든 상태: 끝내는 중 → 끝남 → 다시 열기도 바로 보인다
    for (status, pending) in [
        (Open, false),
        (Parked, false),
        (Open, false),
        (Resolved, true),
        (Resolved, false),
        (Open, false),
        (Failed, false),
    ] {
        let (id, text) = rec("a", n, status, pending);
        db.thread_save("a", &id, status.as_str(), &text).unwrap();
        assert_same(&db, &format!("저장 {status:?} 정리 남음 {pending}"));
    }
    // 자동화 thread는 머신 실행 한도에 들지 않아 자리가 찬 여기서도 다시 시작한다
    let (_, text) = rec("a", n, Failed, false);
    let mut r: ThreadRec = serde_json::from_str(&text).unwrap();
    r.automation = Some("daily".into());
    db.thread_save("a", &id, "failed", &serde_json::to_string(&r).unwrap()).unwrap();
    db.thread_restart_claim("a", &id, "m1", None).unwrap();
    assert_same(&db, "다시 시작");
    {
        // 표식 없이 원장을 바로 고치는 다른 연결(옛 aaa, 이관 도구)도 색인을 함께 고친다
        let other = Connection::open(&path).unwrap();
        other
            .execute_batch(
                "UPDATE threads SET status='resolved', data=json_set(data,'$.status','resolved') WHERE project='b' AND id='t-0001';
                 UPDATE threads SET project='c', data=json_set(data,'$.project','c') WHERE project='b';
                 DELETE FROM threads WHERE project='a' AND id='t-0011';
                 BEGIN; UPDATE threads SET data=json_set(data,'$.status','resolved'); ROLLBACK;",
            )
            .unwrap();
    }
    assert_same(&db, "다른 연결의 쓰기");
    assert!(db.threads_unfinished(Some("b")).unwrap().is_empty());
    assert!(!db.threads_unfinished(Some("c")).unwrap().is_empty());
    // 끝난 줄이 깨져도 목록에 남아, 기록 하나라도 깨지면 멈추는 판정이 전처럼 멈춘다
    db.conn_for_test().execute("UPDATE threads SET data='{' WHERE project='c' AND id='t-0005'", []).unwrap();
    assert_same(&db, "깨진 기록");
    assert!(db.all_machine_worker_slots().is_err());
    drop(db);
    std::fs::remove_dir_all(root).unwrap();
}

// 필요: 끝난 thread가 수천이어도 되풀이해 묻는 목록은 색인만 읽는다. 옛 aaa가 쓰던 원장도 열 때 색인을 얻고, 옛 aaa가 쓴 줄을 놓치지 않는다.
#[test]
fn unfinished_threads_use_the_partial_index_also_after_an_older_aaa_wrote() {
    let root = std::env::temp_dir().join(format!("aaa-unfinished-index-{}", aaa_common::util::new_id()));
    std::fs::create_dir(&root).unwrap();
    let path = root.join("host.db");
    let db = Db::open(&path).unwrap();
    for project in [None, Some("a")] {
        assert!(plan(&db, project).contains("threads_unfinished"), "{}", plan(&db, project));
    }
    db.conn_for_test().execute_batch("DROP INDEX threads_unfinished").unwrap();
    for (n, status) in [(1, ThreadStatus::Open), (2, ThreadStatus::Resolved), (3, ThreadStatus::Parked)] {
        let (id, text) = rec("a", n, status, false);
        db.thread_import("a", &id, status.as_str(), &text).unwrap();
    }
    drop(db);
    let db = Db::open(&path).unwrap();
    assert!(plan(&db, None).contains("threads_unfinished"));
    assert_same(&db, "색인이 없던 원장");
    assert_eq!(db.threads_unfinished(None).unwrap().len(), 2);
    drop(db);
    std::fs::remove_dir_all(root).unwrap();
}

// 필요: 끝나지 않은 알림만 읽는 목록이 새 알림·끝냄·다시 열림 뒤에도 전체에서 거른 것과 같고, 끝난 알림 수만 건을 훑지 않는다.
#[test]
fn open_inbox_matches_a_full_scan_and_uses_the_partial_index() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let same = |after: &str| {
        let ids = |v: Vec<aaa_proto::InboxItem>| v.into_iter().map(|i| (i.project, i.id)).collect::<Vec<_>>();
        for project in [None, Some("a"), Some("b"), Some("none")] {
            let all = db.inbox_list(project, true).unwrap().into_iter().filter(|i| !i.done).collect();
            assert_eq!(ids(db.inbox_list(project, false).unwrap()), ids(all), "{after}: {project:?}");
        }
    };
    same("빈 원장");
    let item = |n: u64, done: bool| aaa_proto::InboxItem {
        short_id: None,
        id: format!("i-{n:02}"),
        project: if n % 3 == 0 { "b" } else { "a" }.into(),
        item_kind: "thread-state".into(),
        subject: format!("t-{:04}", n % 4),
        event: "new report".into(),
        summary: "새 보고".into(),
        body: String::new(),
        done,
        seen: false,
        created_at_ms: 100 - n,
        done_at_ms: done.then_some(200),
    };
    for n in 0..20 {
        assert!(db.inbox_insert(&item(n, false)).unwrap());
    }
    same("새 알림");
    for n in [1, 3, 7] {
        db.inbox_put(&item(n, true)).unwrap();
        same("끝냄");
    }
    assert_eq!(db.inbox_list(None, false).unwrap().len(), 17);
    db.inbox_put(&item(3, false)).unwrap();
    same("다시 열림");
    assert_eq!(db.inbox_list(None, false).unwrap().len(), 18);
    let c = db.conn_for_test();
    for sql in [
        inbox::OPEN_ITEMS,
        "SELECT 1 FROM inbox WHERE project=?1 AND kind='k' AND subject='s' AND event='e' AND done=0 LIMIT 1",
    ] {
        let steps: Vec<String> = c
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map([Some("a")], |r| r.get(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(steps.iter().any(|s| s.contains("inbox_open")), "{steps:?}");
    }
}

fn steps(db: &Db, sql: &str, args: &[&dyn rusqlite::ToSql]) -> String {
    let c = db.conn_for_test();
    let mut st = c.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
    let steps: Vec<String> = st.query_map(args, |r| r.get(3)).unwrap().map(Result::unwrap).collect();
    steps.join("\n")
}

// 필요: ticker가 좁혀 읽는 정리 대상이 전체에서 거른 것과 같다. 빠지면 할 일 정리나 자동화 후속 인계가 영영 오지 않는다.
#[test]
fn threads_to_clean_hold_every_due_thread_after_each_write() {
    let db = Db::open(Path::new(":memory:")).unwrap();
    let due = |texts: Vec<String>| -> Vec<String> {
        texts
            .iter()
            .filter_map(|t| serde_json::from_str::<ThreadRec>(t).ok())
            .filter(crate::task_clean::clean_due)
            .map(|r| r.id)
            .collect()
    };
    let same = |after: &str| {
        for project in ["a", "b", "none"] {
            let all = due(db.threads(Some(project)).unwrap());
            assert_eq!(due(db.threads_to_clean(project).unwrap()), all, "{after}: {project}");
        }
        due(db.threads_to_clean("a").unwrap()).len()
    };
    let follow =
        |handled: Option<u64>| serde_json::json!({"id": "f-1", "revision": "r", "line": "후속", "handled_ms": handled});
    let mut n = 0;
    for status in [ThreadStatus::Open, ThreadStatus::Resolved, ThreadStatus::Parked] {
        for bits in 0..64_u32 {
            for followups in [vec![], vec![follow(Some(1))], vec![follow(Some(1)), follow(None)]] {
                n += 1;
                let on = |b: u32| bits & (1 << b) != 0;
                let role = if on(0) { Role::Evaluator } else { Role::Worker };
                let mut r = ThreadRec::starting("a", "일", "m1", "fake", role, ThreadKind::Dir, 1);
                r.id = format!("t-{n:04}");
                r.status = status;
                r.resolve_pending = on(1).then(Default::default);
                r.automation = on(2).then(|| "daily".into());
                r.task_clean.why = on(3).then(|| "manual".into());
                r.task_clean.judged_ms = on(4).then_some(1);
                let mut value = serde_json::to_value(&r).unwrap();
                value["task_clean"]["followups"] = followups.into();
                // 옛 판이 비운 칸을 null로 썼거나 아예 쓰지 않은 기록
                if on(5) && r.task_clean.judged_ms.is_none() {
                    value["task_clean"]["judged_ms"] = serde_json::Value::Null;
                } else if r.task_clean.judged_ms.is_none() {
                    value["task_clean"].as_object_mut().unwrap().remove("judged_ms");
                }
                serde_json::from_value::<ThreadRec>(value.clone()).expect("제품이 읽는 기록이어야 조건을 견준다");
                assert!(db.thread_import("a", &r.id, status.as_str(), &value.to_string()).unwrap());
            }
        }
    }
    let before = same("가져오기");
    assert!(before > 0 && before < n, "정리할 것과 아닌 것이 섞여 있다");
    let id = due(db.threads_to_clean("a").unwrap()).remove(0);
    let change = |sql: &str| db.conn_for_test().execute(sql, params![id]).unwrap();
    change("UPDATE threads SET data=json_set(data,'$.task_clean.judged_ms',5,'$.automation',NULL) WHERE id=?1");
    assert_eq!(same("판정 저장"), before - 1);
    change(
        "UPDATE threads SET data=json_set(data,'$.task_clean.judged_ms',NULL,'$.task_clean.why','manual') WHERE id=?1",
    );
    assert_eq!(same("다시 판정하게 함"), before);
    change("UPDATE threads SET project='b', data=json_set(data,'$.project','b') WHERE id=?1");
    assert_eq!(same("프로젝트 이동"), before - 1);
    change("UPDATE threads SET data='{' WHERE id=?1");
    same("깨진 기록");
    let plan = steps(&db, &threads::to_clean_sql(), &[&"a"]);
    assert!(plan.contains("threads_to_clean"), "{plan}");
}

// 필요: 예약 판정이 끝난 예약 이력을 풀지 않고도 살아 있는 예약을 같은 차례로 빠짐없이 본다. 확정하지 않은 완료 보관도 놓치지 않는다.
#[test]
fn live_reservations_and_uncommitted_archives_match_a_full_scan() {
    use aaa_proto::QueueState::*;
    let db = Db::open(Path::new(":memory:")).unwrap();
    let task = crate::tasks::parse("## Backlog\n- [ ] 일 (claude)\n").remove(0);
    let row = |n: u64, state: aaa_proto::QueueState| -> aaa_proto::TaskReservation {
        serde_json::from_value(serde_json::json!({
            "task_id": format!("T{n:02}"), "task": task, "approved_block": "b", "actor": "device:user", "profile": "claude",
            "model": "m", "effort": "e", "selection": {"profile": "claude", "actor": "device:user", "at_ms": 1}, "profile_revision": "r", "state": state, "reason": "자리 대기", "position": 100 - n, "created_ms": n, "updated_ms": n,
        }))
        .unwrap()
    };
    let same = |after: &str| {
        let live = |rows: Vec<aaa_proto::TaskReservation>| -> Vec<_> {
            rows.into_iter().filter(|r| !matches!(r.state, Finished | Cancelled)).collect()
        };
        assert_eq!(db.queue_live("a").unwrap(), live(db.queue_list("a").unwrap()), "{after}");
        assert!(db.queue_live("none").unwrap().is_empty());
        db.queue_live("a").unwrap().len()
    };
    let states = [Queued, Check, Starting, Running, Finished, Cancelled];
    db.queue_change("a", "host", |rows| {
        rows.extend((0..30).map(|n| row(n, states[n as usize % 6])));
        Ok(())
    })
    .unwrap();
    assert_eq!(same("넣기"), 20);
    for state in states {
        db.queue_change("a", "host", |rows| {
            rows.iter_mut().find(|r| r.task_id == "T04").unwrap().state = state;
            Ok(())
        })
        .unwrap();
        same(&format!("{state:?}"));
    }
    db.conn_for_test().execute("UPDATE task_queue SET data='{' WHERE task_id='T05'", []).unwrap();
    assert!(db.queue_list("a").is_err() && db.queue_live("a").is_err(), "끝난 예약이 깨져도 전처럼 멈춘다");

    let archive = |n: u64, committed: bool| aaa_proto::ArchivedTask {
        task_id: format!("T{n:02}"),
        task: task.clone(),
        body: String::new(),
        reason: "끝냄".into(),
        report: None,
        completed_ms: n,
        restored: false,
        committed,
        removed_sha256: format!("rev-{n}"),
        history: vec![],
        started_ms: None,
    };
    let left = |after: &str| {
        let any = db.archive_list("a").unwrap().iter().any(|r| !r.committed);
        assert_eq!(db.archive_uncommitted("a").unwrap(), any, "{after}");
        any
    };
    assert!(!left("빈 보관"));
    for n in 0..4 {
        db.archive_save("a", &archive(n, n % 2 == 0)).unwrap();
    }
    assert!(left("확정 전"));
    db.archive_commit_revision("a", "rev-1").unwrap();
    assert!(left("하나만 확정"));
    db.archive_commit_revision("b", "rev-3").unwrap();
    assert!(left("다른 프로젝트의 확정"));
    db.archive_commit_revision("a", "rev-3").unwrap();
    assert!(!left("모두 확정"));
    db.archive_save("a", &archive(1, false)).unwrap();
    assert!(left("다시 보관"));
    assert_eq!(db.archive_get("a", "T01").unwrap(), Some(archive(1, false)));
    assert_eq!((db.archive_get("b", "T01").unwrap(), db.archive_get("a", "T09").unwrap()), (None, None));
    for (sql, args, index) in [
        (task_queue::live_sql(), &[&"a" as &dyn rusqlite::ToSql][..], "task_queue_live"),
        (task_queue::uncommitted_sql(), &[&"a"], "task_archive_uncommitted"),
        (task_queue::commit_sql(), &[&"a", &"rev"], "task_archive_uncommitted"),
        (inbox::PRUNABLE.to_string(), &[&5], "inbox_done"),
        (task_queue::library_refs_sql(), &[&"a"], "task_archive_library"),
        (task_queue::archived_repo_sql(), &[&"a"], "COVERING INDEX task_archive_repo"),
    ] {
        let plan = steps(&db, &sql, args);
        assert!(plan.contains(index), "{index}: {plan}");
    }
}

// 필요: 보고서 목록이 첨부가 있는 완료 보관만 읽어도 보호할 이름과 저장소가 전체에서 찾은 것과 같다. 이름이 빠지면 완료 기록이 가리키는 보고서를 지울 수 있다.
#[test]
fn archived_library_names_and_repos_match_a_full_scan() {
    use crate::library_catalog::referenced_names;
    let db = Db::open(Path::new(":memory:")).unwrap();
    let same = |after: &str| {
        let all = db.archive_list("a").unwrap();
        let names = referenced_names(&all);
        assert_eq!(referenced_names(&db.archive_with_library("a").unwrap()), names, "{after}");
        let repos: Vec<_> = all.iter().filter_map(|r| r.task.thread.clone().zip(r.task.repo.clone())).collect();
        assert_eq!(db.archive_repos("a").unwrap(), repos, "{after}");
        (names.len(), repos.len())
    };
    let save = |id: &str, line: &str, body: &str, history: Option<(&str, bool)>| {
        let log = history.map(|(text, before)| {
            serde_json::from_value(serde_json::json!({
                "id": 1, "at_ms": 1, "actor": "host", "by": "host", "action": "update", "list": "Backlog", "from_list": null,
                "title": "일", "before": before.then_some(text), "after": (!before).then_some(text), "thread": null, "restored_by": null,
            }))
            .unwrap()
        });
        let row = aaa_proto::ArchivedTask {
            task_id: id.into(),
            task: crate::tasks::parse(&format!("## Backlog\n- [ ] {line}\n")).remove(0),
            body: body.into(),
            reason: "끝냄".into(),
            report: None,
            completed_ms: 1,
            restored: false,
            committed: true,
            removed_sha256: String::new(),
            history: log.into_iter().collect(),
            started_ms: None,
        };
        db.archive_save("a", &row).unwrap();
    };
    save("T1", "일 (claude) [engine] · t-0001", "[계획](library/first/plan.md)", None);
    save("T2", "일 (claude) [작업 폴더] · t-0001", "첨부 없음\n\"따옴표\"", None);
    save("T3", "일 · t-0003", "", Some(("[앞](library/second/a.md)", true)));
    save("T4", "일 (claude) [engine]", "\u{1b}[31m색", Some(("줄\n\t[뒤](library/third/b.md)", false)));
    assert_eq!(same("보관"), (3, 2));
    // 다른 도구가 괄호를 `\u`로 적어도 같은 글이다
    let c = "UPDATE task_archive SET data=replace(data,'](library/first','\\u005d(library/fourth') WHERE task_id='T1'";
    assert_eq!(db.conn_for_test().execute(c, []).unwrap(), 1);
    assert_eq!(same("바꿔 적은 글"), (3, 2));
    save("T2", "일 (claude) [engine] · t-0002", "[새 첨부](library/fifth/c.md)", None);
    assert_eq!(same("다시 보관"), (4, 2));
    db.conn_for_test().execute("UPDATE task_archive SET data='{' WHERE task_id='T3'", []).unwrap();
    assert!(db.archive_with_library("a").is_err(), "읽을 수 없으면 모두 보호하게 실패로 알린다");
}
