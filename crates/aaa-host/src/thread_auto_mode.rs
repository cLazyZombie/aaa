//! 할 일·thread별 auto mode(FRONT_API 1.201, t-2583).
//! - on이면 thread가 일반 결정은 근거로 스스로 정해 진행하고(`## Decisions`), 혹시 올린 일반 질문은 coordinator가
//!   `--auto`로 대신 답하며, `[병합 준비됨]` 뒤에는 사용자에게 묻지 않고 착지 창을 준다(착지는 그대로 한 번에 하나).
//! - off면 일반 질문과 병합 승인을 모두 사용자에게 받는다.
//! - 값은 할 일이 있으면 할 일 ULID 하나가 정본이고(`db/auto_mode.rs`), 할 일 없는 일반 worker thread는 `thread:<id>`에 둔다.
//! - 프로젝트 기본값은 없고 새 할 일·thread는 off에서 시작한다. 옛 `task_auto_merge` 값은 승격하지 않는다(q-6449 2A).
//! - 누가: 사용자(조작 기기·세션 밖 CLI)와, 사용자 지시 근거를 인용한 그 프로젝트 coordinator.
//! - 이미 시작한 착지는 꺼도 되돌리지 않는다.

use aaa_proto::{ErrorBody, ErrorCode, FrontResponse, Role, TaskAction};

use crate::orch::{ThreadRec, bad, internal};
use crate::{Host, err, tasks};

