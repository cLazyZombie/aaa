use super::*;

fn lines(t: &str) -> Vec<String> {
    t.lines().map(|l| l.to_string()).collect()
}

#[test]
fn limit_wait_screen_requires_active_wait_controls() {
    let banner = "Claude Code will continue automatically at 12:30pm.\nPress esc to cancel the wait.";
    assert!(limit_wait_screen(&lines(banner)));
    assert!(!limit_wait_screen(&lines(&format!("{banner}\n────────────────\n❯ \n────────────────"))));
    assert!(!limit_wait_screen(&lines("Do you want to continue?\n❯ Yes\n  No\nEsc to cancel")));
    assert!(!limit_wait_screen(&lines("You've hit your usage limit.\n› ")));
}

/// Claude Code 2.1의 실제 폴더 신뢰 창(경로만 바꿨다). 기본 선택이 「No, exit」다.
const CLAUDE_TRUST: &str = "\
 Accessing workspace:

 /work/demo/t-0001

 Quick safety check: Is this a project you created or one you trust? (Like your own code, a well-known open source
 project, or work from your team). If not, take a moment to review what's in this folder first.

 Claude Code'll be able to read, edit, and execute files here.

 Security guide

 ❯ No, exit
   Yes, I trust this folder

 Enter to confirm · Esc to cancel";

#[test]
fn claude_trust_screen() {
    let l = lines(CLAUDE_TRUST);
    let (kind, text) = modal_of(&l).unwrap();
    assert_eq!(kind, "trust");
    assert!(text.starts_with("Quick safety check: Is this a project"), "{text}");
    assert_eq!(answer_keys(&l, "yes").unwrap(), b"\x1b[B\r");
    assert_eq!(answer_keys(&l, "no").unwrap(), b"\x1b");
}

/// Codex 0.163.0 폴더 신뢰 창. 의미 답은 현재 커서에서 실제 선택지로 옮겨야 한다.
#[test]
fn codex_trust_screen() {
    let screen = include_str!("../../../aaa-agent/src/detect/fixtures/codex-trust.txt");
    for (screen, yes, no) in [
        (screen.to_string(), b"\r".as_slice(), b"\x1b[B\r".as_slice()),
        (screen.replace("› 1.", "  1.").replace("  2.", "› 2."), b"\x1b[A\r".as_slice(), b"\r".as_slice()),
    ] {
        let l = lines(&screen);
        assert_eq!(modal_of(&l).unwrap().0, "trust");
        assert_eq!(answer_keys(&l, "yes").unwrap(), yes);
        assert_eq!(answer_keys(&l, "no").unwrap(), no);
    }
}

/// Claude Code 2.1의 실제 권한 창(기본 선택 Yes, 번호 붙음, 「Esc to cancel」만 있다)
#[test]
fn claude_permission_screen() {
    let l = lines(
        "\
 Do you want to create report.md?
 ❯ 1. Yes
   2. Yes, and switch to accept edits (auto-approve file edits and common file commands) for this session (shift+tab)
   3. No
 Esc to cancel · Tab to amend",
    );
    assert_eq!(modal_of(&l).unwrap(), ("confirm", "Do you want to create report.md?".to_string()));
    assert_eq!(answer_keys(&l, "yes").unwrap(), b"\r");
}

