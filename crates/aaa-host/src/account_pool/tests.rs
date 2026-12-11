use super::*;
use std::sync::Barrier;

const NOW: u64 = 10_000_000;

struct Lab {
    h: Arc<Host>,
    _root: Cleanup,
}
struct Cleanup(std::path::PathBuf, std::sync::Weak<Host>);
impl Drop for Cleanup {
    fn drop(&mut self) {
        assert!(self.1.upgrade().is_none(), "임시 폴더를 지우기 전에 Host와 DB가 닫혀야 한다");
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
impl Lab {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("aaa-pool-{}", util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = root.join("projects").display().to_string();
        cfg.notify.web_push = false;
        let h = Host::open(cfg, root.join("host")).unwrap();
        h.project_create("demo", Default::default(), "local:cli").unwrap();
        let weak = Arc::downgrade(&h);
        Self { h, _root: Cleanup(root, weak) }
    }
    fn configure(&self, candidates: &[Candidate]) -> AccountPoolView {
        let pool = AccountPoolView {
            revision: "revision-a".into(),
            projects: vec![],
            members: candidates.iter().map(|c| c.member.clone()).collect(),
        };
        self.h.db.set_meta(CONFIG, &serde_json::to_string(&pool).unwrap()).unwrap();
        pool
    }
    fn seed(&self, account: &str, allocation: Allocation, status: ThreadStatus, sent: bool) -> String {
        self.h
            .db
            .thread_insert_next("demo", |id| {
                let mut r = ThreadRec::starting("demo", "fixture", "m", "claude", Role::Worker, ThreadKind::Dir, NOW);
                r.id = id.into();
                r.account = Some(account.into());
                r.account_allocation = Some(allocation);
                r.status = status;
                r.launch_sent = sent;
                serde_json::to_string(&r).unwrap()
            })
            .unwrap()
    }
}

fn candidate(name: &str, five: f64, week: f64) -> Candidate {
    let windows = [(300, five), (10080, week)]
        .into_iter()
        .map(|(duration, used)| AccountQuotaWindow {
            window: QuotaWindow {
                limit_id: "claude".into(),
                window_id: format!("w-{duration}"),
                scope: None,
                duration_mins: Some(duration),
                used_percent: used,
                observed_at_ms: NOW,
                resets_at_ms: Some(NOW + u64::from(duration) * 60000),
            },
            machine: "mac-a".into(),
            source: QuotaSource::ClaudeStatusline,
            received_at_ms: NOW,
            freshness: QuotaFreshness::Fresh,
            problem: None,
            conflict: false,
        })
        .collect();
    Candidate {
        member: AccountPoolMember { account: name.into(), group: name.into(), models: vec![] },
        generation: format!("generation-{name}"),
        last_quota: None,
        weight: None,
        coordinator_reserve: 0.0,
        quota: Some(AccountQuota {
            session_limit: None,
            input_missing: None,
            query_status: None,
            account: name.into(),
            harness: "claude".into(),
            windows,
            problem: None,
            retry_at_ms: None,
        }),
    }
}
fn unknown(name: &str) -> Candidate {
    let mut c = candidate(name, 0.0, 0.0);
    let q = c.quota.as_mut().unwrap();
    q.windows.clear();
    q.problem = Some(QuotaProblem::Unknown);
    c
}
fn input(lab: &Lab, candidates: Vec<Candidate>) -> SelectionInput {
    SelectionInput {
        pool: lab.configure(&candidates),
        model: Some("model-a".into()),
        auto: true,
        size: AccountTaskSize::Medium,
        candidates,
        excluded: vec![],
        required_account: None,
        minimum: [None, None],
    }
}

fn image_job(account: String, allocation: Allocation, id: &str) -> crate::image::Job {
    crate::image::Job {
        begin: ImageBegin {
            id: id.into(),
            prompt: "fixture".into(),
            profile: "image".into(),
            account: None,
            transparent: false,
            inputs: vec![],
        },
        machine: "m".into(),
        session: "s".into(),
        project: "demo".into(),
        owner: "thread:t-0001".into(),
        model: "model-a".into(),
        effort: "high".into(),
        view: ImageView {
            engine: aaa_proto::ImageEngine::Codex,
            id: id.into(),
            state: ImageState::Running,
            account: Some(account),
            reason: "fixture".into(),
            outputs: vec![],
            total_tokens: None,
        },
        allocation: Some(allocation),
        launched: true,
    }
}

fn choose(lab: &Lab, input: &SelectionInput) -> anyhow::Result<(String, Allocation)> {
    input.select(&lab.h.db.conn_for_test(), NOW)
}

fn codex_auth() -> String {
    serde_json::json!({"tokens": {
        "access_token": aaa_test_support::token("pool-access"),
        "refresh_token": aaa_test_support::token("pool-refresh")
    }})
    .to_string()
}

fn codex_profile() -> ResolvedProfile {
    ResolvedProfile {
        harness: "codex".into(),
        model: "model-a".into(),
        effort: "high".into(),
        args: vec![],
        command: vec![],
        env: Default::default(),
    }
}

// 필요: 실제 금고·목록·저장 캐시·재열기·공통 배정 경로에서 이번 운영 회귀를 재현한다.
#[tokio::test]
async fn persisted_usage_auth_errors_do_not_block_a_healthy_account_after_reopen() {
    let l = Lab::new();
    l.h.register_account("work", "codex", &codex_auth()).unwrap();
    let generation = l.h.accounts.generation("work").unwrap();
    let now = util::now_ms();
    let good = QuotaSnapshot {
        input_missing: None,
        generation: generation.clone(),
        source: QuotaSource::CodexRpc,
        sampled_at_ms: now - 180_001,
        windows: vec![QuotaWindow {
            limit_id: "codex".into(),
            window_id: "weekly".into(),
            scope: None,
            duration_mins: Some(10080),
            used_percent: 19.0,
            observed_at_ms: now - 180_001,
            resets_at_ms: Some(now + 3_600_000),
        }],
        problem: None,
        retry_at_ms: None,
    };
    let reading = |snapshot: &QuotaSnapshot| serde_json::json!({"snapshot": snapshot, "machine": "host", "received_at_ms": snapshot.sampled_at_ms});
    for problem in [QuotaProblem::Expired, QuotaProblem::Locked] {
        for history in [true, false] {
            let mut failed = good.clone();
            failed.sampled_at_ms = now;
            failed.problem = Some(problem);
            if !history {
                failed.windows.clear();
            }
            let saved = if history { serde_json::json!({"host": reading(&good)}) } else { serde_json::json!({}) };
            let entry = serde_json::json!({
                "generation": generation, "attempted_ms": now, "next_ms": now + 60_000,
                "readings": {"host": reading(&failed)}, "last_known": saved
            });
            l.h.db.set_meta("account-quota-v1/work", &entry.to_string()).unwrap();
            let reopened = Host::open(l.h.cfg.clone(), l._root.0.join("host")).unwrap();
            assert_eq!(reopened.account_views(false).unwrap()[0].health, Some(AccountHealth::Ok));
            let input = reopened
                .account_selection_input("demo", &codex_profile(), None, AccountTaskSize::Medium)
                .await
                .unwrap()
                .unwrap();
            let (name, allocation) = input
                .select(&reopened.db.conn_for_test(), util::now_ms())
                .unwrap_or_else(|e| panic!("{problem:?}, history={history}: 정상 계정 배정 실패: {e}"));
            assert_eq!(name, "work");
            assert!(allocation.selection.unobserved);
            assert!(allocation.selection.reason.contains(if history { "81.0%" } else { "판단 불가" }));
        }
    }
}

// 필요: 조회 실패를 허용해도 실제 갱신 거부·만료·금고 잠김과 인증 세대 경계는 지킨다.
#[tokio::test]
async fn real_auth_failures_still_block_and_old_rejections_do_not_poison_a_new_login() {
    let l = Lab::new();
    let first = l.h.register_account("work", "codex", &codex_auth()).unwrap();
    let original_generation = l.h.accounts.generation("work").unwrap();
    let profile = codex_profile();
    let prepare = || l.h.account_selection_input("demo", &profile, None, AccountTaskSize::Medium);
    l.h.account_refresh_seen(
        "work",
        &crate::accounts::RefreshOutcome::Rejected(crate::accounts::RefreshFailure::provider(401, None)),
        first.version,
        None,
    );
    let input = prepare().await.unwrap().unwrap();
    assert!(choose(&l, &input).unwrap_err().to_string().contains("인증 끊김"));
    l.h.db.set_meta("account-meta:work", &serde_json::json!({"expires_ms": 1}).to_string()).unwrap();
    assert!(choose(&l, &prepare().await.unwrap().unwrap()).unwrap_err().to_string().contains("인증 끊김"));
    l.h.account_logged_in("work", &Default::default(), false).unwrap();
    let root = l._root.0.join("host");
    std::fs::rename(root.join("secrets.key"), root.join("held.key")).unwrap();
    let locked = prepare().await.unwrap().unwrap();
    std::fs::rename(root.join("held.key"), root.join("secrets.key")).unwrap();
    assert!(choose(&l, &locked).unwrap_err().to_string().contains("인증 잠김·없음"));
    l.h.register_account("work", "codex", &codex_auth()).unwrap();
    l.h.account_refresh_seen(
        "work",
        &crate::accounts::RefreshOutcome::Rejected(crate::accounts::RefreshFailure::provider(401, None)),
        first.version,
        None,
    );
    let input = prepare().await.unwrap().unwrap();
    let (_, allocation) = choose(&l, &input).unwrap();
    assert_ne!(allocation.generation, original_generation);
    assert_eq!(l.h.account_views(false).unwrap()[0].health, Some(AccountHealth::Ok));
}

// 필요: 관측 수집과 무관하게 시작한다는 사용자 계약과 알려진 한도의 경계를 지킨다.
#[test]
fn unknown_stale_failed_partial_and_invalid_usage_never_waits_or_requires_a_first_run() {
    let l = Lab::new();
    for mode in [
        "unknown",
        "missing",
        "stale",
        "failed",
        "reset",
        "partial",
        "nan",
        "clock",
        "no-reset",
        "conflict",
        "rate-unknown",
        "usage-expired",
        "usage-locked",
    ] {
        // Host/DB 준비만 공유한다. 각 입력은 이력 없는 새 계정으로 처음·두 번째·종료 뒤를 모두 검사한다.
        let account = format!("work-{mode}");
        let mut c = candidate(&account, 20.0, 20.0);
        if mode == "missing" {
            c.quota = None;
        }
        if let Some(q) = &mut c.quota {
            match mode {
                "unknown" => {
                    q.windows.clear();
                    q.problem = Some(QuotaProblem::Unknown);
                }
                "stale" => q.windows[0].window.observed_at_ms = NOW - 120001,
                "failed" => q.problem = Some(QuotaProblem::Failed),
                "reset" => q.windows[0].window.resets_at_ms = Some(NOW),
                "partial" => {
                    q.windows.remove(0);
                    q.windows[0].window.used_percent = 10.0;
                }
                "nan" => q.windows[0].window.used_percent = f64::NAN,
                "clock" => q.windows[0].window.observed_at_ms = NOW + 30001,
                "no-reset" => q.windows[0].window.resets_at_ms = None,
                "conflict" => q.windows[0].conflict = true,
                "rate-unknown" => q.problem = Some(QuotaProblem::RateLimited),
                "usage-expired" => q.problem = Some(QuotaProblem::Expired),
                "usage-locked" => q.problem = Some(QuotaProblem::Locked),
                _ => {}
            }
        }
        let p = input(&l, vec![c]);
        let (name, allocation) = choose(&l, &p).unwrap();
        assert_eq!(allocation.selection.unobserved, mode != "partial", "{mode}: 들어온 주간 창만으로 판단한다");
        if mode != "partial" {
            assert!(allocation.selection.reason.contains("판단"));
        }
        let id = l.seed(&name, allocation, ThreadStatus::Starting, true);
        assert_eq!(choose(&l, &p).unwrap().0, account, "{mode}: 두 번째도 시작한다");
        l.h.update_rec("demo", &id, |r| r.status = ThreadStatus::Resolved).unwrap();
        assert!(choose(&l, &p).is_ok(), "{mode}: 종료 뒤 관측이 없어도 시작한다");
    }
}

#[test]
fn only_confirmed_usage_limits_exclude_an_authenticated_candidate() {
    let l = Lab::new();
    let mut full = candidate("full", 100.0, 20.0);
    full.quota.as_mut().unwrap().windows.pop(); // 필수 창 누락으로 알려진 고갈을 지우지 않는다.
    let mut p = input(&l, vec![full, candidate("almost", 99.0, 99.0)]);
    assert_eq!(choose(&l, &p).unwrap().0, "almost", "예상 %와 안전 여유로 차단하지 않는다");
    p.candidates[1].quota.as_mut().unwrap().windows[0].window.used_percent = 100.0;
    assert!(choose(&l, &p).unwrap_err().to_string().contains("사용 한도 도달"));
    p.candidates[0].quota.as_mut().unwrap().windows[0].window.scope = Some("other-model".into());
    assert_eq!(choose(&l, &p).unwrap().0, "full");
    p.candidates[0].quota.as_mut().unwrap().windows[0].window.scope = None;
    p.candidates[0].quota.as_mut().unwrap().windows[0].window.observed_at_ms = NOW - 120001;
    assert!(choose(&l, &p).unwrap_err().to_string().contains("사용 한도 도달"), "2분 뒤에도 리셋 전 한도는 유지한다");
    p.candidates[0].quota.as_mut().unwrap().windows[0].window.resets_at_ms = Some(NOW);
    assert_eq!(choose(&l, &p).unwrap().0, "full", "리셋 경계에서는 이전 한도로 막지 않는다");
    let mut c = unknown("limited");
    let q = c.quota.as_mut().unwrap();
    q.problem = Some(QuotaProblem::RateLimited);
    q.retry_at_ms = Some(NOW + 1000);
    let p = input(&l, vec![c]);
    assert!(choose(&l, &p).unwrap_err().to_string().contains("사용 한도 도달"));
}

#[test]
fn active_jobs_then_recent_assignment_balance_accounts_without_legacy_groups_or_models() {
    let l = Lab::new();
    let mut a = unknown("a");
    a.member.group = "shared".into();
    a.member.models = vec!["unused".into()];
    let mut b = unknown("b");
    b.member.group = "shared".into();
    let p = input(&l, vec![b, a]);
    let (name, mut allocation) = choose(&l, &p).unwrap();
    assert_eq!(name, "a", "잔량을 모르면 기존 차례로 분산한다");
    allocation.selection.selected_at_ms = NOW - 20;
    let a = l.seed(&name, allocation, ThreadStatus::Open, true);
    let (name, mut allocation) = choose(&l, &p).unwrap();
    assert_eq!(name, "b");
    allocation.selection.selected_at_ms = NOW - 10;
    let b = l.seed(&name, allocation, ThreadStatus::Open, true);
    assert_eq!(choose(&l, &p).unwrap().0, "a", "작업 수가 같으면 오래전에 배정한 계정");
    l.h.update_rec("demo", &b, |r| r.status = ThreadStatus::Resolved).unwrap();
    assert_eq!(choose(&l, &p).unwrap().0, "b", "종료 후 관측 지연은 진행 중 작업이 아니다");
    let (name, allocation) = choose(&l, &p).unwrap();
    let id = util::new_id();
    l.h.image_save(&image_job(name, allocation, &id)).unwrap();
    assert_eq!(choose(&l, &p).unwrap().0, "a", "진행 중 이미지는 같은 계정 작업 수에 포함한다");
    l.h.update_rec("demo", &a, |r| r.account_allocation.as_mut().unwrap().released = true).unwrap();
    assert_eq!(choose(&l, &p).unwrap().0, "a", "예약 해제 여부와 실제 진행 상태는 다르다");
}

#[test]
fn concurrent_selection_and_receipts_are_atomic_across_projects() {
    let l = Lab::new();
    let p = Arc::new(input(&l, vec![unknown("a"), unknown("b")]));
    let gate = Arc::new(Barrier::new(8));
    let jobs: Vec<_> = (0..8)
        .map(|n| {
            let h = l.h.clone();
            let gate = gate.clone();
            let p = p.clone();
            std::thread::spawn(move || {
                gate.wait();
                let project = if n % 2 == 0 { "demo" } else { "other" };
                h.db.thread_insert_transaction(project, Some(&format!("once-{n}")), None, None, None, |tx, id| {
                    let (name, allocation) = p.select(tx, NOW)?;
                    let mut r = ThreadRec::starting(project, "job", "m", "claude", Role::Worker, ThreadKind::Dir, NOW);
                    r.id = id.into();
                    r.account = Some(name);
                    r.account_allocation = Some(allocation);
                    r.launch_sent = true;
                    Ok(serde_json::to_string(&r)?)
                })
                .unwrap()
            })
        })
        .collect();
    for job in jobs {
        job.join().unwrap();
    }
    let records: Vec<ThreadRec> =
        l.h.db.threads(None).unwrap().iter().map(|s| serde_json::from_str(s).unwrap()).collect();
    assert_eq!(records.len(), 8);
    assert_eq!(records.iter().filter(|r| r.account.as_deref() == Some("a")).count(), 4);
    assert!(
        !l.h.db
            .thread_insert_transaction("demo", Some("once-0"), None, None, None, |_, _| {
                panic!("같은 영수증은 다시 선택하지 않는다")
            })
            .unwrap()
            .1
    );
    assert_eq!(l.h.db.threads(None).unwrap().len(), 8);
}

#[tokio::test]
async fn pool_changes_require_human_control_compare_revisions_and_ignore_legacy_fields() {
    let l = Lab::new();
    l.h.accounts.import("work", "claude", &aaa_test_support::token("fixture-pool-token-01234567890123456789")).unwrap();
    let request = FrontRequest::AccountPoolMember {
        revision: l.h.account_pool().unwrap().revision,
        account: "work".into(),
        member: Some(AccountPoolMember {
            account: "work".into(),
            group: "shared".into(),
            models: vec!["model-a".into()],
        }),
    };
    for (role, actor) in [
        (DeviceRole::Reader, "device:reader"),
        (DeviceRole::Local, "local:cli@pane"),
        (DeviceRole::Local, "worker:demo/t-0001"),
        (DeviceRole::Local, "detached:cli"),
    ] {
        assert_eq!(l.h.call(role, actor, request.clone()).await.unwrap_err().code, ErrorCode::Forbidden);
    }
    l.h.call(DeviceRole::Controller, "device:control", request.clone()).await.unwrap();
    assert_eq!(
        l.h.call(DeviceRole::Controller, "device:control", request).await.unwrap_err().code,
        ErrorCode::Conflict
    );
    let pool = l.h.account_pool().unwrap();
    assert_eq!(pool.members[0].group, "work");
    assert!(pool.members[0].models.is_empty());
    assert!(pool.projects.is_empty());
    assert!(
        l.h.pool_project_set(&pool.revision, "demo", true, "local:cli")
            .unwrap_err()
            .message
            .contains("프로젝트 참여 설정은 없어졌다")
    );
    l.h.pool_forget("work").unwrap();
    assert!(l.h.account_pool().unwrap().members.is_empty());
}

#[tokio::test]
async fn host_uses_only_same_harness_and_never_waits_for_usage_refresh() {
    let l = Lab::new();
    l.h.register_account("one", "claude", &aaa_test_support::token("fixture-model-one-01234567890123456789")).unwrap();
    // 옛 실행의 인증 파일이 없어져도 다른 정상 계정의 시작을 막지 않는다.
    let mut pool = l.h.account_pool().unwrap();
    pool.members.push(AccountPoolMember { account: "missing".into(), group: "legacy".into(), models: vec![] });
    l.h.db.set_meta(CONFIG, &serde_json::to_string(&pool).unwrap()).unwrap();
    l.h.db
        .thread_insert_next("demo", |id| {
            let mut rec = ThreadRec::starting("demo", "옛 실행", "m", "claude", Role::Worker, ThreadKind::Dir, NOW);
            rec.id = id.into();
            rec.account = Some("missing".into());
            rec.status = ThreadStatus::Open;
            serde_json::to_string(&rec).unwrap()
        })
        .unwrap();

    let profile = ResolvedProfile {
        harness: "claude".into(),
        model: "any-model".into(),
        effort: "high".into(),
        args: vec![],
        command: vec![],
        env: Default::default(),
    };
    let lock = l.h.account_quota.lock().await;
    let prepared = l.h.account_selection_input("demo", &profile, None, AccountTaskSize::Medium);
    tokio::pin!(prepared);
    let std::task::Poll::Ready(result) = futures_util::poll!(&mut prepared) else {
        panic!("관측 RPC 잠금을 기다리지 않는다");
    };
    let p = result.unwrap().unwrap();
    assert_eq!(choose(&l, &p).unwrap().0, "one");
    drop(lock);
    l.h.pool_forget("missing").unwrap();
    let profile = ResolvedProfile { harness: "codex".into(), ..profile.clone() };
    assert!(
        l.h.account_selection_input("demo", &profile, None, AccountTaskSize::Medium).await.unwrap().is_none(),
        "다른 harness만 등록돼도 기본 시작으로 돌아간다"
    );
    let revision = l.h.account_pool().unwrap().revision;
    l.h.pool_member_set(&revision, "one", None, "local:cli").unwrap();
    l.h.register_account("one", "claude", &aaa_test_support::token("fixture-renewed-one-01234567890123456789"))
        .unwrap();
    assert!(l.h.account_pool().unwrap().members.is_empty(), "다시 로그인은 사용 해제를 되돌리지 않는다");
}

#[test]
fn migration_preserves_the_original_and_membership_without_rewriting_running_threads() {
    let l = Lab::new();
    let p = input(&l, vec![unknown("work")]);
    let (name, allocation) = choose(&l, &p).unwrap();
    let id = l.seed(&name, allocation, ThreadStatus::Open, true);
    let before = l.h.load("demo", &id).unwrap();
    let original = r#"{"revision":"legacy","members":[{"account":"work","group":"claude","models":["old-model"]}],"projects":["old-project"]}"#;
    l.h.db.set_meta("account-pool-v1", original).unwrap();
    l.h.db.conn_for_test().execute("DELETE FROM meta WHERE key=?1", [CONFIG]).unwrap();
    l.h.pool_migrate().unwrap();
    let pool = l.h.account_pool().unwrap();
    assert_eq!(pool.members[0].account, "work");
    assert_eq!(pool.members[0].group, "work");
    assert!(pool.members[0].models.is_empty());
    assert!(pool.projects.is_empty());
    assert_eq!(l.h.db.meta("account-pool-v1").unwrap().as_deref(), Some(original));
    assert_eq!(serde_json::to_value(l.h.load("demo", &id).unwrap()).unwrap(), serde_json::to_value(before).unwrap());
    l.h.pool_member_set(&pool.revision, "work", None, "local:cli").unwrap();
    l.h.pool_migrate().unwrap();
    assert!(l.h.account_pool().unwrap().members.is_empty(), "이전을 다시 실행해 사용 해제를 되돌리지 않는다");
}
#[test]
fn ended_reservations_wait_for_observations_after_exit_and_survive_relogin() {
    let l = Lab::new();
    l.h.accounts.import("work", "claude", &aaa_test_support::token("fixture-end-canary-01234567890123456789")).unwrap();
    let mut p = input(&l, vec![candidate("work", 60.0, 60.0)]);
    p.candidates[0].generation = l.h.accounts.generation("work").unwrap();
    let (name, mut allocation) = choose(&l, &p).unwrap();
    let now = util::now_ms();
    allocation.ended_at_ms = Some(now - 1);
    let id = l.seed(&name, allocation, ThreadStatus::Resolved, true);
    let mut q = p.candidates[0].quota.clone().unwrap();
    for w in &mut q.windows {
        w.window.observed_at_ms = now - 2;
        w.window.resets_at_ms = Some(now + 3_600_000);
    }
    l.h.pool_reconcile(&AccountQuotaReport { accounts: vec![q.clone()] }).unwrap();
    assert!(
        !l.h.load("demo", &id).unwrap().account_allocation.unwrap().released,
        "종료 전 관측은 예약을 대체하지 않는다"
    );
    l.h.accounts
        .import("work", "claude", &aaa_test_support::token("fixture-end-renewed-01234567890123456789"))
        .unwrap();
    for w in &mut q.windows {
        w.window.observed_at_ms = now;
    }
    l.h.pool_reconcile(&AccountQuotaReport { accounts: vec![q] }).unwrap();
    assert!(
        l.h.load("demo", &id).unwrap().account_allocation.unwrap().released,
        "끝난 실행의 예약은 다시 로그인 뒤에도 종료 이후의 관측으로 교체한다"
    );
}

#[test]
fn image_restart_recovers_auth_without_replaying_or_releasing_unknown_history() {
    let l = Lab::new();
    let selected = input(&l, vec![candidate("work", 85.0, 85.0)]);
    let (account, allocation) =
        l.h.db.image_transaction(|tx| selected.select_with_percent(tx, NOW, crate::image::RESERVE)).unwrap();
    let id = util::new_id();
    let job = image_job(account.clone(), allocation.clone(), &id);
    l.h.image_save(&job).unwrap();
    let dir = l.h.image_dir(&id).unwrap();
    let home = dir.join("rpc-home");
    util::ensure_private_dir(&home).unwrap();
    util::write_private(&home.join("auth.json"), aaa_test_support::token("auth-to-recover").as_bytes()).unwrap();
    util::write_private(&home.join("output.png"), b"preserved-result").unwrap();
    let queued = util::new_id();
    let mut q = image_job(account, allocation, &queued);
    q.launched = false;
    q.view.state = ImageState::Queued;
    l.h.image_save(&q).unwrap();
    l.h.image_recover().unwrap();
    let read = |id: &str| {
        serde_json::from_str::<crate::image::Job>(&l.h.db.meta(&format!("image-job:{id}")).unwrap().unwrap()).unwrap()
    };
    let unknown = read(&id);
    assert_eq!(unknown.view.state, ImageState::Unknown);
    assert!(!unknown.allocation.unwrap().released);
    assert_eq!(read(&queued).view.state, ImageState::Waiting);
    assert!(read(&queued).allocation.unwrap().released);
    assert!(!home.join("auth.json").exists());
    assert_eq!(std::fs::read(home.join("output.png")).unwrap(), b"preserved-result");
    l.h.image_recover().unwrap();
    assert_eq!(read(&id).view.state, ImageState::Unknown);
    // 잔량 15%p에서 불명 이미지 5%p와 안전 여유 10%p를 유지한다.
    assert!(
        l.h.db.image_transaction(|tx| selected.select_with_percent(tx, NOW, crate::image::RESERVE)).is_ok(),
        "불명 실행 이력은 보존하되 예상 소비량으로 새 시작을 막지 않는다"
    );
}

#[test]
fn concurrent_image_claims_keep_distinct_history_and_end_after_new_observations() {
    let l = Lab::new();
    let selected = input(&l, vec![candidate("work", 85.0, 85.0)]);
    let barrier = Barrier::new(2);
    let results = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    barrier.wait();
                    l.h.db.image_transaction(|tx| {
                        let (account, allocation) = selected.select_with_percent(tx, NOW, crate::image::RESERVE)?;
                        let id = util::new_id();
                        let job = image_job(account, allocation, &id);
                        tx.execute(
                            "INSERT INTO meta(key,value) VALUES(?1,?2)",
                            [format!("image-job:{id}"), serde_json::to_string(&job)?],
                        )?;
                        Ok(id)
                    })
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>()
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 2);
    let id = results.into_iter().find_map(Result::ok).unwrap();
    let mut job: crate::image::Job =
        serde_json::from_str(&l.h.db.meta(&format!("image-job:{id}")).unwrap().unwrap()).unwrap();
    let now = util::now_ms();
    let ended = now - 100;
    job.view.state = ImageState::Succeeded;
    job.allocation.as_mut().unwrap().ended_at_ms = Some(ended);
    l.h.image_save(&job).unwrap();
    let mut q = candidate("work", 0.0, 0.0).quota.unwrap();
    for w in &mut q.windows {
        w.window.observed_at_ms = ended - 1;
        w.window.resets_at_ms = Some(now + 60_000);
    }
    let mut report = AccountQuotaReport { accounts: vec![q] };
    l.h.image_reconcile(&report).unwrap();
    let read = || {
        serde_json::from_str::<crate::image::Job>(&l.h.db.meta(&format!("image-job:{id}")).unwrap().unwrap()).unwrap()
    };
    assert!(!read().allocation.unwrap().released);
    for w in &mut report.accounts[0].windows {
        w.window.observed_at_ms = now;
    }
    l.h.image_reconcile(&report).unwrap();
    assert!(read().allocation.unwrap().released);
}

// 통신 조회가 없는 가짜 연결이다. 기동 전에 이미 해석한 profile·머신을 다시 RPC로 묻지 않아야 한다.
fn connect_pool_machine(l: &Lab) {
    l.h.agent_connected(
        &AgentHello {
            proto: AGENT_LINK,
            machine_id: "m".into(),
            machine_name: "mac-a".into(),
            boot_id: "boot".into(),
            os: "test".into(),
            arch: "test".into(),
            software: "test".into(),
            features: vec!["host_profiles.v1".into(), "account_auth.v1".into()],
            dev_mode: true,
            sha256: None,
            selfcheck: None,
            sessions: vec![],
            identity: None,
            harness: vec![],
        },
        true,
        crate::AgentConn::new(aaa_common::conn::spawn_writer(tokio::io::sink(), MAX_FRAME), 1),
    );
}

#[test]
fn direct_start_claims_before_publishing_a_new_job() {
    let l = Lab::new();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        connect_pool_machine(&l);
        let id = "new-job";
        let key = job_key("demo", id);
        let mut job = job_fixture(id);
        // 잠금 순서만 검사한다. 실제 계정 선정을 하기 전에 시작을 끝낸다.
        job.args.task.clear();
        let guard = l.h.claim_thread("demo", "account-new-job").unwrap();
        let submit = l.h.pool_submit(job.args, &job.actor, None, None, false);
        tokio::pin!(submit);
        assert!(futures_util::poll!(&mut submit).is_pending());
        assert!(l.h.db.meta(&key).unwrap().is_none(), "잠금 전에는 새 작업을 배경 배정에 공개하지 않는다");
        l.h.pool_pass("demo").await.unwrap();
        drop(guard);

        let response = submit.await.unwrap();
        assert!(matches!(response, FrontResponse::AccountStart { start }
            if start.state == AccountStartState::Failed && start.reason == "제목·할 일이 비었다"));
        assert_eq!(l.h.pool_job("demo", id).unwrap().view.state, AccountStartState::Failed);
    });
    drop(runtime);
}

