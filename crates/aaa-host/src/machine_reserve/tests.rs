use super::*;
use aaa_proto::{DeviceRole, FrontRequest, PostResult, PostType, Role, ThreadKind};
use std::{path::PathBuf, sync::Arc};

struct Lab {
    root: PathBuf,
    h: Arc<Host>,
}
impl Lab {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("aaa-reserve-{}", aaa_common::util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = root.join("projects").display().to_string();
        cfg.notify.web_push = false;
        let h = Host::open(cfg, root.join("host")).unwrap();
        h.project_create("demo", Default::default(), "local:cli").unwrap();
        for (id, name) in [("m-a", "mac-a"), ("m-b", "mac-b")] {
            h.db.upsert_machine(id, name, None, id == "m-a").unwrap();
        }
        drop(h);
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = root.join("projects").display().to_string();
        cfg.notify.web_push = false;
        let h = Host::open(cfg, root.join("host")).unwrap();
        for m in h.inner.lock().unwrap().machines.values_mut() {
            m.conn = Some(crate::AgentConn::new(aaa_common::conn::frame_channel().0, 1));
        }
        Self { root, h }
    }
    fn tasks(&self) -> Vec<aaa_proto::TaskView> {
        self.h.task_board("demo").unwrap().tasks
    }
    fn thread(&self, machine: &str) -> ThreadRec {
        let id = self
            .h
            .db
            .thread_insert_next("demo", |id| {
                let mut r = ThreadRec::starting("demo", "측정", machine, "claude", Role::Worker, ThreadKind::Dir, 1);
                r.id = id.into();
                r.pane = Some(format!("pane-{id}"));
                r.status = ThreadStatus::Open;
                serde_json::to_string(&r).unwrap()
            })
            .unwrap();
        self.h.load("demo", &id).unwrap()
    }
}
impl Drop for Lab {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn args(machine: &str, task: Option<aaa_proto::TaskView>) -> crate::orch::StartArgs {
    crate::orch::StartArgs {
        automatic_workspace: None,
        start_task: task,
        pool: None,
        over_limit: None,
        reservation: None,
        machine_override: None,
        account: None,
        holds: vec![],
        project: "demo".into(),
        title: "작업".into(),
        machine: Some(machine.into()),
        profile: "claude".into(),
        kind: ThreadKind::Dir,
        repo: None,
        base: None,
        task: "작업".into(),
        role: Role::Worker,
        attachments: vec![],
        design: None,
    }
}

/// 예약 계약(2A): 주인 할 일이 아닌 시작은 자동 배정에서 빠지고 지정 시작은 기다리며, 주인 할 일이 끝나면 저절로 풀린다
#[test]
fn reservation_keeps_others_out_until_the_holder_task_leaves() {
    let lab = Lab::new();
    let file = lab.h.project_dir("demo").unwrap().join("TASKS.md");
    std::fs::write(&file, "## Backlog\n- [ ] 빌드 측정\n- [ ] 다른 일\n").unwrap();
    let tasks = lab.tasks();
    let (measure, other) = (tasks[0].clone(), tasks[1].clone());
    lab.h.machine_reserve("mac-a", "demo", "d-0001", Some("빌드 측정".into()), None, None, "local:cli").unwrap();
    let view = lab.h.machine_views().into_iter().find(|m| m.name == "mac-a").unwrap();
    assert_eq!(view.reservation.as_ref().map(|r| (r.holder.as_str(), r.by.as_str())), Some(("d-0001", "사용자")));

    let (order, blocked) = lab.h.auto_machine_order("demo", other.id.as_deref());
    assert_eq!(order, ["mac-b"]);
    assert!(blocked[0].contains("mac-a 독점 예약(d-0001 · 빌드 측정)"), "{blocked:?}");
    let (order, _) = lab.h.auto_machine_order("demo", measure.id.as_deref());
    assert!(order.contains(&"mac-a".to_string()), "주인 할 일은 그 머신에 들어간다");

    let mut fixed = args("mac-a", Some(other.clone()));
    let e = lab.h.check_machine_reservation(&fixed, "m-a").unwrap_err();
    assert!(e.message.starts_with("start_wait: mac-a 독점 예약"), "{}", e.message);
    fixed.machine_override = Some("사용자".into());
    lab.h.check_machine_reservation(&fixed, "m-a").unwrap();
    lab.h.check_machine_reservation(&args("mac-a", Some(measure)), "m-a").unwrap();
    assert_eq!(
        lab.h.machine_reserve("mac-a", "demo", "d-0002", None, None, None, "local:cli").unwrap_err().code,
        ErrorCode::Conflict,
        "다른 주인은 먼저 풀어야 건다"
    );

    // 주인 할 일이 활성 목록에서 빠지면 읽을 때 푼다
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text.lines().filter(|l| !l.contains("빌드 측정")).collect::<Vec<_>>().join("\n")).unwrap();
    assert!(lab.h.machine_reservation("m-a").is_none());
    assert_eq!(lab.h.auto_machine_order("demo", other.id.as_deref()).0.len(), 2);
}