/// 위쪽 출력(소스 cat 등)에 선택 창 글이 있어도, 맨 아래가 평소 입력 상자면 선택 창이 아니다
#[test]
fn dialog_text_in_scrollback_is_not_a_modal() {
    let l = lines(
        "\
⏺ Bash(cat harness.rs)
  const MODAL_MARKS = [\"Enter to confirm\", \"Esc to cancel\"];
   ❯ 1. Yes
     2. No
 Esc to cancel · Tab to amend
⏺ 위 파일을 읽었다.
✻ Brewed for 2s
────────────────────────────────
❯
────────────────────────────────
  Haiku 5.5 medium | ctx 95% left
  ⏸ manual mode on

",
    );
    assert!(modal_of(&l).is_none());
    assert!(answer_keys(&l, "yes").is_err());
}

/// Codex 0.163의 실제 명령 승인 창(경로만 바꿨다). 선택 커서는 `›`, 맨 아래 줄은 소문자 「enter」·「esc」다.
#[test]
fn codex_approval_screen() {
    let l = lines(
        "\
› .aaa/demo-t-0001/brief.md를 읽고 그대로 하라.

• Failed (exit 1) touch probe.txt
  └ touch: probe.txt: Operation not permitted

• Running touch probe.txt

  Would you like to run the following command?

  Environment: local

  $ touch probe.txt

› 1. Yes, proceed (y)
  2. Yes, and don't ask again for commands that start with `touch probe.txt` (p)
  3. No, and tell Codex what to do differently (esc)

  Press enter to confirm or esc to cancel
",
    );
    assert_eq!(modal_of(&l).unwrap(), ("confirm", "Would you like to run the following command?".to_string()));
    assert_eq!(answer_keys(&l, "yes").unwrap(), b"\r");
    assert_eq!(answer_keys(&l, "no").unwrap(), b"\x1b");
}

#[test]
fn numbered_menu_and_missing_menu() {
    let l = lines(
        "Do you want to proceed?\n  1. Yes\n  2. Yes, and don't ask again\n❯ 3. No, and tell Claude\nEsc to cancel\n",
    );
    assert_eq!(answer_keys(&l, "yes").unwrap(), b"\x1b[A\x1b[A\r");
    let l = lines("Do you want to proceed?\n❯ 1. Yes\n  2. No\nEsc to cancel\n");
    assert_eq!(answer_keys(&l, "yes").unwrap(), b"\r");
    // 선택 창이 없으면 Enter를 보내지 않는다
    assert!(answer_keys(&lines("fake> \nNo idea"), "yes").is_err());
    assert!(modal_of(&lines("fake> got: x")).is_none());
    assert!(answer_keys(&[], "maybe").is_err());
}

/// agent가 다시 붙으며 보낸 옛 기억(옛 agent의 `turn_start`)이 먼저 도착한 화면 감지 idle을 덮지 않는다(t-0334 결함 1)
#[test]
fn older_events_do_not_change_the_activity() {
    let ev = |kind: &str, at_ms| HarnessEvent {
        session: "s".into(),
        harness: "claude".into(),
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
    let idle = AgentStatus {
        activity: AgentActivity::Idle,
        since_ms: 2_000,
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
    };
    assert_eq!(next_activity(Some(&idle), &ev("turn_start", 1_000)), None);
    assert_eq!(next_activity(Some(&idle), &ev("working", 2_000)), Some(AgentActivity::Working));
    // host가 처음 듣는 pane(host 재시작)은 옛 기억으로 상태를 정한다
    assert_eq!(next_activity(None, &ev("turn_start", 1_000)), Some(AgentActivity::Working));
    assert_eq!(next_activity(None, &ev("session_start", 1_000)), Some(AgentActivity::Started));
    assert_eq!(next_activity(Some(&idle), &ev("session_start", 3_000)), None);
}

#[test]
fn discovered_session_uses_the_agents_execution_generation_not_discovery_time() {
    let (h, _tmp) = host_with_pane();
    let id = "00000000-0000-4000-8000-000000000001";
    let native = aaa_proto::ProviderTurn {
        generation_ms: 100,
        harness_session: id.into(),
        started_ms: 150,
        at_ms: 180,
        finished_ms: Some(180),
        error: Some(aaa_proto::ProviderFailure {
            kind: aaa_proto::ProviderFailureKind::Authentication,
            code: Some("authentication_failed".into()),
            http_status: None,
        }),
    };
    let mut event = codex_event("session_start", 200);
    event.harness_session = Some(id.into());
    event.provider_turn =
        Some(aaa_proto::ProviderTurn { started_ms: 100, at_ms: 200, finished_ms: None, error: None, ..native.clone() });
    h.on_harness("m", event.clone());
    event.kind = "provider_turn".into();
    event.at_ms = 180;
    event.provider_turn = Some(native.clone());
    h.on_harness("m", event);
    assert_eq!(h.pane_agent("s").unwrap().provider_turn, Some(native));
}

#[test]
fn native_errors_are_bound_to_machine_session_generation_and_latest_turn() {
    let (h, _tmp) = host_with_pane();
    let id = "00000000-0000-4000-8000-000000000001";
    let mut event = codex_event("session_start", 100);
    event.harness = "claude".into();
    event.harness_session = Some(id.into());
    h.on_harness("m", event.clone());
    let original = h.pane_agent("s").unwrap();
    let native = |generation, start, at, error: bool| aaa_proto::ProviderTurn {
        generation_ms: generation,
        harness_session: id.into(),
        started_ms: start,
        at_ms: at,
        finished_ms: error.then_some(at),
        error: error.then_some(aaa_proto::ProviderFailure {
            kind: aaa_proto::ProviderFailureKind::Overloaded,
            code: Some("overloaded".into()),
            http_status: None,
        }),
    };
    event.kind = "provider_turn".into();
    event.at_ms = 200;
    event.provider_turn = Some(native(100, 150, 200, true));
    h.on_harness("other-machine", event.clone());
    assert_eq!(h.pane_agent("s").unwrap(), original);
    let mut wrong = event.clone();
    wrong.provider_turn.as_mut().unwrap().harness_session = "00000000-0000-4000-8000-000000000002".into();
    h.on_harness("m", wrong);
    assert_eq!(h.pane_agent("s").unwrap(), original);
    h.on_harness("m", event.clone());
    let failed = h.pane_agent("s").unwrap();
    assert_eq!(failed.activity, original.activity);
    assert_eq!(failed.message, original.message);
    assert!(failed.provider_turn.as_ref().unwrap().error.is_some());
    let mut next = event.clone();
    next.at_ms = 300;
    next.provider_turn = Some(native(100, 300, 300, false));
    h.on_harness("m", next.clone());
    h.on_harness("m", event.clone()); // 옛 완료의 재전송
    assert_eq!(h.pane_agent("s").unwrap().provider_turn, next.provider_turn);
    next.kind = "prompt_submit".into();
    next.at_ms = 400;
    next.provider_turn = None;
    h.on_harness("m", next.clone());
    event.at_ms = 350;
    event.provider_turn = Some(native(100, 300, 350, true));
    h.on_harness("m", event.clone());
    assert!(h.pane_agent("s").unwrap().provider_turn.unwrap().error.is_none());
    event.at_ms = 400;
    event.provider_turn = Some(native(100, 300, 400, true));
    h.on_harness("m", event.clone()); // 제출과 같은 ms의 과거 완료도 버린다.
    assert!(h.pane_agent("s").unwrap().provider_turn.unwrap().error.is_none());
    // native 시작이 hook 제출보다 약간 빨라도 완료가 새것이면 받는다.
    event.at_ms = 450;
    event.provider_turn = Some(native(100, 390, 450, true));
    h.on_harness("m", event.clone());
    assert!(h.pane_agent("s").unwrap().provider_turn.unwrap().error.is_some());
    next.kind = "session_start".into();
    next.at_ms = 500;
    h.on_harness("m", next);
    event.at_ms = 600;
    event.provider_turn = Some(native(100, 550, 600, true));
    h.on_harness("m", event); // 같은 ID로 재개한 옛 실행도 거른다.
    assert!(h.pane_agent("s").unwrap().provider_turn.unwrap().error.is_none());
}

struct Tmp(std::path::PathBuf);
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 머신 `m`의 Claude pane `s` 하나가 있는 host(agent 연결 없음)
fn host_with_pane() -> (Arc<Host>, Tmp) {
    let dir = std::env::temp_dir().join(format!("aaa-harness-test-{}", aaa_common::util::new_id()));
    let mut cfg = aaa_config::HostConfig::default();
    cfg.notify.web_push = false;
    cfg.projects.root = dir.join("projects").display().to_string();
    let h = Host::open(cfg, dir.clone()).unwrap();
    let info = aaa_proto::SessionInfo {
        responsibility: None,
        id: "s".into(),
        name: "claude".into(),
        argv: vec!["claude".into()],
        cwd: None,
        pid: None,
        started_at_ms: 0,
        boot_id: "b".into(),
        cols: 80,
        rows: 24,
        state: aaa_proto::SessionState::Running,
        role: None,
        label: None,
        harness: Some("claude".into()),
    };
    h.on_session("m", info, false);
    (h, Tmp(dir))
}

fn codex_event(kind: &str, at_ms: u64) -> HarnessEvent {
    HarnessEvent {
        session: "s".into(),
        harness: "codex".into(),
        kind: kind.into(),
        at_ms,
        harness_session: None,
        message: None,
        question_kind: None,
        transcript: None,
        plan: None,
        background: None,
        context: None,
        model_observation: None,
        codex_speed: None,
        provider_turn: None,
        turn_reply: None,
    }
}

#[test]
fn agy_brief_receipt_requires_current_pane_conversation_and_matching_input() {
    let (h, _tmp) = host_with_pane();
    let mut info = h.inner.lock().unwrap().panes["s"].info.clone();
    info.harness = Some("agy".into());
    info.started_at_ms = 100;
    h.on_session("m", info, false);
    let root = "00000000-0000-4000-8000-000000000001";
    let start =
        HarnessEvent { harness: "agy".into(), harness_session: Some(root.into()), ..codex_event("session_start", 100) };
    h.on_harness("m", start);
    let mut rec =
        ThreadRec::starting("demo", "agy", "m", "gemini", aaa_proto::Role::Worker, aaa_proto::ThreadKind::Dir, 100);
    rec.id = "t-0001".into();
    rec.pane = Some("s".into());
    rec.launch = Some(aaa_proto::Launch {
        profile: "gemini".into(),
        harness: "agy".into(),
        argv: Vec::new(),
        env: Vec::new(),
        resume_argv: Vec::new(),
        session_key: None,
    });
    rec.status = ThreadStatus::Open;
    rec.brief = BriefState::Unknown;
    rec.brief_attempts = 1;
    h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    let saved = || h.load("demo", &rec.id).unwrap();
    let receipt = HarnessEvent {
        harness: "agy".into(),
        harness_session: Some(root.into()),
        message: Some(crate::prompt_receipt::receipt_hash(".aaa/demo-t-0001/brief.md를 읽고 그대로 하라.")),
        ..codex_event("agy_receipt", 110)
    };
    h.on_harness("other", receipt.clone());
    h.on_harness("m", HarnessEvent { at_ms: 99, ..receipt.clone() });
    h.on_harness("m", HarnessEvent { harness_session: None, ..receipt.clone() });
    h.on_harness("m", HarnessEvent { message: Some("draft".into()), ..receipt.clone() });
    assert_eq!(saved().brief, BriefState::Unknown);
    h.on_harness("m", receipt.clone());
    assert_eq!(saved().brief, BriefState::Delivered);
    let delivery = saved().delivered_at_ms;
    assert!(delivery.is_some());
    h.on_harness("m", receipt);
    assert_eq!(saved().delivered_at_ms, delivery);
    assert_eq!(saved().brief_attempts, 1);
}

#[test]
fn codex_thread_speed_uses_launch_and_updates_without_model_observation() {
    use aaa_proto::CodexSpeed;
    let (h, _tmp) = host_with_pane();
    let mut info = h.inner.lock().unwrap().panes["s"].info.clone();
    info.harness = Some("codex".into());
    info.argv = [
        "codex",
        "-c",
        "service_tier=priority",
        "resume",
        "example-session",
        "--config=service_tier='ultrafast'",
        "--",
        "-cservice_tier=default",
    ]
    .map(str::to_owned)
    .into();
    h.on_session("m", info.clone(), false);
    let speed = || h.inner.lock().unwrap().panes["s"].thread_speed();
    let observe = |tier, at_ms| {
        h.on_harness("m", HarnessEvent { codex_speed: Some(tier), ..codex_event("codex_speed", at_ms) });
    };
    assert_eq!(speed().as_deref(), Some("ultrafast"));
    observe(CodexSpeed::Standard, 2_000);
    observe(CodexSpeed::Fast, 1_000);
    assert_eq!(speed(), None);
    observe(CodexSpeed::Fast, 3_000);
    assert_eq!(speed().as_deref(), Some("fast"));
    assert!(h.pane_agent("s").is_none());
    info.state = aaa_proto::SessionState::Lost;
    h.on_session("m", info, false);
    assert_eq!(speed(), None);
}

fn submission_machine(h: &Arc<Host>, conn: crate::AgentConn, os: &str, features: Vec<String>) {
    h.inner.lock().unwrap().machines.insert(
        "m".into(),
        crate::MachineRt {
            name: "mac-a".into(),
            local: true,
            os: Some(os.into()),
            boot_id: None,
            dev_mode: true,
            conn: Some(conn),
            last_seen_ms: None,
            health: None,
            health_sent: None,
            features,
            identity: None,
            agent_pid: None,
            colors: None,
            build: Default::default(),
        },
    );
}

#[tokio::test(start_paused = true)]
async fn card_answers_wait_for_the_same_report_and_pane_and_start_input_once() {
    use aaa_proto::{AgentResponse, AnswerDelivery, LinkMsg, Outcome};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Resume,
        Unconfirmed,
        NewReport,
        LandingWhilePasting,
        ChangedOnAgent,
        Closed,
        Replaced,
        NewExecution,
        ClaimedBeforeRestart,
        Partial,
    }

    for case in [
        Case::Resume,
        Case::Unconfirmed,
        Case::NewReport,
        Case::LandingWhilePasting,
        Case::ChangedOnAgent,
        Case::Closed,
        Case::Replaced,
        Case::NewExecution,
        Case::ClaimedBeforeRestart,
        Case::Partial,
    ] {
        let (h, _lab) = host_with_pane();
        h.project_create("demo", Default::default(), "test").unwrap();
        let mut rec = ThreadRec::starting(
            "demo",
            "한도 대기",
            "m",
            "claude",
            aaa_proto::Role::Worker,
            aaa_proto::ThreadKind::Dir,
            1,
        );
        rec.id = "t-0001".into();
        rec.pane = Some("s".into());
        rec.work_dir = Some("fixture".into());
        rec.brief = BriefState::Delivered;
        rec.status = ThreadStatus::Open;
        rec.report_hash = Some("report-a".into());
        rec.questions = aaa_proto::report_questions("## Questions\n### 1. 자리\n- A 유지\n- B 이동\n");
        h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
        h.on_harness(
            "m",
            HarnessEvent {
                harness: "claude".into(),
                ..codex_event(if case == Case::Partial { "idle" } else { "question" }, 1)
            },
        );

        let (outgoing, mut frames) = aaa_common::conn::frame_channel();
        let conn = crate::AgentConn::new(outgoing, 1);
        submission_machine(&h, conn.clone(), "macos", vec!["report_hash.v1".into()]);
        let (running, resumed) = tokio::sync::watch::channel(case == Case::Partial);
        let writes = Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
        let captured = writes.clone();
        let fake_host = h.clone();
        let fake = tokio::spawn(async move {
            while let Some((_, bytes)) = frames.recv().await {
                let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else {
                    panic!("잘못된 요청")
                };
                let reply = match body {
                    AgentRequest::Screen { .. } => {
                        let writes = captured.lock().unwrap();
                        let screen = match (*resumed.borrow(), writes.as_slice()) {
                            (false, _) => "You've hit your limit · resets 12:30pm\n❯ Wait here, then continue automatically at 12:30pm\n  Stop\nEnter to select · Esc to cancel".to_string(),
                            (true, [_]) if case == Case::Partial =>
                                "Claude Code will continue automatically at 12:30pm.\nPress esc to cancel the wait.".to_string(),
                            (true, [paste]) => format!("────────────────\n❯ {}\n────────────────", String::from_utf8_lossy(paste)),
                            (true, _) => "────────────────\n❯ \n────────────────\n  ? for shortcuts".to_string(),
                        };
                        AgentResponse::Screen(aaa_proto::ScreenText {
                            session: "s".into(),
                            cols: 80,
                            rows: 24,
                            lines: lines(&screen),
                            cursor_row: 0,
                            cursor_col: 0,
                            cursor_visible: None,
                            ansi: screen,
                        })
                    }
                    AgentRequest::ReportHash { .. } => AgentResponse::ReportHash {
                        hash: if case == Case::ChangedOnAgent { "report-b" } else { "report-a" }.into(),
                    },
                    AgentRequest::Input { session, data } => {
                        assert_eq!(session, "s");
                        if case == Case::LandingWhilePasting && data.0 != b"\r" {
                            fake_host
                                .update_rec("demo", "t-0001", |r| {
                                    r.report_hash = Some("report-b".into());
                                    r.report_stage = Some(aaa_proto::ThreadStage::Landing);
                                    r.question_answer = None;
                                })
                                .unwrap();
                        }
                        if data.0 == b"\r" && case != Case::Unconfirmed {
                            fake_host.on_harness(
                                "m",
                                HarnessEvent { harness: "claude".into(), ..codex_event("working", 3) },
                            );
                        }
                        captured.lock().unwrap().push(data.0);
                        AgentResponse::Done
                    }
                    _ => AgentResponse::Done,
                };
                if let Some(tx) = conn.pending.lock().unwrap().remove(&id) {
                    tx.send(Outcome::Ok(reply)).unwrap();
                }
            }
        });
        let answer = || h.thread_answer("demo", &rec.id, "report-a", vec![Some(0)], None, vec![], "device:fixture");
        let view = answer().await.unwrap();
        let answer_delivery = |view: aaa_proto::ThreadView| view.questions.unwrap().answer.unwrap().delivery;
        let pending = || h.db.pending_answers("demo").unwrap();
        let notices = || h.inbox("demo", true, true).unwrap().items;
        let messages = || {
            h.db.rec_list("messages", None)
                .unwrap()
                .iter()
                .map(|row| serde_json::from_str::<MessageView>(row).unwrap())
                .collect::<Vec<_>>()
        };
        if case == Case::Partial {
            assert_eq!(answer_delivery(view), None);
            h.pending_delivery_pass("demo").await;
            assert_eq!(writes.lock().unwrap().len(), 1);
            assert!(pending().is_empty());
            assert_eq!(messages()[0].input, Some(MessageInput::DraftWritten));
            assert!(notices().iter().any(|i| i.event == "message not delivered"));
            fake.abort();
            continue;
        }

        assert_eq!(answer_delivery(view), Some(AnswerDelivery::Waiting), "{case:?}");
        assert!(answer().await.is_err(), "같은 카드의 두 번째 답");
        let notice = notices().into_iter().find(|i| i.event == "question answer waiting").unwrap();
        let waiting = messages().pop().unwrap();
        h.pending_delivery_pass("demo").await;
        h.forget_queued_messages();
        assert_eq!(pending().len(), 1, "대기는 host 재시작 정리 뒤에도 남아야 한다");
        assert!(writes.lock().unwrap().is_empty(), "{case:?}: 한도 대기 중 입력");
        if case == Case::ClaimedBeforeRestart {
            let claimed = serde_json::from_str::<PendingAnswer>(&pending()[0]).unwrap();
            assert!(h.claim_pending_answer(&claimed.message.id).unwrap());
            assert!(!h.claim_pending_answer(&claimed.message.id).unwrap());
            h.forget_queued_messages();
            running.send_replace(true);
            h.pending_delivery_pass("demo").await;
            assert!(writes.lock().unwrap().is_empty());
            assert_eq!(messages()[0].state, DeliveryState::Unknown);
            assert_eq!(messages()[0].input, None);
            assert!(notices().iter().any(|i| i.id == notice.id && i.event == "message not delivered"));
            fake.abort();
            continue;
        }
        match case {
            Case::NewReport => {
                h.update_rec("demo", &rec.id, |r| {
                    r.report_hash = Some("report-b".into());
                    r.question_answer = None;
                })
                .unwrap();
            }
            Case::Closed => {
                h.update_rec("demo", &rec.id, |r| r.status = ThreadStatus::Resolved).unwrap();
            }
            Case::Replaced => {
                h.update_rec("demo", &rec.id, |r| r.pane = Some("replacement".into())).unwrap();
            }
            Case::NewExecution => {
                h.inner.lock().unwrap().panes.get_mut("s").unwrap().info.started_at_ms += 1;
            }
            _ => {}
        }
        running.send_replace(true);
        h.on_harness("m", HarnessEvent { harness: "claude".into(), ..codex_event("idle", 2) });
        h.pending_delivery_pass("demo").await;
        h.pending_delivery_pass("demo").await;
        if case == Case::ChangedOnAgent {
            // 원격 hash만 바뀐 동안에는 자료를 대조할 수 없어 회수가 끝날 때까지 기다린다.
            assert_eq!(pending().len(), 1);
            assert!(writes.lock().unwrap().is_empty());
            assert_eq!(answer_delivery(h.thread_show("demo", &rec.id).unwrap()), Some(AnswerDelivery::Waiting));
            fake.abort();
            continue;
        }
        assert!(pending().is_empty(), "{case:?}");
        let updated = notices().into_iter().find(|i| i.id == notice.id).unwrap();
        assert_eq!(updated.body, notice.body);
        let values = writes.lock().unwrap();
        if matches!(case, Case::Resume | Case::Unconfirmed) {
            assert_eq!(values.as_slice(), &[waiting.text.as_bytes().to_vec(), b"\r".to_vec()]);
            let sent = messages().pop().unwrap();
            assert_eq!(sent.id, waiting.id);
            assert_eq!(sent.input, Some(MessageInput::Submitted));
            assert_eq!(answer_delivery(h.thread_show("demo", &rec.id).unwrap()), None);
            assert_eq!(h.db.ask_list("demo").unwrap().len(), 1);
            if case == Case::Resume {
                assert_eq!(sent.state, DeliveryState::Accepted);
                assert_eq!(updated.event, "question answered");
            } else {
                assert_eq!(sent.state, DeliveryState::Unknown);
                assert_eq!(updated.event, "message not delivered");
                assert_eq!(notices().iter().filter(|i| i.summary.contains(&sent.id)).count(), 1);
                h.flow(&rec, "message_accepted_late", Some(sent.id.clone()), &sent.id);
                assert_eq!(messages()[0].state, DeliveryState::Accepted);
                assert!(notices().iter().any(|i| i.id == notice.id && i.event == "message accepted late"));
            }
        } else if case == Case::LandingWhilePasting {
            assert_eq!(values.as_slice(), &[waiting.text.as_bytes().to_vec()]);
            assert_eq!(messages()[0].input, Some(MessageInput::DraftWritten));
            assert_eq!(updated.event, "message not delivered");
            assert!(h.db.ask_list("demo").unwrap().is_empty());
        } else {
            assert!(values.is_empty(), "{case:?}: 옛 카드 답 입력");
            assert_eq!(updated.event, "question answer held", "{case:?}");
            assert!(updated.summary.contains("전달 보류"));
            assert!(h.db.ask_list("demo").unwrap().is_empty());
        }
        fake.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn restarted_input_waits_for_its_transcript_and_is_written_once() {
    use aaa_proto::{
        AgentResponse, AnswerDelivery, ChatMessage, ChatReceipt, ChatRole, InputReceiptMethod, LinkMsg, Outcome,
    };
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Card,
        ClearDraft,
        Message,
        Interrupt,
        ManualInput,
        CodexResume,
        CodexInterrupt,
        CodexManualInput,
        CodexChangedSession,
        ChangedReport,
        Replaced,
    }

    const SESSION: &str = "11111111-2222-4333-8444-555555555555";
    for case in [
        Case::Card,
        Case::ClearDraft,
        Case::Message,
        Case::Interrupt,
        Case::ManualInput,
        Case::ChangedReport,
        Case::Replaced,
        Case::CodexResume,
        Case::CodexInterrupt,
        Case::CodexManualInput,
        Case::CodexChangedSession,
    ] {
        let codex = matches!(
            case,
            Case::CodexResume | Case::CodexInterrupt | Case::CodexManualInput | Case::CodexChangedSession
        );
        let harness = if codex { "codex" } else { "claude" };
        let card = !codex && !matches!(case, Case::Message | Case::Interrupt);
        let interrupt = matches!(case, Case::Interrupt | Case::CodexInterrupt);
        let (h, _lab) = host_with_pane();
        h.project_create("demo", Default::default(), "test").unwrap();
        let mut rec = ThreadRec::starting(
            "demo",
            "기록 지연",
            "m",
            harness,
            aaa_proto::Role::Worker,
            aaa_proto::ThreadKind::Dir,
            1,
        );
        rec.id = "t-0001".into();
        rec.pane = Some("s".into());
        rec.profile_restart_pane = rec.pane.clone();
        if codex {
            rec.launch = Some(aaa_proto::Launch {
                profile: "model-b".into(),
                harness: "codex".into(),
                argv: vec!["codex".into()],
                env: vec![],
                resume_argv: vec!["codex".into(), "resume".into(), "{session}".into()],
                session_key: Some(SESSION.into()),
            });
        }
        rec.work_dir = Some("fixture".into());
        rec.brief = BriefState::Delivered;
        rec.status = ThreadStatus::Open;
        rec.report_hash = Some("report-a".into());
        rec.questions = aaa_proto::report_questions("## Questions\n### 1. 구현\n- A 지금 구현\n- B 폐기\n");
        h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
        let event = move |kind: &str, at| HarnessEvent { harness: harness.into(), ..codex_event(kind, at) };
        h.on_harness("m", event(if codex { "session_start" } else { "idle" }, 1));

        let (outgoing, mut frames) = aaa_common::conn::frame_channel();
        let conn = crate::AgentConn::new(outgoing, 1);
        submission_machine(
            &h,
            conn.clone(),
            "macos",
            vec!["chat_pages.v1".into(), "report_hash.v1".into(), aaa_proto::CODEX_RESUME_RECEIPT_FEATURE.into()],
        );
        let ready = Arc::new(AtomicBool::new(false));
        let verification_reads = Arc::new(AtomicUsize::new(0));
        let (writes, mut written) = tokio::sync::mpsc::unbounded_channel();
        let fake_host = h.clone();
        let agent_conn = conn.clone();
        let has_transcript = ready.clone();
        let reads = verification_reads.clone();
        let answer = if case == Case::ClearDraft {
            "보고의 질문에 대한 사용자 답(1A)\n1A. 구현 — 지금 구현"
        } else {
            "지금 구현"
        };
        let fake = tokio::spawn(async move {
            let mut entered = false;
            let mut typed = false;
            let mut hides_prompt = interrupt;
            let mut draft = case == Case::ClearDraft;
            while let Some((_, bytes)) = frames.recv().await {
                let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!("요청") };
                let reply = match body {
                    AgentRequest::Screen { .. } => {
                        let prompt = if draft {
                            "el"
                        } else if typed {
                            answer
                        } else {
                            ""
                        };
                        let s = if hides_prompt {
                            "✻ Working… (1s · esc to interrupt)".to_string()
                        } else if codex {
                            if typed {
                                format!("› {prompt}")
                            } else {
                                "› \x1b[2mAsk Codex to do anything\x1b[0m".into()
                            }
                        } else {
                            format!("────────────────\n❯ {prompt}\n────────────────\n  ? for shortcuts")
                        };
                        AgentResponse::Screen(aaa_proto::ScreenText {
                            session: "s".into(),
                            cols: 80,
                            rows: 24,
                            lines: lines(&s),
                            cursor_row: 0,
                            cursor_col: 0,
                            cursor_visible: None,
                            ansi: s,
                        })
                    }
                    request @ (AgentRequest::Chat { .. } | AgentRequest::CodexResumeReceipt { .. }) => {
                        let harness_session = match request {
                            AgentRequest::Chat { harness_session, .. } => {
                                assert!(!codex);
                                harness_session
                            }
                            AgentRequest::CodexResumeReceipt { session, harness_session, .. } => {
                                assert!(codex);
                                assert_eq!(session, "s");
                                Some(harness_session)
                            }
                            _ => unreachable!(),
                        };
                        assert_eq!(harness_session.as_deref(), Some(SESSION));
                        let receipt = |id: &str| ChatMessage {
                            id: Some(id.into()),
                            role: ChatRole::User,
                            text: answer.into(),
                            pending: false,
                            receipt: Some(ChatReceipt {
                                sha256: crate::prompt_receipt::receipt_hash(answer),
                                method: InputReceiptMethod::Normal,
                            }),
                        };
                        let mut messages = Vec::new();
                        let mut history = None;
                        if has_transcript.load(Ordering::Relaxed) {
                            history = Some("resumed".into());
                            messages.push(receipt("file:0001"));
                            if entered {
                                match reads.fetch_add(1, Ordering::Relaxed) {
                                    // 다른 기록의 같은 본문과, 이 기록에 이미 있던 같은 본문은 수락 증거가 아니다.
                                    0 => {
                                        history = Some("previous".into());
                                        messages.push(receipt("file:0002"));
                                    }
                                    1 if codex => fake_host.on_harness(
                                        "m",
                                        HarnessEvent {
                                            harness_session: Some(SESSION.into()),
                                            ..event("session_start", 5)
                                        },
                                    ),
                                    1 => {}
                                    _ => messages.push(receipt("file:0002")),
                                }
                            }
                        }
                        AgentResponse::Chat { messages, history, truncated: false, before: None }
                    }
                    AgentRequest::ReportHash { .. } => AgentResponse::ReportHash { hash: "report-a".into() },
                    AgentRequest::Input { session, data } => {
                        assert_eq!(session, "s");
                        let activity = match data.0.as_slice() {
                            b"\x15" => {
                                draft = false;
                                "idle"
                            }
                            b"\r" => {
                                entered = true;
                                "working"
                            }
                            b"\x1b" => {
                                hides_prompt = false;
                                "idle"
                            }
                            _ => {
                                typed = true;
                                "idle"
                            }
                        };
                        fake_host.on_harness("m", event(activity, 4));
                        writes.send(data.0).unwrap();
                        AgentResponse::Done
                    }
                    _ => AgentResponse::Done,
                };
                if let Some(tx) = agent_conn.pending.lock().unwrap().remove(&id) {
                    tx.send(Outcome::Ok(reply)).unwrap();
                }
            }
        });
        let deliver = || h.load("demo", &rec.id).unwrap().question_answer.unwrap().delivery;
        let message = if case == Case::ClearDraft {
            let view = h
                .thread_answer("demo", &rec.id, "report-a", vec![Some(0)], None, vec![], "device:fixture")
                .await
                .unwrap();
            assert_eq!(
                view.questions.unwrap().answer.unwrap().delivery_reason.as_deref(),
                Some("입력칸에 쓰던 글이 있습니다")
            );
            serde_json::from_str::<MessageView>(&h.db.pending_deliveries("demo").unwrap()[0].1).unwrap()
        } else if card {
            let target = h.restarted_answer_target(&rec, "report-a", 1).await.unwrap();
            let mut pending = PendingAnswer::new(&target, answer.into(), None);
            pending.input_stamp = Some(h.restart_input_stamp(&target.delivery_pane).unwrap());
            h.update_rec_with_answer("demo", &rec.id, Some(&pending), |r| {
                r.question_answer = Some(aaa_proto::QuestionAnswerView {
                    delivery: Some(AnswerDelivery::Waiting),
                    delivery_reason: None,
                    implementation_model: None,
                    picks: vec![Some(0)],
                    text: None,
                    comments: vec![],
                    summary: answer.into(),
                    by: "검수자".into(),
                    at_ms: 1,
                });
                Ok(())
            })
            .unwrap();
            let mut message = pending.message.clone();
            h.deliver(&mut message, "m", "s", Some(CardSend::Initial(&pending, answer)), None, None).await.unwrap();
            assert_eq!(deliver(), Some(AnswerDelivery::Waiting));
            assert!(
                h.thread_answer("demo", &rec.id, "report-a", vec![Some(0)], None, vec![], "device:fixture")
                    .await
                    .is_err()
            );
            message
        } else {
            if interrupt {
                h.on_harness("m", event("working", 2));
            }
            let mode = if interrupt { MessageMode::Interrupt } else { MessageMode::Queue };
            h.thread_message("demo", &rec.id, answer.into(), mode, "device:fixture").await.unwrap()
        };
        let message_row = || {
            let rows = h.db.rec_list("messages", None).unwrap();
            assert_eq!(rows.len(), 1);
            serde_json::from_str::<MessageView>(&rows[0]).unwrap()
        };
        let notice = |event: &str| h.inbox("demo", true, true).unwrap().items.into_iter().find(|i| i.event == event);
        let waiting = notice(if card { "question answer waiting" } else { "message waiting" }).unwrap();
        assert_eq!(message.state, DeliveryState::Queued);
        assert_eq!(message.input, Some(MessageInput::NotWritten));
        assert!(written.try_recv().is_err());
        if codex {
            let events = h.db.input_events(Some("s"), None, 0).unwrap();
            assert!(
                events.iter().any(|e| e.id == message.id
                    && e.event == "receipt_baseline_unavailable"
                    && e.detail == "reason=HistoryMissing"),
                "저장한 재개 ID로 이미 기록 조회를 시도해야 한다"
            );
            if case == Case::CodexResume {
                let data = h.db.pending_deliveries("demo").unwrap().pop().unwrap().1;
                let mut row: serde_json::Value = serde_json::from_str(&data).unwrap();
                row["target"].as_object_mut().unwrap().remove("codex_resume_session").unwrap();
                h.db.rec_put("messages", &message.id, "message_waiting", &row.to_string(), ("demo", &rec.id)).unwrap();
            }
        } else {
            h.on_harness("m", HarnessEvent { harness_session: Some(SESSION.into()), ..event("session_start", 3) });
        }
        h.pending_delivery_pass("demo").await;
        assert_eq!(h.db.pending_deliveries("demo").unwrap().len(), 1);
        assert!(written.try_recv().is_err());

        match case {
            Case::ClearDraft => {
                conn.request(AgentRequest::Input { session: "s".into(), data: B64(vec![0x15]) }).await.unwrap();
                assert_eq!(written.try_recv().unwrap(), [0x15]);
            }
            Case::ManualInput | Case::CodexManualInput => {
                for bytes in [answer.as_bytes(), b"\r"] {
                    conn.request(AgentRequest::Input { session: "s".into(), data: B64(bytes.to_vec()) }).await.unwrap();
                    assert_eq!(written.try_recv().unwrap(), bytes);
                }
            }
            Case::CodexChangedSession => h.on_harness(
                "m",
                HarnessEvent {
                    harness_session: Some("22222222-2222-4333-8444-555555555555".into()),
                    ..event("session_start", 3)
                },
            ),
            Case::ChangedReport => {
                h.update_rec("demo", &rec.id, |r| {
                    r.question_answer = None;
                    r.report_hash = Some("report-b".into());
                })
                .unwrap();
            }
            Case::Replaced => h.inner.lock().unwrap().panes.get_mut("s").unwrap().info.started_at_ms = 1,
            _ => {}
        }
        ready.store(true, Ordering::Relaxed);
        h.pending_delivery_pass("demo").await;
        h.pending_delivery_pass("demo").await;
        assert!(h.db.pending_deliveries("demo").unwrap().is_empty());
        match case {
            Case::ManualInput
            | Case::ChangedReport
            | Case::Replaced
            | Case::CodexManualInput
            | Case::CodexChangedSession => {
                assert_eq!(message_row().input, Some(MessageInput::NotWritten));
                assert_eq!(notice(if card { "question answer held" } else { "message held" }).unwrap().id, waiting.id);
            }
            Case::Card
            | Case::ClearDraft
            | Case::Message
            | Case::Interrupt
            | Case::CodexResume
            | Case::CodexInterrupt => {
                if interrupt {
                    assert_eq!(written.try_recv().unwrap(), b"\x1b");
                }
                assert_eq!(written.try_recv().unwrap(), answer.as_bytes());
                assert_eq!(written.try_recv().unwrap(), b"\r");
                assert_eq!(verification_reads.load(Ordering::Relaxed), 3, "{case:?}");
                let recorded = message_row();
                assert_eq!(recorded.id, message.id);
                assert_eq!(recorded.state, DeliveryState::Accepted, "{case:?}");
                assert_eq!(recorded.input, Some(MessageInput::Submitted));
                assert_eq!(notice(if card { "question answered" } else { "message accepted" }).unwrap().id, waiting.id);
            }
        }
        assert!(written.try_recv().is_err(), "{case:?}");
        fake.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn windows_codex_flushes_the_paste_before_one_enter_and_rechecks_a_modal() {
    use aaa_proto::{AgentResponse, LinkMsg, Outcome};
    for (os, modal) in [("windows", false), ("windows", true), ("macos", false)] {
        let (h, _lab) = host_with_pane();
        h.on_harness("m", codex_event("idle", 1));
        let (outgoing, mut frames) = aaa_common::conn::frame_channel();
        let conn = crate::AgentConn::new(outgoing, 1);
        submission_machine(&h, conn.clone(), os, vec![]);
        let writes = Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
        let captured = writes.clone();
        let fake_host = h.clone();
        let windows = os == "windows";
        let fake = tokio::spawn(async move {
            let mut pending = false;
            let mut typed = false;
            let mut boundary = false;
            while let Some((_, bytes)) = frames.recv().await {
                let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!("요청") };
                let reply = match body {
                    AgentRequest::Screen { .. } => {
                        let text = if modal && boundary {
                            "Press enter to confirm or esc to cancel"
                        } else if typed {
                            "› [Pasted Content 1046 chars]"
                        } else {
                            "›"
                        };
                        AgentResponse::Screen(aaa_proto::ScreenText {
                            session: "s".into(),
                            cols: 80,
                            rows: 24,
                            lines: lines(text),
                            cursor_row: 0,
                            cursor_col: 0,
                            cursor_visible: None,
                            ansi: text.into(),
                        })
                    }
                    AgentRequest::Input { data, .. } => {
                        captured.lock().unwrap().push(data.0.clone());
                        match data.0.as_slice() {
                            b"\x1b[C" => {
                                pending = false;
                                boundary = true;
                            }
                            b"\r" if !windows || !pending => {
                                fake_host.on_harness("m", codex_event("working", 2));
                            }
                            b"\r" => {}
                            _ => {
                                typed = true;
                                pending = true;
                            }
                        }
                        AgentResponse::Done
                    }
                    _ => panic!("입력과 무관한 요청"),
                };
                conn.pending.lock().unwrap().remove(&id).unwrap().send(Outcome::Ok(reply)).unwrap();
            }
        });
        let body = "BODY-PRIVATE-CANARY".repeat(60);
        let result = h.submit_checked("m", "s", Some(&body), None).await;
        if modal {
            assert!(result.unwrap_err().typed);
        } else {
            assert!(result.unwrap());
        }
        let writes = writes.lock().unwrap().clone();
        assert_eq!(writes[0], body.as_bytes());
        assert_eq!(writes.iter().filter(|b| b.as_slice() == b"\r").count(), usize::from(!modal));
        assert_eq!(writes.iter().filter(|b| b.as_slice() == b"\x1b[C").count(), usize::from(windows));
        let events = h.db.input_events(Some("s"), None, 0).unwrap();
        assert!(events.iter().all(|e| !e.detail.contains("BODY-PRIVATE-CANARY")));
        assert!(events.iter().any(|e| e.event == "paste_written"));
        if windows {
            assert!(events.iter().any(|e| e.event == "paste_boundary"));
        }
        fake.abort();
    }
}

/// 같은 본문의 과거 기록·기존 Working은 거부하고 새 기록 영수증만 수락한다.
#[tokio::test(start_paused = true)]
async fn a_busy_submission_requires_its_new_receipt_instead_of_the_previous_working_state() {
    use aaa_proto::{AgentResponse, ChatMessage, ChatReceipt, ChatRole, InputReceiptMethod, LinkMsg, Outcome};
    use sha2::Digest;
    for (harness, new_receipt) in [("claude", false), ("claude", true), ("codex", false), ("codex", true)] {
        let (h, _lab) = host_with_pane();
        h.on_harness(
            "m",
            HarnessEvent {
                harness: harness.into(),
                harness_session: Some("11111111-2222-4333-8444-555555555555".into()),
                ..codex_event("working", 1)
            },
        );
        let (outgoing, mut frames) = aaa_common::conn::frame_channel();
        let conn = crate::AgentConn::new(outgoing, 1);
        submission_machine(&h, conn.clone(), "macos", vec!["chat_pages.v1".into()]);
        let fake = tokio::spawn(async move {
            let mut typed = false;
            let mut entered = false;
            while let Some((_, bytes)) = frames.recv().await {
                let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!("요청") };
                let reply = match body {
                    AgentRequest::Screen { .. } => {
                        let text = if typed { "› 새 본문" } else { "›" };
                        AgentResponse::Screen(aaa_proto::ScreenText {
                            session: "s".into(),
                            cols: 80,
                            rows: 24,
                            lines: lines(text),
                            cursor_row: 0,
                            cursor_col: 0,
                            cursor_visible: None,
                            ansi: text.into(),
                        })
                    }
                    AgentRequest::Input { data, .. } => {
                        if data.0 == b"\r" {
                            entered = true;
                        } else {
                            typed = true;
                        }
                        AgentResponse::Done
                    }
                    AgentRequest::Chat { .. } => {
                        let message = |id: &str| ChatMessage {
                            id: Some(id.into()),
                            role: ChatRole::User,
                            text: "새 본문".into(),
                            pending: harness == "claude",
                            receipt: Some(ChatReceipt {
                                sha256: format!("{:x}", sha2::Sha256::digest("새 본문".as_bytes())),
                                method: InputReceiptMethod::Normal,
                            }),
                        };
                        let mut messages = vec![message("file:0001")];
                        if entered && new_receipt {
                            messages.push(message("file:0002"));
                        }
                        AgentResponse::Chat { messages, history: Some("file".into()), truncated: false, before: None }
                    }
                    _ => panic!("입력과 무관한 요청"),
                };
                conn.pending.lock().unwrap().remove(&id).unwrap().send(Outcome::Ok(reply)).unwrap();
            }
        });
        assert_eq!(h.submit_checked("m", "s", Some("새 본문"), None).await.unwrap(), new_receipt);
        let events = h.db.input_events(Some("s"), None, 0).unwrap();
        assert_eq!(events.iter().any(|e| e.event == "receipt"), new_receipt);
        assert_eq!(events.iter().any(|e| e.event == "unknown"), !new_receipt);
        fake.abort();
    }
}

/// 갓 연 Claude는 첫 말을 받을 때 기록을 만든다. 기록이 없던 때를 기준으로 삼는 것은 번호가 붙은 음성뿐이고,
/// 쉬던 pane의 음성은 상태 사건으로도 받음을 안다. 작업 중이던 pane의 상태 사건은 증거가 아니다.
#[tokio::test(start_paused = true)]
async fn only_voice_accepts_a_record_born_after_enter() {
    use aaa_proto::{AgentResponse, ChatMessage, ChatReceipt, ChatRole, InputReceiptMethod, LinkMsg, Outcome};
    use sha2::Digest;
    const TEXT: &str = "[음성 v-1] 새 본문";
    // (음성, 작업 중, Enter 뒤 기록이 생김, Enter 뒤 working 사건) → 받음
    for (voice, busy, record, event, want) in [
        (true, false, true, false, true),
        (true, false, false, true, true),
        (true, false, false, false, false),
        (true, true, true, false, true),
        (true, true, false, true, false),
        (false, true, true, false, false),
    ] {
        let case = format!("voice={voice} busy={busy} record={record} event={event}");
        let (h, _lab) = host_with_pane();
        let status = |kind: &str, at| HarnessEvent {
            harness: "claude".into(),
            harness_session: Some("11111111-2222-4333-8444-555555555555".into()),
            ..codex_event(kind, at)
        };
        h.on_harness("m", status(if busy { "working" } else { "idle" }, 1));
        let (outgoing, mut frames) = aaa_common::conn::frame_channel();
        let conn = crate::AgentConn::new(outgoing, 1);
        submission_machine(&h, conn.clone(), "macos", vec!["chat_pages.v1".into()]);
        let (fake_host, working) = (h.clone(), status("working", 2));
        let fake = tokio::spawn(async move {
            let (mut typed, mut entered) = (false, false);
            while let Some((_, bytes)) = frames.recv().await {
                let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!("요청") };
                let reply = match body {
                    AgentRequest::Screen { .. } => {
                        let text = if typed { format!("❯ {TEXT}") } else { "❯ ".into() };
                        AgentResponse::Screen(aaa_proto::ScreenText {
                            session: "s".into(),
                            cols: 80,
                            rows: 24,
                            lines: lines(&text),
                            cursor_row: 0,
                            cursor_col: 2,
                            cursor_visible: None,
                            ansi: text,
                        })
                    }
                    AgentRequest::Input { data, .. } => {
                        if data.0 == b"\r" {
                            entered = true;
                            if event {
                                fake_host.on_harness("m", working.clone());
                            }
                        } else {
                            typed = true;
                        }
                        AgentResponse::Done
                    }
                    AgentRequest::Chat { .. } => {
                        let born = entered && record;
                        let message = ChatMessage {
                            id: Some("file:0001".into()),
                            role: ChatRole::User,
                            text: TEXT.into(),
                            pending: false,
                            receipt: Some(ChatReceipt {
                                sha256: format!("{:x}", sha2::Sha256::digest(TEXT.as_bytes())),
                                method: InputReceiptMethod::Normal,
                            }),
                        };
                        AgentResponse::Chat {
                            messages: born.then_some(message).into_iter().collect(),
                            history: born.then(|| "file".into()),
                            truncated: false,
                            before: None,
                        }
                    }
                    _ => panic!("입력과 무관한 요청"),
                };
                conn.pending.lock().unwrap().remove(&id).unwrap().send(Outcome::Ok(reply)).unwrap();
            }
        });
        let got =
            if voice { h.send_voice("m", "s", TEXT).await } else { h.submit_checked("m", "s", Some(TEXT), None).await };
        assert_eq!(got.map_err(|e| e.msg), Ok(want), "{case}");
        fake.abort();
    }
}

