//! coordinator 일 흐름(부록 A, 0.2.35 의미): `context`, `thread next`, `assignable`, `thread start --from-task`.
//!
//! - TASKS.md가 원본이다. 완료는 줄을 지워 표시한다. 웹 할 일 화면은 `tasks`(TaskBoard)로 읽고 ticker가 파일 변화를 `tasks` 사건으로
//!   알린다(할 일 보기 T1, plan §8.306). 웹 조작 기기·그 프로젝트 coordinator·aaa 밖 터미널은 `task_edit`로 고치고(바뀐 블록만, 블록 hash
//!   충돌 감지, 할 일 편집 T2, plan §8.311), 모든 변경을 `task_log`에 남긴다. 파일 직접 편집도 되며 ticker가 「파일 직접」으로 적는다.
//! - `start_threads`(safety, propose·auto)는 coordinator가 따르는 안내 값이다. aaa가 강제하지 않는다(0.2.35와 같다).
//! - 권한을 건너뛰는 실행 인자는 사람만 바꾸는 host.toml `[safety.*]`(yolo·thread_agent_args)와 그 머신 agent.toml의 profile
//!   `args`에 둔다(coordinator가 바꿀 수 없다, plan §8.163).

use crate::orch::internal;

use std::path::Path;
use std::sync::Arc;

use aaa_proto::{
    ErrorBody, ErrorCode, FrontResponse, MessageMode, OwnerChoice, ProjectContext, QueueState, TaskAction, TaskBoard,
    TaskConflict, TaskEditChange, TaskEditReceipt, TaskLogFilter, TaskOp, TaskThread, TaskView, ThreadStatus,
};

use crate::file_rev::{self, Edit};
use crate::orch::StartArgs;
use crate::task_edit::{self, Fail, Removed};
use crate::tasks::{self, Owner};
use crate::{Host, err, front};

struct TaskWriteResult {
    conflict: Option<WriteConflict>,
    log_ids: Vec<i64>,
    receipt: TaskEditReceipt,
    warnings: Vec<String>,
}

const EDIT_DETAIL_BYTES: usize = aaa_proto::MAX_FRAME / 4;

fn bound_edit_details<T: serde::Serialize>(entries: &mut Vec<T>) -> bool {
    let mut bytes = 2;
    let keep = entries
        .iter()
        .take_while(|entry| {
            bytes += serde_json::to_vec(entry).expect("편집 결과는 JSON으로 쓴다").len() + 1;
            bytes <= EDIT_DETAIL_BYTES
        })
        .count();
    let omitted = keep < entries.len();
    entries.truncate(keep);
    omitted
}

fn bad(m: impl Into<String>) -> ErrorBody {
    err(ErrorCode::BadRequest, m)
}

/// `--from-task`에 명시한 글. 할 일에서 가져오는 제목과 메모는 기동 전 다시 합칠 수 있다.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct TaskStartText {
    pub(crate) title: String,
    pub(crate) task: String,
}

impl TaskStartText {
    pub(crate) fn apply(self, args: &mut StartArgs, task: &TaskView) {
        args.title = self.title;
        args.task = self.task;
        Self::apply_task_text(args, task);
    }

    fn apply_task_text(args: &mut StartArgs, task: &TaskView) {
        if args.title.trim().is_empty() {
            args.title.clone_from(&task.title);
        }
        if args.task.trim().is_empty() {
            args.task.clone_from(&task.title);
        }
        if !task.notes.is_empty() {
            args.task = format!("{}{}", args.task.trim_end(), Self::notes_suffix(task));
        }
    }

    pub(crate) fn notes_suffix(task: &TaskView) -> String {
        format!("\n\n## Notes from the task list\n\n{}\n", task.notes.join("\n"))
    }
}

fn next_file(dir: &Path, id: &str) -> std::path::PathBuf {
    dir.join("threads").join(format!("{id}.next.md"))
}

/// `- `·`* `·`N. ` 표시를 뗀 줄
fn item(l: &str) -> Option<String> {
    let t = l.trim();
    if t.is_empty() {
        return None;
    }
    let s = t
        .strip_prefix("- ")
        .or_else(|| t.strip_prefix("* "))
        .or_else(|| t.split_once(". ").filter(|(n, _)| n.chars().all(|c| c.is_ascii_digit())).map(|(_, r)| r))
        .unwrap_or(t);
    Some(s.to_string())
}

impl Host {
    /// 보고서 `## Next` 줄 + `threads/<id>.next.md`
    fn next_lines(&self, dir: &Path, report_next: &[String], id: &str) -> Vec<String> {
        let mut lines = report_next.to_vec();
        if let Ok(t) = std::fs::read_to_string(next_file(dir, id)) {
            lines.extend(t.lines().filter_map(item));
        }
        lines
    }

    pub(crate) async fn thread_next(
        self: &Arc<Self>,
        project: &str,
        id: &str,
        line: Option<u32>,
        add: Option<String>,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        let dir = self.project_dir(project)?;
        let rec = self.thread_show(project, id)?;
        if line.is_some() && add.is_some() {
            return Err(bad("--line과 --add는 함께 쓰지 않는다"));
        }
        if let Some(text) = add {
            let text = text.trim();
            if text.is_empty() || text.contains('\n') {
                return Err(bad("Next 줄은 비지 않은 한 줄이다"));
            }
            use std::io::Write as _;
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(next_file(&dir, id))
                .map_err(|e| err(ErrorCode::Internal, e.to_string()))?;
            writeln!(f, "- {text}").map_err(|e| err(ErrorCode::Internal, e.to_string()))?;
            self.db.audit(actor, "thread_next_add", &format!("{project}/{id}"));
        }
        let lines = self.next_lines(&dir, &rec.next, id);
        let message = match line {
            None => None,
            Some(n) => {
                let Some(text) = n.checked_sub(1).and_then(|i| lines.get(i as usize)) else {
                    return Err(bad(format!("{id}에 Next {n}번째 줄이 없다({}줄)", lines.len())));
                };
                Some(self.thread_message(project, id, text.clone(), MessageMode::Queue, actor).await?)
            }
        };
        Ok(FrontResponse::Next { lines, message })
    }

    /// 머신마다 맡길 수 있는 profile(그 프로젝트 safety `thread_profiles` ∩ 그 머신 agent.toml과 설치·로그인한 기본
    /// profile). 허용 목록에 이름이 있는 기본 profile은 설치를 몰라도 넣는다(참고 `usable`). 끊긴 머신은 모른다.
    pub(crate) async fn assignable(&self, project: &str) -> Vec<OwnerChoice> {
        let safety = self.safety(project);
        let mut out = Vec::new();
        for m in self.machine_views() {
            let mut profiles = Vec::new();
            let connected = m.connection == aaa_proto::Connection::Connected;
            if connected
                && self.machine_feature(&m.id, "host_profiles.v1")
                && let Ok(FrontResponse::Profiles { profiles: ps, .. }) = self.profiles(Some(&m.name)).await
            {
                profiles = ps.into_iter().map(|p| p.name).filter(|n| safety.profile_allowed(n)).collect();
                if self.machine_feature(&m.id, "profiles.v2") {
                    for b in safety.thread_profiles.iter().flatten() {
                        if aaa_config::profile_edit::builtin(b).is_some() && !profiles.contains(b) {
                            profiles.push(b.clone());
                        }
                    }
                }
            }
            out.push(OwnerChoice { machine: m.name, connected, profiles });
        }
        out
    }

    /// owner의 맨 이름이 모델(profile)인지 볼 이름(plan §8.335): host가 정의한 profile, 기본 harness, 프로젝트 `thread_profiles`.
    /// 머신 연결과 상관없다(끊긴 머신에 맡긴 `(codex-fast)`가 사람으로 읽히지 않게). 쓸 수 있는지는 `check_owner`가 따로 본다
    pub(crate) fn known_profiles(&self, project: &str) -> Vec<String> {
        let mut out: Vec<String> = aaa_config::profile_edit::BUILTINS.iter().map(|b| b.to_string()).collect();
        if let Ok(cfg) = self.profile_config() {
            out.extend(cfg.profiles.into_keys());
        }
        out.extend(self.safety(project).thread_profiles.into_iter().flatten().filter(|p| p != "*"));
        out.sort();
        out.dedup();
        out
    }