/// 권한 계약(3A): thread는 post 길로 자기 머신만 자기 이름으로 잡고 풀며, 세션 안·보기 권한은 Front로 못 한다.
/// 주인 thread가 끝나면 풀린다
#[tokio::test]
async fn thread_holds_only_its_own_machine_and_release_follows_the_thread() {
    let lab = Lab::new();
    let rec = lab.thread("m-a");
    let post = |topic: &str, machine: &str| PostInput {
        post_id: "0123456789abcdef0123456789abcdef".into(),
        to: "coordinator".into(),
        post_type: PostType::Request,
        topic: topic.into(),
        title: "머신 예약".into(),
        body: serde_json::json!({"machine": machine, "note": "빌드 시간 측정"}).to_string(),
        needs_user: false,
        refs: vec![],
    };
    assert!(lab.h.thread_machine_hold(&rec, &post("machine-hold", "mac-b")).unwrap_err().contains("자기 머신만"));
    lab.h.thread_machine_hold(&rec, &post("machine-hold", "mac-a")).unwrap();
    let r = lab.h.machine_reservation("m-a").unwrap();
    assert_eq!((r.holder.as_str(), r.by.as_str()), (rec.id.as_str(), rec.id.as_str()));
    assert!(lab.h.reservation_block("m-a", "demo", None).is_some(), "thread 주인은 새 시작을 받지 않는다");

    let release = FrontRequest::MachineRelease { machine: "mac-a".into(), user_request: None };
    for (role, actor) in [
        (DeviceRole::Reader, "device:viewer"),
        (DeviceRole::Local, "worker:p"),
        (DeviceRole::Local, "local:cli@other-pane"),
    ] {
        assert_eq!(lab.h.call(role, actor, release.clone()).await.unwrap_err().code, ErrorCode::Forbidden, "{actor}");
    }
    let weight = FrontRequest::MachineWeightSet { machine: "mac-a".into(), weight: Some(0) };
    assert_eq!(lab.h.call(DeviceRole::Local, "worker:p", weight.clone()).await.unwrap_err().code, ErrorCode::Forbidden);
    lab.h.call(DeviceRole::Controller, "device:owner", weight).await.unwrap();
    assert_eq!(lab.h.machine_views().into_iter().find(|m| m.name == "mac-a").unwrap().weight, Some(0));

    lab.h.update_rec("demo", &rec.id, |r| r.status = ThreadStatus::Resolved).unwrap();
    assert!(lab.h.machine_reservation("m-a").is_none(), "주인 thread가 끝나면 풀린다");
}