#[tokio::test(start_paused = true)]
async fn late_message_receipts_update_the_original_alert_without_writing_again() {
    use aaa_proto::{AgentResponse, ChatMessage, ChatReceipt, ChatRole, InputReceiptMethod, LinkMsg, Outcome};

    for (queued, competing_input) in [(false, false), (true, false), (false, true)] {
        let (h, _lab) = host_with_pane();
        h.project_create("demo", Default::default(), "test").unwrap();
        let mut rec =
            ThreadRec::starting("demo", "영수증", "m", "codex", aaa_proto::Role::Worker, aaa_proto::ThreadKind::Dir, 1);
        rec.id = "t-0001".into();
        rec.pane = Some("s".into());
        rec.brief = BriefState::Delivered;
        rec.status = ThreadStatus::Open;
        h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
        let mut idle = codex_event("idle", 1);
        idle.harness_session = Some("11111111-2222-4333-8444-555555555555".into());
        h.on_harness("m", idle);

        let (outgoing, mut frames) = aaa_common::conn::frame_channel();
        let conn = crate::AgentConn::new(outgoing, 1);
        submission_machine(&h, conn.clone(), "macos", vec!["chat_pages.v1".into(), "chat_watch.v1".into()]);
        let (watch_tx, mut watch_rx) = tokio::sync::mpsc::unbounded_channel();
        let (read_tx, mut read_rx) = tokio::sync::mpsc::unbounded_channel();
        let (record, observed) = tokio::sync::watch::channel(0);
        let agent = conn.clone();
        let fake = tokio::spawn(async move {
            let mut writes = Vec::new();
            while let Some((_, bytes)) = frames.recv().await {
                let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else {
                    panic!("agent 요청")
                };
                let reply = match body {
                    AgentRequest::Screen { .. } => {
                        let text = if writes.is_empty() { "›" } else { "› 보낼 말" };
                        AgentResponse::Screen(aaa_proto::ScreenText {
                            session: "s".into(),
                            cols: 80,
                            rows: 24,
                            lines: lines(text),
                            cursor_row: 0,
                            cursor_col: 0,
                            cursor_visible: None,
                            ansi: text.into(),
                        })
                    }
                    AgentRequest::Input { data, .. } => {
                        writes.push(data.0);
                        AgentResponse::Done
                    }
                    AgentRequest::Chat { .. } => {
                        let message = |id: &str, text: &str, pending| ChatMessage {
                            id: Some(id.into()),
                            role: ChatRole::User,
                            text: text.into(),
                            pending,
                            receipt: Some(ChatReceipt {
                                sha256: crate::prompt_receipt::receipt_hash(text),
                                method: InputReceiptMethod::Normal,
                            }),
                        };
                        let state = *observed.borrow();
                        let mut messages = vec![message("file:0001", "보낼 말", false)];
                        if state >= 1 {
                            messages.push(message("file:0002", "다른 입력", false));
                        }
                        if state == 2 {
                            messages.push(message("file:0003", "보낼 말", queued));
                        }
                        read_tx.send(state).unwrap();
                        AgentResponse::Chat { messages, history: Some("file".into()), before: None, truncated: false }
                    }
                    AgentRequest::ChatWatch { enabled, .. } => {
                        let snapshot = (!enabled).then(|| writes.clone());
                        watch_tx.send(snapshot).unwrap();
                        AgentResponse::Done
                    }
                    _ => panic!("입력과 무관한 요청"),
                };
                if let Some(pending) = agent.pending.lock().unwrap().remove(&id) {
                    pending.send(Outcome::Ok(reply)).unwrap();
                }
            }
        });
        let mut flow = h.flow_events.subscribe();
        let message = h.thread_message("demo", &rec.id, "보낼 말".into(), MessageMode::Queue, "test").await.unwrap();
        assert_eq!((message.state, message.input), (DeliveryState::Unknown, Some(MessageInput::Submitted)));
        let mut second = message.clone();
        second.id = "m-other".into();
        second.text = "다른 입력".into();
        h.save_message(&second);
        h.flow(&rec, "message_unknown", Some(second.id.clone()), format!("{} Enter 입력됨", second.id));
        let page = h.inbox("demo", false, false).unwrap();
        let alert = page.items.iter().find(|i| i.summary.contains(&message.id)).unwrap();
        assert_eq!(alert.event, "message not delivered");
        assert!(alert.summary.contains("Enter 입력됨"));
        if queued {
            h.inbox_done("demo", std::slice::from_ref(&alert.id), false, "test").unwrap();
        }
        let limit = Duration::from_secs(1);
        assert_eq!(tokio::time::timeout(limit, watch_rx.recv()).await.unwrap(), Some(None));
        record.send_replace(1);
        h.on_chat_changed("m", "s".into(), "unrelated".into());
        tokio::time::timeout(limit, async { while read_rx.recv().await.unwrap() != 1 {} }).await.unwrap();
        if competing_input {
            conn.request(AgentRequest::Input { session: "s".into(), data: B64("보낼 말".as_bytes().to_vec()) })
                .await
                .unwrap();
        }
        record.send_replace(2);
        h.on_chat_changed("m", "s".into(), "receipt".into());
        let mut writes = vec!["보낼 말".as_bytes().to_vec(), b"\r".to_vec()];
        if competing_input {
            writes.push("보낼 말".as_bytes().to_vec());
        }
        assert_eq!(tokio::time::timeout(limit, watch_rx.recv()).await.unwrap(), Some(Some(writes)));
        let page = h.inbox("demo", true, true).unwrap();
        let updated = page.items.iter().find(|i| i.id == alert.id).unwrap();
        assert_eq!(updated.event, if competing_input { "message not delivered" } else { "message accepted late" });
        assert!(updated.seen);
        assert_eq!(updated.done, queued);
        if !competing_input {
            assert!(updated.summary.contains("늦게 수락 확인"));
            let mut path = h.projects_root().join("demo/inbox");
            if queued {
                path.push("done");
            }
            let file = std::fs::read_to_string(path.join(format!("{}.md", alert.id))).unwrap();
            assert!(file.contains("message accepted late"), "{file}");
        }
        assert_eq!(
            page.items.iter().filter(|i| i.event == "message not delivered" && i.summary.contains("m-other")).count(),
            1
        );
        let accepted = h.db.rec_list("messages", Some("accepted")).unwrap();
        assert_eq!(accepted.len(), usize::from(!competing_input));
        let events: Vec<_> =
            std::iter::from_fn(|| flow.try_recv().ok()).filter(|e| e.kind == "message_accepted_late").collect();
        assert_eq!(events.len(), usize::from(!competing_input));
        if let Some(e) = events.first() {
            assert_eq!(e.evidence.as_deref(), Some(message.id.as_str()));
        }
        fake.abort();
        assert!(fake.await.unwrap_err().is_cancelled());
    }
}

#[test]
fn an_earlier_same_body_can_arrive_in_the_transcript_late() {
    let (h, _lab) = host_with_pane();
    let mut earlier = MessageView {
        id: "m-earlier".into(),
        project: "demo".into(),
        thread: "t-0001".into(),
        mode: MessageMode::Queue,
        state: DeliveryState::Accepted,
        input: Some(MessageInput::Submitted),
        text: "같은\r\n본문".into(),
        created_at_ms: 1,
    };
    h.save_message(&earlier);
    let current = MessageView { id: "m-current".into(), text: "같은\n본문".into(), ..earlier.clone() };
    assert!(h.db.previous_message(&current).unwrap() == PreviousMessage::Accepted);
    earlier.state = DeliveryState::Unknown;
    earlier.input = Some(MessageInput::NotWritten);
    h.save_message(&earlier);
    assert!(h.db.previous_message(&current).unwrap() == PreviousMessage::None);
    earlier.input = Some(MessageInput::EnterUnconfirmed);
    h.save_message(&earlier);
    assert!(h.db.previous_message(&current).unwrap() == PreviousMessage::Unconfirmed);
}