fn word(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn thread_key(id: &str) -> String {
    format!("thread:{id}")
}

/// 사용자 지시 근거 한 줄(공백 제거 뒤 비면 없음, 2000바이트 이하, 제어 문자 없음)
fn reason(text: Option<String>) -> Result<Option<String>, ErrorBody> {
    let text = text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    if text.as_deref().is_some_and(|t| t.len() > 2000 || t.chars().any(char::is_control)) {
        return Err(bad("사용자 지시 근거는 한 줄(2000바이트 이하)로 쓴다"));
    }
    Ok(text)
}

enum Target {
    Task { task_id: String, title: String, list: String, thread: Option<String> },
    ThreadOnly { thread_id: String },
}

impl Host {
    /// thread의 auto mode. 자동화·평가자 thread는 늘 off다.
    pub(crate) fn thread_auto_mode(&self, r: &ThreadRec) -> bool {
        if r.role != Role::Worker || r.automation.is_some() {
            return false;
        }
        if let Some(id) = r.task_id.as_deref()
            && self
                .db
                .thread_auto_mode(&r.project, id)
                .inspect_err(|error| aaa_common::diagnostic::observe(error, "auto mode를 읽지 못해 off로 보인다"))
                .unwrap_or(false)
        {
            return true;
        }
        self.db
            .thread_auto_mode(&r.project, &thread_key(&r.id))
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "auto mode를 읽지 못해 off로 보인다"))
            .unwrap_or(false)
    }

    fn thread_auto_mode_actor(
        &self,
        project: &str,
        actor: &str,
        user_request: Option<String>,
    ) -> Result<Option<String>, ErrorBody> {
        let reason = reason(user_request)?;
        if self.coordinator_project_of_actor(actor).as_deref() == Some(project) {
            if reason.is_none() {
                return Err(err(
                    ErrorCode::Forbidden,
                    "coordinator는 사용자가 auto mode를 켜거나 끄라고 했을 때만 --user-request '<사용자 지시>'와 함께 바꾼다",
                ));
            }
            return Ok(reason);
        }
        if actor.starts_with("device:") || (actor.starts_with("local:") && !crate::front::in_session(actor)) {
            return Ok(reason);
        }
        Err(err(
            ErrorCode::Forbidden,
            "auto mode는 사용자 직접 조작이나 그 프로젝트 coordinator의 사용자 지시 인용만 바꾼다",
        ))
    }

    /// `t-0001`이면 그 thread(할 일이 있으면 할 일, 없으면 thread 단독), 아니면 할 일 선택자(`d-0001`·ULID·제목).
    fn thread_auto_mode_target(&self, project: &str, target: &str) -> Result<Target, ErrorBody> {
        let board = self.task_board(project)?;
        let of = |t: &aaa_proto::TaskView| -> Option<Target> {
            Some(Target::Task {
                task_id: t.id.clone()?,
                title: t.title.clone(),
                list: t.list.clone(),
                thread: t.thread.clone(),
            })
        };
        let archived = |pick: &dyn Fn(&aaa_proto::ArchivedTask) -> bool| -> Result<Option<Target>, ErrorBody> {
            Ok(self.db.archive_list(project).map_err(internal)?.into_iter().rev().find(|r| !r.restored && pick(r)).map(
                |r| Target::Task { task_id: r.task_id, title: r.task.title, list: r.task.list, thread: r.task.thread },
            ))
        };
        if let Some(tid) = aaa_proto::canonical_short_id(target, 't') {
            let rec = self.load(project, &tid)?;
            if rec.role != Role::Worker || rec.automation.is_some() {
                return Err(bad("자동화·평가자 thread에는 auto mode를 켜지 않는다"));
            }
            if let Some(id) = &rec.task_id {
                if let Some(Target::Task { task_id, title, list, .. }) =
                    board.tasks.iter().find(|t| t.id.as_ref() == Some(id)).and_then(of)
                {
                    return Ok(Target::Task { task_id, title, list, thread: Some(rec.id) });
                }
                if let Some(Target::Task { task_id, title, list, .. }) = archived(&|r| &r.task_id == id)? {
                    return Ok(Target::Task { task_id, title, list, thread: Some(rec.id) });
                }
            }
            if let Some(t) = board.tasks.iter().find(|t| t.thread.as_deref() == Some(tid.as_str())).and_then(of) {
                return Ok(t);
            }
            return Ok(Target::ThreadOnly { thread_id: rec.id });
        }
        let value = self.task_selector(project, target)?;
        if let Some(t) = tasks::find(&board.tasks, &value) {
            return of(t).ok_or_else(|| internal("할 일에 ID가 없다"));
        }
        archived(&|r| r.task_id == value || r.task.title.eq_ignore_ascii_case(value.trim()))?
            .ok_or_else(|| err(ErrorCode::NotFound, format!("할 일이 없다: {target}")))
    }

    pub(crate) fn thread_auto_mode_set(
        &self,
        project: &str,
        target: &str,
        on: bool,
        user_request: Option<String>,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        let user_request = self.thread_auto_mode_actor(project, actor, user_request)?;
        match self.thread_auto_mode_target(project, target)? {
            Target::Task { task_id, title, list, thread } => {
                let log = crate::task_edit::Record {
                    action: TaskAction::AutoMode,
                    list,
                    from_list: None,
                    title,
                    before: Some(word(!on).into()),
                    after: Some(word(on).into()),
                    thread: thread.clone(),
                    restored: None,
                };
                let alias = thread.as_deref().map(thread_key);
                let changed = self
                    .db
                    .thread_auto_mode_set(&crate::db::ThreadAutoModeWrite {
                        project,
                        target: &task_id,
                        clear_alias: alias.as_deref(),
                        on,
                        actor,
                        user_request: user_request.as_deref(),
                        log: Some(&log),
                    })
                    .map_err(internal)?;
                if changed {
                    self.db.audit(
                        actor,
                        "thread_auto_mode",
                        &format!(
                            "{project}/{task_id} {}{}",
                            word(on),
                            user_request.as_deref().map(|r| format!(" 사용자 지시: {r}")).unwrap_or_default()
                        ),
                    );
                    if let Some(tid) = &thread
                        && let Ok(rec) = self.load(project, tid)
                    {
                        if rec.task_id.is_none() {
                            aaa_common::diagnostic::ignored(
                                self.update_rec(project, tid, |r| r.task_id = Some(task_id.clone())),
                                "연결 칸은 다음 변경 때 다시 채운다",
                            );
                        } else {
                            aaa_common::diagnostic::ignored(
                                self.thread_events.send(self.thread_view(&rec)),
                                "수신자가 끝난 뒤에도 현재 작업은 마친다",
                            );
                        }
                    }
                    if self.coordinator_project_of_actor(actor).as_deref() != Some(project) {
                        let short = self.db.task_short_id(project, &task_id).map_err(internal)?;
                        let label =
                            format!("{short}{}", thread.as_deref().map(|x| format!("({x})")).unwrap_or_default());
                        self.notify_auto_mode_change(project, "task", &short, &label, on);
                    }
                    let sha = crate::file_rev::read(&self.project_dir(project)?.join("TASKS.md"))
                        .map(|r| r.sha256)
                        .unwrap_or_default();
                    aaa_common::diagnostic::ignored(
                        self.task_events.send((project.to_string(), sha)),
                        "수신자가 끝난 뒤에도 현재 작업은 마친다",
                    );
                }
                Ok(FrontResponse::ThreadAutoMode {
                    short_id: Some(self.db.task_short_id(project, &task_id).map_err(internal)?),
                    task_id: Some(task_id),
                    thread,
                    on,
                    changed,
                })
            }
            Target::ThreadOnly { thread_id } => {
                let key = thread_key(&thread_id);
                let changed = self
                    .db
                    .thread_auto_mode_set(&crate::db::ThreadAutoModeWrite {
                        project,
                        target: &key,
                        clear_alias: None,
                        on,
                        actor,
                        user_request: user_request.as_deref(),
                        log: None,
                    })
                    .map_err(internal)?;
                if changed {
                    self.db.audit(
                        actor,
                        "thread_auto_mode",
                        &format!(
                            "{project}/{thread_id} {}{}",
                            word(on),
                            user_request.as_deref().map(|r| format!(" 사용자 지시: {r}")).unwrap_or_default()
                        ),
                    );
                    if let Ok(rec) = self.load(project, &thread_id) {
                        aaa_common::diagnostic::ignored(
                            self.thread_events.send(self.thread_view(&rec)),
                            "수신자가 끝난 뒤에도 현재 작업은 마친다",
                        );
                    }
                    if self.coordinator_project_of_actor(actor).as_deref() != Some(project) {
                        self.notify_auto_mode_change(project, "thread", &thread_id, &thread_id, on);
                    }
                }
                Ok(FrontResponse::ThreadAutoMode {
                    task_id: None,
                    short_id: None,
                    thread: Some(thread_id),
                    on,
                    changed,
                })
            }
        }
    }

    fn notify_auto_mode_change(&self, project: &str, kind: &str, subject: &str, label: &str, on: bool) {
        let summary = format!(
            "사용자가 {label}의 auto mode를 {}: {}",
            if on { "켰다" } else { "껐다" },
            if on {
                "일반 질문은 근거로 정하고, 병합 준비되면 사용자에게 묻지 않고 착지 창을 준다"
            } else {
                "일반 질문과 병합 전 승인을 사용자에게 받는다(이미 시작한 착지는 그대로)"
            }
        );
        self.inbox_add(project, kind, subject, &format!("auto-mode {}", word(on)), &summary);
    }
}

