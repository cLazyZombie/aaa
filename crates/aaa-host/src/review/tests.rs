use super::*;

struct Lab(std::path::PathBuf);
impl Drop for Lab {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn job(state: ReviewState) -> Job {
    let start = ReviewStart {
        id: util::new_id(),
        profile: "review-model".into(),
        cwd: "fixture".into(),
        target: ReviewTarget { base: "a".repeat(40), commit: "b".repeat(40), tree: "c".repeat(40) },
    };
    Job {
        view: ReviewView {
            id: start.id.clone(),
            profile: start.profile.clone(),
            target: start.target.clone(),
            state,
            account: (state == ReviewState::Running).then(|| "review-account".into()),
            reason: "fixture".into(),
            timeout: None,
        },
        start,
        project: "demo".into(),
        machine: "machine".into(),
        session: "pane".into(),
        thread: "t-0001".into(),
        harness: "codex".into(),
        model: "model-a".into(),
        effort: "high".into(),
        required_account: None,
        allocation: (state == ReviewState::Running).then(|| Allocation {
            selection: AccountSelection {
                size: AccountTaskSize::Small,
                group: "review-account".into(),
                unobserved: false,
                reason: "fixture".into(),
                selected_at_ms: 123,
            },
            reserve_percent: Some(5),
            generation: "generation".into(),
            ended_at_ms: None,
            released: false,
        }),
    }
}

#[test]
fn host_restart_keeps_sent_reservation_and_resumes_only_pre_dispatch_waiting() {
    let lab = Lab(std::env::temp_dir().join(format!("aaa-review-recovery-{}", util::new_id())));
    let mut cfg = aaa_config::HostConfig::default();
    cfg.projects.root = lab.0.join("projects").display().to_string();
    cfg.notify.web_push = false;
    let state = lab.0.join("host");
    let running = job(ReviewState::Running);
    let queued = job(ReviewState::Queued);
    let mut failed = job(ReviewState::Failed);
    let trace = ReviewTimeout {
        last_completed: Some(ReviewStage::SendInput),
        stages: vec![
            ReviewStageTime { stage: ReviewStage::SendInput, elapsed_ms: 300 },
            ReviewStageTime { stage: ReviewStage::WaitOutput, elapsed_ms: 1_799_700 },
        ],
        elapsed_ms: 1_800_000,
        output_received: false,
        child_exited_at_timeout: Some(false),
        child_exit_confirmed: true,
    };
    failed.view.reason = timeout_reason(&trace);
    assert!(failed.view.reason.contains("검수 실행 시간 상한을 넘었다 (1800000ms)"));
    failed.view.timeout = Some(trace);
    let h = Host::open(cfg.clone(), state.clone()).unwrap();
    h.review_save(&running, None).unwrap();
    h.review_save(&queued, None).unwrap();
    h.review_save(&failed, None).unwrap();
    drop(h);

    let h = Host::open(cfg, state).unwrap();
    let load = |job: &Job| h.review_load(&job.start.id).unwrap().unwrap();
    assert_eq!(load(&running).view.state, ReviewState::Unknown);
    assert_eq!(load(&queued).view.state, ReviewState::Waiting);
    assert!(load(&queued).view.timeout.is_none());
    assert_eq!(load(&failed).view, failed.view);
    h.review_recover().unwrap();
    assert_eq!(load(&running).view.state, ReviewState::Unknown);
    let reservations = h.db.image_transaction(pool_reservations).unwrap();
    assert_eq!(reservations.len(), 1);
    assert_eq!(reservations[0].account, "review-account");
    assert_eq!(reservations[0].allocation.reserve_percent, Some(5));
    assert!(reservations[0].allocation.ended_at_ms.is_none());
}

fn sample_run() -> ReviewRun {
    ReviewRun {
        id: util::new_id(),
        repo: "/repo".into(),
        thread_cwd: "/repo".into(),
        requested_cwd: "/repo".into(),
        target: ReviewTarget { base: "a".repeat(40), commit: "b".repeat(40), tree: "c".repeat(40) },
        model: "review-model".into(),
        effort: "max".into(),
        auth: ReviewAuth::Claude { token: SecretText(aaa_test_support::token("review-host-timeout")) },
    }
}

#[tokio::test(start_paused = true)]
async fn host_review_wait_completes_after_ten_minutes_and_times_out_after_thirty_one_minutes() {
    assert_eq!(REVIEW_RUN_SECS, 1_800);
    let (tx, mut frames) = aaa_common::conn::frame_channel();
    let conn = AgentConn::new(tx, 1);

    let expected = ReviewResult { model: "review-model".into(), findings: vec![] };
    let waiting = tokio::spawn({
        let conn = conn.clone();
        async move {
            conn.request_timeout(
                AgentRequest::ReviewRun(Box::new(sample_run())),
                Duration::from_secs(REVIEW_RUN_SECS + 60),
            )
            .await
        }
    });
    let (_, raw) = frames.recv().await.unwrap();
    let LinkMsg::Req { id, deadline_ms, .. } = serde_json::from_slice(&raw).unwrap() else {
        panic!("LinkMsg::Req expected");
    };
    assert_eq!(deadline_ms, Some((REVIEW_RUN_SECS + 60) * 1000));

    // 10분을 넘기고 30분 안(15분)에 도착한 응답은 그대로 돌려준다.
    tokio::time::advance(Duration::from_secs(15 * 60)).await;
    let pending = conn.pending.lock().unwrap().remove(&id).expect("15분 시점에 요청이 살아 있어야 한다");
    pending.send(Outcome::Ok(AgentResponse::ReviewFinished(ReviewExecution::Done(expected.clone())))).ok().unwrap();
    let reply = waiting.await.unwrap().unwrap();
    assert_eq!(reply, AgentResponse::ReviewFinished(ReviewExecution::Done(expected)));

    // 응답이 없으면 host 대기 상한(30분 + 60초)에 시간 초과로 끝난다.
    let expired = conn
        .request_timeout(AgentRequest::ReviewRun(Box::new(sample_run())), Duration::from_secs(REVIEW_RUN_SECS + 60))
        .await
        .unwrap_err();
    assert_eq!(expired.code, ErrorCode::Timeout);
}