#[test]
fn waiting_direct_start_keeps_one_task_across_passes_and_request_replays() {
    let l = Lab::new();
    // 연결 때 예약한 rewatch도 Host를 쥔다. runtime을 Lab보다 먼저 닫아 DB 수명을 끝낸다.
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        l.h.accounts
            .import("blocked", "claude", &aaa_test_support::token("fixture-blocked-01234567890123456789"))
            .unwrap();
        let mut meta = l.h.account_meta("blocked");
        meta.rejected_ms = Some(util::now_ms());
        l.h.db.set_meta("account-meta:blocked", &serde_json::to_string(&meta).unwrap()).unwrap();
        l.configure(&[unknown("blocked")]);
        connect_pool_machine(&l);
        let mut job = queued_job(&l, "one-task");
        job.profile_revision = l.h.profile_revision(&job.args).unwrap();
        l.h.db.set_meta(&job_key("demo", &job.view.id), &serde_json::to_string(&job).unwrap()).unwrap();
        for _ in 0..2 {
            let response = l.h.pool_run("demo", &job.view.id, true).await.unwrap();
            assert!(
                matches!(response, FrontResponse::AccountStart { start } if start.state == AccountStartState::Queued)
            );
        }
        let response = l.h.pool_submit(job.args, &job.actor, None, None, true).await.unwrap();
        assert!(matches!(response, FrontResponse::AccountStart { start } if start.state == AccountStartState::Queued));
        let board = l.h.task_board("demo").unwrap();
        assert_eq!(board.tasks.len(), 1, "대기 pass마다 새 할 일을 만들지 않는다");
        assert_eq!(board.tasks[0].machine.as_deref(), Some("mac-a"));
        assert!(board.tasks[0].thread.is_none());
        let id = board.tasks[0].id.clone();
        assert_eq!(l.h.pool_job("demo", &job.view.id).unwrap().args.start_task.unwrap().id, id);
        let reopened = Host::open(l.h.cfg.clone(), l._root.0.join("host")).unwrap();
        assert_eq!(reopened.pool_job("demo", &job.view.id).unwrap().args.start_task.unwrap().id, id);
        assert!(reopened.db.threads(None).unwrap().is_empty());
    });
    drop(runtime);
}

