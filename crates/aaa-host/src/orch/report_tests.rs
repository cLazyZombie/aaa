//! 보고 회수의 전송·재시도·저장 경계. fake는 Agent link 응답만 만들고 상태 판정은 host가 한다.
use super::*;
use aaa_common::conn::{FrameRx, spawn_writer};
use aaa_proto::{B64, LibFile, LinkMsg, Outcome, ReportSnapshot};
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct BriefGate {
    entered: tokio::sync::Notify,
    confirm: tokio::sync::Notify,
    paste: Option<Arc<ReportGate>>,
    has_enter: std::sync::atomic::AtomicBool,
    hide_received: std::sync::atomic::AtomicBool,
    inputs: std::sync::Mutex<Vec<u8>>,
}

#[derive(Default)]
struct ReportGate {
    requested: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

struct Lab {
    h: Arc<Host>,
    root: PathBuf,
    requests: Arc<AtomicUsize>,
    hash_requests: Arc<AtomicUsize>,
    empty_conflict: Arc<std::sync::atomic::AtomicBool>,
    report_gate: Arc<std::sync::Mutex<Option<Arc<ReportGate>>>>,
    report_error: Arc<std::sync::Mutex<Option<ErrorBody>>>,
    report: Arc<std::sync::Mutex<&'static str>>,
    file: Arc<std::sync::Mutex<(&'static [u8], &'static [u8])>>,
    cleanup: Arc<std::sync::Mutex<aaa_proto::Cleanup>>,
    merged_head: Arc<std::sync::Mutex<Option<String>>>,
    fake: tokio::task::JoinHandle<()>,
    _cleanup: Cleanup,
}
impl Drop for Lab {
    fn drop(&mut self) {
        self.fake.abort();
    }
}
struct Cleanup(PathBuf, std::sync::Weak<Host>);
impl Drop for Cleanup {
    fn drop(&mut self) {
        assert!(self.1.upgrade().is_none(), "Host와 DB를 닫은 뒤 지운다");
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
impl Lab {
    fn cleanup_thread(&self) {
        self.h.inner.lock().unwrap().machines.get_mut("m").unwrap().features.push("git_merged.v1".into());
        self.h
            .update_rec("p", "t-0001", |r| {
                r.kind = ThreadKind::Worktree;
                r.repo = Some("/repo".into());
                r.cwd = Some("/work/p-t-0001".into());
                r.branch = Some("aaa/p-t-0001".into());
            })
            .unwrap();
        std::fs::write(self.h.project_dir("p").unwrap().join("TASKS.md"), "## Backlog\n- [ ] 구현 · t-0001\n").unwrap();
        self.h.task_board("p").unwrap();
    }

    async fn close(mut self) {
        self.fake.abort();
        if let Err(error) = (&mut self.fake).await {
            assert!(error.is_cancelled(), "가짜 agent 종료 실패: {error}");
        }
    }
    fn new(failures: usize, file_bytes: &'static [u8]) -> Self {
        Self::with_file(failures, file_bytes, "test.log", b"old")
    }

    fn with_file(failures: usize, file_bytes: &'static [u8], name: &'static str, manifest: &'static [u8]) -> Self {
        Self::with_report(failures, file_bytes, name, manifest, "[진행 중] 시험 중\n")
    }

    fn with_report(
        failures: usize,
        file_bytes: &'static [u8],
        name: &'static str,
        manifest: &'static [u8],
        report: &'static str,
    ) -> Self {
        Self::with_brief_gate(failures, file_bytes, name, manifest, report, None)
    }

    fn with_brief_gate(
        failures: usize,
        file_bytes: &'static [u8],
        name: &'static str,
        manifest: &'static [u8],
        report: &'static str,
        brief: Option<Arc<BriefGate>>,
    ) -> Self {
        let root = std::env::temp_dir().join(format!("aaa-copy-{}", aaa_common::util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = root.join("projects").display().to_string();
        cfg.notify.web_push = false;
        let h = Host::open(cfg, root.join("host")).unwrap();
        h.project_create("p", Default::default(), "test").unwrap();
        let mut r = ThreadRec::starting("p", "보고", "m", "codex", Role::Worker, ThreadKind::Dir, 0);
        r.id = "t-0001".into();
        r.status = ThreadStatus::Open;
        r.brief = BriefState::Delivered;
        r.work_dir = Some("/work/.aaa/p-t-0001".into());
        r.report_hash = Some("previous".into());
        r.acked_hash = r.report_hash.clone();
        h.db.thread_import("p", &r.id, "open", &serde_json::to_string(&r).unwrap()).unwrap();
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
        let requests = Arc::new(AtomicUsize::new(0));
        let seen = requests.clone();
        let hash_requests = Arc::new(AtomicUsize::new(0));
        let hash_seen = hash_requests.clone();
        let report = Arc::new(std::sync::Mutex::new(report));
        let reply_report = report.clone();
        let file = Arc::new(std::sync::Mutex::new((file_bytes, manifest)));
        let reply_file = file.clone();
        let empty_conflict = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reject_empty = empty_conflict.clone();
        let report_gate = Arc::new(std::sync::Mutex::new(None::<Arc<ReportGate>>));
        let reply_gate = report_gate.clone();
        let report_error = Arc::new(std::sync::Mutex::new(None::<ErrorBody>));
        let reply_error = report_error.clone();
        let cleanup = Arc::new(std::sync::Mutex::new(aaa_proto::Cleanup {
            worktree_removed: true,
            branch_deleted: true,
            notes: vec![],
        }));
        let reply_cleanup = cleanup.clone();
        let merged_head = Arc::new(std::sync::Mutex::new(Some("a".repeat(40))));
        let reply_head = merged_head.clone();
        let host = Arc::downgrade(&h);
        let fake = tokio::spawn(async move {
            let mut rx = FrameRx::new(reader, aaa_proto::MAX_FRAME);
            while let Ok(LinkMsg::Req { id, body, .. }) = rx.control::<LinkMsg>().await {
                let transfer =
                    matches!(&body, AgentRequest::ReportTransfer { .. } | AgentRequest::ReportFileRead { .. });
                let reply = match body {
                    AgentRequest::Screen { session } if brief.is_some() => {
                        let gate = brief.as_ref().unwrap();
                        let text =
                            if gate.has_enter.load(Ordering::SeqCst) && !gate.hide_received.load(Ordering::SeqCst) {
                                ".aaa/p-t-0001/brief.md 받음"
                            } else {
                                "fake> "
                            };
                        Outcome::Ok(AgentResponse::Screen(aaa_proto::ScreenText {
                            session,
                            cols: 80,
                            rows: 24,
                            lines: vec![text.into()],
                            ansi: text.into(),
                            cursor_row: 0,
                            cursor_col: 0,
                            cursor_visible: None,
                        }))
                    }
                    AgentRequest::Input { data, .. } if brief.is_some() => {
                        let gate = brief.as_ref().unwrap();
                        gate.inputs.lock().unwrap().extend_from_slice(&data.0);
                        if data.0 != b"\r"
                            && let Some(paste) = gate.paste.clone()
                        {
                            let tx = conn.pending.lock().unwrap().remove(&id).unwrap();
                            tokio::spawn(async move {
                                paste.requested.notify_one();
                                paste.release.notified().await;
                                let _ = tx.send(Outcome::Ok(AgentResponse::Done));
                            });
                            continue;
                        }
                        if data.0 == b"\r" && !gate.has_enter.swap(true, Ordering::SeqCst) {
                            let tx = conn.pending.lock().unwrap().remove(&id).unwrap();
                            let gate = gate.clone();
                            tokio::spawn(async move {
                                gate.entered.notify_one();
                                gate.confirm.notified().await;
                                let reply = if gate.hide_received.load(Ordering::SeqCst) {
                                    Outcome::Err(internal("Enter 응답 유실"))
                                } else {
                                    Outcome::Ok(AgentResponse::Done)
                                };
                                let _ = tx.send(reply);
                            });
                            continue;
                        }
                        Outcome::Ok(AgentResponse::Done)
                    }
                    AgentRequest::ReportHash { .. } => {
                        let report = *reply_report.lock().unwrap();
                        hash_seen.fetch_add(1, Ordering::SeqCst);
                        Outcome::Ok(AgentResponse::ReportHash {
                            hash: hex::encode(sha2::Sha256::digest(report.as_bytes())),
                        })
                    }
                    AgentRequest::ReportCollect { max_library_bytes, .. }
                    | AgentRequest::ReportTransfer { max_library_bytes, .. } => {
                        let gate = if max_library_bytes != 0 { reply_gate.lock().unwrap().take() } else { None };
                        if let Some(gate) = gate {
                            gate.requested.notify_one();
                            gate.release.notified().await;
                        }
                        let fail = max_library_bytes != 0 && seen.fetch_add(1, Ordering::SeqCst) < failures;
                        if let Some(error) = reply_error.lock().unwrap().clone() {
                            Outcome::Err(error)
                        } else if fail {
                            Outcome::Err(internal("시험 agent 복사 실패"))
                        } else {
                            let report = reply_report.lock().unwrap().as_bytes().to_vec();
                            if report.is_empty() && reject_empty.load(Ordering::SeqCst) {
                                let reply = Outcome::Err(err(ErrorCode::Conflict, "보고가 비어 있어 보류한다"));
                                if let Some(tx) = conn.pending.lock().unwrap().remove(&id) {
                                    let _ = tx.send(reply);
                                }
                                continue;
                            }
                            let (file_bytes, material) = *reply_file.lock().unwrap();
                            let snapshot = ReportSnapshot {
                                hash: hex::encode(sha2::Sha256::digest(&report)),
                                report: B64(report),
                                files: if !file_bytes.is_empty() && max_library_bytes != 0 {
                                    vec![LibFile {
                                        path: name.into(),
                                        size: material.len() as u64,
                                        sha256: hex::encode(sha2::Sha256::digest(material)),
                                    }]
                                } else {
                                    vec![]
                                },
                                skipped: vec![],
                            };
                            Outcome::Ok(if transfer {
                                AgentResponse::ReportTransfer(snapshot)
                            } else {
                                AgentResponse::Report(snapshot)
                            })
                        }
                    }
                    AgentRequest::FileRead { offset, len, .. } | AgentRequest::ReportFileRead { offset, len, .. } => {
                        // manifest 뒤 append: 요청한 범위만 읽는 실제 agent와 같은 응답이다.
                        let file = reply_file.lock().unwrap().0;
                        let start = offset as usize;
                        let end = (start + len as usize).min(file.len());
                        let data = B64(file[start..end].to_vec());
                        let eof = end == file.len();
                        Outcome::Ok(if transfer {
                            AgentResponse::ReportFileChunk { data, eof }
                        } else {
                            AgentResponse::FileChunk { data, eof }
                        })
                    }
                    AgentRequest::WorkFileWrite { path, data, .. } => {
                        assert!(path.starts_with("inbox/question-format-"));
                        assert!(path.strip_prefix("inbox/").unwrap().strip_suffix(".json").unwrap().len() <= 64);
                        let notice: serde_json::Value = serde_json::from_slice(&data.0).unwrap();
                        assert_eq!(notice["kind"], "question-format-warning");
                        Outcome::Ok(AgentResponse::Done)
                    }
                    AgentRequest::ThreadUnwatch { .. } => Outcome::Ok(AgentResponse::Done),
                    AgentRequest::GitQuery {
                        query: aaa_proto::GitQuery::MergedIntoMain { branch, commits }, ..
                    } => {
                        assert_eq!(branch.as_deref(), Some("aaa/p-t-0001"));
                        assert!(commits.is_empty());
                        Outcome::Ok(AgentResponse::Git(aaa_proto::GitAnswer {
                            merged_commit: reply_head.lock().unwrap().clone(),
                            ..Default::default()
                        }))
                    }
                    AgentRequest::ThreadCleanup { merged_head, .. } => {
                        assert_eq!(merged_head, *reply_head.lock().unwrap());
                        let h = host.upgrade().unwrap();
                        let rec = h.load("p", "t-0001").unwrap();
                        assert!(rec.resolve_pending.is_some());
                        h.followup_notice(&rec);
                        h.task_clean_pass("p", &h.project_dir("p").unwrap());
                        assert!(h.task_board("p").unwrap().tasks.iter().all(|t| t.attention.is_none()));
                        assert!(
                            h.db.inbox_list(Some("p"), true).unwrap().iter().all(|i| i.event != "task needs check")
                        );
                        Outcome::Ok(AgentResponse::Cleanup(reply_cleanup.lock().unwrap().clone()))
                    }
                    other => panic!("예상 밖 요청: {other:?}"),
                };
                if let Some(tx) = conn.pending.lock().unwrap().remove(&id) {
                    let _ = tx.send(reply);
                }
            }
        });
        let weak = Arc::downgrade(&h);
        let file_cleanup = Cleanup(root.clone(), weak);
        Self {
            h,
            root,
            requests,
            hash_requests,
            empty_conflict,
            report_gate,
            report_error,
            report,
            file,
            cleanup,
            merged_head,
            fake,
            _cleanup: file_cleanup,
        }
    }
}

/// 변경 확인은 새 agent에는 hash만 요청하며, 구판 경로도 유지해야 한다.
#[tokio::test]
async fn current_report_hash_uses_the_negotiated_probe_and_legacy_fallback() {
    let lab = Lab::new(0, b"");
    let rec = lab.h.load("p", "t-0001").unwrap();
    let conn = lab.h.live_conn("m").unwrap();
    let expected = hex::encode(sha2::Sha256::digest("[진행 중] 시험 중\n".as_bytes()));
    assert_eq!(lab.h.current_report_hash(&rec, &conn).await.unwrap(), expected);
    assert_eq!(lab.hash_requests.load(Ordering::SeqCst), 0);
    lab.h.inner.lock().unwrap().machines.get_mut("m").unwrap().features.push("report_hash.v1".into());
    assert_eq!(lab.h.current_report_hash(&rec, &conn).await.unwrap(), expected);
    assert_eq!(lab.hash_requests.load(Ordering::SeqCst), 1);
    assert_eq!(lab.requests.load(Ordering::SeqCst), 0, "probe는 library 복사를 시작하지 않는다");
    lab.close().await;
}

/// 실제 보고 회수와 brief 확인의 순서를 뒤집어도 ack 뒤 묶음은 같아야 한다.
/// Enter 처리는 끝났지만 응답만 늦는 Agent link를 사건으로 제어한다. 가상 시각이라 15초 유예를 기다리지 않는다.
#[tokio::test(start_paused = true)]
async fn brief_confirmation_preserves_reports_collected_after_enter() {
    for previous in [None, Some("previous")] {
        for (report_first, late_screen) in [(true, false), (false, false), (true, true)] {
            let gate = Arc::new(BriefGate::default());
            gate.hide_received.store(late_screen, Ordering::SeqCst);
            let lab = Lab::with_brief_gate(0, b"", "unused", b"", "[완료] 끝\n", Some(gate.clone()));
            let h = &lab.h;
            h.on_session(
                "m",
                aaa_proto::SessionInfo {
                    responsibility: None,
                    id: "s".into(),
                    name: "fake".into(),
                    argv: vec!["fake".into()],
                    cwd: None,
                    pid: None,
                    started_at_ms: 0,
                    boot_id: "b".into(),
                    cols: 80,
                    rows: 24,
                    state: aaa_proto::SessionState::Running,
                    role: None,
                    label: None,
                    harness: None,
                },
                false,
            );
            h.update_rec("p", "t-0001", |r| {
                r.pane = Some("s".into());
                r.brief = BriefState::Pending;
                r.report_hash = previous.map(str::to_string);
                r.acked_hash = r.report_hash.clone();
            })
            .unwrap();
            let collect_before_confirmation = async {
                gate.entered.notified().await;
                if report_first {
                    h.collect("p", "t-0001", false).await.unwrap();
                    assert_eq!(h.load("p", "t-0001").unwrap().brief, BriefState::Pending);
                }
                gate.confirm.notify_one();
            };
            let (delivered, ()) = tokio::join!(h.thread_brief("p", "t-0001", "test"), collect_before_confirmation);
            // Enter 응답 유실 뒤 화면으로 재확인해도 첫 전송의 보고 기준을 보존해야 한다.
            let delivered = if late_screen {
                assert!(delivered.unwrap_err().message.contains("Enter 응답 유실"));
                gate.hide_received.store(false, Ordering::SeqCst);
                h.thread_brief("p", "t-0001", "test").await
            } else {
                delivered
            };
            let delivered = delivered.unwrap();
            if !report_first {
                assert_eq!(delivered.group, ThreadGroup::Working, "옛 보고 ack는 새 brief 유예를 끝내지 않는다");
                h.collect("p", "t-0001", false).await.unwrap();
            }
            assert_eq!(h.thread_show("p", "t-0001").unwrap().group, ThreadGroup::ReadyForReview);
            let acked = h.thread_ack("p", "t-0001", "test").unwrap();
            let kinds: Vec<_> = h.events(Some("p"), 0, None, false).unwrap().into_iter().map(|e| e.kind).collect();
            assert_eq!(
                acked.group,
                ThreadGroup::Idle,
                "report_first={report_first}, late_screen={late_screen}, previous={previous:?}, events={kinds:?}"
            );
            let rec = h.load("p", "t-0001").unwrap();
            assert_eq!(rec.delivered_report.as_deref(), previous);
            assert_eq!(rec.acked_hash, rec.report_hash);
            let expected = if report_first {
                ["report_ready", "brief_delivered", "review_acked"]
            } else {
                ["brief_delivered", "report_ready", "review_acked"]
            };
            assert_eq!(kinds, expected);
            lab.close().await;
        }
    }
}

#[tokio::test]
async fn reports_update_progress_preserve_goal_and_keep_later_instructions_across_recollection_and_restart() {
    let lab = Lab::with_report(
        0,
        b"",
        "unused",
        b"",
        "[진행 중] 확인\n## 진행\n- [x] 구현\n- [~] 검증\n- [ ] 문서\n- [ ] 검토\n- [ ] 정리\n- [ ] 전달\n## Decisions\n- 짧게 표시\n",
    );
    let h = &lab.h;
    let dir = h.project_dir("p").unwrap();
    let task = dir.join("threads/t-0001.task.md");
    let first = "# 일\n## Follow-ups\n### 2026-10-22T01:00:00Z\n첫 지시\n";
    std::fs::write(&task, first).unwrap();
    h.thread_summary_set(
        "p",
        "t-0001",
        "# 목표\n원래 목표\n## 진행\n- [ ] 처음 뼈대\n## 정함\n- 사용자 화면 유지",
        "test",
    )
    .unwrap();
    h.collect_if_changed("p", "t-0001").await;
    let v = h.thread_summary("p", "t-0001").unwrap();
    assert_eq!(v.progress.len(), 6);
    assert_eq!(v.progress[5].text, "전달");
    assert_eq!(v.progress[0].state, aaa_proto::SummaryStepState::Done);
    assert_eq!(v.goal.as_deref(), Some("원래 목표"));
    assert_eq!(v.decided[0].text, "화면 유지");
    assert_eq!(v.decisions, ["짧게 표시"]);
    assert_eq!((v.pending, v.by.as_deref()), (0, Some("agent")));

    let second = format!("{first}### 2026-10-22T01:01:00Z\n추가 지시\n");
    std::fs::write(&task, &second).unwrap();
    h.summary_follow_ups("p", "t-0001", &second);
    h.collect("p", "t-0001", true).await.unwrap();
    assert_eq!(h.summary_mark("p", "t-0001").unwrap().pending, 1, "같은 보고 재수집은 새 지시를 지우지 않는다");
    let restarted = Host::open(h.cfg.clone(), lab.root.join("host")).unwrap();
    assert_eq!(restarted.thread_summary("p", "t-0001").unwrap().progress, v.progress);
    assert_eq!(restarted.summary_mark("p", "t-0001").unwrap().pending, 1);

    // 수집 시작 뒤 새 지시가 들어온 차례를 고정한다. 수신 순간의 전체 수로 덮어쓰면 실패한다.
    let seen = h.summary_report_seen(&dir, "t-0001");
    let third = format!("{second}### 2026-10-22T01:02:00Z\n전송 중 지시\n");
    std::fs::write(&task, &third).unwrap();
    h.summary_follow_ups("p", "t-0001", &third);
    h.summary_report_received("p", "t-0001", "## 진행\n- [x] 구현\n- [x] 검증", "next", seen).unwrap();
    let v = h.thread_summary("p", "t-0001").unwrap();
    assert_eq!(v.pending, 1);
    assert_eq!(v.pending_lines[0].text, "전송 중 지시");
    assert!(v.progress.iter().all(|s| s.state == aaa_proto::SummaryStepState::Done));
    // 줄어든 목록에서 사라진 넷은 뺀 것으로 남고, 처음 수와 thread 줄의 개수가 이어진다
    assert_eq!((v.progress_start, v.dropped.len()), (Some(6), 4));
    assert_eq!(
        h.summary_mark("p", "t-0001").unwrap().steps,
        Some(aaa_proto::StepCount { done: 2, working: 0, total: 2 })
    );
    let told = h.summary_report_received("p", "t-0001", "## 진행\n- 잘못된 목록", "invalid", 3).unwrap();
    assert!(told[0].contains("앞서 받은 목록이 그대로"), "읽지 못한 까닭을 쓴 쪽에 돌려준다: {told:?}");
    assert_eq!(h.thread_summary("p", "t-0001").unwrap().progress, v.progress);
    assert_eq!(h.summary_mark("p", "t-0001").unwrap().pending, 1);
    h.thread_summary_set("p", "t-0001", "# 목표\n바뀐 목표\n## 진행\n- [ ] 새 뼈대", "test").unwrap();
    assert_eq!(
        h.thread_summary("p", "t-0001").unwrap().progress,
        v.progress,
        "coordinator의 목표·결정 편집은 보고한 진행을 덮지 않는다"
    );
    h.summary_report_received("p", "t-0001", "## 진행\n- [~] 새 작업", "new-direction", 3).unwrap();
    let v = h.thread_summary("p", "t-0001").unwrap();
    assert_eq!(v.goal.as_deref(), Some("바뀐 목표"));
    assert_eq!(v.progress[0].text, "새 작업");
    assert_eq!(v.pending, 0);
    drop(restarted);
    lab.close().await;
}

#[tokio::test]
async fn question_format_warning_allows_answers_to_reach_delivery_and_notifies_once() {
    for (report, expected) in [
        (
            "[결정 필요] 질문 1개: 진행\n## Questions\n### 1. 진행\n- **A 진행\n- B 보류\n- C 멈춤\n",
            "1번 질문 · 4번 줄. A 선택지의 줄 머리를",
        ),
        ("[검수 대기] 질문 1개: 진행\n## Questions\n### 1. 진행\n- A 진행\n", "1번 질문 · 3번 줄. 선택지가 1개다"),
    ] {
        let lab = Lab::with_report(0, b"", "unused", b"", report);
        lab.h.collect_if_changed("p", "t-0001").await;
        let view = lab.h.thread_show("p", "t-0001").unwrap();
        let q = view.questions.unwrap();
        assert!(q.format_warning.as_deref().unwrap().contains(expected));
        assert!(!q.review, "명시한 질문이 깨지면 기본 검수 카드로 대신하지 않는다");
        assert_eq!(view.copy.as_deref(), Some("complete"));
        let err = lab
            .h
            .thread_answer("p", "t-0001", &q.report_hash, vec![Some(0)], None, Vec::new(), "test")
            .await
            .unwrap_err();
        assert_eq!(err.message, "thread 세션이 없다");
        if let Some(id) = q.items.first().and_then(|q| q.id.as_deref()) {
            let err =
                lab.h.reply_by_id("p", id, Some(&q.items[0].choices[0].letter_at(0)), None, "test").await.unwrap_err();
            assert_eq!(err.message, "thread 세션이 없다");
            assert!(lab.h.db.question_target(Some("p"), id).unwrap().unwrap().draft.is_none());
        }
        lab.h.collect("p", "t-0001", true).await.unwrap();
        let items = lab.h.inbox("p", true, true).unwrap().items;
        let warnings: Vec<_> = items.iter().filter(|i| i.item_kind == "question-format-warning").collect();
        assert_eq!(warnings.len(), 1, "{items:?}");
        assert!(warnings[0].body.contains(expected), "{}", warnings[0].body);
        assert!(warnings[0].body.contains("aaa question check"), "{}", warnings[0].body);
        assert!(warnings[0].body.contains("pane 알림 전달 실패: thread 세션이 없다"));
        assert!(lab.h.load("p", "t-0001").unwrap().question_answer.is_none());
        lab.close().await;
    }
}

/// 그림을 Questions 위에만 둔 보고: 카드는 답할 수 있게 두고, 보고서 r-ID와 근거 위치 경고를 싣고,
/// thread·coordinator에는 고칠 방법을 한 번 알린다. 형식 경고가 아니므로 답 연결 판단은 바꾸지 않는다.
#[tokio::test]
async fn evidence_only_above_questions_warns_once_and_keeps_the_report_link() {
    let report = "[결정 필요] 질문 1개: 시안\n\n![A](library/a.png)\n![B](library/b.png)\n\n## Questions\n### 1. 어느 안\n- A 첫 안 (추천)\n- B 둘째 안\n";
    let lab = Lab::with_report(0, b"", "unused", b"", report);
    lab.h.collect_if_changed("p", "t-0001").await;
    let view = lab.h.thread_show("p", "t-0001").unwrap();
    assert!(view.report_id.as_deref().is_some_and(|id| id.starts_with("r-")), "카드 머리의 보고서 열기: {view:?}");
    let q = view.questions.unwrap();
    assert_eq!(q.items.len(), 1);
    assert_eq!(
        q.format_warning.as_deref(),
        // 실험실 library에는 그림 파일이 없어 빠진 파일 줄도 같은 카드 경고에 줄로 더해진다.
        Some(
            "근거 확인 필요: 그림 2개가 질문 칸 밖에만 있다. 위 「보고서 열기」에서 본다.\n\
             파일 확인 필요: 본문이 가리키는 library 파일 2개가 이 보고 판에 없다(library/a.png 외 1개)."
        )
    );
    let rec = lab.h.load("p", "t-0001").unwrap();
    assert!(rec.question_warning.is_none(), "근거 위치는 형식 경고가 아니다");
    lab.h.collect("p", "t-0001", true).await.unwrap();
    let items = lab.h.inbox("p", true, true).unwrap().items;
    let warnings: Vec<_> = items.iter().filter(|i| i.item_kind == "question-format-warning").collect();
    assert_eq!(warnings.len(), 1, "{items:?}");
    assert_eq!(warnings[0].event, "질문 근거 위치 확인 필요");
    assert!(warnings[0].body.contains("host 사본에 없다(library/a.png, library/b.png)"), "{}", warnings[0].body);
    assert!(warnings[0].body.contains("그림 2개(library/a.png, library/b.png)"), "{}", warnings[0].body);
    assert!(warnings[0].body.contains("`### N.` 아래(선택지 위)로 옮긴다"), "{}", warnings[0].body);
    assert!(!warnings[0].body.contains("선택지는 A부터"), "{}", warnings[0].body);
    lab.close().await;
}

/// 첫 Enter를 처리한 agent의 응답을 보류해, 보고 수집이 brief 확정보다 먼저 끝나는 실제 경합을 고정한다.
#[tokio::test(start_paused = true)]
async fn evidence_warning_waits_for_brief_confirmation_then_reaches_the_pane_once() {
    let report = "[결정 필요] 질문\n\n![시안](library/a.png)\n\n## Questions\n### 1. 어느 안\n- A 첫 안\n- B 둘째 안\n";
    let gate = Arc::new(BriefGate::default());
    let lab = Lab::with_brief_gate(0, b"", "unused", b"", report, Some(gate.clone()));
    let h = &lab.h;
    h.on_session(
        "m",
        aaa_proto::SessionInfo {
            responsibility: None,
            id: "s".into(),
            name: "fake".into(),
            argv: vec!["fake".into()],
            cwd: None,
            pid: None,
            started_at_ms: 0,
            boot_id: "b".into(),
            cols: 80,
            rows: 24,
            state: aaa_proto::SessionState::Running,
            role: None,
            label: None,
            harness: None,
        },
        false,
    );
    h.update_rec("p", "t-0001", |r| {
        r.pane = Some("s".into());
        r.brief = BriefState::Pending;
    })
    .unwrap();
    let report_before_confirmation = async {
        gate.entered.notified().await;
        h.collect("p", "t-0001", false).await.unwrap();
        let early = h.load("p", "t-0001").unwrap();
        gate.confirm.notify_one();
        early
    };
    let (delivered, early) = tokio::join!(h.thread_brief("p", "t-0001", "test"), report_before_confirmation);
    delivered.unwrap();
    // 본문이 그대로여도 기존 수집 점검이 보류한 안내를 내보내고, 같은 판을 다시 보내지 않는다.
    let copies = lab.requests.load(Ordering::SeqCst);
    h.collect_if_changed("p", "t-0001").await;
    h.collect_if_changed("p", "t-0001").await;
    let final_rec = h.load("p", "t-0001").unwrap();
    let warnings: Vec<_> = h
        .inbox("p", true, true)
        .unwrap()
        .items
        .into_iter()
        .filter(|i| i.item_kind == "question-format-warning")
        .collect();
    let inputs = String::from_utf8(gate.inputs.lock().unwrap().clone()).unwrap();
    let final_copies = lab.requests.load(Ordering::SeqCst);
    lab.close().await;
    assert_eq!(early.brief, BriefState::Pending);
    assert!(early.question_warning_sent.is_none(), "brief 확정 전에는 안내를 보낸 것으로 기록하지 않는다");
    assert_eq!(final_rec.question_warning_sent, final_rec.report_hash);
    assert_eq!(inputs.matches("[aaa 질문 근거 확인]").count(), 1, "brief 뒤 실제 입력으로 한 번 전달한다");
    assert_eq!(warnings.len(), 1);
    assert!(!warnings[0].body.contains("pane 알림 전달 실패"), "{}", warnings[0].body);
    assert_eq!(final_copies, copies, "안내를 보내려고 같은 보고를 다시 수집하지 않는다");
}

/// 읽지 못한 `## 진행`은 옛 목록이 말없이 남지 않게 그 thread에 알리되, 같은 보고를 다시 회수해도 한 번이다.
#[tokio::test(start_paused = true)]
async fn unreadable_progress_reaches_the_pane_once_per_report() {
    let gate = Arc::new(BriefGate::default());
    gate.has_enter.store(true, Ordering::SeqCst);
    let lab = Lab::with_brief_gate(0, b"", "unused", b"", "[진행 중] 확인\n## 진행\n- 상태 없음\n", Some(gate.clone()));
    let h = &lab.h;
    h.on_session(
        "m",
        aaa_proto::SessionInfo {
            responsibility: None,
            id: "s".into(),
            name: "fake".into(),
            argv: vec!["fake".into()],
            cwd: None,
            pid: None,
            started_at_ms: 0,
            boot_id: "b".into(),
            cols: 80,
            rows: 24,
            state: aaa_proto::SessionState::Running,
            role: None,
            label: None,
            harness: None,
        },
        false,
    );
    h.update_rec("p", "t-0001", |r| {
        r.pane = Some("s".into());
        r.brief = BriefState::Pending;
    })
    .unwrap();
    // brief 확정 전에 받은 보고의 까닭은 버리지 않고 두었다가 확정 뒤에 보낸다
    h.collect_if_changed("p", "t-0001").await;
    assert_eq!(h.load("p", "t-0001").unwrap().progress_notes.len(), 1);
    h.update_rec("p", "t-0001", |r| r.brief = BriefState::Delivered).unwrap();
    h.collect_if_changed("p", "t-0001").await;
    h.collect("p", "t-0001", true).await.unwrap();
    h.collect_if_changed("p", "t-0001").await;
    let inputs = String::from_utf8(gate.inputs.lock().unwrap().clone()).unwrap();
    lab.close().await;
    assert_eq!(inputs.matches("[aaa 진행 목록 확인]").count(), 1, "{inputs}");
    assert!(inputs.contains("앞서 받은 목록이 그대로"), "{inputs}");
}

/// 질문이 그 판 host 사본에 없는 library 파일을 가리키면(이전 판 파일 등) 카드에 빠진 경로를 보이고 thread에 한 번 알린다.
#[tokio::test]
async fn missing_library_files_warn_with_the_paths() {
    let report = "[결정 필요] 질문 1개: 시안\n\n## Questions\n### 1. 어느 안\n![지난 판](library/map-colors/single-day.png)\n[보고서](library/gone.html)\n\n- A 첫 안 (추천)\n- B 둘째 안\n";
    let lab = Lab::with_report(0, b"", "unused", b"", report);
    lab.h.collect_if_changed("p", "t-0001").await;
    let q = lab.h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_eq!(
        q.format_warning.as_deref(),
        Some(
            "파일 확인 필요: 본문이 가리키는 library 파일 2개가 이 보고 판에 없다(library/map-colors/single-day.png 외 1개)."
        )
    );
    let rec = lab.h.load("p", "t-0001").unwrap();
    assert!(rec.question_warning.is_none() && rec.question_evidence.is_none());
    lab.h.collect("p", "t-0001", true).await.unwrap();
    let items = lab.h.inbox("p", true, true).unwrap().items;
    let warnings: Vec<_> = items.iter().filter(|i| i.item_kind == "question-format-warning").collect();
    assert_eq!(warnings.len(), 1, "{items:?}");
    assert_eq!(warnings[0].event, "보고가 가리키는 파일 없음");
    assert!(
        warnings[0].body.contains(
            "library 파일 2개가 이 보고 판의 host 사본에 없다(library/map-colors/single-day.png, library/gone.html)"
        ),
        "{}",
        warnings[0].body
    );
    lab.close().await;
}

/// 진행 목록만 바뀐 검수는 일반 보고로 알리고, 바뀌거나 섞인 새 질문은 원문 번호로 연다.
/// 접수 뒤 재보고는 원래 카드의 자료로 판단하고, 회수 보류됐던 보고도 받을 수 있다.
#[tokio::test]
async fn accepted_answer_survives_repeated_reports_and_a_previously_rejected_omission() {
    const QUESTION: &str = "[결정 필요] 시안\n## Questions\n### 1. 시안\n![시안](library/a.png)\n- A 적용\n- B 보류\n";
    const REPEATED: &str =
        "[결정 필요] 진행 갱신\n## Questions\n### 1. 시안\n![시안](library/a.png)\n- A 적용\n- B 보류\n";
    const OMITTED: &str = "[진행 중] 작업을 이어 간다\n";
    const WITHDRAWN: &str = "[진행 중] 질문을 거뒀다\n## 질문 철회\n- q-1000\n";
    for (next, clears_delivery) in [(REPEATED, false), (WITHDRAWN, true)] {
        let lab = Lab::with_report(0, b"original material", "a.png", b"original material", QUESTION);
        let h = &lab.h;
        h.collect("p", "t-0001", false).await.unwrap();
        let original = h.thread_show("p", "t-0001").unwrap();
        let q = original.questions.unwrap();
        let id = q.items[0].id.clone().unwrap();
        assert_eq!(id, "q-1000");

        *lab.report.lock().unwrap() = OMITTED;
        h.collect("p", "t-0001", false).await.unwrap();
        assert_eq!(h.thread_show("p", "t-0001").unwrap().report_hash, original.report_hash);

        let answer = aaa_proto::QuestionAnswerView {
            delivery: Some(aaa_proto::AnswerDelivery::Waiting),
            delivery_reason: None,
            implementation_model: None,
            comments: vec![Some("같은 자료를 승인".into())],
            picks: vec![Some(0)],
            text: None,
            summary: "1A+의견".into(),
            by: "CLI".into(),
            at_ms: 10,
        };
        h.update_rec("p", "t-0001", |r| r.question_answer = Some(answer.clone())).unwrap();
        h.collect("p", "t-0001", false).await.unwrap();
        let omitted = h.load("p", "t-0001").unwrap();
        assert_ne!(omitted.report_hash, original.report_hash);
        assert!(omitted.rejected_question_report_hash.is_none());
        assert!(omitted.questions.is_empty());
        assert_eq!(omitted.carried_answers.len(), 1);
        assert_eq!(omitted.carried_answers[0].report_id, original.report_id);
        assert_eq!(omitted.carried_answers[0].answer, answer);

        *lab.report.lock().unwrap() = next;
        h.collect("p", "t-0001", false).await.unwrap();
        if clears_delivery {
            assert!(h.load("p", "t-0001").unwrap().carried_answers.is_empty());
        } else {
            let card = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
            assert_eq!(card.items[0].id.as_deref(), Some(id.as_str()));
            assert_eq!(card.answer, Some(answer));

            // 같은 URL이라도 새 자료면 새 답을 받는다.
            *lab.file.lock().unwrap() = (b"new material", b"new material");
            *lab.report.lock().unwrap() = QUESTION;
            h.collect("p", "t-0001", false).await.unwrap();
            let card = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
            assert_ne!(card.items[0].id.as_deref(), Some(id.as_str()));
            assert!(card.answer.is_none());
            assert!(h.load("p", "t-0001").unwrap().carried_answers.is_empty());
        }
        lab.close().await;
    }
}

#[tokio::test]
async fn answered_reports_reuse_ids_and_mixed_reports_open_only_new_questions() {
    const BEFORE: &str =
        "[검수 대기] 검수\n## 진행\n- [~] 시안\n## Questions\n### 1. 진행\n- B 새 안 (추천)\n- A 원래\n";
    for (report, pending_number) in [
        ("[검수 대기] 검수\n## 진행\n- [x] 시안\n## Questions\n### 1. 진행\n- B 새 안 (추천)\n- A 원래\n", None),
        ("[검수 대기] 검수\n## Questions\n### 1. 진행\n- B 세 번째 안 (추천)\n- A 원래\n", Some(1)),
        (
            "[검수 대기] 검수\n## Questions\n### 1. 진행\n- B 새 안 (추천)\n- A 원래\n### 2. 색\n- A 파랑\n- B 회색\n",
            Some(2),
        ),
    ] {
        let lab = Lab::with_report(0, b"", "unused", b"", BEFORE);
        let h = &lab.h;
        h.collect("p", "t-0001", false).await.unwrap();
        let old = h.load("p", "t-0001").unwrap();
        assert_eq!(old.questions.len(), 1);
        let id = old.questions[0].id.clone();
        let answer = aaa_proto::QuestionAnswerView {
            delivery: None,
            delivery_reason: None,
            implementation_model: None,
            comments: Vec::new(),
            picks: vec![Some(0)],
            text: None,
            summary: "1B".into(),
            by: "CLI".into(),
            at_ms: 10,
        };
        let old = h.update_rec("p", "t-0001", |r| r.question_answer = Some(answer.clone())).unwrap();
        h.record_answer(&old, &answer);
        *lab.report.lock().unwrap() = report;
        h.collect("p", "t-0001", true).await.unwrap();
        let current = h.thread_show("p", "t-0001").unwrap();
        let q = current.questions.unwrap();
        assert_eq!(q.items.len(), 1);
        if let Some(number) = pending_number {
            assert!(q.answer.is_none());
            assert_ne!(q.items[0].id, id);
            if number == 2 {
                assert_eq!(q.items[0].source_number, Some(2));
                assert_eq!(crate::answer::compose(&q.items, &[Some(1)], None, &[]).unwrap().1, "2B");
            }
        } else {
            assert_eq!(q.items[0].id, id);
            assert_eq!(q.answer.unwrap(), answer);
            assert!(h.question_catalog(false).unwrap().is_empty());
        }
        let records = h.db.ask_list("p").unwrap();
        assert_eq!(records.len(), 1, "재보고로 답 기록도 복제하지 않는다");
        h.backfill_review_questions().unwrap();
        let after = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
        assert_eq!(after.items, q.items, "재시작의 재해석에서도 중복을 만들지 않는다");

        let mut notices = h.notice_events.subscribe();
        let publish = |event, attention| {
            let r = h.update_rec("p", "t-0001", |r| r.last_group = Some(aaa_proto::ThreadGroup::Working)).unwrap();
            assert_eq!(h.thread_view(&r).report_attention, attention);
            assert!(h.new_report_item("p", &r), "작업 중인 thread의 새 보고도 inbox에 남긴다");
            let revision = r.report_hash.as_ref().unwrap();
            let items = h.inbox("p", true, true).unwrap().items;
            assert!(items.iter().any(|i| i.summary.contains(&revision[..12]) && i.event == event));
            assert!(!h.new_report_item("p", &h.load("p", "t-0001").unwrap()), "같은 hash는 한 번만 알린다");
        };
        let needs_user = Some(aaa_proto::ReportAttention::NeedsUser);
        if pending_number.is_some() {
            publish("report needs user", needs_user);
            assert_eq!(notices.try_recv().unwrap().kind, aaa_proto::NoticeKind::Report);
        } else {
            publish("new report", None);
            assert!(notices.try_recv().is_err(), "답한 검수의 보고 알림을 다시 보내지 않는다");

            *lab.report.lock().unwrap() = "[확인 필요] 카드 없이 사람이 확인할 새 일\n";
            h.collect("p", "t-0001", false).await.unwrap();
            assert!(h.thread_show("p", "t-0001").unwrap().questions.is_none());
            publish("report needs user", needs_user);
            assert_eq!(notices.try_recv().unwrap().kind, aaa_proto::NoticeKind::Report);
        }
        lab.close().await;
    }
}

#[tokio::test]
async fn report_sandbox_warning_does_not_fail_copy_or_repeat_for_the_same_snapshot() {
    let html = b"<script>fetch('/api/v1/me'); localStorage.x</script>";
    let lab = Lab::with_file(0, html, "index.html", html);
    lab.h.collect_if_changed("p", "t-0001").await;
    assert_eq!(lab.h.load("p", "t-0001").unwrap().copy.as_deref(), Some("complete"));
    let warnings = || {
        lab.h
            .inbox("p", true, true)
            .unwrap()
            .items
            .into_iter()
            .filter(|item| item.item_kind == "report-sandbox-warning")
            .collect::<Vec<_>>()
    };
    let items = warnings();
    assert_eq!(items.len(), 1);
    assert!(items[0].body.contains("index.html") && items[0].body.contains("fetch"), "{items:?}");
    lab.h.collect("p", "t-0001", true).await.unwrap();
    assert_eq!(warnings().len(), 1);
    lab.close().await;
}

#[tokio::test]
async fn copy_failure_retries_without_new_report_and_warns_once() {
    for failures in [1, usize::MAX] {
        let lab = Lab::new(failures, b"");
        lab.h.collect_if_changed("p", "t-0001").await;
        let r = lab.h.load("p", "t-0001").unwrap();
        assert_eq!(lab.requests.load(Ordering::SeqCst), 2, "복사 실패를 한 번 다시 받아야 한다");
        if failures == 1 {
            assert_eq!(r.copy.as_deref(), Some("complete"));
            assert!(lab.h.inbox("p", true, true).unwrap().items.is_empty());
        } else {
            assert_eq!(r.report_hash.as_deref(), Some("previous"), "이전 사본을 보존한다");
            assert_eq!(r.last_group, Some(ThreadGroup::Working));
            // hash 변화·새 harness 사건 없이 ticker만으로 재수집해야 한다.
            lab.h.retry_report_copies("p", u64::MAX);
            while lab.h.report_refresh.lock().unwrap().contains_key("p/t-0001") {
                tokio::task::yield_now().await;
            }
            let items = lab.h.inbox("p", true, true).unwrap().items;
            assert_eq!(items.len(), 1, "계속 실패해도 경고는 한 번이다: {items:?}");
            assert_eq!(items[0].item_kind, "report-copy-failed");
            assert!(!items[0].summary.contains("사람"));
            assert!(lab.requests.load(Ordering::SeqCst) > 2);
        }
        lab.close().await;
    }
}

#[tokio::test]
async fn appended_library_log_copies_only_the_hashed_prefix() {
    let lab = Lab::new(0, b"old appended");
    lab.h.collect_if_changed("p", "t-0001").await;
    let r = lab.h.load("p", "t-0001").unwrap();
    assert_eq!(r.copy.as_deref(), Some("complete"));
    assert_eq!(std::fs::read(lab.h.project_dir("p").unwrap().join("library/t-0001/test.log")).unwrap(), b"old");
    lab.close().await;
}

#[tokio::test]
async fn forbidden_library_paths_do_not_freeze_the_report_or_create_files() {
    for path in ["lab/project/.claude/commands/deploy.md", "capture/.reports/view.json", "../outside.txt"] {
        let lab = Lab::with_file(0, b"old", path, b"old");
        lab.h.collect("p", "t-0001", false).await.unwrap();
        let rec = lab.h.load("p", "t-0001").unwrap();
        assert_eq!(rec.copy.as_deref(), Some("partial"));
        assert_eq!(lab.h.verified_report(&rec).as_deref(), Some("[진행 중] 시험 중\n"));
        let dir = lab.h.project_dir("p").unwrap();
        let revision = lab.h.thread_report_id("p", "t-0001", rec.report_hash.as_deref()).unwrap();
        assert!(lab.h.manifest(&dir, "t-0001").is_empty());
        assert!(lab.h.manifest(&dir, &revision).is_empty());
        assert_eq!(std::fs::read_dir(dir.join("library/t-0001")).unwrap().count(), 0);
        assert!(!dir.join("library/outside.txt").exists());
        assert!(rec.copy_notes.iter().any(|n| n.contains("허용하지 않는 library 상대 경로")));
        lab.close().await;
    }
}

#[tokio::test]
async fn report_version_failure_keeps_the_new_body_stage_and_ack_until_history_recovers() {
    let lab = Lab::with_report(0, b"old", "good.txt", b"old", "[병합 준비됨] 최신 보고\n");
    let dir = lab.h.project_dir("p").unwrap();
    let blocked = dir.join("library/r-0001");
    std::fs::write(&blocked, "판 저장 실패를 만드는 일반 파일").unwrap();
    let error = lab.h.collect("p", "t-0001", false).await.unwrap_err();
    assert!(error.message.contains("보고 판 보존 실패"));
    let rec = lab.h.load("p", "t-0001").unwrap();
    assert_eq!(lab.h.verified_report(&rec).as_deref(), Some("[병합 준비됨] 최신 보고\n"));
    assert_eq!(rec.report_stage, Some(aaa_proto::ThreadStage::MergeReady));
    assert_eq!(rec.copy.as_deref(), Some("failed"));
    assert_eq!(std::fs::read(dir.join("library/t-0001/good.txt")).unwrap(), b"old");
    assert!(lab.h.thread_report_id("p", "t-0001", rec.report_hash.as_deref()).is_none());
    lab.h.thread_ack("p", "t-0001", "test").unwrap();
    let ack = lab.h.load("p", "t-0001").unwrap().acked_hash;
    std::fs::remove_file(blocked).unwrap();
    lab.h.retry_report_copies("p", u64::MAX);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while lab.h.report_refresh.lock().unwrap().contains_key("p/t-0001") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let recovered = lab.h.load("p", "t-0001").unwrap();
    assert_eq!(recovered.report_hash, rec.report_hash);
    assert_eq!(recovered.acked_hash, ack);
    assert_eq!(recovered.copy.as_deref(), Some("complete"));
    let revision = lab.h.thread_report_id("p", "t-0001", rec.report_hash.as_deref()).unwrap();
    assert_eq!(std::fs::read(dir.join("library").join(revision).join("good.txt")).unwrap(), b"old");
    lab.close().await;
}

/// t-2923: 보관함 볼륨이 정지선 아래면 첨부를 받지 않고 본문만 갱신한 뒤, 여유가 돌아오면 같은 보고로 판을 만든다.
#[tokio::test]
async fn low_disk_stop_line_updates_only_the_body_and_retries_the_copy_after_space_returns() {
    let lab = Lab::with_report(0, b"old", "good.txt", b"old", "[진행 중] 디스크 부족\n");
    let dir = lab.h.project_dir("p").unwrap();
    *lab.h.library_free_override.lock().unwrap() = Some(1 << 30);
    let error = lab.h.collect("p", "t-0001", false).await.unwrap_err();
    assert!(error.message.contains("보고 판 보존 실패") && error.message.contains("정지선"), "{}", error.message);
    let rec = lab.h.load("p", "t-0001").unwrap();
    assert_eq!(lab.h.verified_report(&rec).as_deref(), Some("[진행 중] 디스크 부족\n"));
    assert_eq!(rec.copy.as_deref(), Some("failed"));
    assert!(!dir.join("library/t-0001/good.txt").exists(), "정지선 아래에서는 첨부를 쓰지 않는다");
    assert!(lab.h.thread_report_id("p", "t-0001", rec.report_hash.as_deref()).is_none());
    let stops =
        || lab.h.inbox("p", true, true).unwrap().items.iter().filter(|i| i.item_kind == "library-space").count();
    assert_eq!(stops(), 1);
    *lab.h.library_free_override.lock().unwrap() = Some(1 << 50);
    lab.h.retry_report_copies("p", u64::MAX);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while lab.h.report_refresh.lock().unwrap().contains_key("p/t-0001") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let recovered = lab.h.load("p", "t-0001").unwrap();
    assert_eq!(recovered.copy.as_deref(), Some("complete"));
    let revision = lab.h.thread_report_id("p", "t-0001", rec.report_hash.as_deref()).unwrap();
    assert_eq!(std::fs::read(dir.join("library").join(revision).join("good.txt")).unwrap(), b"old");
    assert_eq!(stops(), 1);
    lab.close().await;
}

#[tokio::test]
async fn low_disk_stop_line_lets_unchanged_last_collect_resolve_and_holds_question_reports() {
    let lab = Lab::with_report(0, b"old", "good.txt", b"old", "[완료] 끝\n");
    let dir = lab.h.project_dir("p").unwrap();
    lab.h.collect("p", "t-0001", true).await.unwrap();
    let done = lab.h.load("p", "t-0001").unwrap();
    let revision = lab.h.thread_report_id("p", "t-0001", done.report_hash.as_deref()).unwrap();
    *lab.h.library_free_override.lock().unwrap() = Some(1 << 30);
    // 바뀐 것이 없으면 정지선 아래에서도 마지막 회수가 성공해 resolve를 막지 않는다.
    lab.h.collect("p", "t-0001", true).await.unwrap();
    let again = lab.h.load("p", "t-0001").unwrap();
    assert_eq!(again.copy.as_deref(), Some("complete"));
    assert_eq!(lab.h.thread_report_id("p", "t-0001", again.report_hash.as_deref()).as_deref(), Some(revision.as_str()));
    // 같은 본문이라도 첨부가 바뀌면 받을 것이 있어 판 보존 실패로 남긴다.
    *lab.file.lock().unwrap() = (b"new", b"new");
    let error = lab.h.collect("p", "t-0001", true).await.unwrap_err();
    assert!(error.message.contains("정지선"), "{}", error.message);
    assert_eq!(std::fs::read(dir.join("library/t-0001/good.txt")).unwrap(), b"old");
    // 질문 카드가 있는 보고는 옛 자료로 답하지 않게 본문까지 보류한다.
    *lab.report.lock().unwrap() = "[결정 필요] 질문 1개: 진행\n## Questions\n### 1. 진행\n- A 진행\n- B 보류\n";
    let held = lab.h.collect("p", "t-0001", false).await.unwrap_err();
    assert!(held.message.contains("보고를 보류한다"), "{}", held.message);
    assert_eq!(lab.h.verified_report(&lab.h.load("p", "t-0001").unwrap()).as_deref(), Some("[완료] 끝\n"));
    assert!(lab.h.thread_show("p", "t-0001").unwrap().questions.is_none_or(|q| q.items.is_empty()));
    // 질문 절 없는 기본 검수 보고도 카드가 열리므로 같이 보류한다.
    *lab.report.lock().unwrap() = "[검수 대기] 시안\n\n![그림](library/good.txt)\n";
    let review = lab.h.collect("p", "t-0001", false).await.unwrap_err();
    assert!(review.message.contains("보고를 보류한다"), "{}", review.message);
    assert!(lab.h.thread_show("p", "t-0001").unwrap().questions.is_none_or(|q| q.items.is_empty()));
    // 여유가 돌아오면 같은 보고가 새 자료와 함께 카드로 열린다.
    *lab.h.library_free_override.lock().unwrap() = Some(u64::MAX);
    lab.h.collect("p", "t-0001", false).await.unwrap();
    assert_eq!(std::fs::read(dir.join("library/t-0001/good.txt")).unwrap(), b"new");
    assert!(!lab.h.thread_show("p", "t-0001").unwrap().questions.unwrap().items.is_empty());
    lab.close().await;
}

#[tokio::test]
async fn default_review_recovers_same_body_media_after_version_and_transfer_failures() {
    let lab = Lab::with_report(0, b"old", "view.png", b"old", "[검수 대기] 시안\n\n![그림](library/view.png)\n");
    lab.h.collect("p", "t-0001", false).await.unwrap();
    let first = lab.h.thread_show("p", "t-0001").unwrap();
    assert_eq!(first.report_id.as_deref(), Some("r-0001"));
    let dir = lab.h.project_dir("p").unwrap();
    let blocked = dir.join("library/r-0002");
    std::fs::write(&blocked, b"blocked").unwrap();
    *lab.file.lock().unwrap() = (b"new", b"new");
    assert!(lab.h.collect("p", "t-0001", true).await.unwrap_err().message.starts_with("보고 판 보존 실패"));
    *lab.report_error.lock().unwrap() = Some(internal("시험 전송 오류"));
    assert_eq!(lab.h.collect("p", "t-0001", false).await.unwrap_err().message, "시험 전송 오류");
    let during = lab.h.thread_show("p", "t-0001").unwrap();
    assert!(during.report_id.is_none());
    assert!(!during.questions.unwrap().items[0].body.as_deref().unwrap().contains("library/view.png"));
    *lab.report_error.lock().unwrap() = None;
    std::fs::remove_file(blocked).unwrap();
    lab.h.collect("p", "t-0001", false).await.unwrap();
    let recovered = lab.h.thread_show("p", "t-0001").unwrap();
    assert_eq!(recovered.report_hash, first.report_hash);
    let id = recovered.report_id.unwrap();
    assert_eq!(id, "r-0003");
    assert_eq!(std::fs::read(dir.join("library").join(id).join("view.png")).unwrap(), b"new");
    assert!(recovered.questions.unwrap().items[0].body.as_deref().unwrap().contains("library/view.png"));
    lab.close().await;
}

#[tokio::test]
async fn report_version_recovery_notifies_history_without_repeating_sandbox_warnings() {
    let html = b"<script>fetch('/api/v1/me')</script>";
    let lab = Lab::with_file(0, html, "index.html", html);
    let dir = lab.h.project_dir("p").unwrap();
    let blocked = dir.join("library/r-0001");
    std::fs::write(&blocked, b"blocked").unwrap();
    lab.h.collect("p", "t-0001", false).await.unwrap_err();
    let warnings = || {
        lab.h.inbox("p", true, true).unwrap().items.iter().filter(|i| i.item_kind == "report-sandbox-warning").count()
    };
    assert_eq!(warnings(), 1);
    let updates = lab.h.reports_changed.subscribe();
    std::fs::remove_file(blocked).unwrap();
    lab.h.collect("p", "t-0001", false).await.unwrap();
    assert!(updates.has_changed().unwrap(), "본문·첨부가 같아도 복구된 판을 목록에 알린다");
    assert_eq!(warnings(), 1, "같은 본문·첨부의 sandbox 경고는 반복하지 않는다");
    lab.close().await;
}

#[tokio::test]
async fn rewritten_library_log_keeps_the_previous_verified_copy() {
    let lab = Lab::new(0, b"bad appended");
    let dir = lab.h.project_dir("p").unwrap().join("library/t-0001");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("test.log"), "verified").unwrap();
    lab.h.collect_if_changed("p", "t-0001").await;
    assert_eq!(lab.h.load("p", "t-0001").unwrap().copy.as_deref(), Some("failed"));
    assert_eq!(std::fs::read(dir.join("test.log")).unwrap(), b"verified");
    lab.close().await;
}

#[tokio::test]
async fn host_report_write_failure_is_retried_after_the_storage_recovers() {
    let lab = Lab::new(0, b"");
    let path = lab.h.project_dir("p").unwrap().join("threads/t-0001.md");
    // 최종 report rename을 막는다. FileRead가 성공해도 host 저장 실패는 같은 시스템 오류다.
    std::fs::create_dir_all(&path).unwrap();
    lab.h.collect_if_changed("p", "t-0001").await;
    assert_eq!(lab.h.load("p", "t-0001").unwrap().copy.as_deref(), Some("failed"));
    assert_eq!(lab.h.inbox("p", true, true).unwrap().items.len(), 1);
    std::fs::remove_dir(&path).unwrap();
    lab.h.collect_if_changed("p", "t-0001").await;
    let r = lab.h.load("p", "t-0001").unwrap();
    assert_eq!(r.copy.as_deref(), Some("complete"));
    assert_eq!(r.copy_failures, 0);
    assert_eq!(r.copy_retry_at_ms, 0);
    assert!(path.is_file());
    lab.close().await;
}

#[tokio::test]
async fn broken_library_does_not_freeze_the_report_or_its_ack() {
    let lab = Lab::new(0, b"bad appended");
    lab.h.collect_if_changed("p", "t-0001").await;
    let rec = lab.h.load("p", "t-0001").unwrap();
    assert_eq!(rec.copy.as_deref(), Some("failed"));
    assert_ne!(rec.report_hash.as_deref(), Some("previous"));
    assert_eq!(lab.h.verified_report(&rec).as_deref(), Some("[진행 중] 시험 중\n"));
    let dir = lab.h.project_dir("p").unwrap();
    let files = lab.h.manifest(&dir, "t-0001");
    assert_eq!(files.len(), 1);
    assert!(files[0].on_agent, "실패한 파일을 검증한 사본으로 표시하면 안 된다");
    let revision = lab.h.thread_report_id("p", "t-0001", rec.report_hash.as_deref()).unwrap();
    assert!(!dir.join("library").join(&revision).join("test.log").exists());
    lab.h.thread_ack("p", "t-0001", "test").unwrap();
    let acked = lab.h.load("p", "t-0001").unwrap().acked_hash;
    lab.h.collect_if_changed("p", "t-0001").await;
    assert_eq!(lab.h.load("p", "t-0001").unwrap().acked_hash, acked);
    assert_eq!(
        lab.h.inbox("p", true, true).unwrap().items.iter().filter(|i| i.item_kind == "report-copy-failed").count(),
        1
    );
    lab.close().await;
}

#[tokio::test(start_paused = true)]
async fn disconnected_copy_finishes_without_per_file_timeouts_and_the_next_tick_repairs_it() {
    use aaa_common::conn::frame_channel;
    let lab = Lab::new(0, b"old");
    let h = &lab.h;
    let dir = h.project_dir("p").unwrap();
    let library = dir.join("library/t-0001");
    std::fs::create_dir_all(&library).unwrap();
    std::fs::write(library.join("test.log"), b"previous verified file").unwrap();
    let (tx, mut out) = frame_channel();
    let broken = crate::AgentConn::new(tx, 2);
    let good = h.inner.lock().unwrap().machines.get_mut("m").unwrap().conn.replace(broken.clone()).unwrap();
    let agent = tokio::spawn({
        let h = h.clone();
        async move {
            let (_, bytes) = out.recv().await.unwrap();
            let LinkMsg::Req { id, body: AgentRequest::ReportCollect { .. }, .. } =
                serde_json::from_slice(&bytes).unwrap()
            else {
                panic!("manifest 요청")
            };
            let report = "[진행 중] 시험 중\n".as_bytes();
            let snapshot = ReportSnapshot {
                hash: hex::encode(sha2::Sha256::digest(report)),
                report: B64(report.to_vec()),
                files: ["test.log", "second.log"]
                    .into_iter()
                    .map(|path| LibFile {
                        path: path.into(),
                        size: 3,
                        sha256: hex::encode(sha2::Sha256::digest(b"old")),
                    })
                    .collect(),
                skipped: vec![],
            };
            broken
                .pending
                .lock()
                .unwrap()
                .remove(&id)
                .unwrap()
                .send(Outcome::Ok(AgentResponse::Report(snapshot)))
                .unwrap();
            let (_, bytes) = out.recv().await.unwrap();
            assert!(matches!(
                serde_json::from_slice::<LinkMsg>(&bytes).unwrap(),
                LinkMsg::Req { body: AgentRequest::FileRead { .. }, .. }
            ));
            // 연결 종료 뒤에도 writer 대기열은 살아 있다. 두 번째 파일이 이 연결을 재사용한다.
            h.agent_disconnected("m", broken.generation);
            out
        }
    });
    let started = tokio::time::Instant::now();
    assert!(h.collect("p", "t-0001", false).await.is_err());
    let _out = agent.await.unwrap();
    assert_eq!(tokio::time::Instant::now(), started, "파일마다 120초 기다리면 안 된다");
    let failed = h.load("p", "t-0001").unwrap();
    assert_eq!(failed.copy.as_deref(), Some("failed"));
    assert_eq!(h.verified_report(&failed).as_deref(), Some("[진행 중] 시험 중\n"));
    assert_eq!(std::fs::read(library.join("test.log")).unwrap(), b"previous verified file");
    assert!(h.manifest(&dir, "t-0001").iter().all(|f| f.on_agent));
    h.thread_ack("p", "t-0001", "test").unwrap();
    let ack = h.load("p", "t-0001").unwrap().acked_hash;

    h.inner.lock().unwrap().machines.get_mut("m").unwrap().conn = Some(good);
    h.retry_report_copies("p", u64::MAX);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while h.report_refresh.lock().unwrap().contains_key("p/t-0001") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let recovered = h.load("p", "t-0001").unwrap();
    assert_eq!(recovered.copy.as_deref(), Some("complete"));
    assert_eq!(recovered.report_hash, failed.report_hash, "보고 변경 없이 회복해야 한다");
    assert_eq!(recovered.acked_hash, ack);
    assert_eq!(std::fs::read(library.join("test.log")).unwrap(), b"old");
    assert!(h.manifest(&dir, "t-0001").iter().all(|f| !f.on_agent));
    lab.close().await;
}

#[tokio::test]
async fn another_thread_collects_while_a_report_transfer_is_held() {
    let lab = Lab::new(0, b"");
    let mut other = lab.h.load("p", "t-0001").unwrap();
    other.id = "t-0002".into();
    lab.h.db.thread_import("p", &other.id, "open", &serde_json::to_string(&other).unwrap()).unwrap();
    let lock = lab.h.report_collect_lock("p", "t-0001");
    let held = lock.lock().await;
    lab.h.refresh_report("p", "t-0001");
    // 2번의 실제 회수를 끝낸 뒤에도 1번의 소유권은 그대로다. 고정 sleep·성능 상한이 아니다.
    tokio::time::timeout(std::time::Duration::from_secs(10), lab.h.collect_if_changed("p", "t-0002")).await.unwrap();
    assert_eq!(lab.h.load("p", "t-0002").unwrap().copy.as_deref(), Some("complete"));
    assert_eq!(lab.h.load("p", "t-0001").unwrap().report_hash.as_deref(), Some("previous"));
    drop(held);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        while lab.h.report_refresh.lock().unwrap().contains_key("p/t-0001") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(lab.h.load("p", "t-0001").unwrap().copy.as_deref(), Some("complete"));
    lab.close().await;
}

#[tokio::test]
async fn same_revision_recovery_repairs_the_body_and_keeps_ack() {
    let lab = Lab::new(0, b"");
    lab.h.collect_if_changed("p", "t-0001").await;
    lab.h.thread_ack("p", "t-0001", "test").unwrap();
    let previous = lab.h.load("p", "t-0001").unwrap();
    let path = lab.h.project_dir("p").unwrap().join("threads/t-0001.md");
    std::fs::write(&path, "obsolete").unwrap();
    lab.h
        .update_rec("p", "t-0001", |r| {
            r.copy = Some("failed".into());
            r.report_copy_hash = None;
        })
        .unwrap();
    lab.h.collect_if_changed("p", "t-0001").await;
    let rec = lab.h.load("p", "t-0001").unwrap();
    assert_eq!(rec.copy.as_deref(), Some("complete"));
    assert_eq!(rec.report_hash, previous.report_hash);
    assert_eq!(rec.acked_hash, previous.acked_hash);
    assert_eq!(lab.h.verified_report(&rec).as_deref(), Some("[진행 중] 시험 중\n"));
    lab.close().await;
}

#[tokio::test]
async fn completed_report_automatically_uses_the_same_copy_and_does_not_reset_seen_on_collect_or_restart() {
    let lab = Lab::with_report(0, b"old", "test.log", b"old", "[완료] 시험 완료\n");
    lab.h.collect("p", "t-0001", true).await.unwrap();
    let report = lab.h.library_reports(Some("p"), false).unwrap().remove(0);
    assert!(report.to_user && report.unseen);
    assert_eq!(report.from_thread.as_deref(), Some("t-0001"));
    let dir = lab.h.project_dir("p").unwrap();
    let copies = || std::fs::read_dir(dir.join("library")).unwrap().count();
    let before = copies();
    lab.h.library_opened("p", "t-0001");
    // 같은 본문의 첨부 복구가 새 r 판을 만들어도 열람 상태를 유지한다.
    std::fs::write(dir.join("library/t-0001/test.log"), b"damaged").unwrap();
    lab.h.collect("p", "t-0001", true).await.unwrap();
    lab.h.backfill_completed_reports().unwrap();
    let row = lab.h.db.library_report("p", "t-0001").unwrap().unwrap();
    assert!(row.to_user && !row.unseen(), "같은 완료 보고는 다시 안 봄으로 바꾸지 않는다");
    assert_eq!(copies(), before + 1, "첨부 복구의 새 불변 판 하나만 만들고 자동 올리기 사본은 추가하지 않는다");
    let reopened = Host::open(lab.h.cfg.clone(), lab.root.join("host")).unwrap();
    reopened.backfill_completed_reports().unwrap();
    assert!(!reopened.db.library_report("p", "t-0001").unwrap().unwrap().unseen());
    // 회수 기록과 다른 중간 파일 때문에 기존 사용자 보고를 내리지 않는다.
    std::fs::write(dir.join("threads/t-0001.md"), "[진행 중] 기록과 다른 사본\n").unwrap();
    reopened.backfill_completed_reports().unwrap();
    let unchanged = reopened.db.library_report("p", "t-0001").unwrap().unwrap();
    assert!(unchanged.to_user && !unchanged.unseen());
    drop(reopened);
    lab.close().await;
}

/// 종료·재기동은 사용자에게 읽힐 보고의 근거가 아니다. 실제 collect·resolve·기존 사본 복구를 함께 본다.
#[tokio::test]
async fn working_reports_stay_in_work_reports_after_resolve_and_restart() {
    for body in [
        "[진행 중] 시안 준비 중\n",
        "[진행 중] 질문 정리 중\n## Questions\n### 1. 초안\n- A 계속\n- B 멈춤\n",
        "[착지] 통합 중\n",
        "[병합 준비됨] 착지 창 대기\n",
        "[보류 준비됨] 자리 정리 끝\n",
        "표지 없는 옛 보고\n",
    ] {
        let lab = Lab::with_report(0, b"", "test.log", b"", body);
        lab.h.collect("p", "t-0001", true).await.unwrap();
        let assert_work = |h: &Host| {
            let row = h.library_reports(Some("p"), false).unwrap().into_iter().find(|r| r.name == "t-0001").unwrap();
            assert!(!row.to_user && !row.unseen, "{body}: {row:?}");
            assert_eq!(h.db.library_unseen_count().unwrap(), 0, "{body}");
        };
        assert_work(&lab.h);
        let resolved =
            lab.h.thread_resolve("p", "t-0001", ResolveOpts::default(), ResolveWhy::Manual, "test").await.unwrap();
        assert_eq!(resolved.status, ThreadStatus::Resolved);
        assert_work(&lab.h);
        let reopened = Host::open(lab.h.cfg.clone(), lab.root.join("host")).unwrap();
        reopened.backfill_completed_reports().unwrap();
        assert_work(&reopened);
        drop(reopened);
        lab.close().await;
    }
}

/// 사람이 봐야 하는 보고는 종료를 기다리지 않고 올라오며, 같은 보고를 다시 모아도 읽음이 유지돼야 한다.
#[tokio::test]
async fn user_attention_reports_are_listed_before_resolve_and_keep_seen_on_restart() {
    for body in [
        "[완료] 끝\n",
        "[알림] 새 결함\n",
        "[결정 필요] 선택 필요\n",
        "[검수 대기] 결과 확인\n",
        "[확인 필요] 사람 확인\n",
        "[사람 필요] 옛 표지\n",
    ] {
        let lab = Lab::with_report(0, b"", "test.log", b"", body);
        lab.h.collect("p", "t-0001", true).await.unwrap();
        let row = lab.h.db.library_report("p", "t-0001").unwrap().unwrap();
        assert!(row.to_user && row.unseen(), "{body}");
        lab.h.library_opened("p", "t-0001");
        lab.h.thread_resolve("p", "t-0001", ResolveOpts::default(), ResolveWhy::Manual, "test").await.unwrap();
        let reopened = Host::open(lab.h.cfg.clone(), lab.root.join("host")).unwrap();
        reopened.backfill_completed_reports().unwrap();
        let row = reopened.db.library_report("p", "t-0001").unwrap().unwrap();
        assert!(row.to_user && !row.unseen(), "{body}");
        drop(reopened);
        lab.close().await;
    }
}

/// 구판의 resolve 오등록을 복구할 때 사본·보관 판을 지우지 않고, 뒤의 새 완료 보고를 다시 받을 수 있어야 한다.
#[tokio::test]
async fn backfill_moves_automatically_listed_progress_to_work_reports_and_preserves_archive() {
    let lab = Lab::new(0, b"old");
    lab.h.collect("p", "t-0001", true).await.unwrap();
    let rec = lab.h.update_rec("p", "t-0001", |r| r.status = ThreadStatus::Resolved).unwrap();
    let revision = rec.report_hash.as_deref().unwrap();
    // 구판이 진행 중 보고를 사용자에게 올린 기록을 재현한다.
    lab.h.db.library_complete("p", "t-0001", revision, "진행 중", 1).unwrap();
    let version = lab.h.thread_report_id("p", "t-0001", Some(revision)).unwrap();
    lab.h
        .library_archive(&[aaa_proto::LibraryRef { project: "p".into(), name: version.clone() }], true, "test")
        .unwrap();
    let reopened = Host::open(lab.h.cfg.clone(), lab.root.join("host")).unwrap();
    reopened.backfill_completed_reports().unwrap();
    let row = reopened.db.library_report("p", "t-0001").unwrap().unwrap();
    assert!(!row.to_user && !row.unseen());
    assert!(reopened.db.library_archived("p", &version).unwrap());
    let dir = reopened.project_dir("p").unwrap();
    assert_eq!(std::fs::read_to_string(dir.join(format!("threads/{version}.md"))).unwrap(), "[진행 중] 시험 중\n");
    assert_eq!(std::fs::read(dir.join("library/t-0001/test.log")).unwrap(), b"old");
    drop(reopened);
    // 완료→진행 중→같은 완료 본문 순서도 실제 재수집에서 기존 읽음을 유지한다.
    *lab.report.lock().unwrap() = "[완료] 끝\n";
    lab.h.collect("p", "t-0001", true).await.unwrap();
    assert!(lab.h.db.library_report("p", "t-0001").unwrap().unwrap().unseen());
    lab.h.library_opened("p", "t-0001");
    *lab.report.lock().unwrap() = "[진행 중] 후속 작업\n";
    lab.h.collect("p", "t-0001", true).await.unwrap();
    assert!(!lab.h.db.library_report("p", "t-0001").unwrap().unwrap().to_user);
    *lab.report.lock().unwrap() = "[완료] 끝\n";
    lab.h.collect("p", "t-0001", true).await.unwrap();
    let same = lab.h.db.library_report("p", "t-0001").unwrap().unwrap();
    assert!(same.to_user && !same.unseen());
    *lab.report.lock().unwrap() = "[완료] 새 결과\n";
    lab.h.collect("p", "t-0001", true).await.unwrap();
    assert!(lab.h.db.library_report("p", "t-0001").unwrap().unwrap().unseen());
    lab.close().await;
}

/// 자동화 thread의 끝난 보고는 `[알림]`일 때만 내 보고서에 오고, 아니면 회수·resolve 뒤에도 작업 보고에 남는다.
#[tokio::test]
async fn automation_reports_reach_my_reports_only_with_an_alert() {
    for (report, to_user, acked) in [
        ("[완료] 새 결함 없음\n", false, true),
        ("[알림] 새 결함 있음\nrc 도구 빌드 실패\n", true, true),
        ("[검수 대기] 결과 확인\n", true, false),
        ("[진행 중] 분류 중\n## Questions\n", false, false),
    ] {
        let lab = Lab::with_report(0, b"old", "test.log", b"old", report);
        lab.h.update_rec("p", "t-0001", |r| r.automation = Some("rc-verify".into())).unwrap();
        lab.h.collect("p", "t-0001", true).await.unwrap();
        let rec = lab.h.load("p", "t-0001").unwrap();
        assert_eq!(rec.acked_hash == rec.report_hash, acked, "{report}: 자동화의 끝난 보고만 바로 ack한다");
        lab.h.update_rec("p", "t-0001", |r| r.status = ThreadStatus::Resolved).unwrap();
        lab.h.backfill_completed_reports().unwrap();
        let row = lab.h.db.library_report("p", "t-0001").unwrap().unwrap();
        assert_eq!((row.to_user, row.unseen()), (to_user, to_user), "{report}");
        lab.close().await;
    }
}

/// 구판/전송 agent가 빈 본문을 보내도 첫 판을 만들거나 기존 질문·Next·첨부를 지우지 않는다.
#[tokio::test]
async fn empty_report_snapshots_preserve_state_until_one_nonempty_revision_arrives() {
    const QUESTION: &str =
        "[결정 필요] 선택\n\n## Questions\n### 1. 선택\n- A 진행\n- B 보류\n\n## Next\n선택한 일을 한다\n";
    const NEXT: &str = "[진행 중] 새 본문\n\n## Next\n검증한다\n\n## 질문 철회\n- q-1000\n";
    for transfer in [false, true] {
        for previous in [false, true] {
            let lab = Lab::with_report(0, b"old", "good.txt", b"old", "");
            let h = &lab.h;
            if transfer {
                h.inner.lock().unwrap().machines.get_mut("m").unwrap().features.push("report_copy.v2".into());
            }
            h.update_rec("p", "t-0001", |r| {
                r.report_hash = None;
                r.acked_hash = None;
            })
            .unwrap();
            if previous {
                *lab.report.lock().unwrap() = QUESTION;
                h.collect("p", "t-0001", false).await.unwrap();
                assert_eq!(h.load("p", "t-0001").unwrap().questions.len(), 1);
            }
            let dir = h.project_dir("p").unwrap();
            let rec_before = serde_json::to_value(h.load("p", "t-0001").unwrap()).unwrap();
            let versions_before = h.report_version_names("p", "t-0001");
            let events_before = h.events(Some("p"), 0, None, false).unwrap().len();
            let body_before = std::fs::read(dir.join("threads/t-0001.md")).ok();
            let manifest_before = std::fs::read(crate::library::manifest_path(&dir, "t-0001")).ok();
            *lab.report.lock().unwrap() = "";
            // 마지막 사본 경로도 빈 보고를 강제로 발행하지 않는다.
            for (last, conflict) in [(false, false), (true, false), (false, true), (true, true)] {
                lab.empty_conflict.store(conflict, Ordering::SeqCst);
                let result = h.collect("p", "t-0001", last).await;
                if last {
                    assert_eq!(result.unwrap_err().code, ErrorCode::Conflict);
                } else {
                    result.unwrap();
                }
                assert_eq!(serde_json::to_value(h.load("p", "t-0001").unwrap()).unwrap(), rec_before);
                assert_eq!(h.report_version_names("p", "t-0001"), versions_before);
                assert_eq!(h.events(Some("p"), 0, None, false).unwrap().len(), events_before);
                assert_eq!(std::fs::read(dir.join("threads/t-0001.md")).ok(), body_before);
                assert_eq!(std::fs::read(crate::library::manifest_path(&dir, "t-0001")).ok(), manifest_before);
            }
            lab.empty_conflict.store(false, Ordering::SeqCst);
            *lab.report.lock().unwrap() = NEXT;
            let hash = hex::encode(sha2::Sha256::digest(NEXT.as_bytes()));
            h.on_report_changed("m", "p/t-0001", Some(hash.clone()));
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                while h.report_refresh.lock().unwrap().contains_key("p/t-0001") {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            let rec = h.load("p", "t-0001").unwrap();
            assert_eq!(rec.report_hash.as_deref(), Some(hash.as_str()));
            assert!(rec.questions.is_empty());
            assert_eq!(rec.next, ["검증한다"]);
            assert_eq!(h.report_version_names("p", "t-0001").len(), versions_before.len() + 1);
            h.collect("p", "t-0001", false).await.unwrap();
            h.collect("p", "t-0001", true).await.unwrap();
            assert_eq!(h.report_version_names("p", "t-0001").len(), versions_before.len() + 1);
            assert_eq!(
                h.events(Some("p"), 0, None, false).unwrap().iter().filter(|e| e.kind == "report_ready").count(),
                usize::from(previous) + 1
            );
            assert_eq!(std::fs::read(dir.join("library/t-0001/good.txt")).unwrap(), b"old");
            lab.close().await;
        }
    }
}

const PENDING_QUESTIONS: &str =
    "[결정 필요] 질문\n## Questions\n### 1. 자리\n- A 아래\n- B 위\n### 2. 색\n- A 파랑\n- B 회색\n";

#[tokio::test]
async fn reports_without_unanswered_questions_keep_the_card_and_its_materials() {
    let original = "[검수 대기] 시안\n## Questions\n### 1. 시안\n![시안](library/a.png)\n- A 적용\n- B 보류\n";
    let lab = Lab::with_report(0, b"original", "a.png", b"original", original);
    let h = &lab.h;
    h.collect("p", "t-0001", false).await.unwrap();
    let previous = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_eq!(previous.items[0].id.as_deref(), Some("q-1000"));
    let versions = h.report_version_names("p", "t-0001");
    *lab.file.lock().unwrap() = (b"replacement", b"replacement");
    for (i, report) in [
        "[병합 준비됨] 앞 작업 검증 끝\n## Next\n다른 묶음 검수 답변을 기다린다\n",
        "[착지] 앞 작업 통합 중\n## 진행\n- [~] q-1000 대기\n## Next\nq-1000 답을 기다린다\n",
        "[진행 중] 질문 대기\n## Questions\n### 1. 시안\n![시안](library/a.png)\n- A 적용\n- B 보류\n",
        "[검수 대기] q-1000 답 대기\n",
    ]
    .into_iter()
    .enumerate()
    {
        *lab.report.lock().unwrap() = report;
        h.collect_if_changed("p", "t-0001").await;
        h.collect_if_changed("p", "t-0001").await;
        assert_eq!(h.collect("p", "t-0001", true).await.unwrap_err().code, ErrorCode::Conflict);
        let rec = h.load("p", "t-0001").unwrap();
        assert_eq!(rec.copy.as_deref(), Some("complete"));
        assert_eq!(rec.question_revision(None).as_deref(), Some(previous.report_hash.as_str()));
        assert_eq!(h.question_catalog(false).unwrap()[0].id, "q-1000");
        assert_eq!(h.report_version_names("p", "t-0001"), versions);
        let dir = h.project_dir("p").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("threads/t-0001.md")).unwrap(), original);
        assert_eq!(std::fs::read(dir.join("library/t-0001/a.png")).unwrap(), b"original");
        let notices: Vec<_> =
            h.db.inbox_list(Some("p"), false)
                .unwrap()
                .into_iter()
                .filter(|item| item.event == "report drops an unanswered question")
                .collect();
        assert_eq!(notices.len(), i + 1);
        assert!(notices.iter().all(|item| item.subject == "t-0001" && item.body.contains("q-1000")));
    }
    lab.close().await;
}

#[tokio::test]
async fn report_replacement_and_explicit_withdrawal_close_only_the_intended_questions() {
    let lab = Lab::with_report(0, b"", "unused", b"", PENDING_QUESTIONS);
    let h = &lab.h;
    h.collect("p", "t-0001", false).await.unwrap();
    let old = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_eq!(old.items[1].id.as_deref(), Some("q-1001"));

    for report in [
        "[결정 필요] 자리\n## Questions\n### 1. 자리\n- A 아래\n- B 위\n",
        "[결정 필요] 새 모양과 이전 색\n## Report\nq-1001 답을 기다린다\n## Questions\n### 1. 모양\n- A 원\n- B 사각형\n",
    ] {
        *lab.report.lock().unwrap() = report;
        h.collect("p", "t-0001", false).await.unwrap();
        assert_eq!(h.thread_show("p", "t-0001").unwrap().questions.unwrap().items, old.items);
    }

    *lab.report.lock().unwrap() =
        "[결정 필요] 자리만 묻는다\n## Questions\n### 1. 자리\n- A 아래\n- B 위\n\n## 질문 철회\n- q-1001\n";
    h.collect("p", "t-0001", false).await.unwrap();
    assert_eq!(h.question_catalog(false).unwrap()[0].id, "q-1000");

    *lab.report.lock().unwrap() =
        "[결정 필요] 새 배치\n## Report\n옛 번호: q-1000\n\n## Questions\n### 1. 새 배치\n- A 중앙\n- B 양끝\n";
    h.collect("p", "t-0001", false).await.unwrap();
    let open = h.question_catalog(false).unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].id, "q-1002");