#[test]
fn thread_release_replays_the_receipt_and_skips_only_the_duplicate_notice() {
    let lab = Lab::new();
    let rec = lab.thread("m-a");
    let pane = rec.pane.as_deref().unwrap();
    let post = |id: u32, topic: &str| PostInput {
        post_id: format!("{id:032x}"),
        to: "coordinator".into(),
        post_type: PostType::Notice,
        topic: topic.into(),
        title: topic.into(),
        body: r#"{"machine":"mac-a"}"#.into(),
        needs_user: false,
        refs: vec![],
    };
    let hold = post(1, "machine-hold");
    let first = post(10, "machine-release");
    let second = post(11, "machine-release");
    let release = |input: &PostInput| lab.h.receive_post("m-a", pane, input.clone());

    lab.h.thread_machine_hold(&rec, &hold).unwrap();
    let first_result = release(&first);
    assert!(matches!(first_result, PostResult::Accepted { .. }), "{first_result:?}");
    assert!(lab.h.machine_reservation("m-a").is_none());
    assert_eq!(release(&first), first_result);

    lab.h.thread_machine_hold(&rec, &hold).unwrap();
    assert_eq!(release(&first), first_result, "이전 ID는 그 뒤에 건 예약을 건드리지 않는다");
    assert!(lab.h.machine_reservation("m-a").is_some());

    // 알림 원장 저장이 실패하면 해제와 해제 감사도 함께 돌아간다.
    let db = &lab.h.db;
    db.conn_for_test()
        .execute_batch(
            "CREATE TRIGGER fail_post BEFORE INSERT ON posts BEGIN SELECT RAISE(ABORT,'post store failed'); END;",
        )
        .unwrap();
    assert!(matches!(release(&second), PostResult::Refused { reason, .. } if reason.contains("post store failed")));
    assert!(lab.h.machine_reservation("m-a").is_some());
    assert!(db.post_row(&second.post_id).unwrap().is_none());
    db.conn_for_test().execute_batch("DROP TRIGGER fail_post").unwrap();

    let second_result = release(&second);
    assert!(matches!(second_result, PostResult::Accepted { .. }), "{second_result:?}");
    assert_ne!(second_result, first_result);
    assert!(lab.h.machine_reservation("m-a").is_none());
    assert_eq!(db.post_row(&second.post_id).unwrap().unwrap().result, second_result);
    assert_eq!(release(&second), second_result);
    assert_eq!(db.post_recent("demo", &rec.id, 0, None).unwrap().len(), 1, "생략한 알림은 중복 창을 연장하지 않는다");
    assert_eq!(db.post_list("demo").unwrap().len(), 1);
    assert_eq!(db.inbox_list(Some("demo"), false).unwrap().len(), 1);

    let third = post(12, "machine-release");
    assert!(matches!(release(&third), PostResult::Refused { reason, .. } if reason.contains("걸린 예약이 없다")));
    let other = lab.thread("m-a");
    lab.h.thread_machine_hold(&other, &hold).unwrap();
    assert!(
        matches!(release(&post(13, "machine-release")), PostResult::Refused { reason, .. } if reason.contains("자기 예약만"))
    );
    assert_eq!(db.post_list("demo").unwrap().len(), 1);
    assert_eq!(lab.h.machine_reservation("m-a").unwrap().holder, other.id);
    let releases: u32 = db
        .conn_for_test()
        .query_row("SELECT COUNT(*) FROM audit WHERE action='machine_release'", [], |row| row.get(0))
        .unwrap();
    assert_eq!(releases, 2, "성공한 해제만 감사 기록으로 남는다");
}

/// 선점 트랜잭션 계약: 앞 판정 뒤에 걸린 예약도 DB 선점에서 막고, 시한이 지난 기록은 막지 않는다
#[test]
fn transaction_recheck_sees_a_reservation_made_after_the_precheck() {
    let c = rusqlite::Connection::open_in_memory().unwrap();
    c.execute("CREATE TABLE meta(key TEXT PRIMARY KEY, value TEXT NOT NULL)", []).unwrap();
    check_tx(&c, "m-a", "demo", None, 10).unwrap();
    let r = MachineReservation {
        project: "demo".into(),
        holder: "d-0001".into(),
        task_id: Some("T1".into()),
        note: None,
        until_ms: Some(100),
        by: "사용자".into(),
        user_request: None,
        at_ms: 1,
    };
    c.execute("INSERT INTO meta VALUES(?1, ?2)", [key("m-a"), serde_json::to_string(&r).unwrap()]).unwrap();
    assert!(check_tx(&c, "m-a", "demo", None, 10).unwrap_err().to_string().starts_with("start_wait:"));
    check_tx(&c, "m-a", "demo", Some("T1"), 10).unwrap();
    check_tx(&c, "m-a", "demo", None, 100).unwrap();
}