#[test]
fn failure_after_waiting_reaches_the_inbox_once() {
    let l = Lab::new();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    runtime.block_on(async {
        connect_pool_machine(&l);
        // 저장한 profile 판과 지금 판이 달라 다음 pass에서 시작하지 못한다.
        let job = queued_job(&l, "changed-while-waiting");
        for _ in 0..2 {
            l.h.pool_pass("demo").await.unwrap();
        }
        assert_eq!(l.h.pool_job("demo", &job.view.id).unwrap().view.state, AccountStartState::Failed);
        let items: Vec<_> =
            l.h.db
                .inbox_list(Some("demo"), false)
                .unwrap()
                .into_iter()
                .filter(|i| i.item_kind == "task-start")
                .collect();
        assert_eq!(items.len(), 1, "끝난 실패를 pass마다 다시 알리지 않는다");
        assert_eq!(items[0].event, "account start failed");
        assert!(items[0].summary.contains("모델·effort 설정이 바뀌었다"), "{}", items[0].summary);
        let task = l.h.pool_job("demo", &job.view.id).unwrap().args.start_task.unwrap();
        assert_eq!(Some(items[0].subject.clone()), task.short_id);
    });
    drop(runtime);
}

fn job_fixture(id: &str) -> Job {
    Job {
        args: StartArgs {
            automatic_workspace: None,
            start_task: None,
            pool: Some(PoolRequest { id: id.into(), size: AccountTaskSize::Medium }),
            over_limit: None,
            reservation: None,
            machine_override: None,
            account: None,
            holds: vec![],
            project: "demo".into(),
            title: "대기".into(),
            machine: Some("m".into()),
            profile: "claude".into(),
            kind: ThreadKind::Dir,
            repo: None,
            base: None,
            task: "task".into(),
            role: Role::Worker,
            attachments: vec![],
            design: None,
        },
        actor: "local:cli".into(),
        picked: None,
        start_text: None,
        refreshed_task: None,
        profile_revision: "fixture".into(),
        view: AccountStartView {
            id: id.into(),
            project: "demo".into(),
            title: "대기".into(),
            size: AccountTaskSize::Medium,
            state: AccountStartState::Queued,
            thread: None,
            reason: "대기".into(),
            created_at_ms: NOW,
        },
    }
}