#[cfg(test)]
mod tests {
    use aaa_proto::{DeviceRole, ErrorCode, FrontRequest as R, FrontResponse, Role, ThreadKind, ThreadStatus};

    use crate::Host;

    fn host() -> std::sync::Arc<Host> {
        let root = std::env::temp_dir().join(format!("aaa-thread-auto-mode-{}", aaa_common::util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = root.join("projects").display().to_string();
        cfg.notify.web_push = false;
        let h = Host::open(cfg, root.join("host")).unwrap();
        h.project_create("demo", Default::default(), "local:cli").unwrap();
        let dir = h.project_dir("demo").unwrap();
        std::fs::write(dir.join("TASKS.md"), "## Backlog\n- [ ] 새 일\n- [ ] 이은 일 · t-0007\n- [ ] 옛 일 · t-0008\n")
            .unwrap();
        h.task_identify("demo").unwrap();
        h
    }

    fn set(target: &str, on: bool, user_request: Option<&str>) -> R {
        R::ThreadAutoModeSet {
            project: "demo".into(),
            target: target.into(),
            on,
            user_request: user_request.map(str::to_string),
        }
    }

    fn thread(h: &Host, id: &str, task_id: Option<String>) {
        let mut rec =
            crate::orch::ThreadRec::starting("demo", "이은 일", "mac-a", "fake", Role::Worker, ThreadKind::Dir, 1);
        rec.id = id.into();
        rec.status = ThreadStatus::Open;
        rec.task_id = task_id;
        h.db.thread_import("demo", id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    }

    #[tokio::test]
    async fn user_sets_task_and_thread_shows_it() {
        let h = host();
        let board = h.task_board("demo").unwrap();
        let linked = board.tasks.iter().find(|t| t.title == "이은 일").unwrap().clone();
        assert!(board.tasks.iter().all(|t| !t.auto_mode), "기본 off");
        thread(&h, "t-0007", linked.id.clone());
        let r = h.call(DeviceRole::Controller, "device:d", set(linked.short_id.as_deref().unwrap(), true, None)).await;
        let Ok(FrontResponse::ThreadAutoMode { on: true, changed: true, thread: Some(t), .. }) = r else {
            panic!("{r:?}")
        };
        assert_eq!(t, "t-0007");
        let board = h.task_board("demo").unwrap();
        assert!(board.tasks.iter().find(|t| t.title == "이은 일").unwrap().auto_mode);
        assert!(!board.tasks.iter().find(|t| t.title == "새 일").unwrap().auto_mode);
        assert!(h.thread_show("demo", "t-0007").unwrap().auto_mode);
        // 같은 값: 기록·inbox를 더하지 않는다
        let again = h.call(DeviceRole::Controller, "device:d", set("이은 일", true, None)).await;
        assert!(matches!(again, Ok(FrontResponse::ThreadAutoMode { on: true, changed: false, .. })), "{again:?}");
        let log = h.db.task_log_list("demo", None, 50, None).unwrap();
        let modes: Vec<_> = log.iter().filter(|e| e.action == aaa_proto::TaskAction::AutoMode).collect();
        assert_eq!(modes.len(), 1);
        assert_eq!((modes[0].before.as_deref(), modes[0].after.as_deref()), (Some("off"), Some("on")));
        assert_eq!(modes[0].thread.as_deref(), Some("t-0007"));
        let inbox = h.db.inbox_list(Some("demo"), true).unwrap();
        assert_eq!(inbox.iter().filter(|i| i.event == "auto-mode on").count(), 1);
        // thread 번호 별칭으로 끈다
        let off = h.call(DeviceRole::Controller, "device:d", set("t-7", false, None)).await;
        assert!(matches!(off, Ok(FrontResponse::ThreadAutoMode { on: false, changed: true, .. })), "{off:?}");
        assert!(!h.thread_show("demo", "t-0007").unwrap().auto_mode);
    }

    /// 할 일 연결이 없는 일반 worker thread도 단독으로 켜고 끌 수 있고, 옛 task_auto_merge 값은 승격하지 않는다(q-6449 2A).
    #[tokio::test]
    async fn thread_without_task_works_and_legacy_auto_merge_does_not_promote() {
        let h = host();
        let board = h.task_board("demo").unwrap();
        let linked = board.tasks.iter().find(|t| t.title == "이은 일").unwrap().clone();
        // 옛 task_auto_merge 표에 on_=1이 남아 있어도 새 auto_mode는 off다
        h.db.conn_for_test().execute(
            "INSERT INTO task_auto_merge(project,task_id,on_,actor,user_request,at_ms) VALUES('demo',?1,1,'local:cli',NULL,1)",
            [linked.id.as_deref().unwrap()],
        ).unwrap();
        thread(&h, "t-0007", linked.id.clone());
        assert!(!h.task_board("demo").unwrap().tasks.iter().find(|t| t.title == "이은 일").unwrap().auto_mode);
        assert!(!h.thread_show("demo", "t-0007").unwrap().auto_mode);

        // 할 일 없는 일반 worker thread
        thread(&h, "t-0009", None);
        let r = h.call(DeviceRole::Controller, "device:d", set("t-0009", true, None)).await;
        assert!(matches!(r, Ok(FrontResponse::ThreadAutoMode { task_id: None, on: true, changed: true, .. })), "{r:?}");
        assert!(h.thread_show("demo", "t-0009").unwrap().auto_mode);
        let inbox = h.db.inbox_list(Some("demo"), true).unwrap();
        assert!(inbox.iter().any(|i| i.event == "auto-mode on" && i.subject == "t-0009"));
    }

    #[tokio::test]
    async fn legacy_ops_are_rejected() {
        let h = host();
        for req in [
            R::AutoModeGet { project: "demo".into() },
            R::AutoModeSet { project: "demo".into(), on: true },
            R::AutoMergeSet { project: "demo".into(), target: "새 일".into(), on: true, user_request: None },
        ] {
            let e = h.call(DeviceRole::Local, "local:cli", req).await.unwrap_err();
            assert_eq!(e.code, ErrorCode::BadRequest, "{e:?}");
        }
    }

    #[tokio::test]
    async fn only_user_or_quoting_coordinator_changes_it() {
        let h = host();
        for (role, actor) in [
            (DeviceRole::Reader, "device:r"),
            (DeviceRole::Reader, "worker:t-0007"),
            (DeviceRole::Local, "local:cli@shell-pane"),
        ] {
            let e = h.call(role, actor, set("새 일", true, Some("사용자가 켜라고 했다"))).await.unwrap_err();
            assert!(matches!(e.code, ErrorCode::Forbidden), "{actor}: {e:?}");
        }
        let long = "x".repeat(2001);
        let e = h.call(DeviceRole::Local, "local:cli", set("새 일", true, Some(&long))).await.unwrap_err();
        assert_eq!(e.code, ErrorCode::BadRequest);
        assert!(h.task_board("demo").unwrap().tasks.iter().all(|t| !t.auto_mode));
        let ok = h.call(DeviceRole::Local, "local:cli", set("새 일", true, None)).await;
        assert!(matches!(ok, Ok(FrontResponse::ThreadAutoMode { on: true, thread: None, .. })), "{ok:?}");
    }
}