/// 출력 알림만으로 수락하지 않고 실제 화면 변화에 반응해야 한다. 정지 시계로
/// 250ms 관측 간격을 기다리지 않는 것과 원래 paste 간격을 함께 검사한다.
#[tokio::test(start_paused = true)]
async fn unhooked_submission_rechecks_output_without_accepting_an_unchanged_screen() {
    use aaa_proto::{AgentResponse, LinkMsg, Outcome};
    let (h, _tmp) = host_with_pane();
    let (outgoing, mut frames) = aaa_common::conn::frame_channel();
    let conn = crate::AgentConn::new(outgoing, 1);
    h.inner.lock().unwrap().machines.insert(
        "m".into(),
        crate::MachineRt {
            name: "mac-a".into(),
            local: true,
            os: None,
            boot_id: None,
            dev_mode: true,
            conn: Some(conn.clone()),
            last_seen_ms: None,
            health: None,
            health_sent: None,
            features: vec![],
            identity: None,
            agent_pid: None,
            colors: None,
            build: Default::default(),
        },
    );
    let (observed, mut reads) = tokio::sync::mpsc::unbounded_channel();
    let changed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let screen_changed = changed.clone();
    let fake = tokio::spawn(async move {
        while let Some((_, bytes)) = frames.recv().await {
            let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!("요청") };
            let (reply, label) = match body {
                AgentRequest::Screen { .. } => {
                    let screen =
                        if screen_changed.load(std::sync::atomic::Ordering::SeqCst) { "received" } else { "ready>" };
                    (
                        AgentResponse::Screen(aaa_proto::ScreenText {
                            session: "s".into(),
                            cols: 80,
                            rows: 24,
                            lines: lines(screen),
                            cursor_row: 0,
                            cursor_col: 0,
                            cursor_visible: None,
                            ansi: screen.into(),
                        }),
                        "screen",
                    )
                }
                AgentRequest::Input { data, .. } => {
                    (AgentResponse::Done, if data.0 == b"\r" { "enter" } else { "text" })
                }
                _ => panic!("입력과 무관한 요청"),
            };
            conn.pending.lock().unwrap().remove(&id).unwrap().send(Outcome::Ok(reply)).unwrap();
            observed.send((label, tokio::time::Instant::now())).unwrap();
        }
    });
    let submitter = h.clone();
    let submit = tokio::spawn(async move { submitter.submit_checked("m", "s", Some("hello"), None).await });
    let mut typed_at = None;
    let enter_at = loop {
        let (label, at) = reads.recv().await.unwrap();
        if label == "text" {
            typed_at = Some(at);
        }
        if label == "enter" {
            break at;
        }
    };
    assert_eq!(enter_at - typed_at.unwrap(), Duration::from_millis(300));
    let sender = h.inner.lock().unwrap().panes["s"].events.clone();
    // 앞서 읽은 typed 화면 다음에는 Enter 뒤의 동일 화면도 확인한다.
    while reads.recv().await.unwrap().0 != "screen" {}
    sender.send(crate::PaneEvent::State).unwrap();
    assert_eq!(reads.recv().await.unwrap().0, "screen");
    assert!(!submit.is_finished(), "화면이 그대로인 알림을 수락으로 셌다");
    changed.store(true, std::sync::atomic::Ordering::SeqCst);
    sender.send(crate::PaneEvent::Output(0, Arc::new(b"received".to_vec()))).unwrap();
    assert!(submit.await.unwrap().unwrap());
    assert_eq!(tokio::time::Instant::now(), enter_at, "출력 뒤 관측 간격을 기다렸다");
    fake.abort();
}

/// m13의 무반응 PTY는 두 번의 실제 10초 시한을 반복했다. 같은 Host/DB/AgentConn
/// owner에서 원래 시한과 입력·Enter·unknown·수동 재전송·조기 메시지 거부를 검사한다.
#[tokio::test(start_paused = true)]
async fn unknown_brief_keeps_the_accept_deadline_and_never_retypes_without_a_person() {
    use aaa_proto::{AgentResponse, LinkMsg, Outcome, Role, ThreadGroup, ThreadKind};
    let (h, _tmp) = host_with_pane();
    assert_eq!(h.cfg.projects.accept_wait_ms, 10_000);
    h.project_create("demo", Default::default(), "test").unwrap();
    let mut rec = ThreadRec::starting("demo", "mute", "m", "mute", Role::Worker, ThreadKind::Dir, 1);
    rec.id = "t-0001".into();
    rec.pane = Some("s".into());
    rec.status = ThreadStatus::Open;
    h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    let (outgoing, mut frames) = aaa_common::conn::frame_channel();
    let conn = crate::AgentConn::new(outgoing, 1);
    h.inner.lock().unwrap().machines.insert(
        "m".into(),
        crate::MachineRt {
            name: "mac-a".into(),
            local: true,
            os: None,
            boot_id: None,
            dev_mode: true,
            conn: Some(conn.clone()),
            last_seen_ms: None,
            health: None,
            health_sent: None,
            features: vec![],
            identity: None,
            agent_pid: None,
            colors: None,
            build: Default::default(),
        },
    );
    let writes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let captured = writes.clone();
    let (inputs, mut observed) = tokio::sync::mpsc::unbounded_channel();
    let fake = tokio::spawn(async move {
        while let Some((_, bytes)) = frames.recv().await {
            let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!("요청") };
            let reply = match body {
                AgentRequest::Screen { .. } => AgentResponse::Screen(aaa_proto::ScreenText {
                    session: "s".into(),
                    cols: 80,
                    rows: 24,
                    lines: lines("mute>"),
                    cursor_row: 0,
                    cursor_col: 5,
                    cursor_visible: None,
                    ansi: "mute>".into(),
                }),
                AgentRequest::Input { data, .. } => {
                    captured.lock().unwrap().push(data.0.clone());
                    inputs.send((tokio::time::Instant::now(), data.0)).unwrap();
                    AgentResponse::Done
                }
                _ => panic!("brief와 무관한 요청"),
            };
            conn.pending.lock().unwrap().remove(&id).unwrap().send(Outcome::Ok(reply)).unwrap();
        }
    });
    let mut flow = h.flow_events.subscribe();
    h.spawn_brief("demo", &rec.id);
    let (typed_at, text) = observed.recv().await.unwrap();
    let (_, enter) = observed.recv().await.unwrap();
    assert_eq!(text, ".aaa/demo-t-0001/brief.md를 읽고 그대로 하라.".as_bytes());
    assert_eq!(enter, b"\r");
    let deadline = typed_at + Duration::from_millis(h.cfg.projects.accept_wait_ms);
    tokio::time::advance(deadline.duration_since(tokio::time::Instant::now()) - Duration::from_nanos(1)).await;
    tokio::task::yield_now().await;
    assert_eq!(h.load("demo", &rec.id).unwrap().brief, BriefState::Pending, "받음 시한 전에 unknown으로 끝났다");
    tokio::time::advance(Duration::from_nanos(1)).await;
    let event = flow.recv().await.unwrap();
    assert!(tokio::time::Instant::now() <= deadline + Duration::from_millis(500), "받음 시한과 두 관측 간격을 넘겼다");
    assert_eq!(event.kind, "brief_unknown");
    assert!(event.detail.contains("입력창을 읽을 수 없어"));
    let view = h.thread_show("demo", &rec.id).unwrap();
    assert_eq!((view.brief, view.group), (BriefState::Unknown, ThreadGroup::WaitingOnYou));
    tokio::time::advance(Duration::from_secs(60)).await;
    tokio::task::yield_now().await;
    assert_eq!(writes.lock().unwrap().as_slice(), &[text.clone(), enter.clone()]);
    let error = h.thread_brief("demo", &rec.id, "local:cli").await.unwrap_err();
    assert!(error.message.contains("아직 보내지 못했다"));
    assert_eq!(writes.lock().unwrap().as_slice(), &[text.clone(), enter.clone(), text, enter]);
    let error =
        h.thread_message("demo", &rec.id, "MSG-EARLY-1".into(), MessageMode::Queue, "local:cli").await.unwrap_err();
    assert!(error.message.contains("아직 brief를 받지 않았다"));
    assert_eq!(writes.lock().unwrap().len(), 4, "brief 전 메시지가 전송됐다");
    assert!(matches!(flow.try_recv(), Err(tokio::sync::broadcast::error::TryRecvError::Empty)));
    fake.abort();
}

#[tokio::test]
async fn shell_harness_replacement_clears_the_previous_chat_identity() {
    let (h, _tmp) = host_with_pane();
    let id = "019a4c5e-1f2b-7c3d-8e4f-a5b6c7d8e9f0";
    let mut first = codex_event("session_start", 1_000);
    first.harness = "claude".into();
    first.harness_session = Some(id.into());
    first.transcript = Some("/example/projects/session.jsonl".into());
    h.on_harness("m", first);
    assert_eq!(h.pane_agent("s").unwrap().harness_session.as_deref(), Some(id));
    h.on_harness("m", codex_event("session_start", 2_000));
    assert_eq!(h.pane_agent("s").unwrap().harness_session, None);
    assert_eq!(h.inner.lock().unwrap().panes["s"].transcript, None);
    let mut second = codex_event("session_start", 3_000);
    second.harness_session = Some(id.into());
    h.on_harness("m", second);
    h.on_harness("m", codex_event("released", 4_000));
    assert!(h.pane_agent("s").is_none());
    assert_eq!(h.inner.lock().unwrap().panes["s"].transcript, None);
}

/// 옛 agent의 `aaa report` 사건은 버린다: 상태를 만들지도 바꾸지도 않는다(plan §8.578)
#[tokio::test]
async fn old_agent_progress_events_are_dropped() {
    let (h, _tmp) = host_with_pane();
    let mut old = codex_event("progress", 1);
    old.harness = "report".into();
    old.message = Some("Waiting for you".into());
    h.on_harness("m", old.clone());
    assert_eq!(h.pane_agent("s"), None);
    h.on_harness("m", codex_event("idle", 2));
    let before = h.pane_agent("s");
    old.at_ms = 3;
    h.on_harness("m", old);
    assert_eq!(h.pane_agent("s"), before);
}