fn queued_job(l: &Lab, id: &str) -> Job {
    let job = job_fixture(id);
    l.h.db.set_meta(&job_key("demo", id), &serde_json::to_string(&job).unwrap()).unwrap();
    job
}

#[tokio::test]
async fn cancel_rechecks_a_receipt_committed_by_the_inflight_allocation() {
    let l = Lab::new();
    let job = queued_job(&l, "allocated-during-cancel");
    let guard = l.h.claim_thread("demo", "account-allocated-during-cancel").unwrap();
    let cancel = l.h.pool_cancel("demo", &job.view.id, "local:cli");
    tokio::pin!(cancel);
    assert!(futures_util::poll!(&mut cancel).is_pending());
    l.h.db.set_meta(&receipt("demo", &job.view.id), "t-0001").unwrap();
    drop(guard);
    let error = cancel.await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
    assert_eq!(error.message, "이미 시작한 thread는 thread에서 끝낸다");
    assert_eq!(l.h.pool_job("demo", &job.view.id).unwrap().view.state, AccountStartState::Queued);
    assert_eq!(l.h.db.meta(&receipt("demo", &job.view.id)).unwrap().as_deref(), Some("t-0001"));
}

#[tokio::test]
async fn cancel_preserves_reader_denial_missing_jobs_and_repeated_cancellation() {
    let l = Lab::new();
    let job = queued_job(&l, "human-cancel");
    let request = FrontRequest::AccountStartCancel { project: "demo".into(), id: job.view.id.clone() };
    // Reader의 쓰기 거부는 배정 잠금이 잡혀 있어도 기다리지 않고 끝나야 한다.
    let guard = l.h.claim_thread("demo", "account-human-cancel").unwrap();
    assert_eq!(
        l.h.call(DeviceRole::Reader, "device:reader", request.clone()).await.unwrap_err().code,
        ErrorCode::Forbidden
    );
    drop(guard);
    assert_eq!(l.h.pool_cancel("demo", "missing", "local:cli").await.unwrap_err().code, ErrorCode::NotFound);
    for _ in 0..2 {
        let result = l.h.call(DeviceRole::Controller, "device:control", request.clone()).await.unwrap();
        assert!(matches!(result, FrontResponse::AccountStart { start } if start.state == AccountStartState::Cancelled));
    }
}