    /// TASKS.md owner로 써도 되는가(0.2.35 `assignable --check`). 맨 profile은 기본 머신(host 로컬)을 본다.
    pub(crate) fn check_owner(&self, project: &str, owners: &[OwnerChoice], raw: &str) -> Result<String, ErrorBody> {
        let raw = raw.trim().trim_start_matches('(').trim_end_matches(')').trim();
        let mut all: Vec<String> = owners.iter().flat_map(|o| o.profiles.clone()).collect();
        all.extend(self.known_profiles(project));
        let local = self.machine_views().into_iter().find(|m| m.local).map(|m| m.name);
        let on = |machine: &str| owners.iter().find(|o| o.machine == machine);
        match Owner::parse(Some(raw), &all) {
            Owner::Unassigned => Ok(format!("`{raw}`: 미할당(thread를 시작할 때 --profile을 고른다)")),
            Owner::Me => Ok("`me`: 사용자의 할 일".into()),
            Owner::Person(p) => {
                Err(bad(format!("`{p}`는 사람 이름으로 읽힌다. agent owner는 profile·@machine·profile@machine이다")))
            }
            Owner::Agent { profile, machine } => {
                let m = machine.or(local).ok_or_else(|| bad("로컬 agent가 없다. @machine을 붙인다"))?;
                let o = on(&m).ok_or_else(|| bad(format!("모르는 머신: {m}")))?;
                if let Some(p) = profile {
                    if !o.connected {
                        return Err(bad(format!("{m}이 연결되지 않아 profile 목록을 모른다")));
                    }
                    if !o.profiles.contains(&p) {
                        return Err(bad(format!(
                            "{m}에서 쓸 수 있는 profile이 아니다: {p}({})",
                            o.profiles.join(", ")
                        )));
                    }
                }
                Ok(format!("`{raw}`는 쓸 수 있는 owner다"))
            }
        }
    }

    /// task 없이 시작할 때 TASKS.md의 비슷한 열린 task를 알린다. 파일이 없으면 평소처럼 시작한다.
    pub(crate) fn task_start_warning(&self, project: &str, title: &str) -> Option<String> {
        let dir = self
            .project_dir(project)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
            .ok()?;
        let text = std::fs::read_to_string(dir.join("TASKS.md"))
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
            .ok()?;
        tasks::start_warning(&tasks::parse(&text), title)
    }

    /// `thread start --from-task`: owner를 profile·machine 기본값으로, 메모를 할 일에 붙인다
    /// 돌려주는 것은 경고 한 줄(이미 열린 thread가 맡은 task: 참고에는 그 거부가 없어 막지 않는다)과 읽은 task다(시작한 뒤 그 블록에
    /// thread를 잇는다). `block`(화면이 본 블록 hash)을 주면 지금 파일의 블록이 같을 때만 받는다: 본 것과 다른 일을 맡기지 않는다.
    pub(crate) async fn apply_from_task(
        &self,
        a: &mut StartArgs,
        title: &str,
        block: Option<&str>,
    ) -> Result<(Option<String>, TaskView), ErrorBody> {
        let list = self.task_board(&a.project)?.tasks;
        let t = tasks::find(&list, title).ok_or_else(|| bad(format!("TASKS.md에 없는 task: {title}")))?.clone();
        if block.is_some_and(|b| b != t.block_sha256) {
            return Err(err(
                ErrorCode::Unavailable,
                format!("「{}」 task가 그사이 바뀌었다. 할 일 화면에서 최신을 보고 다시 시작한다", t.title),
            ));
        }
        // 끝 괄호의 상태 메모를 사람 owner로 오인해 거부하지 않는다: 정확한 까닭으로 거부한다
        if tasks::owner_misread(&t) {
            return Err(bad(format!("owner 칸 형식 어긋남, 고친 뒤 시작: {}", t.title)));
        }
        let mut warning = None;
        if let Some(tid) = &t.thread
            && self
                .thread_show(&a.project, tid)
                .inspect_err(|error| aaa_common::diagnostic::observe(error, "성공 여부만 쓰는 분기의 하위 오류"))
                .is_ok_and(|r| r.status == ThreadStatus::Open)
        {
            warning = Some(format!("열린 {tid}가 이미 이 task를 맡고 있다. 그래도 시작했다"));
        }
        let mut all: Vec<String> = self.assignable(&a.project).await.into_iter().flat_map(|o| o.profiles).collect();
        all.extend(self.known_profiles(&a.project));
        match Owner::parse(t.owner.as_deref(), &all) {
            Owner::Me => return Err(bad(format!("사용자의 할 일(me)이다: {}", t.title))),
            Owner::Person(p) => return Err(bad(format!("사람({p})이 맡은 task다: {}", t.title))),
            Owner::Unassigned => {}
            Owner::Agent { profile, machine } => {
                if let Some(w) = profile {
                    if a.profile.is_empty() {
                        a.profile = w;
                    } else if a.profile != w {
                        return Err(bad(format!("task owner와 --profile이 다르다: {w} / {}", a.profile)));
                    }
                }
                if let Some(w) = machine {
                    match &a.machine {
                        None => a.machine = Some(w),
                        Some(h) if *h != w => return Err(bad(format!("task owner와 --machine이 다르다: {w} / {h}"))),
                        _ => {}
                    }
                }
            }
        }
        TaskStartText::apply_task_text(a, &t);
        // 기획에서 맡긴 할 일(t-1894 3-2): 그 기획 branch 끝에서 갈라지고 brief에 맡긴 자리를 적는다. 상태 파일 읽기만 한다
        self.design_handoff_start(a, t.short_id.as_deref(), t.id.as_deref(), t.repo.as_deref())?;
        // 메모의 그림은 그 머신 작업 폴더 `attachments/`로 넘긴다(plan §8.327): 할 일 글도 그 경로를 가리킨다
        let (attachments, missing) = self.task_attachments(&a.project, &mut a.task);
        a.attachments = attachments;
        let warning = match (warning, missing.into_iter().next()) {
            (Some(w), Some(m)) => Some(format!("{w}. {m}")),
            (w, m) => w.or(m),
        };
        a.start_task = Some(t.clone());
        Ok((warning, t))
    }

    /// 옛 CLI·웹의 제목/할 일 직접 시작도 먼저 TASKS.md에 기록한다. 비슷한 task를 임의로 재사용하지 않는다.
    /// 본문은 인용으로 보존하여 Markdown 머리·체크 목록이 TASKS.md의 목록/하위 task로 읽히지 않게 한다.
    pub(crate) async fn create_start_task(&self, a: &StartArgs, actor: &str) -> Result<TaskView, ErrorBody> {
        if a.title.trim().is_empty() || a.task.trim().is_empty() {
            return Err(bad("제목·할 일이 비었다"));
        }
        let _queue_guard = self.queue_gate.lock().await;
        let board = self.task_board(&a.project)?;
        let mut title = a.title.trim().to_string();
        if tasks::check_title(&title)
            .as_ref()
            .inspect_err(|error| aaa_common::diagnostic::observe(*error, "성공 여부만 쓰는 분기의 하위 오류"))
            .is_err()
            || title.ends_with(']')
        {
            title.push_str(" · 새 작업");
        }
        let original = title.clone();
        let mut n = 2;
        while board.tasks.iter().any(|t| t.title.to_lowercase() == title.to_lowercase()) {
            title = format!("{original} · 별도 {n}");
            n += 1;
        }
        let repo = match a.repo.as_deref() {
            None => Some(tasks::REPO_DIR.to_string()),
            Some(r) => self
                .task_repo_ok(&a.project, r)
                .inspect_err(|error| {
                    aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                })
                .ok(),
        };
        let mut notes: Vec<String> = a.task.lines().map(|l| format!("> {l}")).collect();
        if repo.is_none()
            && let Some(r) = &a.repo
        {
            notes.push(format!("시작 저장소(프로젝트 미등록): `{r}`"));
        }
        let op = TaskOp::Add {
            list: "Backlog".into(),
            title: title.clone(),
            owner: None,
            person: false,
            profile: Some(a.profile.clone()),
            machine: a
                .machine
                .as_deref()
                .map(|m| self.resolve_machine(Some(m)).map(|id| self.machine_name(&id)))
                .transpose()?,
            review: None,
            repo,
            notes,
            parent: None,
            before: None,
            thread: None,
        };
        // 기동 경로가 이미 profile·머신을 해석했다. 편집 UI의 assignable RPC를 다시 보내지 않는다.
        let actor = self.task_writer(&a.project, actor)?;
        let owner_ok = |_: &str, _: bool| Ok(());
        let repo_ok = |r: &str| self.task_repo_ok(&a.project, r);
        let removed = |_: i64| Err("새 할 일 생성에는 복원을 쓰지 않는다".into());
        let profiles = self.known_profiles(&a.project);
        let ctx = task_edit::Ctx { owner_ok: &owner_ok, profiles: &profiles, repo_ok: &repo_ok, removed: &removed };
        let dir = self.project_dir(&a.project)?;
        let (conflict, _) = self.task_write(&a.project, &dir, &[op], None, &actor, &ctx, false)?;
        if let Some((_, reason, _)) = conflict {
            return Err(err(ErrorCode::Conflict, reason));
        }
        tasks::find(&self.task_board(&a.project)?.tasks, &title)
            .cloned()
            .ok_or_else(|| internal("새 할 일을 읽지 못했다"))
    }