/// `thread read`는 입력창의 흐린 글(Claude 다음 입력 예측)에 표지를 단다(t-1940). host 화면 사본(replay)에서 읽는 실제 길이다.
#[tokio::test]
async fn thread_read_marks_a_predicted_prompt_in_the_box() {
    use aaa_proto::{Role, Snapshot, ThreadKind};
    let rule = format!("\x1b[38;2;136;136;136m{}\x1b[m", "─".repeat(60));
    for (boxed, want) in [
        ("\u{a0}\x1b[2m바뀐 것을 main에 올려\x1b[m", "❯ [흐린 글·입력 아님] 바뀐 것을 main에 올려"),
        ("\u{a0}바뀐 것을 main에 올려", "❯\u{a0}바뀐 것을 main에 올려"),
    ] {
        let (h, _tmp) = host_with_pane();
        h.project_create("demo", Default::default(), "test").unwrap();
        let mut r = ThreadRec::starting("demo", "읽기", "m", "claude", Role::Worker, ThreadKind::Dir, 1);
        r.id = "t-0001".into();
        r.pane = Some("s".into());
        r.status = ThreadStatus::Open;
        r.brief = BriefState::Delivered;
        h.db.thread_import("demo", &r.id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
        let screen = format!("⏺ 끝났습니다.\r\n\r\n{rule}\r\n❯{boxed}\r\n{rule}\r\n  status");
        h.on_subscribed(
            "s",
            Some(Snapshot {
                compression: None,
                session: "s".into(),
                offset: 0,
                cols: 80,
                rows: 24,
                replay: B64(screen.into_bytes()),
                history_more: false,
            }),
            0,
        );
        for lines in [None, Some(20)] {
            let aaa_proto::FrontResponse::ThreadPane(v) = h.thread_read("demo", "t-0001", lines).await.unwrap() else {
                panic!("ThreadPane 응답이 아니다")
            };
            let text = v.read.unwrap().text;
            assert!(text.lines().any(|l| l == want), "{lines:?}\n{text}");
        }
    }
}

/// thread keys의 글+Enter는 Codex의 paste 판정 창을 넘긴 뒤 제출한다.
/// 가상 시계와 실제 Agent link 경계로 바이트·순서를 본다(실제 시간을 재지 않는다).
#[tokio::test(start_paused = true)]
async fn thread_keys_separates_paste_from_enter() {
    use aaa_common::conn::{FrameRx, spawn_writer};
    use aaa_proto::{AgentResponse, LinkMsg, Role, Snapshot, ThreadKind};
    for (paste, trust_after_text) in [(false, false), (true, false), (true, true)] {
        let (h, _tmp) = host_with_pane();
        h.project_create("demo", Default::default(), "test").unwrap();
        let mut r = ThreadRec::starting("demo", "입력", "m", "codex", Role::Worker, ThreadKind::Dir, 1);
        r.id = "t-0001".into();
        r.pane = Some("s".into());
        r.status = ThreadStatus::Open;
        r.brief = BriefState::Delivered;
        h.db.thread_import("demo", &r.id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
        h.on_subscribed(
            "s",
            Some(Snapshot {
                compression: None,
                session: "s".into(),
                offset: 0,
                cols: 80,
                rows: 24,
                replay: B64(if paste { b"\x1b[?2004h".to_vec() } else { vec![] }),
                history_more: false,
            }),
            0,
        );
        let (writer, reader) = tokio::io::duplex(65536);
        let conn = crate::AgentConn::new(spawn_writer(writer, aaa_proto::MAX_FRAME), 1);
        h.inner.lock().unwrap().machines.insert(
            "m".into(),
            crate::MachineRt {
                name: "mac-a".into(),
                local: true,
                os: None,
                boot_id: None,
                dev_mode: true,
                conn: Some(conn.clone()),
                last_seen_ms: None,
                health: None,
                health_sent: None,
                features: vec![],
                identity: None,
                agent_pid: None,
                colors: None,
                build: Default::default(),
            },
        );
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured = seen.clone();
        let fake = tokio::spawn(async move {
            let mut rx = FrameRx::new(reader, aaa_proto::MAX_FRAME);
            while let Ok(LinkMsg::Req { id, body, .. }) = rx.control::<LinkMsg>().await {
                let reply = match body {
                    AgentRequest::Screen { .. } => {
                        let screen = if trust_after_text && !captured.lock().unwrap().is_empty() {
                            "Trust this folder?\n› 1. Trust and continue\n  2. Open restricted"
                        } else {
                            "› Ready"
                        };
                        AgentResponse::Screen(aaa_proto::ScreenText {
                            session: "s".into(),
                            cols: 80,
                            rows: 24,
                            lines: lines(screen),
                            cursor_row: 0,
                            cursor_col: 0,
                            cursor_visible: None,
                            ansi: screen.into(),
                        })
                    }
                    AgentRequest::Input { data, .. } => {
                        captured.lock().unwrap().push((tokio::time::Instant::now(), data.0));
                        AgentResponse::Done
                    }
                    _ => AgentResponse::Done,
                };
                if let Some(tx) = conn.pending.lock().unwrap().remove(&id) {
                    tx.send(aaa_proto::Outcome::Ok(reply)).unwrap();
                }
            }
        });
        let result = h.thread_keys("demo", &r.id, &["enter".into()], Some("이어서 계속하라".into()), "test").await;
        fake.abort();
        let got = seen.lock().unwrap();
        if trust_after_text {
            assert!(result.unwrap_err().message.contains("trust_screen"));
            assert_eq!(got.len(), 1, "치는 동안 뜬 신뢰 창에 Enter를 보내면 안 된다");
            continue;
        }
        result.unwrap();
        assert_eq!(got.len(), 2);
        assert!(got[1].0.duration_since(got[0].0) >= Duration::from_millis(300), "Enter가 paste 판정 창 안에 갔다");
        let expected = if paste { "\x1b[200~이어서 계속하라\x1b[201~" } else { "이어서 계속하라" };
        assert_eq!(got[0].1, expected.as_bytes());
        assert_eq!(got[1].1, b"\r");
    }
}

/// 실제 메시지·Next 전송 owner를 통과한다. 가짜 Codex는 입력 받음 뒤 잠깐 idle 화면을 낸다.
/// 카드 없는 확인 필요 보고는 답이 들어가면 끝나고 되살아나지 않으며, 새 보고·실제 질문은 숨기지 않는다.
#[tokio::test]
async fn codex_message_and_next_end_the_wait_of_an_acked_report() {
    use aaa_common::conn::{FrameRx, spawn_writer};
    use aaa_proto::{AgentResponse, LinkMsg, Role, ThreadGroup, ThreadKind};
    for hooked in [false, true] {
        for next in [false, true] {
            let (h, _tmp) = host_with_pane();
            h.project_create("demo", Default::default(), "test").unwrap();
            let mut r = ThreadRec::starting("demo", "시험", "m", "codex", Role::Worker, ThreadKind::Dir, 1);
            r.id = "t-0001".into();
            r.pane = Some("s".into());
            r.status = ThreadStatus::Open;
            r.brief = BriefState::Delivered;
            r.next = vec!["다음 작업".into()];
            let report = "[확인 필요] 장비를 켠다\n\n## Next\n- 다음 작업\n";
            let dir = h.project_dir("demo").unwrap().join("threads");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("t-0001.md"), report).unwrap();
            r.report_hash = Some(hex::encode(<sha2::Sha256 as sha2::Digest>::digest(report)));
            r.acked_hash = r.report_hash.clone();
            r.report_changed_ms = Some(1);
            h.db.thread_import("demo", &r.id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
            h.on_harness("m", codex_event("idle", 1));
            let view = h.thread_view(&r);
            assert_eq!((view.group, view.user_wait), (ThreadGroup::WaitingOnYou, Some(aaa_proto::UserWait::Report)));

            let (writer, reader) = tokio::io::duplex(65536);
            let conn = crate::AgentConn::new(spawn_writer(writer, aaa_proto::MAX_FRAME), 1);
            h.inner.lock().unwrap().machines.insert(
                "m".into(),
                crate::MachineRt {
                    name: "mac-a".into(),
                    local: true,
                    os: None,
                    boot_id: None,
                    dev_mode: true,
                    conn: Some(conn.clone()),
                    last_seen_ms: None,
                    health: None,
                    health_sent: None,
                    features: vec![],
                    identity: None,
                    agent_pid: None,
                    colors: None,
                    build: Default::default(),
                },
            );
            let fake_host = h.clone();
            let fake = tokio::spawn(async move {
                let mut rx = FrameRx::new(reader, aaa_proto::MAX_FRAME);
                let mut screen = "› Ask Codex to do anything\n? for shortcuts".to_string();
                while let Ok(LinkMsg::Req { id, body, .. }) = rx.control::<LinkMsg>().await {
                    let reply = match body {
                        AgentRequest::Screen { .. } => AgentResponse::Screen(aaa_proto::ScreenText {
                            session: "s".into(),
                            cols: 80,
                            rows: 24,
                            lines: lines(&screen),
                            cursor_row: 0,
                            cursor_col: 0,
                            cursor_visible: None,
                            ansi: screen.clone(),
                        }),
                        AgentRequest::Input { data, .. } => {
                            if data.0 == b"\r" {
                                if hooked {
                                    fake_host.on_harness("m", codex_event("prompt_submit", 3));
                                }
                                // 감지의 working이 받음 신호다. 곧바로 idle로 돌아온 중간 화면도 처리한다.
                                fake_host.on_harness("m", codex_event("working", 4));
                                fake_host.on_harness("m", codex_event("idle", 5));
                            } else {
                                screen = format!("› {}\n? for shortcuts", String::from_utf8_lossy(&data.0));
                            }
                            AgentResponse::Done
                        }
                        _ => AgentResponse::Done,
                    };
                    if let Some(tx) = conn.pending.lock().unwrap().remove(&id) {
                        tx.send(aaa_proto::Outcome::Ok(reply)).unwrap();
                    }
                }
            });
            if next {
                let response = h.thread_next("demo", &r.id, Some(1), None, "test").await.unwrap();
                assert!(
                    matches!(response, aaa_proto::FrontResponse::Next { message: Some(m), .. } if m.state == DeliveryState::Accepted)
                );
            } else {
                let message = h.thread_message("demo", &r.id, "계속".into(), MessageMode::Queue, "test").await.unwrap();
                assert_eq!(message.state, DeliveryState::Accepted);
            }
            assert_ne!(h.thread_view(&r).group, ThreadGroup::WaitingOnYou, "hook={hooked}, Next={next}: 중간 idle");
            // 보고 확인 task가 끝나야 thread_pass가 이 thread를 셈한다. 완료 알림을 기다린다.
            tokio::time::timeout(Duration::from_secs(5), async {
                while h.report_refresh.lock().unwrap().contains_key("demo/t-0001") {
                    h.tick_wake.notified().await;
                }
            })
            .await
            .expect("보고 확인 완료");
            h.thread_pass("demo");
            assert_eq!(h.load("demo", &r.id).unwrap().last_group, Some(ThreadGroup::Idle));
            assert!(
                !h.db
                    .inbox_list(Some("demo"), false)
                    .unwrap()
                    .iter()
                    .any(|i| i.item_kind == "thread-state" && i.event == "waiting on you")
            );
            h.on_harness("m", codex_event("working", 6));
            assert_eq!(h.thread_view(&r).group, ThreadGroup::Working);
            // 그 뒤 새로 낸 확인 필요 보고는 다시 보인다.
            h.on_harness("m", codex_event("idle", 8));
            assert_ne!(h.thread_view(&r).group, ThreadGroup::WaitingOnYou);
            r.report_changed_ms = Some(aaa_common::util::now_ms() + 60_000);
            assert_eq!(h.thread_view(&r).group, ThreadGroup::WaitingOnYou);
            h.on_harness("m", codex_event("question", 9));
            assert!(h.open_question_of("s").is_some());
            fake.abort();
        }
    }
}

/// 계획 사건(agent plan.rs, 차이 목록 S5)은 계획·배경 수만 바꾸고 상태는 그대로 둔다. harness가 끝나면 배경 수는 지운다
#[tokio::test]
async fn plan_events_set_counts_without_changing_the_activity() {
    let (h, _t) = host_with_pane();
    let ev = |kind: &str, at_ms, plan: Option<aaa_proto::PlanSummary>, background| HarnessEvent {
        session: "s".into(),
        harness: "claude".into(),
        kind: kind.into(),
        harness_session: None,
        message: None,
        question_kind: None,
        at_ms,
        transcript: None,
        plan,
        background,
        context: None,
        model_observation: None,
        codex_speed: None,
        provider_turn: None,
        turn_reply: None,
    };
    h.on_harness("m", ev("working", 1_000, None, None));
    let plan = aaa_proto::PlanSummary { done: 1, total: 3, current: Some("고치는 중".into()) };
    // 컨텍스트 사용량도 같은 사건으로 온다(plan §8.321)
    let context = aaa_proto::ContextUsage { used: 43_922, window: Some(200_000), percent: Some(22), compaction: None };
    let model = aaa_proto::ModelObservation {
        model: "gpt-6-astra".into(),
        effort: Some("high".into()),
        at_ms: 2_000,
        speed: None,
    };
    h.on_harness(
        "m",
        HarnessEvent {
            context: Some(context.clone()),
            model_observation: Some(model.clone()),
            codex_speed: None,
            provider_turn: None,
            turn_reply: None,
            ..ev("plan", 2_000, Some(plan.clone()), Some(2))
        },
    );
    let a = h.pane_agent("s").unwrap();
    assert_eq!(
        (a.activity, a.since_ms, a.plan, a.background, a.context),
        (AgentActivity::Working, 1_000, Some(plan.clone()), Some(2), Some(context.clone()))
    );
    // 다른 상태 사건은 계획·컨텍스트를 지우지 않는다
    h.on_harness("m", ev("idle", 3_000, None, None));
    let a = h.pane_agent("s").unwrap();
    assert_eq!(a.model_observation, Some(model.clone()));
    assert_eq!(
        (a.activity, a.plan.as_ref(), a.background, a.context.as_ref()),
        (AgentActivity::Idle, Some(&plan), Some(2), Some(&context))
    );
    // harness가 끝나면 배경 작업과 그 세션의 컨텍스트가 지워진다
    h.on_harness("m", ev("exited", 4_000, None, None));
    let a = h.pane_agent("s").unwrap();
    assert_eq!((a.plan.as_ref(), a.background, a.context), (Some(&plan), None, None));
    // 계획이 없어졌다는 사건
    h.on_harness("m", ev("plan", 5_000, None, None));
    assert_eq!(h.pane_agent("s").unwrap().plan, None);
    assert_eq!(h.pane_agent("s").unwrap().model_observation, None);
    h.on_harness("m", HarnessEvent { model_observation: Some(model), ..ev("plan", 6_000, None, None) });
    h.on_harness("m", ev("session_start", 7_000, None, None));
    assert_eq!(h.pane_agent("s").unwrap().model_observation, None);
}

/// 답한 확인창 뒤 늦게 온 질문 사건은 그 질문을 다시 열지 않는다(t-0333 m13 사건 16·plan §8.99: 부하에서
/// PermissionRequest → 답 → 1.3초 뒤 Notification `permission_prompt`). 막힘이 끝난 뒤(작업 중: 화면 감지나 옛 agent의
/// PostToolUse·PreToolUse)의 질문 사건은 다음 확인창의 새 질문이다.
#[tokio::test]
async fn a_late_question_event_does_not_reopen_the_answered_question() {
    let (h, _t) = host_with_pane();
    let ev = |kind: &str, at_ms| HarnessEvent {
        session: "s".into(),
        harness: "claude".into(),
        kind: kind.into(),
        harness_session: None,
        message: Some("Bash make test".into()),
        question_kind: Some("permission".into()),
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
    h.on_harness("m", ev("question", 1_000));
    let mut q = h.open_question_of("s").expect("질문");
    // 답의 마지막 걸음(`answer`: 키를 보낸 뒤 Answered로 적는다)
    q.state = QuestionState::Answered;
    q.answer = Some("yes".into());
    h.save_question(&q);
    h.on_harness("m", ev("question", 2_300));
    assert_eq!(h.open_question_of("s").map(|x| x.id), None, "답한 질문을 다시 열었다");
    assert_eq!(h.questions(true).len(), 1);
    h.on_harness("m", ev("working", 3_000));
    h.on_harness("m", ev("question", 4_000));
    let again = h.open_question_of("s").expect("다음 확인창의 질문");
    assert_ne!(again.id, q.id);
}

/// brief 화면 읽기 → 실제 답 저장 → 첫 감지 Question → Idle을 직접 순서대로 처리한다.
/// 감지 사건이 먼저 온 기존 회귀와 달리, 답할 때 host 상태는 아직 Idle이다.
#[tokio::test]
async fn a_late_first_trust_observation_keeps_the_answered_brief_question() {
    use aaa_proto::{AgentResponse, LinkMsg, Role, ThreadKind};

    for anew in [false, true] {
        let (h, _tmp) = host_with_pane();
        h.project_create("demo", Default::default(), "test").unwrap();
        let mut r = ThreadRec::starting("demo", "시험", "m", "claude", Role::Worker, ThreadKind::Dir, 1);
        r.id = "t-0001".into();
        r.pane = Some("s".into());
        r.status = ThreadStatus::Open;
        h.db.thread_import("demo", &r.id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
        h.on_harness("m", codex_event("idle", 1_000));

        let screen =
            "Quick safety check: Do you trust the files in this folder?\n❯ 1. Yes\n  2. No, exit\nEnter to confirm";
        let (outgoing, mut frames) = aaa_common::conn::frame_channel();
        let conn = crate::AgentConn::new(outgoing, 1);
        h.inner.lock().unwrap().machines.insert(
            "m".into(),
            crate::MachineRt {
                name: "mac-a".into(),
                local: true,
                os: None,
                boot_id: None,
                dev_mode: true,
                conn: Some(conn.clone()),
                last_seen_ms: None,
                health: None,
                health_sent: None,
                features: if anew { vec!["ask_anew.v1".into()] } else { vec![] },
                identity: None,
                agent_pid: None,
                colors: None,
                build: Default::default(),
            },
        );
        let fake = tokio::spawn(async move {
            while let Some((_, bytes)) = frames.recv().await {
                let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!("요청") };
                let reply = match body {
                    AgentRequest::Screen { .. } => AgentResponse::Screen(aaa_proto::ScreenText {
                        session: "s".into(),
                        cols: 80,
                        rows: 24,
                        lines: lines(screen),
                        cursor_row: 0,
                        cursor_col: 0,
                        cursor_visible: None,
                        ansi: screen.into(),
                    }),
                    AgentRequest::Input { data, .. } => {
                        assert_eq!(data.0, b"\r");
                        AgentResponse::Done
                    }
                    other => panic!("예상 밖 요청: {other:?}"),
                };
                conn.pending.lock().unwrap().remove(&id).unwrap().send(aaa_proto::Outcome::Ok(reply)).unwrap();
            }
        });

        let error = h.thread_brief("demo", &r.id, "test").await.unwrap_err();
        assert!(error.message.contains("확인창에 답을 기다린다"), "{error:?}");
        let q = h.open_question_of("s").expect("brief가 연 신뢰 질문");
        assert_eq!(q.question_kind, "trust");
        let answered = h.answer(&q.id, "yes", "test").await.unwrap();
        assert_eq!(answered.state, QuestionState::Answered);
        assert_eq!(h.pane_agent("s").unwrap().activity, AgentActivity::Idle);

        let observed = HarnessEvent {
            harness: "claude".into(),
            question_kind: Some(q.question_kind.clone()),
            message: Some(q.text.clone()),
            ..codex_event("question", 2_000)
        };
        h.on_harness("m", observed.clone());
        assert!(h.open_question_of("s").is_none(), "첫 관측이 답한 질문을 다시 열었다: anew={anew}");
        h.on_harness("m", codex_event("idle", 3_000));
        let saved = h.questions(true);
        assert_eq!(saved.len(), 1, "Idle이 중복 질문을 Gone으로 숨기면 안 된다: {saved:?}");
        assert_eq!(
            (saved[0].id.as_str(), saved[0].state, saved[0].answer.as_deref()),
            (q.id.as_str(), QuestionState::Answered, Some("yes"))
        );

        // 같은 본문도 막힘이 끝난 뒤 다시 나타나면 다음 질문이다.
        h.on_harness("m", HarnessEvent { at_ms: 4_000, ..observed.clone() });
        let next = h.open_question_of("s").unwrap();
        assert_ne!(next.id, q.id);
        h.answer(&next.id, "yes", "test").await.unwrap();
        // 이미 관측한 막힘은 원래 계약대로: 새 agent의 재질문은 열고 옛 중복 사건은 묶는다.
        h.on_harness("m", HarnessEvent { at_ms: 5_000, ..observed });
        assert_eq!(h.open_question_of("s").is_some(), anew);
        fake.abort();
        assert!(fake.await.unwrap_err().is_cancelled());
    }
}

/// 첫 감지가 다른 창이면 앞 신뢰 답으로 가리지 않는다. 그 새 질문의 답 전 중복도 열린 질문 하나다.
#[tokio::test]
async fn a_different_first_observation_is_not_an_answered_screen_question() {
    for (kind, text) in [("permission", "Do you want to proceed?"), ("trust", "Do you trust another folder?")] {
        let (h, _tmp) = host_with_pane();
        h.on_harness("m", codex_event("idle", 1_000));
        let mut trust = h.ask("s", "trust", "Do you trust the files in this folder?".into());
        trust.state = QuestionState::Answered;
        trust.answer = Some("yes".into());
        h.save_question(&trust);
        let ev = HarnessEvent {
            question_kind: Some(kind.into()),
            message: Some(text.into()),
            ..codex_event("question", 2_000)
        };
        h.on_harness("m", ev.clone());
        let next = h.open_question_of("s").expect("다른 첫 질문은 열린다");
        assert_ne!(next.id, trust.id);
        assert_eq!((next.question_kind.as_str(), next.text.as_str()), (kind, text));
        h.on_harness("m", HarnessEvent { at_ms: 3_000, ..ev });
        assert_eq!(h.open_question_of("s").unwrap().id, next.id);
        assert_eq!(h.questions(true).len(), 2);
    }
}

/// 대화 정리(plan §8.309): 화면 감지의 `compacting`은 작업 중이고 정리 표지를 단다. 같은 작업 중이라 상태가 된 때(목록 차례)는
/// 그대로다. 다음 상태 사건(작업 중·쉼)이 오면 표지를 지운다. 정리 중에는 대기 메시지 「지금 보내기」를 하지 않는다
#[tokio::test]
async fn compacting_is_working_with_a_marker_until_the_next_state() {
    let (h, _t) = host_with_pane();
    let state = |h: &Arc<Host>| h.pane_agent("s").map(|a| (a.activity, a.compacting, a.since_ms));
    h.on_harness("m", codex_event("working", 1_000));
    h.on_harness("m", codex_event("compacting", 2_000));
    assert_eq!(state(&h), Some((AgentActivity::Working, true, 1_000)));
    assert_eq!(h.steer_queued_data("s", "t"), Err(aaa_proto::SteerRefusal::Compacting));
    h.on_harness("m", codex_event("working", 3_000));
    assert_eq!(state(&h), Some((AgentActivity::Working, false, 1_000)));
    h.on_harness("m", codex_event("compacting", 4_000));
    h.on_harness("m", codex_event("idle", 5_000));
    assert_eq!(state(&h), Some((AgentActivity::Idle, false, 5_000)));
}

/// 같은 ms에 잇달아 만든 ID도 다르다(전에는 ULID 시각 부분이라 같아져 둘째 질문·메시지가 첫째 기록을 덮었다)
#[test]
fn ids_made_in_the_same_millisecond_differ() {
    let ids: std::collections::HashSet<String> = (0..1000).map(|_| short_id("q")).collect();
    assert_eq!(ids.len(), 1000);
}
/// host는 파일을 읽지 않는다. Reader의 같은 pane 권한/커서 중계와 구 agent 기능 경계를 소유한다.
#[tokio::test(start_paused = true)]
async fn chat_pages_relay_boundaries_without_reinterpreting_them_and_gate_old_agents() {
    use aaa_common::conn::{FrameRx, spawn_writer};
    use aaa_proto::{AgentResponse, ChatMessage, ChatRole, FrontRequest, FrontResponse, LinkMsg};
    let (h, _tmp) = host_with_pane();
    let (writer, reader) = tokio::io::duplex(65536);
    let conn = crate::AgentConn::new(spawn_writer(writer, aaa_proto::MAX_FRAME), 1);
    h.inner.lock().unwrap().machines.insert(
        "m".into(),
        crate::MachineRt {
            name: "mac-a".into(),
            local: true,
            os: None,
            boot_id: None,
            dev_mode: true,
            conn: Some(conn.clone()),
            last_seen_ms: None,
            health: None,
            health_sent: None,
            features: vec![],
            identity: None,
            agent_pid: None,
            colors: None,
            build: Default::default(),
        },
    );
    h.on_harness("m", codex_event("idle", 1));
    let denied = h
        .call(
            crate::DeviceRole::Reader,
            "test",
            FrontRequest::PaneChat {
                pane: "s".into(),
                thinking: false,
                compact: false,
                commands: false,
                before: Some("older".into()),
            },
        )
        .await
        .unwrap_err();
    assert_eq!(denied.code, ErrorCode::UnsupportedVersion);
    let fake = tokio::spawn(async move {
        let mut rx = FrameRx::new(reader, aaa_proto::MAX_FRAME);
        for (asked, cursor, history, text) in [
            (None, None, None, "옛 agent"),
            (None, Some("boundary"), Some("file"), "최신 쪽"),
            (Some("boundary"), None, Some("file"), "첫 쪽"),
            (None, Some("grown-boundary"), Some("file"), "파일이 자람"),
        ] {
            let LinkMsg::Req { id, body: AgentRequest::Chat { before, harness, compact, commands, .. }, .. } =
                rx.control::<LinkMsg>().await.unwrap()
            else {
                panic!("chat 요청이 아니다")
            };
            assert_eq!(harness, "codex");
            // 정리된 자리는 그것을 청한 front에만 싣는다(옛 front는 모르는 role로 답을 읽지 못한다)
            assert!(compact);
            // 명령 줄(plan §8.323)도 청한 front에만
            assert!(commands);
            assert_eq!(before.as_deref(), asked);
            let message = |text: &str| ChatMessage {
                id: history.map(|_| text.into()),
                role: ChatRole::Assistant,
                text: text.into(),
                pending: false,
                receipt: None,
            };
            let reply = AgentResponse::Chat {
                messages: vec![message(text), message(crate::guide::IDLE_AUDIT_NO_REPLY)],
                truncated: cursor.is_some(),
                before: cursor.map(str::to_string),
                history: history.map(str::to_string),
            };
            conn.pending.lock().unwrap().remove(&id).unwrap().send(aaa_proto::Outcome::Ok(reply)).unwrap();
        }
    });
    for (index, (before, expected_cursor, expected_text)) in [
        (None, None, "옛 agent"),
        (None, Some("boundary"), "최신 쪽"),
        (Some("boundary"), None, "첫 쪽"),
        (None, Some("grown-boundary"), "파일이 자람"),
    ]
    .into_iter()
    .enumerate()
    {
        if index == 1 {
            let mut inner = h.inner.lock().unwrap();
            inner.machines.get_mut("m").unwrap().features.push("chat_pages.v1".into());
            inner.panes.get_mut("s").unwrap().info.role = Some(aaa_proto::Role::Coordinator);
        }
        let response = h
            .call(
                crate::DeviceRole::Reader,
                "test",
                FrontRequest::PaneChat {
                    pane: "s".into(),
                    thinking: false,
                    compact: true,
                    commands: true,
                    before: before.map(str::to_string),
                },
            )
            .await
            .unwrap();
        let FrontResponse::Chat(view) = response else { panic!("chat 응답이 아니다") };
        assert_eq!(view.before.as_deref(), expected_cursor);
        assert_eq!(view.messages[0].text, expected_text);
        if index == 0 {
            assert_eq!(view.messages[1].text, crate::guide::IDLE_AUDIT_NO_REPLY);
        } else {
            assert_eq!(view.messages.len(), 1, "coordinator 대화는 단독 종료 표지를 생략한다");
        }
        assert_eq!(view.truncated, expected_cursor.is_some());
        assert_eq!(view.history.as_deref(), if index == 0 { None } else { Some("file") });
    }
    fake.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn agy_waits_for_the_complete_draft_and_sends_at_most_one_enter() {
    use aaa_proto::{AgentResponse, LinkMsg, Outcome};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Scroll,
        Segmented,
        Collapsed,
        Confirm,
        Manual,
        AlreadySent,
        BeforePasteConfirm,
        NoOverlap,
        Reflow,
        ReflowMismatch,
        ReflowConfirm,
        ReflowManual,
    }
    let short = "첫 줄\n둘째 줄\n셋째 줄\n    끝";
    let long = "첫 줄\n둘째 줄\n셋째 줄\n\n다섯째 줄\n여섯째 줄\n일곱째 줄\n    여덟째 줄\n아홉째 줄\n끝";
    for case in [
        Case::Scroll,
        Case::Segmented,
        Case::Collapsed,
        Case::Confirm,
        Case::Manual,
        Case::AlreadySent,
        Case::BeforePasteConfirm,
        Case::NoOverlap,
        Case::Reflow,
        Case::ReflowMismatch,
        Case::ReflowConfirm,
        Case::ReflowManual,
    ] {
        let message = if matches!(case, Case::Segmented | Case::Collapsed) { long } else { short };
        let submit = matches!(case, Case::Scroll | Case::Segmented | Case::Reflow);
        let reflow = matches!(case, Case::Reflow | Case::ReflowMismatch | Case::ReflowConfirm | Case::ReflowManual);
        let (h, _lab) = host_with_pane();
        agy_test_pane(&h, "idle");
        let (outgoing, mut frames) = aaa_common::conn::frame_channel();
        let conn = crate::AgentConn::new(outgoing, 1);
        submission_machine(&h, conn.clone(), "macos", vec![]);
        let agent = h.clone();
        let fake = tokio::spawn(async move {
            let mut writes = vec![];
            let mut redraws = 0;
            let mut before_paste = 0;
            let mut tail_pending = true;
            let reflowed_head = || agy_test_screen("첫 줄\n  둘째\n  줄\n  셋째 줄\n  ↓ 1 more line", true);
            while let Some((_, bytes)) = frames.recv().await {
                let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!("요청") };
                let reply = match body {
                    AgentRequest::Screen { .. } => {
                        let page = match writes.as_slice() {
                            [] => {
                                before_paste += 1;
                                if case == Case::BeforePasteConfirm && before_paste > 1 {
                                    "명령을 승인할까요?\n↑/↓ Navigate · enter Confirm".into()
                                } else {
                                    agy_test_screen("Plan mode: research & plan only (shift+tab to cycle)", false)
                                }
                            }
                            [_] if case == Case::AlreadySent => {
                                format!("> {message}\n모델 응답 완료\n{}", agy_test_screen("", false))
                            }
                            [_] if case == Case::Collapsed => agy_test_screen("[Pasted text #1 +10 lines]", true),
                            [_] if case == Case::Segmented => agy_test_screen(&message.replace('\n', "\n  "), true),
                            [_] if reflow => agy_test_screen("↑ 1 more line\n  둘째 줄\n  셋째 줄\n      끝", true),
                            [_] if case == Case::NoOverlap => {
                                agy_test_screen("↑ 2 more lines\n  셋째 줄\n      끝", true)
                            }
                            [_] if case == Case::Confirm => {
                                format!(
                                    "> {message}\n모델 응답 완료\n{}\n명령을 승인할까요?\n↑/↓ Navigate · enter Confirm",
                                    agy_test_screen("사용자가 직접 쓴 초안", true)
                                )
                            }
                            [_] if redraws == 0 => {
                                redraws += 1;
                                "agy가 화면을 다시 그리는 중".to_owned()
                            }
                            [_] if redraws == 1 => {
                                redraws += 1;
                                agy_test_screen("첫 줄", true)
                            }
                            [_] if redraws == 2 => {
                                redraws += 1;
                                agy_test_activity(&agent, "working", 2);
                                agy_test_screen("첫 줄", true)
                            }
                            [_] if redraws == 3 => {
                                redraws += 1;
                                agy_test_activity(&agent, "idle", 3);
                                agy_test_screen("↑ 1 more line\n  둘째 줄\n  셋째 줄\n      끝", true)
                            }
                            [_] => agy_test_screen("↑ 1 more line\n  둘째 줄\n  셋째 줄\n      끝", true),
                            [_, _] if reflow => reflowed_head(),
                            [_, _, _] if case == Case::ReflowConfirm => {
                                "명령을 승인할까요?\n↑/↓ Navigate · enter Confirm".into()
                            }
                            [_, _, _] if reflow && tail_pending => {
                                // 이동 키 수신과 화면 갱신은 별개다. 이전 화면을 한 번 더 돌려준다.
                                tail_pending = false;
                                reflowed_head()
                            }
                            [_, _, _] if reflow => {
                                if case == Case::ReflowManual {
                                    // 마지막으로 필요한 끝부분을 읽는 동안 사용자의 입력을 먼저 등록한다.
                                    let other = conn.clone();
                                    let manual = tokio::spawn(async move {
                                        other
                                            .request(AgentRequest::Input {
                                                session: "s".into(),
                                                data: B64(b"x".to_vec()),
                                            })
                                            .await
                                            .unwrap()
                                    });
                                    let (_, bytes) = frames.recv().await.unwrap();
                                    let LinkMsg::Req { id, body: AgentRequest::Input { data, .. }, .. } =
                                        serde_json::from_slice(&bytes).unwrap()
                                    else {
                                        panic!("직접 입력 요청이 아니다");
                                    };
                                    assert_eq!(data.0, b"x");
                                    conn.pending
                                        .lock()
                                        .unwrap()
                                        .remove(&id)
                                        .unwrap()
                                        .send(Outcome::Ok(AgentResponse::Done))
                                        .unwrap();
                                    manual.await.unwrap();
                                }
                                let end = if case == Case::ReflowMismatch { "다른 끝" } else { "끝" };
                                agy_test_screen(&format!("↑ 2 more lines\n  줄\n  셋째 줄\n      {end}"), true)
                            }
                            [_, key] if case == Case::NoOverlap && key == b"\x1b[1;5H" => {
                                agy_test_screen("첫 줄\n  둘째 줄\n  ↓ 2 more lines", true)
                            }
                            [_, key] if key == b"\x1b[1;5H" => {
                                agy_test_screen("첫 줄\n  둘째 줄\n  셋째 줄\n  ↓ 1 more line", true)
                            }
                            _ => agy_test_screen("", false),
                        };
                        AgentResponse::Screen(agy_test_snapshot(page))
                    }
                    AgentRequest::Input { data, .. } => {
                        assert_ne!(case, Case::BeforePasteConfirm, "확인창에 입력했다");
                        if reflow {
                            let paste = format!("\x1b[200~{message}\x1b[201~");
                            // 끝부분 위치가 바뀌면 Ctrl+End로 새 끝을 읽는다. 겹친 행과 전체 원문이 맞으면 Enter 한 번이다.
                            let expected: &[&[u8]] = if submit {
                                &[paste.as_bytes(), b"\x1b[1;5H", b"\x1b[1;5F", b"\r"]
                            } else {
                                &[paste.as_bytes(), b"\x1b[1;5H", b"\x1b[1;5F"]
                            };
                            assert_eq!(Some(data.0.as_slice()), expected.get(writes.len()).copied(), "{case:?}");
                        }
                        if case == Case::Segmented && writes.is_empty() {
                            let paste = std::str::from_utf8(&data.0).unwrap();
                            let paste = paste.strip_prefix("\x1b[200~").unwrap().strip_suffix("\x1b[201~").unwrap();
                            let parts: Vec<_> = paste.split("\x1b[201~\x1b[200~").collect();
                            assert_eq!(parts.len(), 2);
                            assert!(parts[1].starts_with('\n'));
                            assert_eq!(parts.concat(), message);
                        }
                        if data.0 == b"\r" {
                            assert!(submit && writes.iter().all(|w| w != b"\r"), "{case:?}에 Enter를 더 보냈다");
                            agy_test_activity(&agent, "working", 4);
                        }
                        if case == Case::Manual && writes.is_empty() {
                            let other = conn.clone();
                            tokio::spawn(async move {
                                other
                                    .request(AgentRequest::Input {
                                        session: "s".into(),
                                        data: B64(b"manual\r".to_vec()),
                                    })
                                    .await
                                    .unwrap();
                            });
                        }
                        writes.push(data.0);
                        AgentResponse::Done
                    }
                    _ => AgentResponse::Done,
                };
                if let Some(tx) = conn.pending.lock().unwrap().remove(&id) {
                    tx.send(Outcome::Ok(reply)).unwrap();
                }
            }
            writes
        });
        let mut sub = Submission::new("fixture");
        let sent = h.submit_traced("m", "s", Some(message), None, &mut sub).await;
        let events = h.db.input_events(Some("s"), None, 0).unwrap();
        let reasons: &[&str] = match case {
            Case::Scroll => &["prompt_unreadable", "body_mismatch", "activity_changed", "joined_match"],
            Case::Segmented => &["full_match"],
            Case::Collapsed => &["collapsed_preview"],
            Case::Confirm => &["modal"],
            Case::Manual => &[],
            Case::AlreadySent => &["empty_editor"],
            Case::BeforePasteConfirm => &["before_paste"],
            Case::NoOverlap => &["no_overlap"],
            Case::Reflow => &["range_changed", "joined_match"],
            Case::ReflowMismatch => &["range_changed", "body_mismatch"],
            Case::ReflowConfirm => &["range_changed", "modal"],
            Case::ReflowManual => &["range_changed", "joined_match"],
        };
        for reason in reasons {
            assert!(
                events.iter().any(|e| e.detail.split_whitespace().next() == Some(&format!("result={reason}"))),
                "{case:?}: {reason}"
            );
        }
        assert!(events.iter().all(|e| !e.detail.contains("첫 줄") && !e.detail.contains("Plan mode")));
        assert_eq!(events.iter().filter(|e| e.event == "enter_written").count(), usize::from(submit));
        if submit {
            assert!(sent.as_ref().is_ok_and(|ok| *ok), "{}", sent.err().map_or(String::new(), |e| e.msg));
            assert_eq!(sub.input, MessageInput::Submitted);
        } else {
            assert!(sent.is_err());
            assert_eq!(
                sub.input,
                if case == Case::BeforePasteConfirm { MessageInput::NotWritten } else { MessageInput::DraftWritten }
            );
        }
        fake.abort();
    }
}

/// agy 1.6.4는 붙인 줄이 화면 높이의 절반을 넘으면 접는다(t-3449 실측: 10행 5줄, 14행 7줄, 24행 12줄까지 펼친다).
#[test]
fn agy_paste_segments_stay_below_the_fold_limit_of_the_screen() {
    let modes = aaa_vt::KeyModes { bracketed_paste: true, ..Default::default() };
    let text = (0..30).map(|i| format!("줄 {i}")).collect::<Vec<_>>().join("\n");
    for (screen_rows, lines) in [(10, 5), (14, 7), (16, 8), (24, 8), (60, 8)] {
        let paste = String::from_utf8(super::input::agy_segmented_paste(&modes, &text, screen_rows).unwrap()).unwrap();
        let paste = paste.strip_prefix("\x1b[200~").unwrap().strip_suffix("\x1b[201~").unwrap();
        let parts: Vec<_> = paste.split("\x1b[201~\x1b[200~").collect();
        assert_eq!(parts.concat(), text);
        assert_eq!(parts.iter().map(|part| part.split('\n').count()).max(), Some(lines), "{screen_rows}행");
    }
}

/// 실제 agy 1.5.32 편집기의 이동(t-3077 PTY 확인): Ctrl+Home·Ctrl+End는 양끝, Down은 화면 행 하나씩 내려가며
/// 커서가 보이는 마지막 행을 넘을 때만 창이 따라 내려간다. 마지막 행에서는 더 내려가지 않는다.
struct FakeAgyEditor {
    rows: Vec<String>,
    visible: usize,
    top: usize,
    cursor: usize,
}

impl FakeAgyEditor {
    fn pasted(rows: Vec<String>, visible: usize) -> Self {
        let last = rows.len() - 1;
        Self { top: rows.len() - visible, cursor: last, rows, visible }
    }

    fn key(&mut self, data: &[u8]) {
        let last = self.rows.len() - 1;
        match data {
            b"\x1b[1;5H" => (self.cursor, self.top) = (0, 0),
            b"\x1b[1;5F" => (self.cursor, self.top) = (last, self.rows.len() - self.visible),
            _ => {
                assert!(!data.is_empty() && data.chunks(3).all(|key| key == b"\x1b[B"), "이동 키가 아니다: {data:?}");
                for _ in 0..data.len() / 3 {
                    self.cursor = (self.cursor + 1).min(last);
                    if self.cursor >= self.top + self.visible {
                        self.top = self.cursor + 1 - self.visible;
                    }
                }
            }
        }
    }

    fn screen(&self) -> aaa_proto::ScreenText {
        let below = self.rows.len() - self.top - self.visible;
        let mut lines = vec!["이전 대화".to_owned(), "─".repeat(60)];
        let start = lines.len();
        if self.top > 0 {
            lines.push(format!("> ↑ {} more lines", self.top));
        }
        for (i, row) in self.rows[self.top..self.top + self.visible].iter().enumerate() {
            lines.push(if i == 0 && self.top == 0 { format!("> {row}") } else { format!("  {row}") });
        }
        if below > 0 {
            lines.push(format!("  ↓ {below} more lines"));
        }
        lines.push("─".repeat(60));
        lines.push("     Gemini 4 Neon · high".into());
        let cursor_row = start + usize::from(self.top > 0) + self.cursor - self.top;
        let ansi = lines.join("\n");
        aaa_proto::ScreenText {
            session: "s".into(),
            cols: 68,
            rows: 60,
            lines,
            cursor_row: cursor_row as u16,
            cursor_col: 2,
            cursor_visible: None,
            ansi,
        }
    }
}

#[tokio::test(start_paused = true)]
async fn agy_reads_the_middle_rows_of_a_long_draft_before_one_enter() {
    use aaa_proto::{AgentResponse, LinkMsg, Outcome};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Middle,
        /// 원문이 접힌 요약의 문구를 그대로 담고 있다(t-3449). 화면과 같으면 보낸다.
        QuotedSummary,
        StaleFrame,
        MiddleMismatch,
        ManualWhileMoving,
        ConfirmWhileMoving,
    }
    // 12-16 t-3051: 68열에서 38행 착지 안내의 앞뒤 18행만 보여 19·20번째 행을 확인하지 못했다.
    let message: String = (1..=38).map(|n| format!("L{n:02} 착지 안내 줄 {n}")).collect::<Vec<_>>().join("\n");
    for case in [
        Case::Middle,
        Case::QuotedSummary,
        Case::StaleFrame,
        Case::MiddleMismatch,
        Case::ManualWhileMoving,
        Case::ConfirmWhileMoving,
    ] {
        let submit = matches!(case, Case::Middle | Case::QuotedSummary | Case::StaleFrame);
        let mut message = message.clone();
        if case == Case::QuotedSummary {
            for line in ["L01 ", "L19 ", "L38 "] {
                message = message.replace(line, &format!("{line}[Pasted text #1 +8 lines] "));
            }
        }
        let (h, _lab) = host_with_pane();
        agy_test_pane(&h, "idle");
        let (outgoing, mut frames) = aaa_common::conn::frame_channel();
        let conn = crate::AgentConn::new(outgoing, 1);
        submission_machine(&h, conn.clone(), "macos", vec![]);
        let agent = h.clone();
        let mut shown: Vec<String> = message.lines().map(str::to_owned).collect();
        if case == Case::MiddleMismatch {
            // 양끝 18행씩은 원문과 같고, 양끝 사이의 19번째 행만 다르다.
            shown[18] = "L19 다른 초안의 줄".into();
        }
        let written = Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
        let log = written.clone();
        let fake = tokio::spawn(async move {
            let mut writes: Vec<Vec<u8>> = vec![];
            let mut editor = None::<FakeAgyEditor>;
            let mut stale = None::<aaa_proto::ScreenText>;
            while let Some((_, bytes)) = frames.recv().await {
                let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!("요청") };
                let reply = match body {
                    AgentRequest::Screen { .. } => {
                        let page = match editor.as_ref() {
                            None => agy_test_snapshot(agy_test_screen("", false)),
                            Some(_) if stale.is_some() => stale.take().unwrap(),
                            Some(_) if case == Case::ConfirmWhileMoving && writes.len() == 3 => {
                                agy_test_snapshot("명령을 승인할까요?\n↑/↓ Navigate · enter Confirm".into())
                            }
                            Some(editor) => editor.screen(),
                        };
                        AgentResponse::Screen(page)
                    }
                    AgentRequest::Input { data, .. } => {
                        if writes.is_empty() {
                            editor = Some(FakeAgyEditor::pasted(shown.clone(), 18));
                        } else if data.0 == b"\r" {
                            agy_test_activity(&agent, "working", 4);
                        } else {
                            let editor = editor.as_mut().unwrap();
                            if case == Case::StaleFrame && data.0.starts_with(b"\x1b[B") {
                                // 이동 키를 받은 뒤에도 이전 화면이 한 번 더 온다.
                                stale = Some(editor.screen());
                            }
                            editor.key(&data.0);
                            if case == Case::ManualWhileMoving && data.0.starts_with(b"\x1b[B") {
                                // 가운데로 옮기는 동안 사람의 직접 입력이 먼저 등록된다.
                                let other = conn.clone();
                                let manual = tokio::spawn(async move {
                                    other
                                        .request(AgentRequest::Input { session: "s".into(), data: B64(b"x".to_vec()) })
                                        .await
                                        .unwrap()
                                });
                                let (_, bytes) = frames.recv().await.unwrap();
                                let LinkMsg::Req { id, body: AgentRequest::Input { data, .. }, .. } =
                                    serde_json::from_slice(&bytes).unwrap()
                                else {
                                    panic!("직접 입력 요청이 아니다");
                                };
                                assert_eq!(data.0, b"x");
                                let done = Outcome::Ok(AgentResponse::Done);
                                conn.pending.lock().unwrap().remove(&id).unwrap().send(done).unwrap();
                                manual.await.unwrap();
                            }
                        }
                        log.lock().unwrap().push(data.0.clone());
                        writes.push(data.0);
                        AgentResponse::Done
                    }
                    _ => AgentResponse::Done,
                };
                if let Some(tx) = conn.pending.lock().unwrap().remove(&id) {
                    tx.send(Outcome::Ok(reply)).unwrap();
                }
            }
        });
        let mut sub = Submission::new("fixture");
        let sent = h.submit_traced("m", "s", Some(&message), None, &mut sub).await;
        fake.abort();
        let events = h.db.input_events(Some("s"), None, 0).unwrap();
        let reasons: &[&str] = match case {
            Case::Middle | Case::QuotedSummary | Case::StaleFrame => &["reading_head", "no_overlap", "joined_match"],
            Case::MiddleMismatch => &["reading_head", "no_overlap", "body_mismatch"],
            Case::ManualWhileMoving => &["reading_head", "no_overlap"],
            Case::ConfirmWhileMoving => &["reading_head", "no_overlap", "modal"],
        };
        for reason in reasons {
            assert!(
                events.iter().any(|e| e.detail.split_whitespace().next() == Some(&format!("result={reason}"))),
                "{case:?}: {reason}"
            );
        }
        if case == Case::StaleFrame {
            assert!(events.iter().any(|e| e.detail.starts_with("result=move_pending ")), "이전 화면을 기다리지 않았다");
        }
        if case == Case::MiddleMismatch {
            // 첫 차이의 행과 종류만 남긴다
            assert!(events.iter().any(|e| e.detail.contains(" diff_row=18 diff=char")), "첫 차이를 남기지 않았다");
        }
        assert!(events.iter().all(|e| !e.detail.contains("착지 안내")), "진단에 본문을 남겼다");
        assert_eq!(events.iter().filter(|e| e.event == "enter_written").count(), usize::from(submit), "{case:?}");
        if submit {
            assert!(sent.as_ref().is_ok_and(|ok| *ok), "{case:?}: {}", sent.err().map_or(String::new(), |e| e.msg));
            assert_eq!(sub.input, MessageInput::Submitted);
        } else {
            assert!(sent.is_err(), "{case:?}");
            assert_eq!(sub.input, MessageInput::DraftWritten, "{case:?}");
        }
        // 쓰기 순서: 붙여넣기 → 앞부분(Ctrl+Home) → Down 33번 한 번에(창 16..34행) → 전체가 맞을 때만 Enter 한 번
        let writes = written.lock().unwrap().clone();
        assert!(writes[0].starts_with(b"\x1b[200~"), "{case:?}");
        let down = b"\x1b[B".repeat(33);
        let mut expected: Vec<&[u8]> = vec![b"\x1b[1;5H", &down];
        if submit {
            expected.push(b"\r");
        }
        let keys: Vec<&[u8]> = writes[1..].iter().map(Vec::as_slice).filter(|w| *w != b"x").collect();
        assert_eq!(keys, expected, "{case:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn agy_redraws_an_unreadable_idle_editor_once_before_typing() {
    use aaa_proto::{AgentResponse, LinkMsg, Outcome};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        /// 12-16 t-3059의 화면: 응답 끝부분이 겹쳐 그려지고 편집기 상자 자리가 빈 채 단축키 안내만 남았다.
        BlankedEditor,
        /// Esc 한 번 뒤 「press esc again to rewind」 줄이 테두리와 안내 사이에 남는다(실제 agy 1.5.32 확인).
        EscHint,
        /// 일을 마친 직후 그리는 중인 화면. 단축키 안내가 아니므로 다시 그리기 없이 다음 화면을 기다린다.
        TornFrame,
        /// 다시 그린 뒤에도 편집기를 읽지 못하면 쓰지 않는다.
        StillBlank,
        /// 사람이 쓰던 초안은 읽을 수 있으므로 다시 그리기도 입력도 하지 않는다.
        Draft,
        /// 모델 상태줄 아래의 선택 목록은 단축키 안내가 아니다.
        RewindMenu,
    }
    let rule = "─".repeat(60);
    let empty = agy_test_screen("", false);
    let blanked = "⣾                    .aaa/report.md\nush·CI 확인을\n                    .aaa/report.md\nush·CI 확인을 진행하겠습니다.\n\n\n\n\n? for shortcuts".to_owned();
    let hint = format!("{rule}\n>\n{rule}\n  press esc again to rewind\n? for shortcuts");
    let torn = format!("▸ Thought for 5s\n⢿  User prompt 1s\n{}· Gemini 4 Neon · high", "─".repeat(50));
    let rewind = format!(
        "{rule}\n>\n{rule}\nRewind Conversation (chat only)\n  지난 입력\n> (current)\nKeyboard: ↑/↓ Navigate  enter Select  esc Cancel\n\n     auto · Gemini 4 Neon · high"
    );
    for case in [Case::BlankedEditor, Case::EscHint, Case::TornFrame, Case::StillBlank, Case::Draft, Case::RewindMenu] {
        let (h, _lab) = host_with_pane();
        agy_test_pane(&h, "idle");
        let (outgoing, mut frames) = aaa_common::conn::frame_channel();
        let conn = crate::AgentConn::new(outgoing, 1);
        submission_machine(&h, conn.clone(), "macos", vec![]);
        let agent = h.clone();
        let message = "착지 창을 보낸다";
        let first = match case {
            Case::BlankedEditor | Case::StillBlank => blanked.clone(),
            Case::EscHint => hint.clone(),
            Case::TornFrame => torn.clone(),
            Case::Draft => agy_test_screen("사람이 쓰던 글", true),
            Case::RewindMenu => rewind.clone(),
        };
        let (empty, typed) = (empty.clone(), agy_test_screen(message, true));
        let fake = tokio::spawn(async move {
            let mut writes: Vec<Vec<u8>> = vec![];
            let mut reads = 0;
            while let Some((_, bytes)) = frames.recv().await {
                let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!("요청") };
                let reply = match body {
                    AgentRequest::Screen { .. } => {
                        reads += 1;
                        let redrawn = writes.iter().any(|w| w == b"\x0c");
                        let page = if writes.iter().any(|w| w.starts_with(b"\x1b[200~")) {
                            typed.clone()
                        } else if case == Case::TornFrame && reads > 2 || redrawn && case != Case::StillBlank {
                            empty.clone()
                        } else {
                            first.clone()
                        };
                        AgentResponse::Screen(agy_test_snapshot(page))
                    }
                    AgentRequest::Input { data, .. } => {
                        if data.0 == b"\r" {
                            agy_test_activity(&agent, "working", 4);
                        }
                        writes.push(data.0);
                        AgentResponse::Done
                    }
                    _ => AgentResponse::Done,
                };
                if let Some(tx) = conn.pending.lock().unwrap().remove(&id) {
                    tx.send(Outcome::Ok(reply)).unwrap();
                }
            }
        });
        let mut sub = Submission::new("fixture");
        let sent = h.submit_traced("m", "s", Some(message), None, &mut sub).await;
        fake.abort();
        let events = h.db.input_events(Some("s"), None, 0).unwrap();
        let redraws = events.iter().filter(|e| e.event == "agy_redraw").count();
        let pasted = events.iter().filter(|e| e.event == "paste_written").count();
        let entered = events.iter().filter(|e| e.event == "enter_written").count();
        let (expect_redraw, expect_sent) = match case {
            Case::BlankedEditor | Case::EscHint => (1, true),
            Case::TornFrame => (0, true),
            Case::StillBlank => (1, false),
            Case::Draft | Case::RewindMenu => (0, false),
        };
        assert_eq!(redraws, expect_redraw, "{case:?}");
        assert_eq!((pasted, entered), if expect_sent { (1, 1) } else { (0, 0) }, "{case:?}");
        if expect_sent {
            assert!(sent.as_ref().is_ok_and(|ok| *ok), "{case:?}: {}", sent.err().map_or(String::new(), |e| e.msg));
        } else {
            let err = sent.unwrap_err();
            assert!(!err.typed, "{case:?}");
            assert_eq!(sub.input, MessageInput::NotWritten, "{case:?}");
        }
        assert!(events.iter().all(|e| !e.detail.contains("CI 확인") && !e.detail.contains("쓰던 글")));
    }
}