#[test]
fn automation_thresholds_filter_the_selected_account_and_ignore_missing_windows() {
    let l = Lab::new();
    let mut p = input(&l, vec![candidate("a", 96.0, 20.0), candidate("b", 20.0, 20.0)]);
    p.minimum = [Some(5.0), Some(10.0)];
    assert_eq!(choose(&l, &p).unwrap().0, "b", "작업 수 동률이어도 문턱 아래 계정은 고르지 않는다");
    p.candidates[1].quota.as_mut().unwrap().windows[1].window.used_percent = 91.0;
    assert!(choose(&l, &p).unwrap_err().to_string().contains("자동화 사용량 문턱"));
    p.candidates[0].quota.as_mut().unwrap().windows.remove(0);
    assert_eq!(choose(&l, &p).unwrap().0, "a", "5시간 창이 없으면 들어온 주간 창만 판정한다");
}

// 필요: 조회 실패 사례의 11% 대신 65% 계정을 실제 배정하고 주간 리셋 경계를 지킨다.
#[test]
fn last_weekly_quota_ranks_accounts_and_reset_restores_full_capacity() {
    let l = Lab::new();
    let mut low = candidate("a", 1.0, 89.0);
    let mut high = candidate("b", 80.0, 35.0);
    for c in [&mut low, &mut high] {
        let q = c.quota.as_mut().unwrap();
        for w in &mut q.windows {
            w.window.observed_at_ms = NOW - 600_001;
        }
        c.last_quota = Some(q.clone());
        q.windows.clear();
        q.problem = Some(QuotaProblem::Failed);
    }
    let mut p = input(&l, vec![low, high, unknown("c")]);
    let (name, allocation) = choose(&l, &p).unwrap();
    assert_eq!(name, "b");
    assert!(allocation.selection.unobserved);
    assert!(allocation.selection.reason.contains("마지막 관측으로 판단 잔량 65.0%"));
    l.seed(&name, allocation, ThreadStatus::Open, true);
    assert_eq!(choose(&l, &p).unwrap().0, "b", "잔량이 작업 수보다 먼저다");
    p.candidates[0].last_quota.as_mut().unwrap().windows[1].window.resets_at_ms = Some(NOW + 1);
    let (name, allocation) = choose(&l, &p).unwrap();
    assert_eq!(name, "a", "리셋 직전 남은 11%는 곧 버려지므로 먼저 쓴다(1시간 하한: 11 > 65÷168)");
    assert!(allocation.selection.reason.contains("잔량 11.0%"), "리셋 직전에는 원래 잔량이다");
    p.candidates[0].last_quota.as_mut().unwrap().windows[1].window.resets_at_ms = Some(NOW);
    let (name, allocation) = choose(&l, &p).unwrap();
    assert_eq!(name, "a");
    assert!(allocation.selection.reason.contains("100.0%"));
    p.candidates[0].last_quota.as_mut().unwrap().windows[1].window.resets_at_ms = None;
    assert_eq!(choose(&l, &p).unwrap().0, "b", "리셋을 모르면 채워졌다고 추정하지 않는다");
    // 현재 정상 조회는 같은 계정의 지난 기록보다 먼저 쓴다.
    p.candidates[0].quota = candidate("a", 50.0, 1.0).quota;
    assert_eq!(choose(&l, &p).unwrap().0, "a");
    p.candidates[0].quota.as_mut().unwrap().windows[1].window.used_percent = 99.0;
    assert_eq!(choose(&l, &p).unwrap().0, "b");
}

