use super::*;

/// Hello의 앞 pane 상태를 적용한 사건 경계에서 ticker를 돌린다. 뒤 pane의 저장된 Working을
/// 아직 적용하지 않았다고 쉼(no agent) 알림을 만들면 안 된다. sleep·부하에 기대지 않는다.
#[test]
fn hello_replay_does_not_publish_idle_between_panes() {
    use aaa_common::conn::spawn_writer;
    use aaa_proto::{AgentHello, HarnessEvent, SessionInfo, SessionState};
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let roots = rt.block_on(async {
        let mut roots = Vec::new();
        for local in [true, false] {
            let root = std::env::temp_dir().join(format!("aaa-hello-{}", aaa_common::util::new_id()));
            let mut cfg = aaa_config::HostConfig::default();
            cfg.projects.root = root.join("projects").display().to_string();
            cfg.notify.web_push = false;
            let h = Host::open(cfg, root.join("host")).unwrap();
            h.project_create("p", Default::default(), "test").unwrap();
            h.db.upsert_machine("m", "mac-a", None, local).unwrap();
            let mut r = rec();
            r.pane = Some("s".into());
            r.last_group = Some(ThreadGroup::Working);
            h.db.thread_import("p", &r.id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
            let event = |session: &str, kind: &str, at_ms| HarnessEvent {
                session: session.into(),
                harness: "codex".into(),
                kind: kind.into(),
                harness_session: None,
                message: None,
                question_kind: None,
                at_ms,
                transcript: None,
                plan: None,
                background: None,
                context: None,
                model_observation: None,
                codex_speed: None,
                provider_turn: None,
                turn_reply: None,
            };
            let sessions = ["first", "s"].map(|id| SessionInfo {
                responsibility: None,
                id: id.into(),
                name: "codex".into(),
                argv: vec!["codex".into()],
                cwd: None,
                pid: None,
                started_at_ms: 0,
                boot_id: "boot".into(),
                cols: 80,
                rows: 24,
                state: SessionState::Running,
                role: None,
                label: None,
                harness: Some("codex".into()),
            });
            let (done, seen) = tokio::sync::oneshot::channel();
            let during = h.clone();
            h.waiters.lock().unwrap().insert(
                "first".into(),
                vec![(
                    &["working"],
                    done,
                    Some(Box::new(move || {
                        during.thread_pass("p");
                        let items = during.inbox("p", true, true).unwrap().items;
                        assert!(items.is_empty(), "Hello 복원 중 거짓 전이: {items:?}");
                        let r = during.load("p", "t-0001").unwrap();
                        assert_eq!(during.thread_view(&r).group, ThreadGroup::Working);
                    })),
                )],
            );
            let (writer, _peer) = tokio::io::duplex(65536);
            let generation = h.next_gen();
            h.agent_connected(
                &AgentHello {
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
                    sessions: sessions.to_vec(),
                    identity: None,
                    harness: vec![event("first", "working", 1), event("s", "working", 1)],
                },
                local,
                crate::AgentConn::new(spawn_writer(writer, aaa_proto::MAX_FRAME), generation),
            );
            assert_eq!(seen.await.unwrap(), "working");
            h.thread_pass("p");
            assert!(h.inbox("p", true, true).unwrap().items.is_empty());
            assert_eq!(h.thread_view(&h.load("p", &r.id).unwrap()).group, ThreadGroup::Working);
            // 초기화가 끝난 뒤의 실제 쉼은 숨기지 않는다.
            h.on_harness("m", event("s", "idle", 2));
            tokio::time::timeout(std::time::Duration::from_secs(3), async {
                loop {
                    let changed = h.tick_wake.notified();
                    tokio::pin!(changed);
                    changed.as_mut().enable();
                    if !h.report_refresh.lock().unwrap().contains_key("p/t-0001") {
                        break;
                    }
                    changed.await;
                }
            })
            .await
            .unwrap();
            h.thread_pass("p");
            let items = h.inbox("p", true, true).unwrap().items;
            assert_eq!(items.len(), 1, "{items:?}");
            assert!(items[0].summary.contains("쉼(idle)"), "{items:?}");
            drop(h);
            roots.push(root);
        }
        roots
    });
    // agent_connected의 구독 task도 Host·DB를 잡고 있다. runtime을 먼저 끝내 열린 DB 파일을 닫는다.
    drop(rt);
    for root in roots {
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// 계속 일하는 thread도 명시한 착지는 알린다. adopt와 새로 띄운 thread의 보고 계약은 같다.
/// 실제 사본·DB·inbox 경계에서 hash당 한 번, ack와 작업 상태는 별개임을 본다.
#[tokio::test]
async fn working_threads_publish_landing_reports_once() {
    use sha2::Digest;
    let root = std::env::temp_dir().join(format!("aaa-landing-report-{}", aaa_common::util::new_id()));
    let mut cfg = aaa_config::HostConfig::default();
    cfg.projects.root = root.join("projects").to_string_lossy().into();
    cfg.notify.web_push = false;
    let h = Host::open(cfg, root.join("host")).unwrap();
    let mut notices = h.notice_events.subscribe();
    let (tx, mut notifications) = tokio::sync::mpsc::unbounded_channel();
    *h.notify_tx.lock().unwrap() = Some(tx);
    h.project_create("p", Default::default(), "local:cli").unwrap();
    let dir = h.project_dir("p").unwrap().join("threads");
    std::fs::create_dir_all(&dir).unwrap();
    for (id, kind) in [
        ("t-0001", aaa_proto::ThreadKind::Adopted),
        ("t-0002", aaa_proto::ThreadKind::Worktree),
        ("t-0003", aaa_proto::ThreadKind::Dir),
    ] {
        let mut r = rec();
        r.id = id.into();
        r.kind = kind;
        r.automation = (id == "t-0003").then(|| "check".into());
        r.last_group = Some(ThreadGroup::Working);
        h.db.thread_import("p", id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
        let write = |r: &mut ThreadRec, body: &str| {
            std::fs::write(dir.join(format!("{id}.md")), body).unwrap();
            r.report_hash = Some(hex::encode(sha2::Sha256::digest(body)));
            // 사람이 이미 사본을 읽고 ack해도 inbox 기록은 hash당 한 번 남아야 한다.
            r.acked_hash = r.report_hash.clone();
            h.db.thread_save("p", id, "open", &serde_json::to_string(r).unwrap()).unwrap();
        };
        write(&mut r, "[진행 중] 검증 중\n\n## Report\n중간\n");
        assert!(!h.new_report_item("p", &r));
        std::fs::write(dir.join(format!("{id}.md")), "[착지] 아직 기록에 반영되기 전 사본\n").unwrap();
        assert!(!h.new_report_item("p", &r), "다른 hash의 사본을 이 보고로 알렸다");
        write(&mut r, "[착지] 1234abcd 첫 변경\n\n## Report\n후속 작업 중\n");
        assert!(h.new_report_item("p", &r), "{kind:?}: 작업 중 착지가 inbox에서 빠졌다");
        assert!(notifications.try_recv().is_err(), "중간 착지는 inbox에만 남고 push하지 않는다");
        r = h.load("p", id).unwrap();
        assert_eq!(r.last_group, Some(ThreadGroup::Working));
        assert!(!h.new_report_item("p", &r), "같은 hash의 중복 알림");
        write(&mut r, "[착지] abcd5678 다음 변경\n\n## Report\n계속한다\n");
        assert!(h.new_report_item("p", &r));
        let items = h.inbox("p", true, true).unwrap().items;
        assert_eq!(items.iter().filter(|i| i.subject == id && i.event == "new report").count(), 2);
        r = h.load("p", id).unwrap();
        write(&mut r, "[병합 준비됨] 전체 확인 뒤 착지 창 대기\n");
        assert_eq!(h.thread_view(&r).report_attention, None);
        assert!(h.new_report_item("p", &r), "병합 대기도 coordinator inbox에 남긴다");
        r = h.load("p", id).unwrap();
        assert!(!h.new_report_item("p", &r));
        assert!(notifications.try_recv().is_err(), "병합 대기로 외부 push를 만들지 않는다");
        for (mark, attention, event) in [
            ("[완료]", aaa_proto::ReportAttention::Completed, "new report"),
            ("[결정 필요]", aaa_proto::ReportAttention::NeedsUser, "report needs user"),
            ("[검수 대기]", aaa_proto::ReportAttention::NeedsUser, "report needs user"),
            ("[확인 필요]", aaa_proto::ReportAttention::NeedsUser, "report needs user"),
            ("[사람 필요]", aaa_proto::ReportAttention::NeedsUser, "report needs user"),
        ] {
            r = h.load("p", id).unwrap();
            write(&mut r, &format!("{mark} 명시적인 알림\n## Report\n결과\n"));
            r.acked_hash = None;
            h.db.thread_save("p", id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
            assert_eq!(h.thread_view(&r).report_attention, Some(attention));
            assert!(h.new_report_item("p", &r));
            assert_eq!(notices.try_recv().is_ok(), !(id == "t-0003" && mark == "[완료]"), "{id} {mark} 앱 안 알림");
            let items = h.inbox("p", true, true).unwrap().items;
            assert!(items.iter().any(|i| i.subject == id && i.event == event), "앱 안 inbox에 보고가 남아야 한다");
            assert!(notifications.try_recv().is_err(), "thread 완료·확인 필요 보고는 외부 푸시 대기열에 넣지 않는다");
        }
        write(&mut r, "[완료인 척] 표지 아님\n[완료] 본문\n");
        assert_eq!(h.thread_view(&r).report_attention, None);
        assert!(!h.new_report_item("p", &r));
    }
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

/// 사용자 차례가 된 thread는 보고 항목 하나로만 알린다. 중간 보고를 잇달아 고쳐 써도 5분에 한 번이고, 미룬 판은 잃지 않는다(plan §8.578)
#[tokio::test]
async fn asking_reports_notify_once_and_interim_reports_are_coalesced() {
    use sha2::Digest;
    let root = std::env::temp_dir().join(format!("aaa-interim-{}", aaa_common::util::new_id()));
    let mut cfg = aaa_config::HostConfig::default();
    cfg.projects.root = root.join("projects").to_string_lossy().into();
    cfg.notify.web_push = false;
    let h = Host::open(cfg, root.join("host")).unwrap();
    h.project_create("p", Default::default(), "local:cli").unwrap();
    let dir = h.project_dir("p").unwrap().join("threads");
    std::fs::create_dir_all(&dir).unwrap();
    h.db.upsert_machine("m", "mac-a", None, true).unwrap();
    let (writer, _peer) = tokio::io::duplex(65536);
    let hello = aaa_proto::AgentHello {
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
    };
    let conn = crate::AgentConn::new(aaa_common::conn::spawn_writer(writer, aaa_proto::MAX_FRAME), h.next_gen());
    h.agent_connected(&hello, true, conn);
    let mut r = rec();
    r.last_group = Some(ThreadGroup::Working);
    h.db.thread_import("p", &r.id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
    let write = |body: &str| {
        std::fs::write(dir.join("t-0001.md"), body).unwrap();
        let mut r = h.load("p", "t-0001").unwrap();
        r.report_hash = Some(hex::encode(sha2::Sha256::digest(body)));
        r.questions = crate::report_mark::questions(body);
        h.db.thread_save("p", &r.id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
        h.thread_pass("p");
        h.load("p", "t-0001").unwrap()
    };
    let events = || {
        let mut items = h.inbox("p", true, true).unwrap().items;
        items.sort_by_key(|i| i.created_at_ms);
        items.into_iter().map(|i| i.event).collect::<Vec<_>>()
    };
    let first = write("[진행 중] 하나\n");
    assert_eq!((first.last_group, events()), (Some(ThreadGroup::ReadyForReview), vec!["new report".to_string()]));
    let second = write("[진행 중] 둘\n");
    assert_eq!(events().len(), 1, "5분 안의 중간 보고는 미룬다");
    assert_ne!(second.review_item_hash, second.report_hash, "미룬 판을 알린 것으로 적으면 뒤에 잃는다");
    let later = |ms: u64| {
        h.db.conn_for_test().execute("UPDATE inbox SET created_at=created_at-?1", [ms as i64]).unwrap();
        h.thread_pass("p");
    };
    later(super::INTERIM_REPORT_GAP_MS - 60_000);
    assert_eq!(events().len(), 1, "아직 5분이 안 됐다");
    later(60_000);
    assert_eq!(events(), ["new report", "new report"], "미룬 마지막 판을 알린다");
    assert_eq!(h.load("p", "t-0001").unwrap().review_item_hash, second.report_hash);
    let asked = write("[착지] 셋\n\n## Questions\n### 1. 색\n- A 회색\n- B 파랑\n");
    assert_eq!(asked.last_group, Some(ThreadGroup::WaitingOnYou));
    assert_eq!(
        events(),
        ["new report", "new report", "new report"],
        "열린 카드가 있는 보고는 미루지 않고, 확인 필요 항목을 따로 더하지 않는다"
    );
    write("[확인 필요] 장비를 켠다\n");
    assert_eq!(events(), ["new report", "new report", "new report", "report needs user"]);
    // 알린 보고 그대로 다시 일하고 멈췄다: 스스로 깨어난 쉼은 다시 알리지 않고, 말을 받았으면 한 번 알린다
    let session = |state| aaa_proto::SessionInfo {
        responsibility: None,
        id: "s".into(),
        name: "claude".into(),
        argv: vec!["claude".into()],
        cwd: None,
        pid: None,
        started_at_ms: 0,
        boot_id: "boot".into(),
        cols: 80,
        rows: 24,
        state,
        role: Some(aaa_proto::Role::Worker),
        label: None,
        harness: Some("claude".into()),
    };
    h.on_session("m", session(aaa_proto::SessionState::Running), false);
    let agent = |background_wait| {
        let status =
            serde_json::json!({"activity":"idle", "since_ms":1, "harness":"claude", "background_wait":background_wait});
        h.inner.lock().unwrap().panes.get_mut("s").unwrap().agent = Some(serde_json::from_value(status).unwrap());
    };
    agent(false);
    let reported_at = aaa_common::util::now_ms();
    let work_and_stop = || {
        let mut r = h.load("p", "t-0001").unwrap();
        r.pane = Some("s".into());
        (r.last_group, r.report_changed_ms) = (Some(ThreadGroup::Working), Some(reported_at));
        h.db.thread_save("p", &r.id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
        h.thread_pass("p");
        assert_eq!(h.load("p", "t-0001").unwrap().last_group, Some(ThreadGroup::WaitingOnYou));
        events().split_off(4)
    };
    assert!(work_and_stop().is_empty(), "일하는 중에 낸 보고의 턴 끝과 스스로 깨어난 쉼");
    h.flow(&h.load("p", "t-0001").unwrap(), "message_accepted", None, "m-1");
    assert_eq!(work_and_stop(), ["waiting on you"], "답을 받고도 보고를 고치지 않고 멈췄다");
    // 항목과 입력의 차례를 시각으로 본다: 앞 입력을 항목보다 앞으로 옮긴다
    h.db.conn_for_test().execute("UPDATE flow_events SET at_ms=at_ms-1 WHERE kind='message_accepted'", []).unwrap();
    let reported_at = reported_at - 1;
    assert_eq!(work_and_stop().len(), 1, "새 말 없이 깨어난 쉼은 되풀이하지 않는다");
    // agent가 보내는 실제 입력 사건: Claude의 배경 작업 알림은 몇 번 와도 새 말이 아니고, 직접 친 말은 새 말이다
    let input = |kind: &str| {
        h.db.conn_for_test().execute("UPDATE inbox SET created_at=created_at-1", []).unwrap();
        let ev = serde_json::json!({"session":"s", "harness":"claude", "kind":kind,
            "at_ms":aaa_common::util::now_ms()});
        h.on_harness("m", serde_json::from_value(ev).unwrap());
    };
    let red = || {
        let mut r = h.load("p", "t-0001").unwrap();
        r.acked_hash = r.report_hash.clone();
        h.thread_view(&r).user_wait
    };
    h.db.conn_for_test().execute("DELETE FROM flow_events WHERE kind='message_accepted'", []).unwrap();
    for _ in 0..2 {
        input("background_notice");
        assert_eq!(work_and_stop().len(), 1, "배경 작업 알림으로 깨어난 쉼");
        assert_eq!(red(), Some(aaa_proto::UserWait::Report), "답하기 전에는 확인 필요가 꺼지지 않는다");
    }
    input("prompt_submit");
    assert_eq!(work_and_stop(), ["waiting on you", "waiting on you"], "친 말을 받고도 보고를 고치지 않고 멈췄다");
    assert_eq!(red(), None, "답이 들어가면 확인 필요가 끝난다");
    // 확인한 보고: 답할 agent가 있는 동안만 사용자를 기다리고, 끝난 보고 뒤에 남은 배경 작업은 새 말이 들어가야 센다
    let acked = |body: &str| {
        write(body);
        let mut r = h.load("p", "t-0001").unwrap();
        r.acked_hash = r.report_hash.clone();
        r.report_changed_ms = Some(aaa_common::util::now_ms() + 1);
        h.db.thread_save("p", &r.id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
        r
    };
    let done = acked("[완료] 끝\n");
    agent(true);
    assert_eq!(h.thread_view(&done).group, ThreadGroup::Idle);
    let more = ThreadRec { report_changed_ms: Some(reported_at), ..done };
    assert_eq!(h.thread_view(&more).group, ThreadGroup::Working, "보고 뒤 받은 일의 배경 작업");
    let more = ThreadRec { acked_hash: None, ..more };
    assert_eq!(h.thread_view(&more).group, ThreadGroup::Working, "확인하지 않은 보고도 같다");
    let asked = acked("[확인 필요] 장비를 끈다\n");
    agent(false);
    assert_eq!(h.thread_view(&asked).group, ThreadGroup::WaitingOnYou);
    h.on_session("m", session(aaa_proto::SessionState::Exited { code: Some(0) }), false);
    assert!(h.pane_agent("s").is_some(), "닫힌 pane에도 마지막 agent 상태가 남는다");
    assert_eq!(h.thread_view(&asked).group, ThreadGroup::Idle);
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

fn rec() -> ThreadRec {
    serde_json::from_value(serde_json::json!({
        "project": "p", "id": "t-0001", "title": "t", "machine_id": "m", "profile": "x", "role": "worker",
        "kind": "dir", "status": "open", "brief": "delivered", "created_at_ms": 0, "updated_at_ms": 0
    }))
    .unwrap()
}

/// herdr-projects steps.rs `auto_resolve`: 묶음·보고가 바뀐 때와 ticker(host)가 뜬 때 중 가장 늦은 때부터 잰다
#[test]
fn auto_resolve_counts_from_the_latest_change_or_host_start() {
    let mut r = rec();
    let due = |r: &ThreadRec, now, started| auto_resolve_due(r, now, started, 100);
    assert!(!due(&r, 1_000, 0), "잴 시각이 없는 옛 기록은 끝내지 않는다");
    r.group_changed_ms = Some(500);
    assert!(due(&r, 600, 0) && !due(&r, 599, 0));
    r.report_changed_ms = Some(550);
    assert!(!due(&r, 600, 0), "보고가 더 늦게 바뀌었다");
    assert!(!due(&r, 1_000, 950), "host가 방금 떴다: 꺼져 있던 동안은 세지 않는다");
    assert!(due(&r, 1_050, 950));

    // m13 보류 keeper의 2.1초 대기 대신 실제 pass의 자격 판정을 지난 시각에도 검사한다.
    r.last_group = Some(ThreadGroup::Idle);
    assert!(auto_resolve_eligible(&r) && due(&r, 1_050, 950));
    r.status = ThreadStatus::Parked;
    assert!(due(&r, 1_050, 950));
    assert!(!auto_resolve_eligible(&r), "기한이 지난 쉼 기록이어도 보류는 자동 종료하지 않는다");
    r.status = ThreadStatus::Open;
    r.role = Role::Evaluator;
    assert!(!auto_resolve_eligible(&r));
    r.role = Role::Worker;
    for group in [ThreadGroup::Working, ThreadGroup::WaitingOnYou, ThreadGroup::ReadyForReview] {
        r.last_group = Some(group);
        assert!(!auto_resolve_eligible(&r), "{group:?}: 쉼만 자동 종료한다");
    }
}

fn agent(activity: AgentActivity) -> AgentStatus {
    AgentStatus {
        activity,
        since_ms: 0,
        harness: "claude".into(),
        message: None,
        harness_session: None,
        seen: true,
        plan: None,
        background: None,
        background_wait: false,
        compacting: false,
        context: None,
        model_observation: None,
        provider_turn: None,
    }
}

#[test]
fn sessions_are_lost_only_when_every_recorded_pane_of_two_or_more_is_gone() {
    let m = |recorded, missing| MachinePanes { recorded, missing, threads: vec![] };
    // 하나뿐인 pane이 닫힌 것은 그 thread의 전이(pane closed)다
    assert!(!m(1, 1).lost());
    assert!(!m(2, 1).lost() && !m(3, 2).lost());
    assert!(m(2, 2).lost() && m(3, 3).lost());
    assert!(!m(0, 0).lost());
}

#[test]
fn notes_and_events_follow_the_reference() {
    let q = agent(AgentActivity::Question);
    assert_eq!(note(false, Some(&q)), "pane closed");
    assert_eq!(note(true, None), "no agent");
    assert_eq!(note(true, Some(&q)), "blocked");
    let t = |to, note: &str| Transition { to, note: note.into() };
    assert_eq!(transition_event(&t(ThreadGroup::WaitingOnYou, "blocked")), "blocked on a prompt");
    assert_eq!(transition_event(&t(ThreadGroup::WaitingOnYou, "pane closed")), "pane closed");
    assert_eq!(transition_event(&t(ThreadGroup::WaitingOnYou, "no agent")), "agent gone");
    assert_eq!(transition_event(&t(ThreadGroup::WaitingOnYou, "idle")), "waiting on you");
    assert_eq!(transition_event(&t(ThreadGroup::Idle, "idle")), "idle");
    assert!(writes_item(ThreadGroup::WaitingOnYou) && writes_item(ThreadGroup::Idle));
    assert!(!writes_item(ThreadGroup::Working) && !writes_item(ThreadGroup::ReadyForReview));
    assert!(!writes_item(ThreadGroup::Resolved));
}