/// 머신별 동시 thread 한도 계약(t-3059): 미설정은 기본 3, 사용자·coordinator 모두 조정 가능, worker·reader 거부,
/// 모든 프로젝트 합산으로 머신별 한도를 집행하고 자동 배정은 한도 찬 머신을 뺀다.
#[tokio::test]
async fn machine_max_threads_permissions_cross_project_count_and_auto_order() {
    use aaa_proto::{MachineThreadLimit, SessionInfo, SessionState};
    let lab = Lab::new();
    // coordinator pane 등록(coordinator_project_of_actor 판정용)
    let coord_dir = lab.h.project_dir("demo").unwrap().display().to_string();
    lab.h.on_session(
        "m-a",
        SessionInfo {
            responsibility: None,
            id: "coord-pane".into(),
            name: "demo/coordinator".into(),
            argv: vec!["claude".into()],
            cwd: Some(coord_dir),
            pid: None,
            started_at_ms: 1,
            boot_id: "boot".into(),
            cols: 120,
            rows: 32,
            state: SessionState::Running,
            role: Some(Role::Coordinator),
            harness: Some("claude".into()),
            label: None,
        },
        false,
    );

    let view = |name: &str| lab.h.machine_views().into_iter().find(|m| m.name == name).unwrap();
    assert_eq!(view("mac-a").max_threads, Some(MachineThreadLimit::Default));
    assert_eq!(view("mac-a").worker_threads, Some(0));

    // worker·reader·일반 세션 pane은 거부
    let req = |machine: &str, limit| FrontRequest::MachineMaxThreadsSet { machine: machine.into(), limit };
    for (role, actor) in [
        (DeviceRole::Reader, "device:viewer"),
        (DeviceRole::Local, "worker:p"),
        (DeviceRole::Local, "local:cli@other-pane"),
    ] {
        assert_eq!(
            lab.h.call(role, actor, req("mac-a", MachineThreadLimit::Count(5))).await.unwrap_err().code,
            ErrorCode::Forbidden,
            "{actor}"
        );
    }

    // coordinator는 올리기·내리기·무제한·기본값 모두 가능
    lab.h.call(DeviceRole::Local, "local:cli@coord-pane", req("mac-a", MachineThreadLimit::Count(5))).await.unwrap();
    assert_eq!(view("mac-a").max_threads, Some(MachineThreadLimit::Count(5)));
    lab.h.call(DeviceRole::Local, "local:cli@coord-pane", req("mac-a", MachineThreadLimit::Unlimited)).await.unwrap();
    assert_eq!(view("mac-a").max_threads, Some(MachineThreadLimit::Unlimited));
    lab.h.call(DeviceRole::Local, "local:cli@coord-pane", req("mac-a", MachineThreadLimit::Default)).await.unwrap();
    assert_eq!(view("mac-a").max_threads, Some(MachineThreadLimit::Default));

    // 사용자(웹 조작 기기·세션 밖 CLI)도 조정 가능, 1001은 거부
    assert_eq!(
        lab.h
            .call(DeviceRole::Controller, "device:owner", req("mac-a", MachineThreadLimit::Count(1001)))
            .await
            .unwrap_err()
            .code,
        ErrorCode::BadRequest
    );
    lab.h.call(DeviceRole::Controller, "device:owner", req("mac-a", MachineThreadLimit::Count(2))).await.unwrap();
    lab.h.call(DeviceRole::Local, "local:cli", req("mac-b", MachineThreadLimit::Count(1))).await.unwrap();
    assert_eq!(view("mac-a").max_threads, Some(MachineThreadLimit::Count(2)));
    assert_eq!(view("mac-b").max_threads, Some(MachineThreadLimit::Count(1)));

    // demo + other 두 프로젝트의 thread가 같은 머신 mac-a 한도(2)를 함께 쓴다
    lab.thread("m-a");
    lab.h
        .db
        .thread_insert_admitted("other", None, None, Some("mac-a"), None, |id| {
            let mut r =
                ThreadRec::starting("other", "다른 프로젝트", "m-a", "claude", Role::Worker, ThreadKind::Dir, 1);
            r.id = id.into();
            r.status = ThreadStatus::Open;
            serde_json::to_string(&r).unwrap()
        })
        .unwrap();
    assert_eq!(view("mac-a").worker_threads, Some(2));
    assert_eq!(view("mac-b").worker_threads, Some(0));

    // mac-a는 2/2로 막히고, mac-b는 0/1로 열린다
    let denied = lab
        .h
        .db
        .thread_insert_admitted("demo", None, None, Some("mac-a"), None, |id| {
            let mut r = ThreadRec::starting("demo", "초과", "m-a", "claude", Role::Worker, ThreadKind::Dir, 1);
            r.id = id.into();
            serde_json::to_string(&r).unwrap()
        })
        .unwrap_err();
    assert!(denied.to_string().contains("mac-a 실행 한도 2"), "{denied}");

    // 자동 배정은 한도 찬 mac-a를 빼고 mac-b를 고른다
    let (avail, blocked, full) = lab.h.auto_worker_machine_order("demo", None);
    assert_eq!(avail, vec!["mac-b"]);
    assert_eq!(full, vec!["mac-a"]);
    assert!(blocked.iter().any(|b| b.contains("mac-a 한도 참(2/2)")), "{blocked:?}");

    // 무제한으로 풀면 mac-a도 다시 자동 배정 후보와 선점에 들어온다
    lab.h.call(DeviceRole::Local, "local:cli", req("mac-a", MachineThreadLimit::Unlimited)).await.unwrap();
    let (avail, _, full) = lab.h.auto_worker_machine_order("demo", None);
    assert!(avail.contains(&"mac-a".to_string()) && full.is_empty(), "{avail:?} / {full:?}");
    lab.h
        .db
        .thread_insert_admitted("demo", None, None, Some("mac-a"), None, |id| {
            let mut r = ThreadRec::starting("demo", "무제한 통과", "m-a", "claude", Role::Worker, ThreadKind::Dir, 1);
            r.id = id.into();
            serde_json::to_string(&r).unwrap()
        })
        .unwrap();
    assert_eq!(view("mac-a").worker_threads, Some(3));
}