// 필요: 시각 오류·충돌·다른 모델 잔량은 자동 배정 근거로 쓰면 안 된다.
#[test]
fn last_quota_ignores_invalid_conflicting_and_unrelated_windows() {
    let l = Lab::new();
    for mode in ["nan", "clock", "conflict", "scope"] {
        let mut c = candidate("a", 0.0, 0.0);
        let q = c.quota.as_mut().unwrap();
        q.problem = Some(QuotaProblem::Failed);
        q.windows.remove(0);
        let w = &mut q.windows[0];
        match mode {
            "nan" => w.window.used_percent = f64::NAN,
            "clock" => w.window.observed_at_ms = NOW + 30_001,
            "conflict" => w.conflict = true,
            "scope" => w.window.scope = Some("other-model".into()),
            _ => unreachable!(),
        }
        let p = input(&l, vec![c, candidate("b", 50.0, 50.0)]);
        assert_eq!(choose(&l, &p).unwrap().0, "b", "{mode}");
    }
}

// 필요: 다른 머신의 이전 성공이 조회 실패 직전의 더 최근 정상 기록을 덮지 않게 한다.
#[test]
fn newest_saved_weekly_observation_beats_an_older_still_fresh_source() {
    let l = Lab::new();
    let mut c = candidate("a", 20.0, 5.0);
    c.last_quota = candidate("a", 20.0, 95.0).quota;
    for w in &mut c.quota.as_mut().unwrap().windows {
        w.window.observed_at_ms -= 1000;
    }
    let p = input(&l, vec![c, candidate("b", 20.0, 35.0)]);
    assert_eq!(choose(&l, &p).unwrap().0, "b", "계정 a의 최신 잔량은 95%가 아니라 5%다");
}

// 필요: 10분 뒤에도 소진·자동화 문턱이 사라지지 않고 실제 배정에서 리셋 때 해제된다.
#[test]
fn idle_observation_still_excludes_exhausted_and_below_threshold_accounts_until_reset() {
    let l = Lab::new();
    for duration in [300, 10080] {
        for (used, minimum, reason) in
            [(100., [None, None], "사용 한도 도달"), (96., [Some(5.), Some(5.)], "자동화 사용량 문턱")]
        {
            let mut c = candidate("work", used, used);
            let q = c.quota.as_mut().unwrap();
            q.windows.retain(|w| w.window.duration_mins == Some(duration));
            let w = &mut q.windows[0];
            w.window.observed_at_ms = NOW - 3_600_000;
            w.window.resets_at_ms = Some(NOW + 1000);
            w.freshness = QuotaFreshness::Stale;
            let mut p = input(&l, vec![c]);
            p.minimum = minimum;
            assert!(choose(&l, &p).unwrap_err().to_string().contains(reason));
            let (_, allocation) = p.select(&l.h.db.conn_for_test(), NOW + 1000).unwrap();
            assert!(allocation.selection.unobserved, "리셋 뒤에는 마지막 기록 추정임을 남긴다");
        }
    }
}