    /// 시작할 thread를 그 task 줄 끝에 잇는다. 같은 ID 연결은 그대로 두며 읽은 블록이 바뀌었거나 권한이 없으면 까닭을 돌려준다.
    /// 공통 기동은 실패 때 pane을 띄우지 않는다. 옛 풀 영수증의 사후 연결 복구는 경고로 알린다.
    pub(crate) async fn link_started(&self, project: &str, t: &TaskView, thread: &str, actor: &str) -> Option<String> {
        if self
            .task_board(project)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "성공 여부만 쓰는 분기의 하위 오류"))
            .is_ok_and(|b| b.tasks.iter().any(|now| now.id == t.id && now.thread.as_deref() == Some(thread)))
        {
            return None;
        }
        let at = aaa_proto::TaskAnchor {
            list: t.list.clone(),
            title: t.title.clone(),
            block_sha256: t.block_sha256.clone(),
            line: t.line,
        };
        let op = TaskOp::Update {
            at,
            title: None,
            owner: None,
            person: false,
            profile: None,
            machine: None,
            review: None,
            notes: None,
            thread: Some(thread.to_string()),
            done: None,
            repo: None,
        };
        let why = match self.task_edit(project, vec![op], None, None, actor).await {
            Ok(FrontResponse::TaskEdited { conflict: None, .. }) => return None,
            Ok(FrontResponse::TaskEdited { conflict: Some(c), .. }) => c.reason,
            Ok(_) => "모르는 응답".into(),
            Err(e) => e.message,
        };
        Some(format!("{thread}를 「{}」 task에 잇지 못했다({why}). 할 일 화면 「task에 잇기」로 잇는다", t.title))
    }

    /// thread 모델 변경의 선택값과 (다른 harness면) 새 thread 연결을 같은 할 일 판에 쓴다.
    /// 호출자는 예약 gate와 기존 thread의 작업 잠금을 보유한다.
    pub(crate) fn task_change_thread_profile(
        &self,
        project: &str,
        task: &TaskView,
        change: &aaa_proto::ThreadProfileChange,
    ) -> Result<(), ErrorBody> {
        let op = TaskOp::Update {
            at: aaa_proto::TaskAnchor {
                list: task.list.clone(),
                title: task.title.clone(),
                block_sha256: task.block_sha256.clone(),
                line: task.line,
            },
            title: None,
            owner: None,
            person: false,
            profile: Some(change.after.clone()),
            machine: None,
            review: None,
            notes: None,
            thread: (change.from_thread != change.to_thread).then(|| change.to_thread.clone()),
            done: None,
            repo: None,
        };
        // 변경 경로가 이미 머신에서 profile을 해석했다. 지금 task의 머신과 나머지 칸은 유지한다.
        let owner_ok = |_: &str, _: bool| Ok(());
        let repo_ok = |r: &str| self.task_repo_ok(project, r);
        let removed = |_: i64| Err("모델 변경에는 할 일 복원을 쓰지 않는다".into());
        let profiles = self.known_profiles(project);
        let ctx = task_edit::Ctx { owner_ok: &owner_ok, profiles: &profiles, repo_ok: &repo_ok, removed: &removed };
        let dir = self.project_dir(project)?;
        let actor = self.task_writer(project, &change.actor)?;
        let result = self.task_write_requested(
            project,
            &dir,
            &[op],
            None,
            &actor,
            &ctx,
            false,
            change.user_request.as_deref(),
            Some(&change.from_thread),
            None,
            false,
        )?;
        if let Some((_, reason, _)) = result.conflict {
            return Err(err(ErrorCode::Conflict, reason));
        }
        Ok(())
    }

    /// 할 일 「바로 시작」 확인창(`thread_start_preview`): `thread start --from-task`와 같은 규칙으로 채운 값과 저장소·한도
    pub(crate) async fn thread_start_preview(
        &self,
        project: &str,
        from_task: &str,
        block: Option<&str>,
        omit_task: bool,
    ) -> Result<FrontResponse, ErrorBody> {
        let mut a = StartArgs {
            automatic_workspace: None,
            start_task: None,
            pool: None,
            over_limit: None,
            reservation: None,
            machine_override: None,
            account: None,
            holds: vec![],
            project: project.to_string(),
            title: String::new(),
            machine: None,
            profile: String::new(),
            kind: aaa_proto::ThreadKind::Dir,
            repo: None,
            base: None,
            task: String::new(),
            role: aaa_proto::Role::Worker,
            attachments: Vec::new(),
            design: None,
        };
        let (warning, t) = self.apply_from_task(&mut a, from_task, block).await?;
        if a.profile.is_empty() {
            a.profile = self.default_thread_profile(project);
        }
        let (model, effort, profile_revision) = crate::task_queue::model_selection(self, &a.profile)?;
        let set = self.settings(project);
        let machine_slots = self.machine_slots_by_name();
        // 기본 머신 표시도 실제 자동 배정과 같은 차례다(독점 예약·착지 중 제외, 자리 남은 머신 우선·찬 머신은 뒤)
        let local_machine = self.machine_order().1;
        let (mut machine_order, _, full) = self.auto_worker_machine_order(project, t.id.as_deref());
        machine_order.extend(full);
        Ok(FrontResponse::ThreadStartPreview(aaa_proto::ThreadStartPreview {
            model,
            effort,
            profile_revision,
            title: a.title,
            task_block: t.block_sha256,
            task: if omit_task { String::new() } else { a.task },
            profile: a.profile,
            machine: a.machine,
            repos: set.repos.into_iter().map(|r| aaa_proto::RepoChoice { path: r.path, machine: r.machine }).collect(),
            machine_slots,
            warnings: warning.into_iter().collect(),
            repo: t.repo,
            local_machine,
            workspace_access: self.workspace_access_preview(project)?,
            machine_order,
        }))
    }

    /// 식별 주석만 추가한 쓰기는 사용자 내용의 변경 기록으로 중복 관측하지 않는다.
    pub(crate) fn task_identity_seen(&self, project: &str, before: &str, after: &file_rev::Rev) {
        if let Some(seen) = self.tasks_seen.lock().unwrap().get_mut(project)
            && seen.sha256 == before
        {
            seen.len = u64::MAX;
            seen.mtime = None;
            seen.sha256 = after.sha256.clone();
            seen.text = after.text.clone();
        }
    }

    /// 할 일 화면(`tasks`): TASKS.md 목록·task, task 없는 열린 thread. 읽은 파일 상태를 ticker 기억에 심는다
    /// (host가 뜬 직후 첫 tick 전에 읽고 그사이 바뀐 것을 놓치지 않게)
    /// TASKS.md의 할 일 줄(ID 이행·짧은 ID·모델/머신 칸까지). 보드의 thread·확인 필요·예약 칸은 채우지 않는다.
    fn task_rows(
        &self,
        project: &str,
    ) -> Result<(String, TasksSeen, Vec<aaa_proto::TaskListView>, Vec<TaskView>), ErrorBody> {
        self.project_dir(project)?;
        self.task_identify(project)?;
        let rows = self.task_rows_read(project)?;
        self.tasks_seen.lock().unwrap().entry(project.to_string()).or_insert(rows.1.clone());
        Ok(rows)
    }

    /// 쓰지 않고 읽는다. 아직 표지가 없는 줄은 `id`·`short_id` 없이 준다(ticker가 곧 붙인다).
    fn task_rows_read(
        &self,
        project: &str,
    ) -> Result<(String, TasksSeen, Vec<aaa_proto::TaskListView>, Vec<TaskView>), ErrorBody> {
        let (text, seen) = tasks_file(&self.project_dir(project)?);
        let (lists, mut tasks) = tasks::parse_board(&text);
        self.fill_task_ids(project, &mut tasks)?;
        tasks::fill_agent(&mut tasks, &self.known_profiles(project));
        Ok((text, seen, lists, tasks))
    }

    /// 끝 대괄호가 저장소 꼴이라 칸으로 읽었지만 project.toml에 없는 이름(손으로 쓴 `[WIP]` 등): 시작 전에 화면에서 보이게
    fn mark_unknown_repos(&self, project: &str, tasks: &mut [TaskView]) -> Vec<String> {
        let repos = crate::task_repo::repo_names(&self.settings(project).repos);
        for t in tasks {
            if let Some(r) = t.repo.as_deref().filter(|r| *r != tasks::REPO_DIR && !repos.iter().any(|x| x == r)) {
                t.problems.push(format!("project.toml repos에 없는 저장소 칸: [{r}]"));
            }
        }
        repos
    }

    /// 예약 판정·기동에 쓰는 할 일 목록: 보드와 같은 줄·ID·형식 문제이고, thread·확인 필요·예약 칸은 읽지 않는다.
    pub(crate) fn task_list(&self, project: &str) -> Result<Vec<TaskView>, ErrorBody> {
        let (_, _, _, mut tasks) = self.task_rows(project)?;
        self.mark_unknown_repos(project, &mut tasks);
        Ok(tasks)
    }

    /// 할 일 줄과 확인 필요(`attention`)만: 편집이 푼 확인 필요를 기록할 때 쓴다.
    fn task_attention_list(&self, project: &str) -> Result<Vec<TaskView>, ErrorBody> {
        let mut tasks = self.task_list(project)?;
        self.fill_attention(project, &mut tasks);
        Ok(tasks)
    }

    /// 한 순회 안에서 같은 판이면 다시 읽지 않는 `task_list`(예약 순회가 예약마다 부른다). 판이 바뀌면(기동의 thread 연결 등) 새로 읽는다.
    pub(crate) fn task_list_cached(
        &self,
        project: &str,
        cache: &mut Option<(String, Vec<TaskView>)>,
    ) -> Result<Vec<TaskView>, ErrorBody> {
        if let Some((sha, tasks)) = cache.as_ref()
            && tasks_file(&self.project_dir(project)?).1.sha256 == *sha
        {
            return Ok(tasks.clone());
        }
        let (_, seen, _, mut tasks) = self.task_rows(project)?;
        self.mark_unknown_repos(project, &mut tasks);
        *cache = Some((seen.sha256, tasks.clone()));
        Ok(tasks)
    }

    pub(crate) fn task_board(&self, project: &str) -> Result<TaskBoard, ErrorBody> {
        self.task_board_of(project, self.task_rows(project)?)
    }

    /// 할 일 파일과 확인 기록을 건드리지 않는 보드(음성 조회)
    pub(crate) fn task_board_read(&self, project: &str) -> Result<TaskBoard, ErrorBody> {
        self.task_board_of(project, self.task_rows_read(project)?)
    }

    fn task_board_of(
        &self,
        project: &str,
        (text, seen, lists, mut tasks): (String, TasksSeen, Vec<aaa_proto::TaskListView>, Vec<TaskView>),
    ) -> Result<TaskBoard, ErrorBody> {
        let auto_mode = self.db.thread_auto_mode_on(project).map_err(internal)?;
        for t in &mut tasks {
            t.auto_mode = t.id.as_ref().is_some_and(|id| auto_mode.contains(id));
        }
        let linked: std::collections::HashSet<String> = tasks.iter().filter_map(|t| t.thread.clone()).collect();
        // 기획 대화 thread는 할 일과 잇지 않는다. 끝난 thread는 읽지 않는다(수천 건이면 보드마다 초 단위가 든다)
        let open: Vec<_> = self.unfinished_threads_of(project)?.into_iter().filter(|t| t.design.is_none()).collect();
        // 「정리 제안」의 연결 후보는 이 프로젝트의 열린 thread 번호다
        let open_ids: Vec<String> = open.iter().map(|t| t.id.clone()).collect();
        for t in &mut tasks {
            t.suggestion = tasks::suggest(t, &open_ids);
        }
        self.fill_attention(project, &mut tasks);
        let repos = self.mark_unknown_repos(project, &mut tasks);
        // 임무 thread는 특수 패널의 일이고, 자동화 thread는 출처(규칙)가 있어 task가 필요 없다(plan t-0475 §5.3): 할 일과 잇지 않는다
        let unlinked_threads = open
            .into_iter()
            .filter(|t| t.automation.is_none() && !linked.contains(&t.id))
            .map(|t| TaskThread { id: t.id, title: t.title, group: t.group, stage: t.stage })
            .collect();
        // 화면은 기다리는·도는 예약과 목록에 있는 할 일의 예약만 쓴다. 끝난 예약 이력(지운·완료 보관한 할 일)은 `aaa task queue`가 읽는다
        let listed: std::collections::HashSet<&str> = tasks.iter().filter_map(|t| t.id.as_deref()).collect();
        let queue = self
            .db
            .queue_list_where(project, |q| {
                !matches!(q.state, QueueState::Finished | QueueState::Cancelled) || listed.contains(q.task_id.as_str())
            })
            .map_err(crate::orch::internal)?;
        Ok(TaskBoard {
            queue,
            project: project.to_string(),
            sha256: seen.sha256,
            lists,
            tasks,
            unlinked_threads,
            text,
            repos,
            default_profile: Some(self.default_thread_profile(project)),
            review_profiles: self.profile_config().ok().map(|cfg| {
                let safety = self.safety(project);
                cfg.profiles
                    .into_iter()
                    .filter(|(name, p)| {
                        safety.profile_allowed(name) && crate::review::supports_profile(&p.harness, &p.model)
                    })
                    .map(|(name, p)| (name, p.harness))
                    .collect()
            }),
        })
    }

    /// 할 일 사건(`tasks`): 화면이 보드를 다시 읽는다. 이어 읽던 보드 페이지 보관도 이때 낡는다.
    pub(crate) fn send_task_event(
        &self,
        event: (String, String),
    ) -> Result<usize, tokio::sync::broadcast::error::SendError<(String, String)>> {
        self.task_event_generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.task_events.send(event)
    }

    pub(crate) fn task_board_response(
        &self,
        project: &str,
        page: Option<aaa_proto::JsonPageQuery>,
    ) -> Result<FrontResponse, ErrorBody> {
        const LABEL: &str = "할 일 보드";
        let Some(page) = page else { return Ok(FrontResponse::TaskBoard(self.task_board(project)?)) };
        // 이어지는 페이지는 첫 페이지를 낸 그 판에서 자른다. 큰 보드(여러 페이지)를 페이지마다 다시 계산하지 않는다
        let generation = self.task_event_generation.load(std::sync::atomic::Ordering::SeqCst);
        if let Some(cursor) = page.cursor.as_deref()
            && let Some(cached) = self.task_board_pages.lock().unwrap().get(project).cloned()
            && cached.generation == generation
            && cursor.split_once(':').is_some_and(|(want, _)| want == cached.revision)
            // 사건 없이 바뀐 파일(직접 편집을 ticker가 아직 못 봄)도 낡은 판이다
            && tasks_file(&self.project_dir(project)?).1.sha256 == cached.tasks_sha256
        {
            let (json, next) = front::json_page_of(&cached.json, &cached.revision, Some(cursor), LABEL)?;
            return Ok(FrontResponse::TaskBoardPage { json, next });
        }
        let board = self.task_board(project)?;
        let tasks_sha256 = board.sha256.clone();
        let (json, revision) = front::page_json(&board, LABEL)?;
        let (part, next) = front::json_page_of(&json, &revision, page.cursor.as_deref(), LABEL)?;
        if next.is_some() {
            self.task_board_pages
                .lock()
                .unwrap()
                .insert(project.to_string(), BoardPages { revision, json: json.into(), generation, tasks_sha256 });
        }
        Ok(FrontResponse::TaskBoardPage { json: part, next })
    }

    pub(crate) fn task_edit_response(
        &self,
        project: &str,
        compact: bool,
        mut response: FrontResponse,
    ) -> Result<FrontResponse, ErrorBody> {
        if !compact && let FrontResponse::TaskEdited { board, receipt, .. } = &mut response {
            *board = Some(self.task_board(project)?);
            *receipt = None;
        }
        Ok(response)
    }

    /// 할 일을 고쳐도 되는 actor(t-0469 §5): 조작 권한은 요청 판정(`needs_control`)이 이미 봤다. aaa 세션 안에서는 그 프로젝트의
    /// coordinator pane만 된다(thread pane·남의 프로젝트 pane·사람의 셸 pane 거부). 기록에 남길 actor를 돌려준다.
    pub(crate) fn task_writer(&self, project: &str, actor: &str) -> Result<String, ErrorBody> {
        if !front::in_session(actor) {
            return Ok(actor.to_string());
        }
        match self.coordinator_project_of_actor(actor) {
            Some(p) if p == project => {
                Ok(format!("coordinator:{}", actor.rsplit_once('@').map(|(_, pane)| pane).unwrap_or_default()))
            }
            _ => Err(err(
                ErrorCode::Forbidden,
                "aaa 세션 안에서는 그 프로젝트 coordinator만 할 일을 고친다. thread는 보고 `## Next`·post로 제안한다",
            )),
        }
    }

    /// `task_edit`(할 일 편집 T2, plan §8.311): 동작을 최신 파일에 차례로 적용해 한 번에 쓴다(t-0469 §2.2·§2.3). 대상 블록이
    /// 없으면 쓰지 않고 `conflict`와 그 task의 지금 원문을 준다. 쓴 뒤 기록·ticker 기억·`tasks` 사건.
    pub(crate) async fn task_edit(
        &self,
        project: &str,
        ops: Vec<TaskOp>,
        base_sha256: Option<String>,
        user_request: Option<String>,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        self.task_edit_inner(project, ops, base_sha256, user_request, actor, None).await
    }

    pub(crate) async fn task_edit_from_answer(
        &self,
        project: &str,
        task: TaskOp,
        actor: &str,
        model: &aaa_proto::ImplementationModel,
        title: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        self.task_edit_inner(project, vec![task], None, None, actor, Some((model, title))).await
    }

    async fn task_edit_inner(
        &self,
        project: &str,
        mut ops: Vec<TaskOp>,
        base_sha256: Option<String>,
        user_request: Option<String>,
        actor: &str,
        decision: Option<(&aaa_proto::ImplementationModel, &str)>,
    ) -> Result<FrontResponse, ErrorBody> {
        let dir = self.project_dir(project)?;
        let by = self.answered_by(actor);
        let actor = self.task_writer(project, actor)?;
        if actor.starts_with("coordinator:") && ops.iter().any(|o| matches!(o, TaskOp::RawSave { .. })) {
            return Err(err(
                ErrorCode::Forbidden,
                "coordinator는 원문 편집으로 선택 보호를 우회하지 않는다. task 편집 명령을 쓴다",
            ));
        }

        if ops.is_empty() {
            return Err(bad("동작이 없다"));
        }
        let user_request = user_request.as_deref().map(str::trim);
        if let Some(reason) = user_request {
            if reason.is_empty() || reason.len() > 2000 || reason.chars().any(char::is_control) {
                return Err(bad("사용자 지시 근거는 비지 않은 한 줄(2000바이트 이하)로 쓴다"));
            }
            if !matches!(ops.as_slice(), [TaskOp::Update {
                profile, machine, review, owner: None, person: false, title: None, notes: None,
                thread: None, done: None, repo: None, ..
            }] if profile.is_some() || machine.is_some() || review.as_ref().is_some_and(|r| r.profile.is_some() || r.account.is_some()))
            {
                return Err(bad(
                    "--user-request는 한 task의 --profile·--machine·--review-profile·--review-account 변경에만 쓴다. 다른 칸은 따로 고친다",
                ));
            }
        }
        // 「답할 것」의 할 일 확인 필요(plan §8.345): 이 편집으로 풀린 것을 기록에 남긴다
        let attention_before: Vec<(String, String, Option<String>)> = self
            .task_attention_list(project)
            .map(|tasks| tasks.into_iter().filter_map(|t| Some((t.title.clone(), t.attention?, t.thread))).collect())
            .unwrap_or_default();
        self.task_op_ids(project, &mut ops)?;
        // owner 판정에 쓸 목록(쓰기 lock 밖에서 한 번, 머신마다 묻는다)
        let checks_owner = ops.iter().any(|o| match o {
            TaskOp::Add { owner, profile, machine, .. } | TaskOp::Update { owner, profile, machine, .. } => {
                // 칸 하나를 비워도 남은 칸(지금 머신 등)을 다시 판정한다
                owner.as_deref().is_some_and(|o| !o.trim().is_empty()) || profile.is_some() || machine.is_some()
            }
            _ => false,
        });
        let owners = if checks_owner { self.assignable(project).await } else { Vec::new() };
        // 승인판을 바꾸는 편집은 기동 선점과 직렬화한다. 기동의 thread 연결은 이 문을 다시 잡지 않는다.
        let refresh_content = crate::task_queue::refreshable_content_edit(&actor, &ops);
        let refresh_choices = crate::task_queue::refreshable_choice_edit(&actor, &ops);
        // 선택을 검증하고 파일에 쓰는 동안 계정 별칭이 바뀌지 않게 한다.
        let _account_read = self.account_rename_gate.read().await;
        let _queue_guard = if user_request.is_some() || refresh_content || refresh_choices {
            Some(self.queue_gate.lock().await)
        } else {
            None
        };
        let owner_ok = |o: &str, person: bool| -> Result<(), String> {
            if person {
                return tasks::check_person(o);
            }
            if decision.is_some_and(|(model, _)| o == model.profile) {
                return owners
                    .iter()
                    .any(|owner| owner.connected && owner.profiles.iter().any(|p| p == o))
                    .then_some(())
                    .ok_or_else(|| format!("지금 맡길 수 있는 머신에 모델 {o}가 없다"));
            }
            self.check_owner(project, &owners, o).map(|_| ()).map_err(|e| {
                if matches!(Owner::parse(Some(o), &[]), Owner::Person(_)) && !o.contains('@') {
                    format!("{}. 사람에게 맡기는 일이면 「사람으로 저장」을 고른다", e.message)
                } else {
                    e.message
                }
            })
        };
        let removed = |id: i64| -> Result<Removed, String> {
            let e = self.db.task_log_get(project, id).map_err(|e| e.to_string())?.ok_or(format!("없는 기록: {id}"))?;
            if !e.action.removes() {
                return Err(format!("삭제 기록이 아니다: {id}"));
            }
            if let Some(by) = e.restored_by {
                return Err(format!("이미 되살렸다(기록 {by})"));
            }
            Ok(Removed { list: e.list, text: e.before.unwrap_or_default() })
        };
        let repo_ok = |r: &str| self.task_repo_ok(project, r);
        let profiles = self.known_profiles(project);
        let ctx = task_edit::Ctx { owner_ok: &owner_ok, profiles: &profiles, repo_ok: &repo_ok, removed: &removed };
        let log_actor = decision.map(|(model, _)| format!("{actor} (웹 모델 선택 {})", model.question));
        let TaskWriteResult { conflict, mut log_ids, mut receipt, mut warnings } = self.task_write_requested(
            project,
            &dir,
            &ops,
            base_sha256.as_deref(),
            log_actor.as_deref().unwrap_or(&actor),
            &ctx,
            false,
            user_request,
            None,
            decision,
            refresh_content,
        )?;
        // 보드를 다시 채우는 일이 실패해도 이미 끝난 저장 결과를 보낸다. 충돌 화면은 보드와 같은 할 일 칸을, 확인 필요 풀림은
        // 할 일 줄과 확인 필요만 본다(보드 전체는 thread·예약까지 읽어 큰 프로젝트에서 저장마다 초 단위가 든다)
        let board = if conflict.is_some() {
            self.task_board(project)
                .map(|b| b.tasks)
                .inspect_err(|e| tracing::warn!(project, error = %e.message, "편집 뒤 할 일 조회 실패"))
                .ok()
        } else if !attention_before.is_empty() {
            self.task_attention_list(project)
                .inspect_err(|e| tracing::warn!(project, error = %e.message, "편집 뒤 할 일 조회 실패"))
                .ok()
        } else {
            None
        };
        if let Some(board) = &board {
            for (title, why, thread) in &attention_before {
                let now = tasks::find(board, title);
                if now.is_some_and(|t| t.attention.is_some()) {
                    continue;
                }
                let summary = match now {
                    None => "끝남으로 지움",
                    Some(t) if t.done => "완료 체크",
                    Some(t) if t.thread.is_none() => "연결만 풂",
                    Some(t) if t.thread != *thread => "다시 맡김",
                    Some(_) => "처리함",
                };
                self.record_task(project, title, why, summary, &by);
            }
        }
        let conflict = conflict.map(|(op, mut reason, title)| {
            let latest = board.as_ref().filter(|_| !title.is_empty()).and_then(|b| tasks::find(b, &title));
            let (latest, latest_id) = match latest {
                Some(t) if serde_json::to_vec(t).expect("할 일은 JSON으로 쓴다").len() > EDIT_DETAIL_BYTES => {
                    (None, t.id.clone())
                }
                t => (t.cloned().map(Box::new), None),
            };
            if reason.len() > 2048 {
                reason.truncate(front::char_boundary_at_or_before(&reason, 2048));
                reason.push('…');
            }
            TaskConflict { op: op as u32, reason, latest, latest_id }
        });
        let sizes = [
            bound_edit_details(&mut receipt.changes),
            bound_edit_details(&mut log_ids),
            bound_edit_details(&mut warnings),
        ];
        receipt.details_omitted = sizes.contains(&true);
        Ok(FrontResponse::TaskEdited { board: None, receipt: Some(receipt), conflict, log_ids, warnings })
    }

    /// 할 일 쓰기(편집 `task_edit`과 끝난 thread의 자동 정리가 함께 쓴다): 동작을 최신 파일에 차례로 적용해 한 번에 쓰고, 기록·ticker
    /// 기억·`tasks` 사건을 남긴다. 대상이 없으면 쓰지 않고 충돌(동작 차례, 까닭, 제목)을 돌려준다. `auto`면 지운 기록을 「자동 정리」로 남긴다
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn task_write(
        &self,
        project: &str,
        dir: &Path,
        ops: &[TaskOp],
        base_sha256: Option<&str>,
        actor: &str,
        ctx: &task_edit::Ctx,
        auto: bool,
    ) -> Result<(Option<WriteConflict>, Vec<i64>), ErrorBody> {
        let result =
            self.task_write_requested(project, dir, ops, base_sha256, actor, ctx, auto, None, None, None, false)?;
        Ok((result.conflict, result.log_ids))
    }

    #[allow(clippy::too_many_arguments)]
    fn task_write_requested(
        &self,
        project: &str,
        dir: &Path,
        ops: &[TaskOp],
        base_sha256: Option<&str>,
        actor: &str,
        ctx: &task_edit::Ctx,
        auto: bool,
        user_request: Option<&str>,
        profile_thread: Option<&str>,
        decision: Option<(&aaa_proto::ImplementationModel, &str)>,
        refresh_content: bool,
    ) -> Result<TaskWriteResult, ErrorBody> {
        let requested = user_request.is_some() || profile_thread.is_some();
        let log_actor = user_request.map(|reason| format!("{actor} (사용자 지시: {reason})"));
        let log_actor = log_actor.as_deref().unwrap_or(actor);
        let path = dir.join("TASKS.md");
        let lock = self.file_locks.of(&path);
        let guard = lock.lock().unwrap();
        let receipt = if let Some((model, title)) = decision {
            let key = format!("implementation-task:{project}:{}", model.question);
            let title = tasks::check_title(title).map_err(bad)?;
            if !self.db.insert_meta(&key, &format!("등록 중 · {title}")).map_err(internal)? {
                let recorded = self.db.meta(&key).map_err(internal)?.unwrap_or_default();
                return Err(err(ErrorCode::Conflict, format!("이 카드의 할 일 등록 기록이 있다 · {recorded}")));
            }
            Some((key, model, title))
        } else {
            None
        };
        let mut conflict: Option<WriteConflict> = None;
        let saved = file_rev::save(&path, |rev| {
            conflict = None;
            let expected = base_sha256.or(match ops {
                [TaskOp::RawSave { expected_sha256, .. }] => Some(expected_sha256.as_str()),
                _ => None,
            });
            if expected.is_some_and(|want| want != rev.sha256) {
                conflict = Some((0, "파일이 그사이 바뀌었다(전체 판이 다르다)".into(), String::new()));
                return Ok(Edit::Keep(Vec::new()));
            }
            match task_edit::apply(&rev.text, ops, ctx) {
                Ok(a) if a.text == rev.text => Ok(Edit::Keep(Vec::new())),
                Ok(mut a) => {
                    a.text = crate::task_queue::identify(&a.text)?;
                    let identified = tasks::parse(&a.text);
                    for r in &mut a.records {
                        if r.action == TaskAction::Raw {
                            r.after = Some(a.text.clone());
                            continue;
                        }
                        if let Some(after) = &mut r.after {
                            *after = after
                                .split_inclusive('\n')
                                .map(|line| {
                                    if !tasks::is_task(line) || crate::task_queue::split_id(line).1.is_some() {
                                        return line.to_string();
                                    }
                                    let body = line.trim_end_matches(['\r', '\n']);
                                    let title = tasks::split_line(&body.trim_start()[5..]).title;
                                    let id = identified.iter().find(|t| t.title == title).and_then(|t| t.id.as_deref());
                                    format!("{body}{}{}", crate::task_queue::id_suffix(id), &line[body.len()..])
                                })
                                .collect();
                        }
                    }
                    if requested {
                        self.check_requested_task_choices(project, &rev.text, &a.text, profile_thread)?;
                    } else {
                        self.protect_task_choices(&rev.text, &a.text, actor)?;
                    }
                    if ops.iter().any(|op| {
                        matches!(
                            op,
                            TaskOp::Add { review: Some(_), .. }
                                | TaskOp::Update { review: Some(_), .. }
                                | TaskOp::Update { owner: Some(_), .. }
                                | TaskOp::Update { profile: Some(_), .. }
                        )
                    }) {
                        self.check_task_reviews(project, &rev.text, &a.text, ctx.profiles, requested)?;
                    }
                    for r in a.records.iter().filter(|_| !requested) {
                        if r.action == TaskAction::Update {
                            self.protect_task_choices(
                                r.before.as_deref().unwrap_or_default(),
                                r.after.as_deref().unwrap_or_default(),
                                actor,
                            )?;
                        }
                    }
                    self.protect_task_followups(project, &rev.text, &a.text)?;
                    // 완료 보관은 CLI 기록과 별도로 완료 근거·모델·머신을 보존한다.
                    if auto {
                        for r in a.records.iter_mut().filter(|r| r.action == TaskAction::Delete) {
                            let mut task = tasks::parse(&rev.text)
                                .into_iter()
                                .find(|t| t.title == r.title)
                                .ok_or_else(|| internal("완료 task가 없다"))?;
                            let id = task.id.clone().ok_or_else(|| internal("완료 보관에는 task ID가 필요하다"))?;
                            tasks::fill_agent(std::slice::from_mut(&mut task), &self.known_profiles(project));
                            let report = task.thread.as_ref().map(|t| format!("threads/{t}.md"));
                            let reason = if actor != "host" {
                                "사용자 완료 확인".to_string()
                            } else if task.done {
                                "완료 체크 [x]".to_string()
                            } else {
                                task.thread
                                    .as_ref()
                                    .and_then(|tid| {
                                        self.load(project, tid)
                                            .inspect_err(|error| {
                                                aaa_common::diagnostic::observe(
                                                    error,
                                                    "선택 자료를 읽지 못해 기존 fallback을 쓴다",
                                                )
                                            })
                                            .ok()
                                    })
                                    .map(|rec| {
                                        if rec.task_clean.merged_main.is_some() {
                                            "origin/main 병합"
                                        } else {
                                            "보고 [완료]"
                                        }
                                    })
                                    .unwrap_or("완료 판정")
                                    .to_string()
                            };
                            let marker = format!("<!-- aaa-task:{id} -->");
                            let mut history = self
                                .db
                                .task_log_list(project, None, u32::MAX, None)
                                .map_err(internal)?
                                .into_iter()
                                .filter(|h| {
                                    h.title == task.title
                                        || h.before.as_ref().is_some_and(|s| s.contains(&marker))
                                        || h.after.as_ref().is_some_and(|s| s.contains(&marker))
                                })
                                .collect::<Vec<_>>();
                            // 복원 뒤 다시 완료해도 이전 완료·결과와 보관 안의 유일한 이력을 남긴다.
                            if let Some(old) =
                                self.db.archive_list(project).map_err(internal)?.into_iter().find(|a| a.task_id == id)
                            {
                                for h in old.history {
                                    if !history.iter().any(|n| n.id == h.id && n.at_ms == h.at_ms) {
                                        history.push(h);
                                    }
                                }
                                history.push(aaa_proto::TaskLogEntry {
                                    id: 0,
                                    at_ms: old.completed_ms,
                                    actor: "host".into(),
                                    by: "host 완료 보관".into(),
                                    action: TaskAction::Completed,
                                    list: old.task.list,
                                    from_list: None,
                                    title: old.task.title,
                                    before: Some(old.body),
                                    after: None,
                                    thread: old.task.thread,
                                    restored_by: None,
                                });
                            }
                            self.db
                                .archive_save(
                                    project,
                                    &aaa_proto::ArchivedTask {
                                        task_id: id,
                                        task,
                                        body: r.before.clone().unwrap_or_default(),
                                        reason,
                                        report,
                                        completed_ms: aaa_common::util::now_ms(),
                                        restored: false,
                                        committed: false,
                                        removed_sha256: tasks::sha256(&a.text),
                                        history,
                                        started_ms: None,
                                    },
                                )
                                .map_err(internal)?;
                            r.action = TaskAction::Completed;
                        }
                    }
                    Ok(Edit::Write(a.text, a.records))
                }
                Err(Fail::Conflict { op, reason, title }) => {
                    conflict = Some((op, reason, title));
                    Ok(Edit::Keep(Vec::new()))
                }
                Err(Fail::Bad(m)) => Err(bad(m)),
            }
        });
        if let Some((key, _, _)) = &receipt
            && (matches!(&saved, Err(file_rev::SaveError::Edit(_))) || saved.as_ref().is_ok_and(|s| s.after.is_none()))
        {
            // 파일에 쓴 적이 없음을 확인했을 때만 자리를 풀어 준다.
            self.db.delete_meta(key).map_err(internal)?;
        }
        let saved = saved.map_err(|e| match e {
            file_rev::SaveError::Edit(e) => e,
            file_rev::SaveError::Io(e) => err(ErrorCode::Internal, format!("TASKS.md: {e}")),
        })?;
        let mut log_ids = Vec::new();
        let mut warnings = Vec::new();
        if let Some(after) = &saved.after {
            if let Some((key, model, title)) = receipt {
                let tasks = tasks::parse(&after.text);
                let long_id = tasks::find(&tasks, &title)
                    .and_then(|task| task.id.as_deref())
                    .ok_or_else(|| internal("카드에서 등록한 할 일 ID가 없다"))?;
                let task = self.db.task_short_id(project, long_id).map_err(internal)?;
                self.db.set_meta(&key, &task).map_err(internal)?;
                self.db.audit(
                    actor,
                    "implementation_task_added",
                    &format!("{project}/{} → {task} ({})", model.question, model.profile),
                );
            }
            if requested {
                self.record_requested_task_choices(
                    project,
                    &saved.before.text,
                    &after.text,
                    log_actor,
                    profile_thread,
                )?;
            } else {
                // 사용자의 칸 편집은 기다리는 예약도 옮긴다(예약 문은 task_edit가 쥐었다). 원문 저장·내부 쓰기는 아니다
                let refresh_choices = crate::task_queue::refreshable_choice_edit(actor, ops);
                self.record_task_choices(project, &saved.before.text, &after.text, actor, refresh_choices)?;
            }
            if refresh_content {
                self.refresh_task_content(project, &saved.before.text, &after.text, log_actor)?;
            }
            if auto {
                self.archive_recover(project)?;
            }
            // 할 일 사건보다 먼저 예약도 끝낸다. 응답·다른 기기의 다음 board가 같은 상태를 본다.
            self.retire_task_queue(project, Some(&saved.before.text), &after.text)?;
            let now = aaa_common::util::now_ms();
            // ticker가 아직 못 본 직접 편집이 이 쓰기에 묻히지 않게 먼저 「파일 직접」으로 적는다
            let unseen = self
                .tasks_seen
                .lock()
                .unwrap()
                .get(project)
                .filter(|seen| seen.sha256 != saved.before.sha256)
                .map(|seen| task_edit::diff(&seen.text, &saved.before.text))
                .unwrap_or_default();
            for r in &unseen {
                if let Err(e) = self.db.task_log_add(project, now, FILE_ACTOR, r) {
                    tracing::warn!(error = %e, "할 일 기록 실패");
                }
            }
            for r in &saved.out {
                match self.db.task_log_add(project, now, log_actor, r) {
                    Ok(id) => {
                        log_ids.push(id);
                        if r.action == TaskAction::Update
                            && let (Some(before), Some(after)) = (&r.before, &r.after)
                            && let Some((old, new)) = task_edit::note_loss(before, after)
                        {
                            warnings.push(format!("「{}」 메모 {old}줄→{new}줄: 기존 줄이 빠지거나 바뀌었다. 변경 전 원문: aaa --json task log (기록 #{id}, before)", r.title));
                        }
                    }
                    Err(e) => tracing::warn!(error = %e, "할 일 기록 실패"),
                }
            }
            // 자기 쓰기를 다음 tick이 「파일 직접」으로 적지 않게 기억을 새 판으로 둔다. 크기·mtime은 비워 다음 tick이 다시 재게 한다
            // (rename과 이 기억 사이에 끼어든 직접 편집은 내용 hash가 달라 그대로 잡힌다)
            // 기억이 아직 없으면(host가 뜬 뒤 첫 tick 전) 새 판으로 심는다: 쓰기 전에 읽은 `tasks`가 옛 글을 심지 못하게
            let mut seen = self.tasks_seen.lock().unwrap();
            let seen = seen.entry(project.to_string()).or_insert_with(|| TasksSeen {
                len: u64::MAX,
                mtime: None,
                sha256: String::new(),
                text: String::new(),
            });
            (seen.len, seen.mtime, seen.sha256, seen.text) = (u64::MAX, None, after.sha256.clone(), after.text.clone());
            drop(guard);
            aaa_common::diagnostic::ignored(
                self.send_task_event((project.to_string(), after.sha256.clone())),
                "수신자가 끝난 뒤에도 현재 작업은 마친다",
            );
            self.tick_wake.notify_one();
            self.db.audit(
                actor,
                if requested {
                    "task_choices_user_request"
                } else if auto {
                    "task_auto_clean"
                } else {
                    "task_edit"
                },
                &format!(
                    "{project} ops={} sha={}→{}{}",
                    ops.len(),
                    saved.before.sha256,
                    after.sha256,
                    user_request.map(|r| format!(" 사용자 지시: {r}")).unwrap_or_default()
                ),
            );
        } else {
            drop(guard);
        }
        let receipt = TaskEditReceipt {
            saved: saved.after.is_some(),
            sha256: saved.after.as_ref().unwrap_or(&saved.before).sha256.clone(),
            changes: saved
                .out
                .iter()
                .map(|r| TaskEditChange {
                    action: r.action,
                    list: r.list.clone(),
                    title: r.title.clone(),
                    id: match r.action {
                        TaskAction::Add
                        | TaskAction::Update
                        | TaskAction::Delete
                        | TaskAction::Move
                        | TaskAction::Restore
                        | TaskAction::Completed => r.after.as_ref().or(r.before.as_ref()).and_then(|block| {
                            let first = block.lines().next().filter(|line| tasks::is_task(line))?;
                            crate::task_queue::split_id(first).1.map(str::to_string)
                        }),
                        _ => None,
                    },
                })
                .collect(),
            details_omitted: false,
        };
        Ok(TaskWriteResult { conflict, log_ids, receipt, warnings })
    }

    /// 할 일 기록(최신부터). `by`를 보이는 이름으로 바꾼다
    pub(crate) fn task_log(
        &self,
        project: &str,
        before: Option<i64>,
        limit: Option<u32>,
        filter: Option<TaskLogFilter>,
        task: Option<&str>,
    ) -> Result<FrontResponse, ErrorBody> {
        self.task_log_search(project, before, limit, filter, task, None)
    }

    pub(crate) fn task_log_search(
        &self,
        project: &str,
        before: Option<i64>,
        limit: Option<u32>,
        filter: Option<TaskLogFilter>,
        task: Option<&str>,
        search: Option<&aaa_proto::TaskHistorySearch>,
    ) -> Result<FrontResponse, ErrorBody> {
        self.project_dir(project)?;
        let limit = limit.unwrap_or(50).clamp(1, 500) as usize;
        let selector = task.map(|s| self.task_selector(project, s)).transpose()?;
        let marker = selector.as_ref().map(|want| format!("<!-- aaa-task:{want} -->"));
        let mut cursor = before;
        let mut entries = Vec::new();
        let mut bytes = 0;
        let mut next = None;
        // 검색 결과를 자른 뒤 다음 커서를 정한다. 일치하지 않는 앞 페이지가 뒤 결과를 숨기지 않는다.
        'scan: loop {
            let batch = self.db.task_log_list(project, cursor, 100, filter).map_err(internal)?;
            if batch.is_empty() {
                break;
            }
            cursor = batch.last().map(|e| e.id);
            for e in batch {
                if let Some(want) = &selector
                    && !e.title.eq_ignore_ascii_case(want)
                    && !e.before.iter().chain(e.after.iter()).any(|body| body.contains(marker.as_ref().unwrap()))
                {
                    continue;
                }
                let matches = if let Some(search) = search {
                    let mut tasks: Vec<_> =
                        e.before.iter().chain(e.after.iter()).flat_map(|body| tasks::parse(body)).collect();
                    for task in &mut tasks {
                        if let Some(id) = &task.id {
                            task.short_id = Some(self.db.task_short_id(project, id).map_err(internal)?);
                        }
                    }
                    tasks.iter().any(|task| crate::task_queue::history_matches(task, Some(search)))
                        || (tasks.is_empty()
                            && search.repo.is_none()
                            && e.title.to_lowercase().contains(&search.query.trim().to_lowercase()))
                } else {
                    true
                };
                if !matches {
                    continue;
                }
                let size = serde_json::to_vec(&e).map_err(internal)?.len();
                if entries.len() >= limit
                    || (!entries.is_empty() && bytes + size > crate::task_queue::HISTORY_PAGE_BYTES)
                {
                    next = entries.last().map(|r: &aaa_proto::TaskLogEntry| r.id);
                    break 'scan;
                }
                if size > crate::task_queue::HISTORY_PAGE_BYTES {
                    return Err(err(ErrorCode::TooLarge, format!("기록 {} 한 건이 페이지 상한을 넘는다", e.id)));
                }
                bytes += size;
                entries.push(e);
            }
        }
        let devices = self.db.devices().unwrap_or_default();
        for e in &mut entries {
            e.by = task_actor_label(&e.actor, &devices);
        }
        let repos = if search.is_some() {
            let past = self.db.task_log_list(project, None, u32::MAX, None).map_err(internal)?;
            let tasks: Vec<_> = past
                .iter()
                .flat_map(|e| e.before.iter().chain(e.after.iter()))
                .flat_map(|body| tasks::parse(body))
                .collect();
            crate::task_queue::history_repos(tasks.iter())
        } else {
            Vec::new()
        };
        Ok(FrontResponse::TaskLog { entries, next, repos })
    }

    pub(crate) fn task_log_prune(
        &self,
        project: &str,
        before_ms: u64,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        self.project_dir(project)?;
        self.task_writer(project, actor)?;
        let n = self.db.task_log_prune(project, before_ms).map_err(|e| err(ErrorCode::Internal, e.to_string()))?;
        self.db.audit(actor, "task_log_prune", &format!("{project} before={before_ms} n={n}"));
        self.task_log(project, None, None, None, None)
    }

    /// ticker: TASKS.md의 (크기, mtime)이 기억과 다르면 내용 hash를 다시 재고, 바뀌었으면 `tasks` 사건을 낸다(파일 감시는 두지
    /// 않는다). 처음 보는 프로젝트는 기억만 한다.
    /// 파일 직접 편집(사람·agent가 파일을 고침)은 task마다의 차이를 「파일 직접」으로 기록한다(t-0469 §2.3). host가 쓴 판은 쓰기가
    /// 기억을 새 판으로 두므로 여기서 다시 적지 않는다: 그래서 쓰기와 같은 파일 lock 안에서 본다.
    pub(crate) fn tasks_pass(&self, project: &str, dir: &Path) {
        let path = dir.join("TASKS.md");
        let lock = self.file_locks.of(&path);
        let _guard = lock.lock().unwrap();
        // tick이 목록을 받은 뒤 프로젝트가 삭제될 수 있다. 삭제와 같은 파일 lock 아래서
        // 생존을 확인해, 사라진 폴더를 빈 TASKS.md로 기억하거나 변경 기록을 되살리지 않는다.
        if !dir.join("PROJECT.md").is_file() {
            return;
        }
        let stamp = file_stamp(&path);
        let mut seen = self.tasks_seen.lock().unwrap();
        let Some(old) = seen.get_mut(project) else {
            seen.insert(project.to_string(), tasks_file(dir).1);
            return;
        };
        let mut changed = false;
        let mut edits = Vec::new();
        if (old.len, old.mtime) != stamp {
            let now = tasks_file(dir).1;
            if now.sha256 != old.sha256 {
                changed = true;
                edits = task_edit::diff(&old.text, &now.text);
            }
            (old.len, old.mtime, old.sha256, old.text) = (now.len, now.mtime, now.sha256, now.text);
        }
        let sha256 = old.sha256.clone();
        drop(seen);
        let now = aaa_common::util::now_ms();
        for r in &edits {
            if let Err(e) = self.db.task_log_add(project, now, FILE_ACTOR, r) {
                tracing::warn!(error = %e, "할 일 기록 실패");
            }
        }
        if changed {
            aaa_common::diagnostic::ignored(
                self.send_task_event((project.to_string(), sha256)),
                "수신자가 끝난 뒤에도 현재 작업은 마친다",
            );
        }
    }

    /// coordinator용 요약. herdr-projects `context`처럼 처리 안 한 inbox 항목을 보이고, `peek`이 아니면 「봤다」로 표시한다
    /// (본 항목은 다음 nudge에 다시 나오지 않는다).
    pub(crate) async fn context(self: &Arc<Self>, project: &str, peek: bool) -> Result<ProjectContext, ErrorBody> {
        let dir = self.project_dir(project)?;
        let mut tasks = self.task_board(project)?.tasks;
        tasks::fill_agent(&mut tasks, &self.known_profiles(project));
        self.fill_attention(project, &mut tasks);
        // 기획 대화 thread는 사용자와의 대화라 coordinator가 맡지 않는다
        let mut threads: Vec<_> =
            self.unfinished_threads_of(project)?.into_iter().filter(|t| t.design.is_none()).collect();
        for t in &mut threads {
            t.next = self.next_lines(&dir, &t.next, &t.id);
        }
        let page = self.inbox(project, false, peek)?;
        Ok(ProjectContext {
            auto_mode_exceptions: aaa_proto::AUTO_MODE_EXCEPTIONS.into(),
            post_warnings: self.post_warnings(project)?,
            project: project.to_string(),
            path: dir.display().to_string(),
            start_threads: self.safety(project).start_threads,
            tasks,
            threads,
            assignable: self.assignable(project).await,
            inbox_open: page.items.len() as u32 + page.omitted_open,
            inbox: page.items,
            web_url: self.public_origin(),
        })
    }
}