#[tokio::test(start_paused = true)]
async fn agy_logs_why_an_idle_screen_blocks_input_without_logging_the_screen() {
    use aaa_proto::{AgentResponse, LinkMsg, Outcome};

    for (footer, reason, blocked) in [
        ("비공개 메뉴", "unrecognized_footer", "unreadable"),
        ("↑/↓ Navigate · tab Amend", "unrecognized_footer", "modal"),
    ] {
        let (h, _lab) = host_with_pane();
        agy_test_pane(&h, "idle");
        let (outgoing, mut frames) = aaa_common::conn::frame_channel();
        let conn = crate::AgentConn::new(outgoing, 1);
        submission_machine(&h, conn.clone(), "macos", vec![]);
        let inputs = Arc::new(std::sync::Mutex::new(0));
        let written = inputs.clone();
        let fake = tokio::spawn(async move {
            let rule = "─".repeat(200);
            let bottom = format!("{} ctx 0% ──", "─".repeat(190));
            let mut vt = aaa_vt::Vt::new(66, 200);
            vt.feed(format!("{rule}\r\n> 비공개 화면\r\n{bottom}\r\n{footer}").as_bytes());
            // 판독 시한 동안 같은 화면을 계속 보인다. 화면 조회에만 답하고 입력은 세기만 한다.
            while let Some((_, bytes)) = frames.recv().await {
                let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!("요청") };
                let reply = match body {
                    AgentRequest::Screen { .. } => AgentResponse::Screen(vt.text("s")),
                    _ => {
                        *written.lock().unwrap() += 1;
                        AgentResponse::Done
                    }
                };
                conn.pending.lock().unwrap().remove(&id).unwrap().send(Outcome::Ok(reply)).unwrap();
            }
        });
        let err = h.submit_checked("m", "s", Some("비공개 메시지"), None).await.unwrap_err();
        assert!(!err.typed);
        fake.abort();
        assert_eq!(*inputs.lock().unwrap(), 0, "거부한 화면에 입력을 보냈다");
        let events = h.db.input_events(Some("s"), None, 0).unwrap();
        assert!(events.iter().any(|e| e.event == "agy_prompt_check"
            && e.detail == format!("result=initial cols=200 screen_rows=66 prompt=unreadable reason={reason}")));
        assert!(events.iter().any(|e| e.event == "agy_prompt_blocked"
            && e.detail.split_whitespace().next() == Some(&format!("result={blocked}"))));
        assert!(events.iter().all(|e| !e.detail.contains("비공개")));
    }
}