// 필요: 요금제·입력 미제공·과거 5시간 값으로 시작을 막거나 잔량 순위를 바꾸지 않는다.
#[test]
fn session_policy_and_absence_exclude_history_from_all_allocation_checks() {
    let mut q = candidate("work", 100., 20.).quota.unwrap();
    assert!(known_limit(&q, None, NOW));
    q.session_limit = Some(false);
    assert!(!known_limit(&q, None, NOW));
    assert!(!below_usage_threshold(&q, [Some(50.), None], NOW));
    assert_eq!(fresh_windows(&q, None, NOW).unwrap().len(), 1);
    assert_eq!(remaining_quota(&q, None, NOW, false, false).unwrap().percent, 80.);
    q.session_limit = Some(true);
    q.input_missing = Some(vec![300]);
    assert!(!known_limit(&q, None, NOW));
    assert!(!below_usage_threshold(&q, [Some(50.), None], NOW));
    assert_eq!(remaining_quota(&q, None, NOW, false, false).unwrap().percent, 80.);
    q.windows.retain(|w| w.window.duration_mins == Some(300));
    assert_eq!(remaining_quota(&q, None, NOW, false, false), None);
    q.input_missing = None;
    q.windows[0].window.resets_at_ms = Some(NOW);
    assert_eq!(remaining_quota(&q, None, NOW, false, false), None, "지난 5시간 숫자를 마지막 관측으로 배정하지 않는다");
    q.windows[0].window.resets_at_ms = Some(NOW + 60000);
    assert!(known_limit(&q, None, NOW), "실제 5시간 제한은 남는다");
}

/// 주간 창만 남기고 잔량·초기화까지 시간을 정한다.
fn weekly(name: &str, weight: Option<f64>, left: f64, reset_hours: u64) -> Candidate {
    let mut c = candidate(name, 0.0, 100.0 - left);
    let q = c.quota.as_mut().unwrap();
    q.windows.retain(|w| w.window.duration_mins == Some(10080));
    q.windows[0].window.resets_at_ms = Some(NOW + reset_hours * 3_600_000);
    c.weight = weight;
    c
}

// 필요: 사용자 결정 1A·3A. 요금제 배수와 초기화까지 시간으로 곧 버려질 양을 먼저 쓴다.
#[test]
fn plan_weight_and_time_to_reset_pick_the_account_that_would_waste_most() {
    let l = Lab::new();
    // 큰 요금제(×2)·60%·19시간 뒤 초기화가 ×1·66%·3일 뒤보다 먼저다(지금 규칙은 66%를 골랐다).
    let p = input(&l, vec![weekly("small", Some(1.0), 66.0, 72), weekly("large", Some(2.0), 60.0, 19)]);
    let (name, allocation) = choose(&l, &p).unwrap();
    assert_eq!(name, "large");
    let reason = &allocation.selection.reason;
    assert!(reason.contains("최신 관측 잔량 60.0% · 요금제 ×2 · 초기화 19.0시간 뒤 · 시간당 6.32"), "{reason}");
    // 작은 계정이 6시간 뒤 초기화되면 그 66이 먼저 버려진다.
    let p = input(&l, vec![weekly("small", Some(1.0), 66.0, 6), weekly("large", Some(2.0), 60.0, 19)]);
    assert_eq!(choose(&l, &p).unwrap().0, "small");
    // 요금제를 모르면 1배로 본다: 0.6×100÷19 ≒ 3.16 < 0.7×100÷20 = 3.5.
    let p = input(&l, vec![weekly("unknown", None, 60.0, 19), weekly("known", Some(1.0), 70.0, 20)]);
    assert_eq!(choose(&l, &p).unwrap().0, "known");
    let p = input(&l, vec![weekly("unknown", None, 60.0, 19), weekly("known", Some(1.0), 59.0, 19)]);
    let (name, allocation) = choose(&l, &p).unwrap();
    assert_eq!(name, "unknown");
    assert!(allocation.selection.reason.contains("요금제 미확인 ×1"));
    // 초기화를 모르면 한 주(168시간)로 본다: 같은 잔량이면 19시간 뒤 초기화가 먼저다.
    let mut none = weekly("none", Some(1.0), 60.0, 1);
    none.quota.as_mut().unwrap().windows[0].window.resets_at_ms = None;
    let p = input(&l, vec![none, weekly("soon", Some(1.0), 60.0, 19)]);
    assert_eq!(choose(&l, &p).unwrap().0, "soon");
}

// 필요: 사용자 결정 4A. 곧 막힐 계정(주간 5% 미만·5시간 10% 미만)은 점수와 관계없이 뒤로 두되 제외하지는 않는다.
#[test]
fn nearly_exhausted_weekly_or_session_windows_go_behind_other_accounts() {
    let l = Lab::new();
    // 주간 4%·1시간 뒤 초기화는 점수(4)가 커도 주간 50%·168시간(0.3)보다 뒤다.
    let p = input(&l, vec![weekly("low", Some(1.0), 4.0, 1), weekly("plenty", Some(1.0), 50.0, 168)]);
    assert_eq!(choose(&l, &p).unwrap().0, "plenty");
    let p = input(&l, vec![weekly("low", Some(1.0), 4.0, 1)]);
    let (name, allocation) = choose(&l, &p).unwrap();
    assert_eq!(name, "low", "다른 계정이 없으면 그대로 쓴다");
    assert!(allocation.selection.reason.contains("주간 잔량 5% 미만이라 뒤로"));
    // 5시간 창 잔량 9%는 주간 점수가 커도 뒤로, 10%는 그대로 비교한다.
    for (used, expected) in [(91.0, "other"), (90.0, "session")] {
        let mut session = weekly("session", Some(2.0), 90.0, 24);
        let mut five = candidate("session", used, 0.0).quota.unwrap().windows.remove(0);
        five.window.resets_at_ms = Some(NOW + 3_600_000);
        session.quota.as_mut().unwrap().windows.push(five);
        let p = input(&l, vec![session, weekly("other", Some(1.0), 50.0, 168)]);
        assert_eq!(choose(&l, &p).unwrap().0, expected, "5시간 {used}% 사용");
    }
}

// 필요: 지정 예약은 풀 자동 선택으로 우회하지 않고 실제 인증·현재 한도만 기다린다.
#[test]
fn reserved_account_waits_for_auth_and_limit_but_query_failure_is_not_auth_failure() {
    let l = Lab::new();
    l.h.register_account("work", "codex", &codex_auth()).unwrap();
    let profile = codex_profile();
    assert!(l.h.check_reserved_account("work", &profile).is_ok(), "미관측 계정 허용");
    l.h.db.set_meta("account-meta:work", r#"{"rejected_ms":1}"#).unwrap();
    let e = l.h.check_reserved_account("work", &profile).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unavailable);
    assert!(e.message.contains("인증 끊김"));
    l.h.db.set_meta("account-meta:work", "{}").unwrap();
    let now = util::now_ms();
    let generation = l.h.accounts.generation("work").unwrap();
    let snapshot = QuotaSnapshot {
        input_missing: None,
        generation: generation.clone(),
        source: QuotaSource::CodexRpc,
        sampled_at_ms: now,
        windows: vec![QuotaWindow {
            limit_id: "codex".into(),
            window_id: "weekly".into(),
            scope: None,
            duration_mins: Some(10080),
            used_percent: 100.0,
            observed_at_ms: now,
            resets_at_ms: Some(now + 3_600_000),
        }],
        problem: None,
        retry_at_ms: None,
    };
    let mut entry = serde_json::json!({"generation": generation, "attempted_ms": now, "next_ms": now + 60_000,
        "readings": {"host": {"snapshot": snapshot, "machine": "mac-a", "received_at_ms": now}}});
    l.h.db.set_meta("account-quota-v1/work", &entry.to_string()).unwrap();
    assert!(l.h.check_reserved_account("work", &profile).unwrap_err().message.contains("사용 한도 도달"));
    entry["readings"]["host"]["snapshot"]["problem"] = serde_json::json!(QuotaProblem::Expired);
    entry["readings"]["host"]["snapshot"]["windows"] = serde_json::json!([]);
    l.h.db.set_meta("account-quota-v1/work", &entry.to_string()).unwrap();
    assert!(l.h.check_reserved_account("work", &profile).is_ok(), "조회 인증 실패는 작업 인증 거부가 아니다");
    let root = l._root.0.join("host");
    std::fs::rename(root.join("secrets.key"), root.join("held.key")).unwrap();
    assert!(l.h.check_reserved_account("work", &profile).unwrap_err().message.contains("인증 잠김"));
    std::fs::rename(root.join("held.key"), root.join("secrets.key")).unwrap();
    assert!(l.h.check_reserved_account("work", &profile).is_ok());
}