/// 파일 직접 편집 기록의 actor
const FILE_ACTOR: &str = "file";

/// 기록 actor → 보이는 이름: 기기 이름·coordinator·터미널·파일 직접·host 자동 정리
fn task_actor_label(actor: &str, devices: &[crate::db::DeviceRow]) -> String {
    if let Some((by, reason)) = actor.split_once(" (사용자 지시: ") {
        return format!(
            "{}가 사용자 지시로 변경: {}",
            task_actor_label(by, devices),
            reason.strip_suffix(')').unwrap_or(reason)
        );
    }
    if actor == FILE_ACTOR {
        return "파일 직접".into();
    }
    if actor == "host" {
        return "host 자동 정리".into();
    }
    if let Some(id) = actor.strip_prefix("device:") {
        return devices.iter().find(|d| d.id == id).map_or_else(|| format!("기기 {id}"), |d| d.label.clone());
    }
    if actor.starts_with("coordinator:") {
        return "coordinator".into();
    }
    if actor.starts_with("local:") || actor.starts_with("person:") {
        return "터미널".into();
    }
    actor.to_string()
}

/// ticker가 기억하는 TASKS.md 상태
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TasksSeen {
    len: u64,
    mtime: Option<std::time::SystemTime>,
    sha256: String,
    /// 마지막으로 본 글(파일 직접 편집의 차이를 task마다 적는다)
    text: String,
}