fn agy_test_pane(h: &Arc<Host>, activity: &str) {
    let mut info = h.inner.lock().unwrap().panes["s"].info.clone();
    info.harness = Some("agy".into());
    h.on_session("m", info, false);
    agy_test_activity(h, activity, 1);
    let mut vt = aaa_vt::Vt::new(24, 80);
    vt.feed(b"\x1b[?2004h");
    h.inner.lock().unwrap().panes.get_mut("s").unwrap().mirror =
        Some(crate::Mirror { vt, offset: 0, synced: true, source_more: false });
}

fn agy_test_activity(h: &Arc<Host>, activity: &str, at_ms: u64) {
    h.on_harness("m", HarnessEvent { harness: "agy".into(), ..codex_event(activity, at_ms) });
}

fn agy_test_screen(body: &str, typed: bool) -> String {
    let footer = if typed { "     Gemini 4 Neon · high" } else { "? for shortcuts" };
    // 실제 agy의 테두리는 화면 폭과 같다(`agy_test_snapshot`의 80열). 안내 글의 잘림을 이 폭으로 셈한다.
    let rule = "─".repeat(80);
    format!("{rule}\n> {body}\n{rule}\n{footer}")
}

fn agy_test_snapshot(ansi: String) -> aaa_proto::ScreenText {
    aaa_proto::ScreenText {
        session: "s".into(),
        cols: 80,
        rows: 24,
        lines: lines(&ansi),
        cursor_row: 0,
        cursor_col: 0,
        cursor_visible: None,
        ansi,
    }
}

#[tokio::test(start_paused = true)]
async fn agy_defers_unwritten_input_until_the_same_empty_pane() {
    use aaa_proto::{AgentResponse, AnswerDelivery, LinkMsg, Outcome};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Case {
        Message,
        Answer,
        GeneratingMessage,
        GeneratingAnswer,
        GeneratingBeforePaste,
        Draft,
        ReportChanged,
        PaneChanged,
        ManualAnswer,
        ManualWhileLocked,
    }
    for case in [
        Case::Message,
        Case::Answer,
        Case::GeneratingMessage,
        Case::GeneratingAnswer,
        Case::GeneratingBeforePaste,
        Case::Draft,
        Case::ReportChanged,
        Case::PaneChanged,
        Case::ManualAnswer,
        Case::ManualWhileLocked,
    ] {
        let (h, _lab) = host_with_pane();
        let generating = matches!(case, Case::GeneratingMessage | Case::GeneratingAnswer | Case::GeneratingBeforePaste);
        agy_test_pane(&h, if generating || case == Case::Draft { "idle" } else { "working" });
        h.project_create("demo", Default::default(), "test").unwrap();
        let mut rec = ThreadRec::starting(
            "demo",
            "agy 대기",
            "m",
            "gemini",
            aaa_proto::Role::Worker,
            aaa_proto::ThreadKind::Dir,
            1,
        );
        rec.id = "t-0001".into();
        rec.pane = Some("s".into());
        rec.work_dir = Some("fixture".into());
        rec.brief = BriefState::Delivered;
        rec.status = ThreadStatus::Open;
        rec.launch = Some(aaa_proto::Launch {
            profile: "gemini".into(),
            harness: "agy".into(),
            argv: vec!["agy".into()],
            env: vec![],
            resume_argv: vec![],
            session_key: None,
        });
        rec.report_hash = Some("report-a".into());
        rec.questions = aaa_proto::report_questions("## Questions\n### 1. 자리\n- A 유지\n- B 이동\n");
        h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();

        let (outgoing, mut frames) = aaa_common::conn::frame_channel();
        let conn = crate::AgentConn::new(outgoing, 1);
        submission_machine(&h, conn.clone(), "macos", vec!["report_hash.v1".into()]);
        let manual = conn.clone();
        let writes = Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
        let captured = writes.clone();
        let current = h.clone();
        let release = Arc::new(AtomicBool::new(false));
        let released = release.clone();
        let fake = tokio::spawn(async move {
            let mut draft = None::<String>;
            let mut screens = 0;
            while let Some((_, bytes)) = frames.recv().await {
                let LinkMsg::Req { id, body, .. } = serde_json::from_slice(&bytes).unwrap() else { panic!("요청") };
                let reply = match body {
                    AgentRequest::Screen { .. } => {
                        screens += 1;
                        let screen = if let Some(body) = &draft {
                            agy_test_screen(&body.replace('\n', "\n  "), true)
                        } else if case == Case::Draft && !released.load(Ordering::Relaxed) {
                            agy_test_screen("사람이 쓰던 글", true)
                        } else {
                            agy_test_screen("", false)
                        };
                        let tasks = if matches!(case, Case::Answer | Case::Draft) {
                            "\n────────────────\n  ● [13:08:44] SAMPLE_RENDER=1 render running\n────────────────\n"
                        } else {
                            "\n● [15:19:26] 1h 6m timer running\n────────────────\n"
                        };
                        let screen = screen.replacen("\n────────────────\n", tasks, 1);
                        let screen = if generating
                            && !released.load(Ordering::Relaxed)
                            && (case != Case::GeneratingBeforePaste || screens >= 3)
                        {
                            if case == Case::GeneratingMessage {
                                "⠋ Generating…\n─── esc to cancel\n● [15:19:26] 1h 6m timer running".into()
                            } else {
                                format!("⠋ Generating...\n{screen}")
                            }
                        } else {
                            screen
                        };
                        AgentResponse::Screen(agy_test_snapshot(screen))
                    }
                    AgentRequest::ReportHash { .. } => AgentResponse::ReportHash {
                        hash: if case == Case::ReportChanged { "report-b" } else { "report-a" }.into(),
                    },
                    AgentRequest::ReportCollect { .. } if case == Case::ReportChanged => {
                        AgentResponse::Report(aaa_proto::ReportSnapshot {
                            hash: "report-b".into(),
                            report: B64("[결정 필요] 새 자리\n## Questions\n### 1. 자리\n- A 바닥\n- B 가운데\n"
                                .as_bytes()
                                .to_vec()),
                            files: vec![],
                            skipped: vec![],
                        })
                    }
                    AgentRequest::Input { data, .. } => {
                        if let Some(text) = data.0.strip_prefix(b"\x1b[200~").and_then(|d| d.strip_suffix(b"\x1b[201~"))
                        {
                            draft = Some(std::str::from_utf8(text).unwrap().into());
                        }
                        if data.0 == b"\r" {
                            draft = None;
                            agy_test_activity(&current, "working", 4);
                        }
                        captured.lock().unwrap().push(data.0);
                        AgentResponse::Done
                    }
                    _ => AgentResponse::Done,
                };
                if let Some(tx) = conn.pending.lock().unwrap().remove(&id) {
                    tx.send(Outcome::Ok(reply)).unwrap();
                }
            }
        });
        let message = matches!(case, Case::Message | Case::GeneratingMessage);
        if case == Case::ManualWhileLocked {
            let lock = h.deliver_lock.lock().await;
            let mut events = h.thread_events.subscribe();
            let reply = h.thread_answer("demo", &rec.id, "report-a", vec![Some(0)], None, vec![], "device:fixture");
            tokio::pin!(reply);
            tokio::select! {
                result = &mut reply => panic!("잠금을 기다리지 않았다: {result:?}"),
                event = events.recv() => assert!(event.unwrap().questions.unwrap().answer.is_some()),
            }
            manual
                .request(AgentRequest::Input {
                    session: "s".into(),
                    data: B64("보고의 질문에 대한 사용자 답(1A)\r".as_bytes().to_vec()),
                })
                .await
                .unwrap();
            release.store(true, Ordering::Relaxed);
            agy_test_activity(&h, "idle", 3);
            drop(lock);
            reply.await.unwrap();
            h.pending_delivery_pass("demo").await;
            assert_eq!(writes.lock().unwrap().len(), 1, "사람이 직접 넣은 답만 있다");
            assert_eq!(
                h.thread_show("demo", &rec.id).unwrap().questions.unwrap().answer.unwrap().delivery,
                Some(AnswerDelivery::Held)
            );
            fake.abort();
            continue;
        }
        if message {
            let m = h.thread_message("demo", &rec.id, "메시지".into(), MessageMode::Queue, "test").await.unwrap();
            assert_eq!(m.state, DeliveryState::Queued);
            assert_eq!(m.input, Some(MessageInput::NotWritten));
        } else {
            let result =
                h.thread_answer("demo", &rec.id, "report-a", vec![Some(0)], None, vec![], "device:fixture").await;
            let answer = result.unwrap();
            assert_eq!(answer.questions.unwrap().answer.unwrap().delivery, Some(AnswerDelivery::Waiting), "{case:?}");
        }
        h.pending_delivery_pass("demo").await;
        assert_eq!(h.db.pending_deliveries("demo").unwrap().len(), 1);
        assert!(writes.lock().unwrap().is_empty(), "{case:?}: 작업 중에는 PTY에 쓰지 않는다");

        if case == Case::PaneChanged {
            h.inner.lock().unwrap().panes.get_mut("s").unwrap().info.started_at_ms += 1;
        }
        if case == Case::ManualAnswer {
            manual
                .request(AgentRequest::Input {
                    session: "s".into(),
                    data: B64("보고의 질문에 대한 사용자 답(1A)\r".as_bytes().to_vec()),
                })
                .await
                .unwrap();
        }
        release.store(true, Ordering::Relaxed);
        agy_test_activity(&h, "idle", 3);
        if case == Case::ReportChanged {
            let lock = h.report_collect_lock("demo", &rec.id);
            let _guard = lock.lock().await;
            h.pending_delivery_pass("demo").await;
            assert_eq!(h.db.pending_deliveries("demo").unwrap().len(), 1, "새 판을 회수할 때까지 대기한다");
            assert!(writes.lock().unwrap().is_empty());
            h.collect("demo", &rec.id, false).await.unwrap();
            let card = h.thread_show("demo", &rec.id).unwrap().questions.unwrap();
            assert!(card.answer.is_none());
            assert_eq!(card.items[0].choices[0].label, "바닥");
        }
        h.pending_delivery_pass("demo").await;
        h.pending_delivery_pass("demo").await;
        assert!(h.db.pending_deliveries("demo").unwrap().is_empty(), "{case:?}");
        let writes = writes.lock().unwrap();
        if message || generating || matches!(case, Case::Answer | Case::Draft) {
            assert_eq!(writes.len(), 2, "{case:?}");
            assert!(writes[0].starts_with(b"\x1b[200~"));
            assert_eq!(writes[1], b"\r");
            if !message {
                let answer = h.thread_show("demo", &rec.id).unwrap().questions.unwrap().answer.unwrap();
                assert_eq!(answer.delivery, None, "{case:?}");
                assert!(h.inbox("demo", true, true).unwrap().items.iter().any(|n| n.event == "question answered"));
            }
        } else {
            assert_eq!(writes.len(), usize::from(case == Case::ManualAnswer), "{case:?}");
            let notice = h.inbox("demo", true, true).unwrap().items;
            assert!(notice.iter().any(|n| n.event == "question answer held"), "{case:?}");
        }
        fake.abort();
    }
}