// 필요: coordinator 몫으로 실제 선택이 바뀌며, 마지막 관측·0 하한·명시 계정에도 일관되게 적용한다.
#[test]
fn coordinator_reserve_changes_ranking_and_records_effective_weekly_quota() {
    let l = Lab::new();
    for (reserve, effective) in [(5.0, "35.0%"), (10.0, "30.0%")] {
        let mut coordinator = weekly("coordinator", Some(2.0), 40.0, 20);
        coordinator.coordinator_reserve = reserve;
        let mut p = input(&l, vec![coordinator, weekly("other", Some(2.0), 38.0, 20)]);
        assert_eq!(choose(&l, &p).unwrap().0, "other");
        p.candidates.pop();
        let (_, allocation) = choose(&l, &p).unwrap();
        assert!(allocation.selection.reason.contains("최신 관측 잔량 40.0%"));
        assert!(allocation.selection.reason.contains(&format!("배정 잔량 {effective}")));
        let c = &mut p.candidates[0];
        c.last_quota = c.quota.take();
        let (_, allocation) = choose(&l, &p).unwrap();
        assert!(allocation.selection.reason.contains("마지막 관측으로 판단 잔량 40.0%"));
        assert!(allocation.selection.reason.contains(&format!("배정 잔량 {effective}")));
        p.candidates[0].last_quota.as_mut().unwrap().windows[0].window.used_percent = 98.0;
        let (_, allocation) = choose(&l, &p).unwrap();
        assert!(allocation.selection.reason.contains("배정 잔량 0.0%"));
        assert!(allocation.selection.reason.contains("시간당 0.00"));
        // 주간 공용 창이 아닌 보조 모델 창에는 주간 예약분을 빼지 않는다.
        p.candidates[0].last_quota.as_mut().unwrap().windows[0].window.scope = Some("model-a".into());
        let (_, allocation) = choose(&l, &p).unwrap();
        assert!(!allocation.selection.reason.contains("coordinator 몫"));
        assert!(allocation.selection.reason.contains("시간당 0.20"));
        p.auto = false;
        assert_eq!(choose(&l, &p).unwrap().1.selection.reason, "명시한 계정");
    }
}

// 필요: 현재 기본 계정이 아닌 실행 인증을 읽고, 여러 프로젝트·중복 coordinator·종료·원격·사람 셸을 구분한다.
#[tokio::test]
async fn allocation_reserves_each_running_coordinator_account_across_projects_once() {
    let l = Lab::new();
    // 현재 새 프로젝트 생성은 host당 하나로 제한한다. 이미 있는 여러 프로젝트 폴더의 읽기 계약을 구성한다.
    let second = l.h.project_dir("demo").unwrap().parent().unwrap().join("second");
    std::fs::create_dir(&second).unwrap();
    std::fs::copy(l.h.project_dir("demo").unwrap().join("PROJECT.md"), second.join("PROJECT.md")).unwrap();
    for (name, plan) in [("large", "pro_200"), ("small", "pro_100"), ("other", "pro_200")] {
        l.h.register_account(name, "codex", &codex_auth()).unwrap();
        l.h.account_plan(name, Some(plan), "local:cli").unwrap();
    }
    l.h.set_default_account("codex", Some("other")).unwrap();
    for (id, local) in [("host", true), ("remote", false)] {
        l.h.inner.lock().unwrap().machines.insert(
            id.into(),
            crate::MachineRt {
                name: id.into(),
                local,
                os: None,
                boot_id: None,
                dev_mode: true,
                conn: None,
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
    }
    for (pane, project, account, machine, role, harness, state) in [
        ("large-1", "demo", "large", "host", Some(Role::Coordinator), Some("codex"), SessionState::Running),
        ("large-2", "second", "large", "host", Some(Role::Coordinator), Some("codex"), SessionState::Running),
        ("small", "second", "small", "host", None, Some("codex"), SessionState::Running),
        ("shell", "demo", "other", "host", None, None, SessionState::Running),
        ("remote", "demo", "other", "remote", Some(Role::Coordinator), Some("codex"), SessionState::Running),
        (
            "exited",
            "demo",
            "other",
            "host",
            Some(Role::Coordinator),
            Some("codex"),
            SessionState::Exited { code: Some(0) },
        ),
    ] {
        l.h.on_session(
            machine,
            SessionInfo {
                responsibility: None,
                id: pane.into(),
                name: pane.into(),
                argv: vec![harness.unwrap_or("sh").into()],
                cwd: Some(l.h.project_dir(project).unwrap().display().to_string()),
                pid: None,
                started_at_ms: NOW,
                boot_id: "boot".into(),
                cols: 80,
                rows: 24,
                state,
                role,
                label: None,
                harness: harness.map(str::to_owned),
            },
            false,
        );
        l.h.save_account_run(&crate::account_policy::PaneAccount {
            run: format!("{project}/c-{pane}"),
            account: account.into(),
            account_label: Some("previous-name".into()),
            harness: "codex".into(),
            machine: machine.into(),
            pane: Some(pane.into()),
            profile: None,
        })
        .unwrap();
    }
    let mut p =
        l.h.account_selection_input("demo", &codex_profile(), None, AccountTaskSize::Medium).await.unwrap().unwrap();
    for c in &mut p.candidates {
        let (reserve, remaining) = match c.member.account.as_str() {
            "large" => (5.0, 40.0),
            "small" => (10.0, 40.0),
            "other" => (0.0, 38.0),
            _ => unreachable!(),
        };
        assert_eq!(c.coordinator_reserve, reserve, "{}", c.member.account);
        c.quota = weekly(&c.member.account, None, remaining, 20).quota;
    }
    assert_eq!(choose(&l, &p).unwrap().0, "other");
    p.candidates.retain(|c| c.member.account != "other");
    let (name, allocation) = choose(&l, &p).unwrap();
    assert_eq!(name, "large");
    assert!(allocation.selection.reason.contains("coordinator 몫 5.0%p 제외 → 배정 잔량 35.0%"));
    for id in ["large-1", "large-2"] {
        l.h.inner.lock().unwrap().panes.get_mut(id).unwrap().info.state = SessionState::Exited { code: Some(0) };
    }
    let p =
        l.h.account_selection_input("demo", &codex_profile(), None, AccountTaskSize::Medium).await.unwrap().unwrap();
    assert_eq!(p.candidates.iter().find(|c| c.member.account == "large").unwrap().coordinator_reserve, 0.0);
    assert_eq!(p.candidates.iter().find(|c| c.member.account == "small").unwrap().coordinator_reserve, 10.0);
}