    *lab.report.lock().unwrap() = "[진행 중] 배치 변경 취소\n## 질문 철회\n- q-1002\n";
    h.collect("p", "t-0001", false).await.unwrap();
    assert!(h.question_catalog(false).unwrap().is_empty());
    let gone: std::collections::BTreeSet<_> = h
        .question_catalog(true)
        .unwrap()
        .into_iter()
        .filter(|q| q.state == aaa_proto::QuestionState::Gone)
        .map(|q| q.id)
        .collect();
    assert_eq!(gone, ["q-1000".to_owned(), "q-1001".to_owned(), "q-1002".to_owned()].into());
    assert!(h.load("p", "t-0001").unwrap().rejected_question_report_hash.is_none());
    lab.close().await;
}

#[tokio::test]
async fn landing_reports_keep_only_identical_open_questions_and_the_landing_stage() {
    const ORIGINAL: &str = "[결정 필요] 질문\n## Questions\n### 1. 자리\n- A 아래\n- B 위\n### 2. 시안\n![시안](library/a.png)\n- A 적용\n- B 보류\n### 3. 색\n- A 파랑\n- B 회색\n### 4. 크기\n- A 작게\n- B 크게\n";
    const LANDING: &str = "[착지] 검증 중\n## Questions\n### 1. 자리\n- A 아래\n- B 가운데\n### 2. 시안\n![시안](library/a.png)\n- A 적용\n- B 보류\n### 3. 크기\n- A 작게\n- B 크게\n### 4. 모양\n- A 네모\n- B 원\n\n## 질문 철회\n- q-1000\n- q-1002\n";
    let lab = Lab::with_report(0, b"image", "a.png", b"image", LANDING);
    let h = &lab.h;
    h.collect("p", "t-0001", false).await.unwrap();
    assert!(h.thread_show("p", "t-0001").unwrap().questions.is_none(), "첫 착지 보고에서는 카드를 열지 않는다");
    *lab.report.lock().unwrap() = "[착지] 통합 중\n## Questions\n### 1. 자리\n- A 아래\n";
    h.collect("p", "t-0001", false).await.unwrap();
    assert!(h.load("p", "t-0001").unwrap().question_warning.is_some());
    assert!(h.thread_show("p", "t-0001").unwrap().questions.is_none(), "형식 경고만으로 빈 카드를 열지 않는다");
    *lab.report.lock().unwrap() = ORIGINAL;
    h.collect("p", "t-0001", false).await.unwrap();
    let original = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    let ids: Vec<_> = original.items.iter().map(|item| item.id.as_deref().unwrap()).collect();
    h.reply_by_id("p", ids[3], Some("B"), Some("크기만 변경".into()), "test").await.unwrap();
    *lab.report.lock().unwrap() = LANDING;
    h.collect("p", "t-0001", false).await.unwrap();
    h.backfill_review_questions().unwrap();
    let view = h.thread_show("p", "t-0001").unwrap();
    assert_eq!(view.stage, Some(aaa_proto::ThreadStage::Landing));
    let q = view.questions.unwrap();
    assert_eq!(q.items.iter().map(|item| item.id.as_deref().unwrap()).collect::<Vec<_>>(), [ids[1], ids[3]]);
    assert_eq!(q.items.iter().map(|item| item.source_number).collect::<Vec<_>>(), [Some(2), Some(3)]);
    assert_eq!(q.draft.as_ref().unwrap().picks, [None, Some(1)]);
    assert_eq!(q.draft.unwrap().comments, [None, Some("크기만 변경".into())]);
    assert!(h.reply_by_id("p", ids[0], Some("A"), None, "test").await.is_err());
    assert!(h.reply_by_id("p", ids[2], Some("A"), None, "test").await.is_err());
    assert_eq!(h.db.question_target(Some("p"), ids[3]).unwrap().unwrap().position, 1);
    let before_attach = q.report_hash;
    let before_report = h.report_id("p", "t-0001").unwrap();

    // 같은 경로의 새 자료만 수집된 경우에도 해당 카드만 닫는다.
    *lab.file.lock().unwrap() = (b"changed", b"changed");
    h.collect("p", "t-0001", true).await.unwrap();
    let q = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_ne!(q.report_hash, before_attach);
    assert_eq!(q.items.len(), 1);
    assert_eq!(q.items[0].id.as_deref(), Some(ids[3]));
    assert_eq!(q.draft.unwrap().picks, [Some(1)]);
    assert!(h.reply_by_id("p", ids[1], Some("A"), None, "test").await.is_err());
    let closed =
        h.db.ask_list("p").unwrap().into_iter().find(|r| r.report_id.as_deref() == Some(&before_report)).unwrap();
    assert_eq!(closed.items[0].id.as_deref(), Some(ids[1]));
    assert_eq!(ids[3], "q-1003");
    *lab.report.lock().unwrap() = "[착지] 통합 끝\n## 질문 철회\n- q-1003\n";
    h.collect("p", "t-0001", false).await.unwrap();
    assert!(h.thread_show("p", "t-0001").unwrap().questions.is_none());
    assert!(h.question_catalog(false).unwrap().is_empty());
    assert!(h.reply_by_id("p", ids[3], Some("A"), None, "test").await.is_err());
    lab.close().await;
}

#[tokio::test]
async fn landing_success_defers_stall_until_window_or_work_changes() {
    const SUCCESS: &str = "착지: repo main abc1234d · push함 · 실패 없음\n";
    const FAILED: &str = "착지: repo main abc1234d · push 실패\n";
    const WORKING: &str = "[진행 중] 통합 검증 중\n";
    let lab = Lab::with_report(0, b"", "unused", b"", SUCCESS);
    let h = &lab.h;
    let target = crate::db::LandingTarget {
        project: "p",
        thread: "t-0001",
        repo: "repo",
        candidate: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        base: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
    };
    h.update_rec("p", "t-0001", |r| {
        r.pane = Some("s".into());
        r.repo = Some("/source/repo".into());
    })
    .unwrap();
    h.on_session(
        "m",
        aaa_proto::SessionInfo {
            responsibility: None,
            id: "s".into(),
            name: "codex".into(),
            argv: vec!["codex".into()],
            cwd: None,
            pid: None,
            started_at_ms: 0,
            boot_id: "b".into(),
            cols: 80,
            rows: 24,
            state: aaa_proto::SessionState::Running,
            role: None,
            label: None,
            harness: Some("codex".into()),
        },
        false,
    );
    h.on_subscribed(
        "s",
        Some(aaa_proto::Snapshot {
            compression: None,
            session: "s".into(),
            offset: 0,
            cols: 80,
            rows: 24,
            replay: B64("› ".as_bytes().to_vec()),
            history_more: false,
        }),
        0,
    );
    let window = h.db.grant_landing_window(&target, "test").unwrap();
    let FrontResponse::LandingWindow { window, issued_ms, .. } = window.response("p", "t-0001") else {
        unreachable!();
    };
    let cases = [
        ("현재 창의 성공", SUCCESS, "repo", issued_ms + 1, false),
        ("착지 결과 전", WORKING, "repo", issued_ms + 2, true),
        ("실패 보고", FAILED, "repo", issued_ms + 3, true),
        ("앞 창의 성공", SUCCESS, "repo", issued_ms - 1, true),
        ("같은 밀리초", SUCCESS, "repo", issued_ms, true),
        ("다른 저장소의 보고", "착지: other main abc1234d · push함 · 실패 없음\n", "repo", issued_ms + 4, true),
        ("다른 저장소의 창", "착지: other main abc1234d · push함 · 실패 없음\n", "other", issued_ms + 5, true),
    ];
    let stalled =
        || h.db.inbox_list(Some("p"), false).unwrap().iter().filter(|item| item.event == "thread stalled").count();
    for (index, (name, report, repo, receipt, expect_stall)) in cases.into_iter().enumerate() {
        let tick = h.started_ms + index as u64 * 200_000;
        *lab.report.lock().unwrap() = report;
        h.collect_snapshot("p", "t-0001", false).await.unwrap();
        let r = h
            .update_rec("p", "t-0001", |r| {
                assert!(r.report_changed_ms.is_some());
                r.report_changed_ms = Some(receipt);
                r.repo = Some(format!("/source/{repo}"));
            })
            .unwrap();
        assert_eq!(h.verified_report(&r).as_deref(), Some(report));
        h.inner.lock().unwrap().panes.get_mut("s").unwrap().agent = Some(
            serde_json::from_value(serde_json::json!({
                "activity":"idle", "since_ms":tick, "harness":"codex"
            }))
            .unwrap(),
        );
        let before = stalled();
        h.thread_stall_pass_at("p", tick).await;
        h.thread_stall_pass_at("p", tick + 90_000).await;
        assert_eq!(stalled() - before, usize::from(expect_stall), "{name}");
    }
    let tick = h.started_ms + 2_000_000;
    {
        let mut inner = h.inner.lock().unwrap();
        let a = inner.panes.get_mut("s").unwrap().agent.as_mut().unwrap();
        a.since_ms = tick;
        a.provider_turn = Some(aaa_proto::ProviderTurn {
            generation_ms: issued_ms - 3,
            harness_session: "00000000-0000-4000-8000-000000000001".into(),
            started_ms: issued_ms + 7,
            at_ms: issued_ms + 8,
            finished_ms: Some(issued_ms + 8),
            error: None,
        });
    }
    let before = stalled();
    h.thread_stall_pass_at("p", tick).await;
    h.thread_stall_pass_at("p", tick + 90_000).await;
    assert_eq!(stalled() - before, 1, "보고 뒤 새 턴이 끝나면 다시 감시한다");

    assert!(h.db.close_landing_window("p", "t-0001", &window).unwrap(), "감시는 창을 닫지 않는다");
    let tick = tick + 200_000;
    {
        let mut inner = h.inner.lock().unwrap();
        let a = inner.panes.get_mut("s").unwrap().agent.as_mut().unwrap();
        a.since_ms = tick;
        a.provider_turn = None;
    }
    let before = stalled();
    h.thread_stall_pass_at("p", tick).await;
    h.thread_stall_pass_at("p", tick + 90_000).await;
    assert_eq!(stalled() - before, 1, "창을 닫으면 성공 보고의 보류가 끝난다");
    lab.close().await;
}

#[tokio::test]
async fn landing_dependency_main_push_restarts_stall_watch_for_its_waiter() {
    let lab = landing_wait_lab(LANDING_WAIT).await;
    let h = &lab.h;
    let now = h.started_ms;
    let push = |thread: &str, repo: &str, branch: &str| {
        h.publish_watch_event(
            "p",
            crate::watch_event::Event {
                id: &format!("{thread}-{repo}-{branch}"),
                kind: "git_pushed",
                at_ms: now + 100_000,
                owners: &[thread.into()],
                repo: Some(repo),
                detail: serde_json::json!({ "branch": branch }).to_string(),
            },
        )
        .unwrap();
    };
    push("t-0003", "/source/app", "main");
    push("t-0002", "/source/other", "main");
    push("t-0002", "/source/app", "dev");
    h.thread_stall_pass_at("p", now).await;
    h.thread_stall_pass_at("p", now + 90_000).await;
    assert_eq!(landing_wait_alerts(h), 0, "선행 작업의 main push만 대기를 끝낸다");

    push("t-0002", "/source/app", "main");
    assert_landing_wait_resumed(h, now + 100_000).await;
    lab.close().await;
}

#[tokio::test]
async fn stale_landing_dependency_cannot_hide_a_stall() {
    for change in [
        "원본 삭제",
        "사본 불일치",
        "원본 조회 실패",
        "선행 연결 끊김",
        "새 메시지 수락",
        "새 직접 입력",
        "착지 창 닫힘",
        "완료 보고",
        "순환",
    ] {
        let lab = landing_wait_lab(LANDING_WAIT).await;
        let h = &lab.h;
        let now = h.started_ms;
        h.thread_stall_pass_at("p", now).await;
        h.thread_stall_pass_at("p", now + 90_000).await;
        assert_eq!(landing_wait_alerts(h), 0, "{change} 전에는 알림 보류");

        match change {
            "원본 삭제" => h.on_report_changed("m", "p/t-0001", None),
            "사본 불일치" => {
                let path = h.project_dir("p").unwrap().join("threads/t-0001.md");
                std::fs::write(path, "[진행 중] 원본과 다른 사본\n").unwrap();
            }
            "원본 조회 실패" => {
                *lab.report_error.lock().unwrap() = Some(err(ErrorCode::NotFound, "report.md가 없다"));
                h.collect_if_changed("p", "t-0001").await;
            }
            "선행 연결 끊김" => {
                h.update_rec("p", "t-0002", |r| r.machine_id = "offline".into()).unwrap();
            }
            "새 메시지 수락" => {
                let rec = h.load("p", "t-0001").unwrap();
                h.flow(&rec, "message_queued", None, "m-queued");
                h.thread_stall_pass_at("p", now + 90_001).await;
                assert_eq!(landing_wait_alerts(h), 0, "아직 받지 않은 말은 대기를 유지한다");
                h.flow(&rec, "message_accepted", None, "m-queued");
            }
            "새 직접 입력" => {
                h.on_harness(
                    "m",
                    serde_json::from_value(serde_json::json!({
                        "session":"s", "harness":"codex", "kind":"prompt_submit", "at_ms":now + 90_001
                    }))
                    .unwrap(),
                );
            }
            "착지 창 닫힘" => {
                let target = crate::db::LandingTarget {
                    project: "p",
                    thread: "t-0002",
                    repo: "app",
                    candidate: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    base: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                };
                h.db.grant_landing_window(&target, "test").unwrap();
                let replacement =
                    crate::db::LandingTarget { candidate: "cccccccccccccccccccccccccccccccccccccccc", ..target };
                let FrontResponse::LandingWindow { window, .. } =
                    h.db.grant_landing_window(&replacement, "test").unwrap().response("p", "t-0002")
                else {
                    unreachable!();
                };
                h.thread_stall_pass_at("p", now + 91_000).await;
                h.thread_stall_pass_at("p", now + 181_000).await;
                assert_eq!(landing_wait_alerts(h), 0, "같은 저장소의 새 착지 창으로 교체하면 계속 기다린다");
                assert!(h.db.close_landing_window("p", "t-0002", &window).unwrap());
            }
            "완료 보고" | "순환" => {
                *lab.report.lock().unwrap() = if change == "순환" {
                    "[진행 중] 선행 대기\n\n대기: t-0001 main 착지\n"
                } else {
                    "[완료] 착지 완료\n착지: main abc1234d · push함 · 실패 없음\n"
                };
                h.collect_snapshot("p", "t-0002", false).await.unwrap();
            }
            _ => unreachable!(),
        }
        assert_landing_wait_resumed(h, now + 200_000).await;
        lab.close().await;
    }
}

#[tokio::test]
async fn unverifiable_landing_dependencies_never_defer_stall() {
    for report in [
        "[진행 중] t-0002가 착지하기를 기다린다\n",
        "[진행 중] 선행 대기\n\n대기: t-0001 main 착지\n",
        "[진행 중] 선행 대기\n\n대기: t-0123 main 착지\n",
    ] {
        let lab = landing_wait_lab(report).await;
        assert_landing_wait_resumed(&lab.h, lab.h.started_ms).await;
        lab.close().await;
    }
}

const LANDING_WAIT: &str = "[진행 중] 합본 검증 대기\n\n대기: t-0002 main 착지\n";

async fn landing_wait_lab(report: &'static str) -> Lab {
    let lab = Lab::with_report(0, b"", "unused", b"", report);
    let h = &lab.h;
    h.update_rec("p", "t-0001", |r| {
        r.pane = Some("s".into());
        r.branch = Some("work/waiter".into());
        r.repo = Some("/source/app".into());
    })
    .unwrap();
    let mut other = ThreadRec::starting("p", "선행 작업", "m", "codex", Role::Worker, ThreadKind::Worktree, 0);
    other.id = "t-0002".into();
    other.status = ThreadStatus::Open;
    other.brief = BriefState::Delivered;
    other.pane = Some("prerequisite".into());
    other.repo = Some("/source/app".into());
    other.branch = Some("work/prerequisite".into());
    other.work_dir = Some("/work/.aaa/p-t-0002".into());
    h.db.thread_import("p", &other.id, "open", &serde_json::to_string(&other).unwrap()).unwrap();
    for pane in ["s", "prerequisite"] {
        h.on_session(
            "m",
            aaa_proto::SessionInfo {
                responsibility: None,
                id: pane.into(),
                name: "codex".into(),
                argv: vec!["codex".into()],
                cwd: None,
                pid: None,
                started_at_ms: 0,
                boot_id: "b".into(),
                cols: 80,
                rows: 24,
                state: aaa_proto::SessionState::Running,
                role: None,
                label: None,
                harness: Some("codex".into()),
            },
            false,
        );
    }
    h.on_subscribed(
        "s",
        Some(aaa_proto::Snapshot {
            compression: None,
            session: "s".into(),
            offset: 0,
            cols: 80,
            rows: 24,
            replay: B64("› ".as_bytes().to_vec()),
            history_more: false,
        }),
        0,
    );
    h.collect_snapshot("p", "t-0001", false).await.unwrap();
    h.update_rec("p", "t-0001", |r| r.report_changed_ms = Some(h.started_ms - 1)).unwrap();
    h.inner.lock().unwrap().panes.get_mut("s").unwrap().agent = Some(
        serde_json::from_value(serde_json::json!({
            "activity":"idle", "since_ms":h.started_ms, "harness":"codex"
        }))
        .unwrap(),
    );
    lab
}

fn landing_wait_alerts(h: &Host) -> usize {
    h.db.inbox_list(Some("p"), false)
        .unwrap()
        .iter()
        .filter(|item| item.subject == "t-0001" && item.event == "thread stalled")
        .count()
}

async fn assert_landing_wait_resumed(h: &Arc<Host>, now: u64) {
    h.thread_stall_pass_at("p", now).await;
    h.thread_stall_pass_at("p", now + 89_999).await;
    assert_eq!(landing_wait_alerts(h), 0, "대기가 풀린 시점부터 다시 잰다");
    h.thread_stall_pass_at("p", now + 90_000).await;
    h.thread_stall_pass_at("p", now + 180_000).await;
    assert_eq!(landing_wait_alerts(h), 1, "같은 idle은 한 번만 알린다");
}

#[tokio::test]
async fn identical_landing_text_rejects_answers_for_a_previous_set_of_cards() {
    const LANDING: &str =
        "[착지] 검사 중\n## Questions\n### 1. 자리\n- A 아래\n- B 위\n### 2. 색\n- A 파랑\n- B 회색\n";
    let lab =
        Lab::with_report(0, b"", "unused", b"", "[결정 필요] 자리\n## Questions\n### 1. 자리\n- A 아래\n- B 위\n");
    let h = &lab.h;
    h.collect("p", "t-0001", false).await.unwrap();
    *lab.report.lock().unwrap() = LANDING;
    h.collect("p", "t-0001", false).await.unwrap();
    let first = h.thread_show("p", "t-0001").unwrap();
    let q = first.questions.unwrap();
    assert_eq!(q.items.len(), 1);
    assert_eq!(q.items[0].text, "자리");

    *lab.report.lock().unwrap() = "[결정 필요] 색\n## Questions\n### 1. 색\n- A 파랑\n- B 회색\n";
    h.collect("p", "t-0001", false).await.unwrap();
    *lab.report.lock().unwrap() = LANDING;
    h.collect("p", "t-0001", false).await.unwrap();
    let next = h.thread_show("p", "t-0001").unwrap();
    assert_eq!(next.report_hash, first.report_hash);
    let next = next.questions.unwrap();
    assert_eq!(next.items.len(), 1);
    assert_eq!(next.items[0].text, "색");
    assert_ne!(next.report_hash, q.report_hash);
    let error =
        h.thread_answer("p", "t-0001", &q.report_hash, vec![Some(0)], None, Vec::new(), "test").await.unwrap_err();
    assert!(error.message.contains("질문이 바뀌었다"));
    assert!(h.load("p", "t-0001").unwrap().question_answer.is_none());
    lab.close().await;
}

#[tokio::test]
async fn landing_report_updated_during_answer_delivery_rejects_the_old_answer() {
    let paste = Arc::new(ReportGate::default());
    let gate = Arc::new(BriefGate { paste: Some(paste.clone()), ..Default::default() });
    let lab = Lab::with_brief_gate(0, b"", "unused", b"", PENDING_QUESTIONS, Some(gate.clone()));
    let h = &lab.h;
    h.on_session(
        "m",
        aaa_proto::SessionInfo {
            responsibility: None,
            id: "s".into(),
            name: "fake".into(),
            argv: vec!["fake".into()],
            cwd: None,
            pid: None,
            started_at_ms: 0,
            boot_id: "b".into(),
            cols: 80,
            rows: 24,
            state: aaa_proto::SessionState::Running,
            role: None,
            label: None,
            harness: None,
        },
        false,
    );
    h.update_rec("p", "t-0001", |r| r.pane = Some("s".into())).unwrap();
    h.collect("p", "t-0001", false).await.unwrap();
    let original = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    {
        let mut answer = std::pin::pin!(h.thread_answer(
            "p",
            "t-0001",
            &original.report_hash,
            vec![Some(0), Some(1)],
            None,
            Vec::new(),
            "test"
        ));
        tokio::select! {
            result = answer.as_mut() => panic!("붙여넣기 응답을 기다리지 않았다: {result:?}"),
            reached = tokio::time::timeout(std::time::Duration::from_secs(5), paste.requested.notified()) => reached.unwrap(),
        }
        assert!(h.load("p", "t-0001").unwrap().question_answer.is_some());
        *lab.report.lock().unwrap() =
            "[착지] 검사 중\n## Questions\n### 1. 자리\n- A 아래\n- B 가운데\n### 2. 색\n- A 파랑\n- B 회색\n";
        h.collect("p", "t-0001", false).await.unwrap();
        paste.release.notify_one();
        assert_eq!(answer.await.unwrap_err().code, ErrorCode::Conflict);
    }
    let q = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_ne!(q.report_hash, original.report_hash);
    assert_eq!(q.items.len(), 1);
    assert_eq!(q.items[0].id, original.items[1].id);
    assert!(q.answer.is_none() && q.draft.is_none());
    assert!(String::from_utf8_lossy(&gate.inputs.lock().unwrap()).contains("보고의 질문에 대한 사용자 답"));
    assert!(!gate.has_enter.load(Ordering::SeqCst), "보고가 바뀌면 붙여넣은 답을 제출하지 않는다");
    assert!(h.db.ask_list("p").unwrap().iter().all(|record| record.answer.is_none()));
    lab.close().await;
}

/// 보고 수집 → 짧은 ID 답 → 재수집·재해석의 실제 경로에서 번호·부분 의견이 질문을 따라야 한다.
#[tokio::test]
async fn pending_questions_keep_ids_and_partial_comments_across_progress_reorder_and_reversion() {
    let lab = Lab::with_report(0, b"", "unused", b"", PENDING_QUESTIONS);
    let h = &lab.h;
    h.collect("p", "t-0001", false).await.unwrap();
    let first = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    let ids: Vec<_> = first.items.iter().map(|q| q.id.clone().unwrap()).collect();
    let stale = h.db.question_target(Some("p"), &ids[1]).unwrap().unwrap();
    h.reply_by_id("p", &ids[0], Some("B"), Some("간격 유지\n색만 변경".into()), "test").await.unwrap();
    *lab.report.lock().unwrap() = "[결정 필요] 질문\n## 진행\n- [x] 조사\n## Remember\n기억\n## Next\n확인한다\n## Questions\n### 1. 자리\n- A 아래\n- B 위\n### 2. 색\n- A 파랑\n- B 회색\n";
    h.collect("p", "t-0001", false).await.unwrap();
    h.backfill_review_questions().unwrap();
    let current = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_ne!(current.report_hash, first.report_hash);
    assert_eq!(current.items.iter().map(|q| q.id.clone().unwrap()).collect::<Vec<_>>(), ids);
    assert_eq!(current.draft.as_ref().unwrap().picks, [Some(1), None]);
    assert_eq!(current.draft.as_ref().unwrap().comments, [Some("간격 유지\n색만 변경".into()), None]);
    assert!(
        !h.db.question_claim_draft(&stale, current.draft.as_ref().unwrap()).unwrap(),
        "옛 판의 경합 답을 받지 않는다"
    );
    *lab.report.lock().unwrap() =
        "[결정 필요] 질문\n## Questions\n### 1. 색\n- A 파랑\n- B 회색\n### 2. 자리\n- A 아래\n- B 위\n";
    h.collect("p", "t-0001", false).await.unwrap();
    let reordered = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_eq!(reordered.items[0].id.as_ref(), Some(&ids[1]));
    assert_eq!(reordered.items[1].id.as_ref(), Some(&ids[0]));
    assert_eq!(reordered.draft.as_ref().unwrap().picks, [None, Some(1)]);
    assert_eq!(reordered.draft.as_ref().unwrap().comments, [None, Some("간격 유지\n색만 변경".into())]);
    *lab.report.lock().unwrap() =
        "[결정 필요] 질문\n## Questions\n### 1. 자리\n- A 아래\n- B 가운데\n### 2. 색\n- A 파랑\n- B 회색\n";
    h.collect("p", "t-0001", false).await.unwrap();
    let changed = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_ne!(changed.items[0].id.as_ref(), Some(&ids[0]));
    assert_eq!(changed.items[1].id.as_ref(), Some(&ids[1]));
    assert!(changed.draft.is_none());
    assert!(h.reply_by_id("p", &ids[0], Some("A"), None, "test").await.is_err());
    *lab.report.lock().unwrap() = PENDING_QUESTIONS;
    h.collect("p", "t-0001", false).await.unwrap();
    let reverted = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_ne!(reverted.items[0].id.as_ref(), Some(&ids[0]), "옛 보고 hash로 돌아가도 폐기한 번호를 열지 않는다");
    assert_eq!(reverted.items[1].id.as_ref(), Some(&ids[1]));
    assert!(reverted.draft.is_none());
    assert_eq!(reverted.items[0].id.as_deref(), Some("q-1003"));
    *lab.report.lock().unwrap() = "[진행 중] 질문 닫음\n## 질문 철회\n- q-1001\n- q-1003\n";
    h.collect("p", "t-0001", false).await.unwrap();
    *lab.report.lock().unwrap() = PENDING_QUESTIONS;
    h.collect("p", "t-0001", false).await.unwrap();
    let reopened = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_ne!(reopened.items[1].id.as_ref(), Some(&ids[1]), "닫았다 다시 연 질문은 새 번호다");
    lab.close().await;
}

#[tokio::test]
async fn fixing_one_question_format_keeps_other_ids_and_partial_answers() {
    const ORIGINAL: &str = "[결정 필요] 질문 3개: 시안\n## Questions\n### 1. 자리\n![시안](library/a.png)\n- A 아래\n- B 위\n### 2. 색\n- A 파랑\n### 3. 색\n- A 파랑\n- B 회색\n";
    const FIXED: &str = "[결정 필요] 질문 3개: 시안\n## Questions\n### 1. 자리\n![시안](library/a.png)\n- A 아래\n- B 위\n### 2. 색\n- A 파랑\n- B 회색\n### 3. 색\n- A 파랑\n- B 회색\n";
    let lab = Lab::with_report(0, b"image", "a.png", b"image", ORIGINAL);
    let h = &lab.h;
    h.collect("p", "t-0001", false).await.unwrap();
    let original = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert!(original.format_warning.as_deref().unwrap().contains("2번 질문"));
    let ids: Vec<_> = original.items.iter().map(|item| item.id.as_deref().unwrap()).collect();
    h.reply_by_id("p", ids[1], Some("A"), None, "test").await.unwrap();
    h.reply_by_id("p", ids[2], Some("B"), Some("회색 유지".into()), "test").await.unwrap();

    *lab.report.lock().unwrap() = FIXED;
    h.collect("p", "t-0001", false).await.unwrap();
    let fixed = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_ne!(fixed.report_hash, original.report_hash);
    assert!(fixed.format_warning.is_none());
    assert_eq!(fixed.items[0].id.as_deref(), Some(ids[0]));
    assert_eq!(fixed.items[1].id.as_deref(), Some("q-1003"));
    assert_eq!(fixed.items[2].id.as_deref(), Some(ids[2]));
    let draft = fixed.draft.unwrap();
    assert_eq!(draft.picks, [None, None, Some(1)]);
    assert_eq!(draft.comments, [None, None, Some("회색 유지".into())]);
    assert!(h.reply_by_id("p", ids[1], Some("A"), None, "test").await.is_err());
    h.reply_by_id("p", ids[0], Some("A"), None, "test").await.unwrap();
    lab.close().await;
}

/// URL·본문이 같아도 그림 bytes가 달라지거나 누락되면 그 질문의 부분 답을 새 판단에 붙이지 않는다.
#[tokio::test]
async fn pending_questions_invalidate_only_changed_material_even_without_report_text_changes() {
    const REPORT: &str = "[결정 필요] 질문\n## Questions\n### 1. 시안\n![시안](library/a.png)\n- A 적용\n- B 보류\n### 2. 색\n- A 파랑\n- B 회색\n";
    let lab = Lab::with_report(0, b"original", "a.png", b"original", REPORT);
    let h = &lab.h;
    h.collect("p", "t-0001", false).await.unwrap();
    let first = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    let ids: Vec<_> = first.items.iter().map(|q| q.id.clone().unwrap()).collect();
    h.reply_by_id("p", &ids[0], None, Some("그림 그대로".into()), "test").await.unwrap();
    // 같은 자료의 마지막 재수집은 부분 답을 보존한다.
    h.collect("p", "t-0001", true).await.unwrap();
    assert!(h.thread_show("p", "t-0001").unwrap().questions.unwrap().draft.is_some());
    *lab.file.lock().unwrap() = (b"changed", b"changed");
    h.collect("p", "t-0001", true).await.unwrap();
    let changed = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_eq!(changed.report_hash, first.report_hash);
    assert_ne!(changed.items[0].id.as_ref(), Some(&ids[0]));
    assert_eq!(changed.items[1].id.as_ref(), Some(&ids[1]));
    assert!(changed.draft.is_none());
    assert!(h.reply_by_id("p", &ids[0], Some("A"), None, "test").await.is_err());
    h.reply_by_id("p", changed.items[0].id.as_ref().unwrap(), Some("A"), None, "test").await.unwrap();
    *lab.file.lock().unwrap() = (b"", b"");
    h.collect("p", "t-0001", true).await.unwrap();
    let missing = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
    assert_ne!(missing.items[0].id, changed.items[0].id);
    assert_eq!(missing.items[1].id.as_ref(), Some(&ids[1]));
    assert!(missing.draft.is_none());
    assert!(missing.format_warning.unwrap().contains("a.png"));
    lab.close().await;
}

#[tokio::test]
async fn queued_background_copy_keeps_the_last_report_after_resolve_or_park() {
    for park in [false, true] {
        let lab = Lab::with_report(0, b"old", "result.txt", b"old", "[진행 중] 이전 보고\n");
        let h = &lab.h;
        h.inner.lock().unwrap().machines.get_mut("m").unwrap().features.push("report_hash.v1".into());
        if !park {
            lab.cleanup_thread();
        }
        h.collect("p", "t-0001", false).await.unwrap();
        let previous = h.report_id("p", "t-0001").unwrap();
        crate::library_files::tests::assert_counts_match_a_recount(h, "첫 회수");
        let gate = Arc::new(ReportGate::default());
        *lab.report_gate.lock().unwrap() = Some(gate.clone());
        *lab.report.lock().unwrap() = if park { "[보류 준비됨] 인계\n" } else { "[완료] 종료 보고\n" };
        *lab.file.lock().unwrap() = (b"final", b"final");
        {
            let mut close = std::pin::pin!(async {
                if park {
                    h.thread_park("p", "t-0001", true, None, None, false, "device:person").await
                } else {
                    h.thread_resolve("p", "t-0001", ResolveOpts::default(), ResolveWhy::Manual, "device:person").await
                }
            });
            tokio::select! {
                result = close.as_mut() => panic!("마지막 회수를 기다리지 않았다: {result:?}"),
                () = gate.requested.notified() => {}
            }
            let mut waiting = std::pin::pin!(h.collect_if_changed("p", "t-0001"));
            // 마지막 사본 요청이 잡힌 동안 배경 future를 직접 한 번 진행한다.
            assert!(std::future::poll_fn(|cx| std::task::Poll::Ready(waiting.as_mut().poll(cx).is_pending())).await);
            gate.release.notify_one();
            let view = close.await.unwrap();
            assert_eq!(view.status, if park { ThreadStatus::Parked } else { ThreadStatus::Resolved });
            if !park {
                // 정리 응답 뒤에는 실제 agent처럼 작업 폴더를 읽을 수 없다.
                *lab.report_error.lock().unwrap() = Some(err(ErrorCode::NotFound, "작업 폴더가 없다"));
            }
            waiting.await;
        }
        let rec = h.load("p", "t-0001").unwrap();
        assert_eq!(rec.copy.as_deref(), Some("complete"));
        assert_eq!(rec.copy_failures, 0);
        assert_eq!(lab.requests.load(Ordering::SeqCst), 2);
        assert_eq!(lab.hash_requests.load(Ordering::SeqCst), 0, "닫힌 자리의 hash도 요청하지 않는다");
        let latest = h.report_id("p", "t-0001").unwrap();
        crate::library_files::tests::assert_counts_match_a_recount(h, "회수");
        assert_eq!(h.report_version_names("p", "t-0001"), [latest.clone(), previous.clone()]);
        assert!(h.inbox("p", true, true).unwrap().items.iter().all(|item| item.item_kind != "report-copy-failed"));
        assert!(h.events(Some("p"), 0, None, false).unwrap().iter().all(|event| event.kind != "copy_failed"));
        for (name, expected) in [("t-0001", b"final".as_slice()), (latest.as_str(), b"final"), (&previous, b"old")] {
            let FrontResponse::LibraryChunk { data, next: None } =
                h.library_read("p", name, "result.txt", 0).await.unwrap()
            else {
                panic!("보고 첨부 응답이어야 한다");
            };
            assert_eq!(data.0, expected, "{name}");
        }
        lab.close().await;
    }
}

#[tokio::test]
async fn resolve_protects_the_worktree_when_the_last_report_cannot_be_read() {
    let lab = Lab::with_report(0, b"old", "result.txt", b"old", "[완료] 이전 보고\n");
    let h = &lab.h;
    lab.cleanup_thread();
    h.collect("p", "t-0001", false).await.unwrap();
    let before = h.report_version_names("p", "t-0001");
    for (fault, expected_copy) in [
        (err(ErrorCode::Conflict, "report.md가 비어 있어 다음 본문을 기다린다"), "complete"),
        (err(ErrorCode::NotFound, "report.md 없이 library에 첨부가 남아 있다"), "failed"),
        (err(ErrorCode::NotFound, "report.md 상태 읽기 실패: Permission denied (os error 13)"), "failed"),
        (err(ErrorCode::AgentDisconnected, "agent가 연결을 끊었다"), "failed"),
    ] {
        *lab.report_error.lock().unwrap() = Some(fault.clone());
        let error = h
            .thread_resolve("p", "t-0001", ResolveOpts::default(), ResolveWhy::Manual, "device:person")
            .await
            .unwrap_err();
        assert!(error.message.contains("마지막 사본이 실패") && error.message.contains(&fault.message));
        let rec = h.load("p", "t-0001").unwrap();
        assert_eq!(rec.status, ThreadStatus::Open);
        assert!(rec.resolve_pending.is_none());
        assert_eq!(rec.copy.as_deref(), Some(expected_copy));
        assert_eq!(h.report_version_names("p", "t-0001"), before);
        assert!(h.events(Some("p"), 0, None, false).unwrap().iter().all(|event| event.kind != "thread_resolved"));
    }
    let FrontResponse::LibraryChunk { data, .. } = h.library_read("p", &before[0], "result.txt", 0).await.unwrap()
    else {
        panic!("보고 첨부 응답이어야 한다");
    };
    assert_eq!(data.0, b"old");
    lab.close().await;
}

#[tokio::test]
async fn missing_report_source_requires_a_complete_matching_archive() {
    for fault in ["정상 사본", "본문 손상", "목록 누락", "첨부 손상", "부분 사본", "새 보고"] {
        let lab = Lab::with_report(0, b"old", "result.txt", b"old", "[완료] 시험\n");
        let h = &lab.h;
        lab.cleanup_thread();
        h.collect_snapshot("p", "t-0001", false).await.unwrap();
        let version = h.report_id("p", "t-0001").unwrap();
        let dir = h.project_dir("p").unwrap();
        let missing = err(ErrorCode::NotFound, "작업 폴더가 없다: /work/.aaa/p-t-0001: 없어진 경로 (os error 2)");
        *lab.report_error.lock().unwrap() = Some(missing);
        match fault {
            "본문 손상" => std::fs::write(dir.join(format!("threads/{version}.md")), b"wrong").unwrap(),
            "목록 누락" => std::fs::remove_file(crate::library::manifest_path(&dir, &version)).unwrap(),
            "첨부 손상" => std::fs::write(dir.join(format!("library/{version}/result.txt")), b"new").unwrap(),
            "부분 사본" => {
                h.update_rec("p", "t-0001", |r| r.copy = Some("partial".into())).unwrap();
            }
            "새 보고" => {
                h.on_report_changed("m", "p/t-0001", Some("b".repeat(64)));
                assert_eq!(h.load("p", "t-0001").unwrap().pending_report_hash, Some("b".repeat(64)));
                tokio::time::timeout(std::time::Duration::from_secs(10), async {
                    while h.report_refresh.lock().unwrap().contains_key("p/t-0001") {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap();
            }
            "정상 사본" => {}
            _ => unreachable!(),
        }
        let result = h.thread_resolve("p", "t-0001", ResolveOpts::default(), ResolveWhy::Manual, "local:cli").await;
        let rec = h.load("p", "t-0001").unwrap();
        if fault == "정상 사본" {
            assert_eq!(result.unwrap().status, ThreadStatus::Resolved);
            assert_eq!(rec.copy.as_deref(), Some("complete"));
            assert!(!rec.task_clean.discard);
        } else {
            let e = result.unwrap_err();
            assert!(e.message.contains("마지막 사본이 실패"), "{fault}: {e}");
            assert_eq!(rec.status, ThreadStatus::Open, "{fault}");
            assert!(rec.resolve_pending.is_none(), "{fault}");
            assert_eq!(rec.copy.as_deref(), Some("failed"), "{fault}");
        }
        assert_eq!(h.report_version_names("p", "t-0001"), [version], "{fault}");
        lab.close().await;
    }
}

#[tokio::test]
async fn resolve_records_cleanup_only_followup_before_exposing_resolved_task() {
    for report in [
        "[완료] 구현\n## Next\n정리: worktree와 branch를 지운다\n",
        "[완료] 구현\n## Next\n정리: worktree와 branch를 지운다.\n",
        "[완료] 구현\n## Next\n정리:worktree와 branch를 지운다。\n",
        "[완료] 구현\n## Next\n  정리:   worktree와 branch를 지운다!  \n",
    ] {
        let lab = Lab::with_report(0, b"", "test.log", b"", report);
        lab.cleanup_thread();
        let view = lab
            .h
            .thread_resolve("p", "t-0001", ResolveOpts::default(), ResolveWhy::Manual, "local:cli@coordinator")
            .await
            .unwrap();
        assert_eq!(view.followups.len(), 1);
        let receipt = &view.followups[0];
        assert_eq!(receipt.actor.as_deref(), Some("host"));
        assert!(receipt.handled_ms.is_some());
        assert_eq!(
            receipt.reason.as_deref(),
            Some(
                "정리 완료: resolve가 worktree와 branch를 지웠다 · worktree /work/p-t-0001 · branch aaa/p-t-0001 · main 포함 SHA aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            )
        );
        assert!(lab.h.task_board("p").unwrap().tasks.iter().all(|t| t.attention.is_none()));
        lab.h.task_clean_pass("p", &lab.h.project_dir("p").unwrap());
        assert!(lab.h.task_board("p").unwrap().tasks.is_empty());
        assert_eq!(lab.h.db.archive_list("p").unwrap().len(), 1);
        let inbox = lab.h.db.inbox_list(Some("p"), true).unwrap();
        assert!(inbox.iter().all(|i| i.event != "task needs check"), "닫힌 알림까지 포함해 깜빡임이 없어야 한다");
        assert!(inbox.iter().any(|i| i.event == "task auto-cleaned"));
        let reopened = Host::open(lab.h.cfg.clone(), lab.root.join("host")).unwrap();
        assert_eq!(reopened.thread_show("p", "t-0001").unwrap().followups, view.followups);
        drop(reopened);
        lab.close().await;
    }
}

#[tokio::test]
async fn resolve_preserves_cleanup_when_other_followups_are_pending() {
    for body in [
        "[완료] 구현\n## Next\n- 정리: worktree와 branch를 지운다\n- 배포한다\n",
        "[완료] 구현\n## Next\n정리: 임시 파일과 worktree와 branch를 지운다\n",
    ] {
        let lab = Lab::with_report(0, b"", "test.log", b"", body);
        lab.cleanup_thread();
        let view = lab
            .h
            .thread_resolve("p", "t-0001", ResolveOpts::default(), ResolveWhy::Manual, "device:person")
            .await
            .unwrap();
        assert!(view.followups.iter().all(|f| f.handled_ms.is_none()));
        lab.h.task_clean_pass("p", &lab.h.project_dir("p").unwrap());
        assert!(lab.h.task_board("p").unwrap().tasks[0].attention.as_deref().unwrap().contains("후속 남음"));
        assert!(lab.h.db.archive_list("p").unwrap().is_empty());
        assert!(lab.h.db.inbox_list(Some("p"), false).unwrap().iter().any(|i| i.event == "task needs check"));
        lab.close().await;
    }
}

#[tokio::test]
async fn cli_resolve_rejects_followups_without_changes_then_allows_handled_followups() {
    let lab = Lab::with_report(
        0,
        b"",
        "test.log",
        b"",
        "[완료] 구현\n## Next\n- 정리: worktree와 branch를 지운다\n- 배포한다\n",
    );
    lab.cleanup_thread();
    lab.h.collect("p", "t-0001", false).await.unwrap();
    let before = serde_json::to_value(lab.h.load("p", "t-0001").unwrap()).unwrap();
    let task_path = lab.h.project_dir("p").unwrap().join("TASKS.md");
    let tasks = std::fs::read(&task_path).unwrap();
    let requests = lab.requests.load(Ordering::SeqCst);
    for actor in ["local:cli", "local:cli@coordinator"] {
        for skip_copy in [false, true] {
            let opts = ResolveOpts { skip_copy, ..Default::default() };
            let e = lab.h.thread_resolve("p", "t-0001", opts, ResolveWhy::Manual, actor).await.unwrap_err();
            assert_eq!(e.code, ErrorCode::Conflict);
            assert!(e.message.contains("배포한다"));
            assert!(e.message.contains("--task d-NNNN"));
            assert!(e.message.contains("--reason-file"));
            assert_eq!(serde_json::to_value(lab.h.load("p", "t-0001").unwrap()).unwrap(), before);
            assert_eq!(std::fs::read(&task_path).unwrap(), tasks);
            assert_eq!(lab.requests.load(Ordering::SeqCst), requests, "마지막 사본도 시작하지 않는다");
        }
    }
    let rec = lab.h.load("p", "t-0001").unwrap();
    let entry = rec.task_clean.followups.iter().find(|f| f.line == "배포한다").unwrap();
    lab.h.thread_followup("p", "t-0001", &entry.id, None, Some("이번 배포는 취소한다"), "local:cli").unwrap();
    let view =
        lab.h.thread_resolve("p", "t-0001", ResolveOpts::default(), ResolveWhy::Manual, "local:cli").await.unwrap();
    assert_eq!(view.status, ThreadStatus::Resolved);
    assert!(view.followups.iter().all(|f| f.handled_ms.is_some()));
    assert!(lab.h.db.inbox_list(Some("p"), true).unwrap().iter().all(|i| i.event != "task needs check"));
    lab.close().await;
}

#[tokio::test]
async fn cli_resolve_stops_on_followups_discovered_in_final_copy() {
    let lab = Lab::with_report(0, b"", "test.log", b"", "[완료] 구현\n## Next\n후속을 구현한다\n");
    lab.cleanup_thread();
    let e =
        lab.h.thread_resolve("p", "t-0001", ResolveOpts::default(), ResolveWhy::Manual, "local:cli").await.unwrap_err();
    assert_eq!(e.code, ErrorCode::Conflict);
    let rec = lab.h.load("p", "t-0001").unwrap();
    assert_eq!(rec.status, ThreadStatus::Open);
    assert!(rec.resolve_pending.is_none());
    assert!(rec.task_clean.why.is_none());
    assert!(e.message.contains(&rec.task_clean.followups[0].id));
    assert!(lab.h.db.inbox_list(Some("p"), true).unwrap().iter().all(|i| i.event != "task needs check"));
    lab.close().await;
}

#[tokio::test]
async fn cli_resolve_allows_empty_next_automation_and_failed_without_report() {
    for scenario in ["empty-next", "automation", "failed"] {
        let lab = Lab::with_report(0, b"", "test.log", b"", "[완료] 구현\n## Next\n");
        lab.cleanup_thread();
        match scenario {
            "automation" => {
                *lab.report.lock().unwrap() = "[완료] 자동화\n## Next\n다음 입력을 확인한다\n";
                lab.h.update_rec("p", "t-0001", |r| r.automation = Some("watch".into())).unwrap();
            }
            "failed" => {
                *lab.report_error.lock().unwrap() = Some(err(ErrorCode::NotFound, "report.md와 첨부가 없다"));
                lab.h
                    .update_rec("p", "t-0001", |r| {
                        r.status = ThreadStatus::Failed;
                        r.report_hash = None;
                        r.acked_hash = None;
                    })
                    .unwrap();
            }
            _ => {}
        }
        let view =
            lab.h.thread_resolve("p", "t-0001", ResolveOpts::default(), ResolveWhy::Manual, "local:cli").await.unwrap();
        assert_eq!(view.status, ThreadStatus::Resolved, "{scenario}");
        assert!(view.followups.is_empty());
        lab.close().await;
    }
}

#[tokio::test]
async fn resolve_preserves_cleanup_followup_without_complete_deletion_evidence() {
    for scenario in ["worktree", "branch", "main", "keep", "left"] {
        let lab =
            Lab::with_report(0, b"", "test.log", b"", "[완료] 구현\n## Next\n- 정리: worktree와 branch를 지운다\n");
        lab.cleanup_thread();
        let mut opts = ResolveOpts::default();
        match scenario {
            "worktree" => {
                *lab.cleanup.lock().unwrap() = aaa_proto::Cleanup {
                    worktree_removed: false,
                    branch_deleted: false,
                    notes: vec!["worktree에 변경이 있다".into()],
                }
            }
            "branch" => lab.cleanup.lock().unwrap().branch_deleted = false,
            "main" => *lab.merged_head.lock().unwrap() = None,
            "keep" => opts.keep_worktree = true,
            "left" => {
                lab.h
                    .update_rec("p", "t-0001", |r| {
                        r.left_places.push(crate::park::LeftPlace {
                            temp_copy_complete: false,
                            machine_id: "other".into(),
                            cwd: Some("/other/worktree".into()),
                            repo: None,
                            work_dir: None,
                            branch: None,
                            launch: None,
                        })
                    })
                    .unwrap();
            }
            _ => unreachable!(),
        }
        let view = lab.h.thread_resolve("p", "t-0001", opts, ResolveWhy::Manual, "test").await.unwrap();
        assert!(view.followups[0].handled_ms.is_none(), "{scenario}");
        lab.h.task_clean_pass("p", &lab.h.project_dir("p").unwrap());
        assert!(lab.h.task_board("p").unwrap().tasks[0].attention.as_deref().unwrap().contains("후속 남음"));
        assert!(lab.h.db.archive_list("p").unwrap().is_empty(), "{scenario}");
        lab.close().await;
    }
}

/// 종료와 구판 복구 모두 두 카드에 붙은 확인 한 건만 닫는다. 답을 만들거나 재개한 새 판을 닫지 않는다.
#[tokio::test]
async fn resolve_closes_only_that_reports_unanswered_questions_and_requests() {
    use aaa_proto::{PostInput, PostResult, PostType};
    for path in ["resolve", "startup", "tick", "reopen"] {
        let lab = Lab::with_report(0, b"", "unused", b"", PENDING_QUESTIONS);
        let h = &lab.h;
        h.collect("p", "t-0001", false).await.unwrap();
        let old = h.load("p", "t-0001").unwrap();
        assert_eq!(old.questions.len(), 2);
        let post = |n: u32, title: &str, body: &str| {
            let result = h
                .front_post(
                    "p",
                    PostInput {
                        post_id: format!("{n:032x}"),
                        to: "user".into(),
                        post_type: PostType::Request,
                        topic: "user-action".into(),
                        title: title.into(),
                        body: body.into(),
                        needs_user: true,
                        refs: vec![],
                    },
                    "local:cli",
                )
                .unwrap();
            let PostResult::Accepted { id } = result else { panic!("{result:?}") };
            id
        };
        let linked = post(1, "보고 확인 aaa:question/t-0001", "두 항목을 확인합니다.");
        let separate = post(2, "독립 요청", "## Questions\n### 1. 다른 일정\n- A 오늘\n- B 다음 주\n");
        let done = |id: &str| h.db.post_inbox("p", id).unwrap().unwrap().done;
        assert!(!done(&linked));
        if path != "resolve" {
            h.update_rec("p", "t-0001", |r| r.status = ThreadStatus::Resolved).unwrap();
            assert_eq!(h.user_requests("p").unwrap().len(), 1, "첫 tick 전에도 종료한 질문을 보이지 않는다");
            assert!(!done(&linked), "조회는 원장을 바꾸지 않는다");
            match path {
                "startup" => h.backfill_review_questions().unwrap(),
                "tick" => h.reconcile_question_requests("p").unwrap(),
                "reopen" => {
                    h.thread_reopen("p", "t-0001", "test").unwrap();
                }
                _ => unreachable!(),
            }
        } else {
            h.thread_resolve("p", "t-0001", ResolveOpts::default(), ResolveWhy::Manual, "device:person").await.unwrap();
        }
        assert!(done(&linked));
        assert!(!done(&separate));
        assert!(h.thread_show("p", "t-0001").unwrap().questions.is_none());
        let open = h.question_catalog(false).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].text, "다른 일정");
        if path != "reopen" {
            h.thread_reopen("p", "t-0001", "test").unwrap();
        }
        h.backfill_review_questions().unwrap();
        assert!(h.load("p", "t-0001").unwrap().questions.is_empty());
        let history = h.db.ask_list("p").unwrap();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].items, old.questions);
        assert!(history[0].answer.is_none());
        *lab.report.lock().unwrap() = "[결정 필요] 새 판\n## Questions\n### 1. 새 위치\n- A 북쪽\n- B 서쪽\n";
        h.collect("p", "t-0001", false).await.unwrap();
        let fresh = h.load("p", "t-0001").unwrap();
        assert_eq!(fresh.questions.len(), 1);
        assert!(!old.questions.iter().any(|q| q.id == fresh.questions[0].id));
        let next = post(3, "새 판 확인 aaa:question/t-0001", "새 위치를 고릅니다.");
        h.reconcile_question_requests("p").unwrap();
        assert!(!done(&next) && !done(&separate));
        assert_eq!(h.question_requests("p", "t-0001").unwrap().len(), 1);
        lab.close().await;
    }
}