fn file_stamp(path: &Path) -> (u64, Option<std::time::SystemTime>) {
    match std::fs::metadata(path) {
        Ok(m) => (
            m.len(),
            m.modified()
                .inspect_err(|error| {
                    aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                })
                .ok(),
        ),
        Err(source_error) => {
            aaa_common::diagnostic::observe(&source_error, "오류 뒤 기존 복구·거부 분기를 따른다");
            (0, None)
        }
    }
}

/// TASKS.md 글과 그 상태. 크기·mtime을 먼저 읽는다: 그사이 바뀌면 다음 tick이 다시 잰다(없으면 빈 글)
fn tasks_file(dir: &Path) -> (String, TasksSeen) {
    let path = dir.join("TASKS.md");
    let (len, mtime) = file_stamp(&path);
    let bytes = std::fs::read(&path)
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 파일을 읽지 못해 기본값을 쓴다"))
        .unwrap_or_default();
    let sha256 = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&bytes));
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (text.clone(), TasksSeen { len, mtime, sha256, text })
}

/// 첫 페이지를 낸 할 일 보드(이어지는 페이지를 같은 판에서 자른다)
#[derive(Clone)]
pub(crate) struct BoardPages {
    revision: String,
    json: Arc<str>,
    /// 그때의 할 일 사건 세대(`send_task_event`)
    generation: u64,
    /// 그때의 TASKS.md 내용 sha256
    tasks_sha256: String,
}

/// 할 일 쓰기 충돌: 동작 차례, 까닭, 대상 제목(없으면 빈 글)
pub(crate) type WriteConflict = (usize, String, String);
