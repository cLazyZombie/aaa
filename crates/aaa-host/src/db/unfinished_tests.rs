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
    let mut st = c
        .prepare(&format!(
            "EXPLAIN QUERY PLAN SELECT data FROM threads WHERE (?1 IS NULL OR project=?1) AND {}",
            threads::UNFINISHED
        ))
        .unwrap();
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
        "SELECT data FROM inbox WHERE (?1 IS NULL OR project=?1) AND done=0 ORDER BY created_at, id",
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