/// Codex 0.179 사이드 대화 화면(t-3140, `codex_focus/tests.rs`와 같은 배치). 100칸이면 63칸 분할선 오른쪽이 사이드 칸이고
/// 커서가 초점이 있는 입력칸 끝에 있다. 99칸이면 사이드는 초점이 있을 때만 화면 전체를 쓰고, 아니면 숨는다.
fn codex_side_screen(cols: u16, main: &str, side: &str, side_focus: bool) -> aaa_proto::ScreenText {
    let width = |s: &str| s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum::<u16>();
    let mut bytes = String::from("\x1b[2J");
    let at = |row: u16, col: u16, text: &str| format!("\x1b[{};{}H{text}", row + 1, col + 1);
    let cursor = if cols >= 100 {
        for row in 0..18 {
            bytes.push_str(&format!("\x1b[{};64H\x1b[2m│\x1b[m", row + 1));
        }
        bytes.push_str(&at(0, 0, "parent-24"));
        bytes.push_str(&at(14, 0, &format!("› {main}")));
        bytes.push_str(&at(16, 0, "  gpt default · Main [default]"));
        bytes.push_str(&at(0, 64, " Side chat  ×                 +  ›"));
        bytes.push_str(&at(14, 64, &format!("› {side}")));
        bytes.push_str(&at(16, 64, "  gpt default"));
        if side_focus { (14, 66 + width(side)) } else { (14, 2 + width(main)) }
    } else if side_focus {
        bytes.push_str(&at(0, 0, " Side chat            ×                                   +  ›"));
        bytes.push_str(&at(13, 0, &format!("› {side}")));
        bytes.push_str(&at(16, 0, "  Side from main thread · ⌃/ to switch · ⌃c to close"));
        (13, 2 + width(side))
    } else {
        bytes.push_str(&at(0, cols - 2, "‹"));
        bytes.push_str(&at(13, 0, &format!("› {main}")));
        bytes.push_str(&at(15, 0, "  gpt default · Main [default]"));
        (13, 2 + width(main))
    };
    bytes.push_str(&format!("\x1b[{};{}H\x1b[?25h", cursor.0 + 1, cursor.1 + 1));
    let mut vt = aaa_vt::Vt::new(18, cols);
    vt.feed(bytes.as_bytes());
    vt.text("s")
}

/// 화면·쓰기를 흉내 내는 Codex agent(t-3140). `side_from_read`번째 화면 조회부터, 또는 글을 붙여넣으면(`side_on_paste`) 초점이
/// 사이드로 옮겨 간다. `limit`이면 사용량 한도 대기 화면을 보인다.
#[derive(Default)]
struct CodexFake {
    cols: u16,
    main: String,
    side: &'static str,
    side_focus: bool,
    side_from_read: Option<usize>,
    side_on_paste: bool,
    limit: bool,
    reads: usize,
    writes: Vec<Vec<u8>>,
}

fn codex_fake_thread(h: &Arc<Host>) -> ThreadRec {
    h.project_create("demo", Default::default(), "test").unwrap();
    let mut r =
        ThreadRec::starting("demo", "사이드", "m", "codex", aaa_proto::Role::Worker, aaa_proto::ThreadKind::Dir, 1);
    r.id = "t-0001".into();
    r.pane = Some("s".into());
    r.status = ThreadStatus::Open;
    r.brief = BriefState::Delivered;
    r.work_dir = Some("fixture".into());
    // 실제 thread처럼 실행 기록이 있어야 입력칸 글 검사(`draft_in_box`)도 Codex 화면으로 읽는다
    r.launch = Some(aaa_proto::Launch {
        profile: "model-b".into(),
        harness: "codex".into(),
        argv: vec!["codex".into()],
        env: vec![],
        resume_argv: vec![],
        session_key: None,
    });
    r.report_hash = Some("report-a".into());
    r.questions = aaa_proto::report_questions("## Questions\n### 1. 자리\n- A 유지\n- B 이동\n");
    h.db.thread_import("demo", &r.id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
    h.on_harness("m", codex_event("idle", 1));
    r
}

fn spawn_codex_fake(h: &Arc<Host>, fake: Arc<std::sync::Mutex<CodexFake>>) -> tokio::task::JoinHandle<()> {
    use aaa_common::conn::{FrameRx, spawn_writer};
    use aaa_proto::{AgentResponse, LinkMsg};
    let (writer, reader) = tokio::io::duplex(65536);
    let conn = crate::AgentConn::new(spawn_writer(writer, aaa_proto::MAX_FRAME), 1);
    submission_machine(h, conn.clone(), "macos", vec!["report_hash.v1".into()]);
    let host = h.clone();
    tokio::spawn(async move {
        let mut rx = FrameRx::new(reader, aaa_proto::MAX_FRAME);
        while let Ok(LinkMsg::Req { id, body, .. }) = rx.control::<LinkMsg>().await {
            let reply = match body {
                AgentRequest::Screen { .. } => {
                    let mut f = fake.lock().unwrap();
                    f.reads += 1;
                    if f.side_from_read.is_some_and(|n| f.reads >= n) {
                        f.side_focus = true;
                    }
                    AgentResponse::Screen(if f.limit {
                        let mut vt = aaa_vt::Vt::new(18, f.cols);
                        vt.feed("You've hit your limit · resets 12:30pm\r\n❯ Wait here, then continue automatically at 12:30pm\r\n  Stop\r\nEnter to select · Esc to cancel".as_bytes());
                        vt.text("s")
                    } else {
                        codex_side_screen(f.cols, &f.main, f.side, f.side_focus)
                    })
                }
                AgentRequest::ReportHash { .. } => AgentResponse::ReportHash { hash: "report-a".into() },
                AgentRequest::Input { data, .. } => {
                    let enter = data.0 == b"\r";
                    {
                        let mut f = fake.lock().unwrap();
                        if !enter && data.0 != b"\x1b" {
                            f.main = String::from_utf8_lossy(&data.0).into_owned();
                            f.side_focus |= f.side_on_paste;
                        }
                        f.writes.push(data.0);
                    }
                    if enter {
                        host.on_harness("m", codex_event("working", 4));
                    }
                    AgentResponse::Done
                }
                _ => AgentResponse::Done,
            };
            if let Some(tx) = conn.pending.lock().unwrap().remove(&id) {
                tx.send(aaa_proto::Outcome::Ok(reply)).unwrap();
            }
        }
    })
}

/// 마지막 선택의 저장 실패로 부분 답·답함 사건이 새지 않으며 같은 질문으로 다시 답할 수 있다.
#[tokio::test]
async fn card_answer_storage_failure_does_not_publish_or_reserve_the_last_pick() {
    let (h, _lab) = host_with_pane();
    let r = codex_fake_thread(&h);
    let fake = Arc::new(std::sync::Mutex::new(CodexFake { cols: 100, main: "el".into(), ..Default::default() }));
    let agent = spawn_codex_fake(&h, fake.clone());
    let id = h.thread_show("demo", &r.id).unwrap().questions.unwrap().items[0].id.clone().unwrap();
    let mut events = h.thread_events.subscribe();
    h.db.conn_for_test()
        .execute_batch(
            "CREATE TEMP TRIGGER reject_answer BEFORE INSERT ON messages
         WHEN NEW.state='answer_waiting' BEGIN SELECT RAISE(ABORT,'answer not saved'); END;",
        )
        .unwrap();
    let reply = || h.reply_by_id("demo", &id, Some("A"), None, "device:fixture");
    let failure = reply().await.unwrap_err();
    assert!(failure.message.contains("answer not saved"), "{failure:?}");
    let q = h.thread_show("demo", &r.id).unwrap().questions.unwrap();
    assert!(q.draft.is_none() && q.answer.is_none());
    assert!(h.db.pending_deliveries("demo").unwrap().is_empty());
    assert!(matches!(events.try_recv(), Err(tokio::sync::broadcast::error::TryRecvError::Empty)));
    h.db.conn_for_test().execute_batch("DROP TRIGGER reject_answer").unwrap();
    // 웹이 저장 사건을 받고 연결을 닫아도 전송을 계속한다. 초기 상태가 없어도 실행 기록으로 초안을 보호한다.
    let guard = h.deliver_lock.lock().await;
    h.inner.lock().unwrap().panes.get_mut("s").unwrap().agent = None;
    tokio::select! {
        result = reply() => panic!("입력 잠금을 기다리기 전에 끝났다: {result:?}"),
        event = events.recv() => assert!(event.unwrap().questions.unwrap().answer.is_some()),
    }
    drop(guard);
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while events.recv().await.unwrap().questions.unwrap().answer.unwrap().delivery_reason.as_deref()
            != Some("입력칸에 쓰던 글이 있습니다")
        {}
    })
    .await
    .unwrap();
    h.on_harness("m", codex_event("idle", 2));
    let answer = h.thread_show("demo", &r.id).unwrap().questions.unwrap().answer.unwrap();
    assert_eq!(answer.delivery, Some(aaa_proto::AnswerDelivery::Waiting));
    assert_eq!(answer.delivery_reason.as_deref(), Some("입력칸에 쓰던 글이 있습니다"));
    assert_eq!(h.db.pending_deliveries("demo").unwrap().len(), 1);
    assert!(fake.lock().unwrap().writes.is_empty());
    fake.lock().unwrap().main.clear();
    h.pending_delivery_pass("demo").await;
    h.pending_delivery_pass("demo").await;
    assert_eq!(fake.lock().unwrap().writes.len(), 2);
    let answer = h.thread_show("demo", &r.id).unwrap().questions.unwrap().answer.unwrap();
    assert_eq!((answer.delivery, answer.delivery_reason), (None, None));
    agent.abort();
}

/// 사이드 대화가 초점을 가졌으면 기록하기 전에 거부하고 아무 키도 쓰지 않는다. 본 작업 입력칸에 초점이 있으면 사이드에 남은 글과
/// 상관없이 보내고, 붙여넣은 뒤 초점이 사이드로 옮겨 가면 Enter를 보내지 않는다(t-3140, 12-18 t-3118 사고).
#[tokio::test]
async fn codex_side_conversation_holds_input_until_the_main_composer_has_focus() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Case {
        SideFocused,
        MainFocusedSideDraft,
        FocusMovesAfterPaste,
        NarrowSide,
        NarrowHidden,
    }
    for case in [
        Case::SideFocused,
        Case::MainFocusedSideDraft,
        Case::FocusMovesAfterPaste,
        Case::NarrowSide,
        Case::NarrowHidden,
    ] {
        let (h, _tmp) = host_with_pane();
        let r = codex_fake_thread(&h);
        let fake = Arc::new(std::sync::Mutex::new(CodexFake {
            cols: if matches!(case, Case::NarrowSide | Case::NarrowHidden) { 99 } else { 100 },
            side: if case == Case::NarrowHidden { "" } else { "coordinator: 이전 글" },
            side_focus: matches!(case, Case::SideFocused | Case::NarrowSide),
            side_on_paste: case == Case::FocusMovesAfterPaste,
            ..Default::default()
        }));
        let agent = spawn_codex_fake(&h, fake.clone());
        let result = h.thread_message("demo", &r.id, "착지한다".into(), MessageMode::Queue, "test").await;
        let writes = fake.lock().unwrap().writes.clone();
        match case {
            Case::SideFocused | Case::NarrowSide => {
                let error = result.unwrap_err().message;
                assert!(
                    error.starts_with("side_conversation:") && error.contains("사이드 대화에 초점"),
                    "{case:?}: {error}"
                );
                assert!(writes.is_empty(), "{case:?}: Esc·글·Enter 어느 것도 쓰지 않는다");
                assert!(h.db.rec_list("messages", None).unwrap().is_empty(), "{case:?}: 기록하지 않는다");
            }
            Case::MainFocusedSideDraft | Case::NarrowHidden => {
                assert_eq!(result.unwrap().state, DeliveryState::Accepted, "{case:?}");
                assert_eq!(writes, vec!["착지한다".as_bytes().to_vec(), b"\r".to_vec()], "{case:?}");
            }
            Case::FocusMovesAfterPaste => {
                let m = result.unwrap();
                assert_eq!((m.state, m.input), (DeliveryState::Unknown, Some(MessageInput::DraftWritten)));
                assert_eq!(
                    writes,
                    vec!["착지한다".as_bytes().to_vec()],
                    "붙여넣은 글은 그대로 두고 Enter를 보내지 않는다"
                );
            }
        }
        agent.abort();
    }
}

/// thread message 앞 검사 뒤에 초점이 옮겨 가도 각 쓰기 앞에서 다시 본다(t-3140). brief·알림·재개처럼 앞 검사가 없는 입력도
/// 같은 길을 쓴다. 두 번째 화면 조회부터 사이드 초점이다.
#[tokio::test]
async fn codex_side_focus_is_checked_again_before_each_write() {
    // 직접 입력: 첫 화면(입력 시작 판정)은 본 작업, 붙여넣기 직전 확인은 사이드
    let (h, _tmp) = host_with_pane();
    codex_fake_thread(&h);
    let fake = Arc::new(std::sync::Mutex::new(CodexFake {
        cols: 100,
        side: "",
        side_from_read: Some(2),
        ..Default::default()
    }));
    let agent = spawn_codex_fake(&h, fake.clone());
    let error = h.submit_checked("m", "s", Some("brief"), None).await.unwrap_err();
    assert!(!error.typed && error.msg.contains("사이드 대화에 초점"), "{}", error.msg);
    assert!(fake.lock().unwrap().writes.is_empty());
    agent.abort();

    // 중단 메시지: 메시지 앞 검사는 본 작업, 작업을 멈추는 Esc 직전은 사이드
    let (h, _tmp) = host_with_pane();
    let r = codex_fake_thread(&h);
    h.on_harness("m", codex_event("working", 2));
    let fake = Arc::new(std::sync::Mutex::new(CodexFake {
        cols: 100,
        side: "",
        side_from_read: Some(2),
        ..Default::default()
    }));
    let agent = spawn_codex_fake(&h, fake.clone());
    let m = h.thread_message("demo", &r.id, "멈추고 착지".into(), MessageMode::Interrupt, "test").await.unwrap();
    assert_eq!((m.state, m.input), (DeliveryState::Unknown, Some(MessageInput::NotWritten)));
    assert!(fake.lock().unwrap().writes.is_empty(), "Esc를 쓰지 않는다");
    agent.abort();
}

/// 한도 대기로 미룬 카드 답은 사이드 대화가 초점을 가진 동안 대기에 남고, 본 작업으로 돌아오면 한 번 보낸다(t-3140).
#[tokio::test]
async fn codex_waiting_card_answer_stays_while_the_side_conversation_has_focus() {
    let (h, _tmp) = host_with_pane();
    let r = codex_fake_thread(&h);
    let fake =
        Arc::new(std::sync::Mutex::new(CodexFake { cols: 100, side: "질문", limit: true, ..Default::default() }));
    let agent = spawn_codex_fake(&h, fake.clone());
    let view = h.thread_answer("demo", &r.id, "report-a", vec![Some(0)], None, vec![], "device:fixture").await.unwrap();
    assert_eq!(view.questions.unwrap().answer.unwrap().delivery, Some(aaa_proto::AnswerDelivery::Waiting));
    {
        let mut f = fake.lock().unwrap();
        (f.limit, f.side_focus) = (false, true);
    }
    h.pending_delivery_pass("demo").await;
    assert_eq!(h.db.pending_answers("demo").unwrap().len(), 1, "대기를 쓰지 않고 남긴다");
    assert!(fake.lock().unwrap().writes.is_empty());
    fake.lock().unwrap().side_focus = false;
    h.pending_delivery_pass("demo").await;
    assert!(h.db.pending_answers("demo").unwrap().is_empty());
    let writes = fake.lock().unwrap().writes.clone();
    assert_eq!(writes.len(), 2, "{writes:?}");
    assert_eq!(writes[1], b"\r");
    agent.abort();
}

#[tokio::test]
async fn voice_transcript_uses_only_the_threads_own_session_and_negotiated_agent() {
    use crate::voice::{Answer, Ask};
    use aaa_proto::{AgentResponse, LinkMsg, Outcome, TRANSCRIPT_FEATURE, TranscriptMessage};
    let (h, _tmp) = host_with_pane();
    // 열린 thread의 idle 사건은 별도 보고 수집을 예약한다. 조회만 관측하도록 먼저 pane을 준비한다.
    h.project_create("demo", Default::default(), "test").unwrap();
    h.on_harness("m", codex_event("idle", 1));
    let mut rec =
        ThreadRec::starting("demo", "대화", "m", "codex", aaa_proto::Role::Worker, aaa_proto::ThreadKind::Dir, 1);
    rec.id = "t-0001".into();
    rec.status = ThreadStatus::Open;
    rec.pane = Some("s".into());
    h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    let (old_tx, mut old_rx) = aaa_common::conn::frame_channel();
    let old_conn = crate::AgentConn::new(old_tx, 1);
    submission_machine(&h, old_conn.clone(), "macos", vec![]);
    let ask = |after: Option<String>| {
        let mut ask = Ask::default();
        ask.path.insert("project".into(), "demo".into());
        ask.path.insert("id".into(), rec.id.clone());
        ask.query.insert("source".into(), "harness".into());
        if let Some(after) = after {
            ask.query.insert("after".into(), after);
        }
        h.voice_read("/projects/{project}/threads/{id}/messages", ask)
    };
    let Answer::Json(old) = ask(None).await.unwrap() else { panic!() };
    assert_eq!(old["gaps"][0]["reason"], "unsupported_agent");
    let (tx, mut rx) = aaa_common::conn::frame_channel();
    let conn = crate::AgentConn::new(tx, 2);
    submission_machine(&h, conn.clone(), "macos", vec![TRANSCRIPT_FEATURE.into()]);
    let agent = tokio::spawn(async move {
        for expected in [None, Some("older")] {
            let (_, bytes) = rx.recv().await.unwrap();
            let LinkMsg::Req { id, body: AgentRequest::Transcript { session, harness, before, .. }, .. } =
                serde_json::from_slice(&bytes).unwrap()
            else {
                panic!()
            };
            assert_eq!(session, "s");
            assert_eq!(harness, "codex");
            assert_eq!(before.as_deref(), expected);
            let reply = if expected.is_none() {
                Outcome::Ok(AgentResponse::Transcript {
                    messages: vec![TranscriptMessage {
                        id: "/home/me/turn".into(),
                        assistant: true,
                        at_ms: None,
                        text: Some("답 /home/me/work".into()),
                    }],
                    before: Some("older".into()),
                    skipped: false,
                })
            } else {
                Outcome::Err(aaa_proto::ErrorBody::new(ErrorCode::NotFound, "old"))
            };
            conn.pending.lock().unwrap().remove(&id).unwrap().send(reply).unwrap();
        }
    });
    let Answer::Json(mut new) = ask(None).await.unwrap() else { panic!() };
    h.voice_mask().unwrap().answer(&mut new);
    assert_eq!(new["items"][0]["text"], "답 ~/work");
    assert_eq!(new["gaps"][0]["id"], "~/turn");
    assert!(!new.to_string().contains("/home/me/"));
    let Err(error) = ask(Some(new["next"].as_str().unwrap().into())).await else { panic!() };
    assert_eq!(error.status, 410);
    submission_machine(&h, old_conn, "macos", vec![]);
    let Answer::Json(old) = ask(None).await.unwrap() else { panic!() };
    assert_eq!(old["gaps"][0]["reason"], "unsupported_agent");
    assert!(futures_util::poll!(Box::pin(old_rx.recv())).is_pending());
    agent.await.unwrap();
}
