//! host 예약. Markdown은 내용, SQLite는 승인판·차례·기동 의도의 정본이다.
use crate::orch::{StartArgs, internal};
use crate::{Host, err, file_rev, tasks};
use aaa_proto::{
    ErrorBody, ErrorCode, FrontResponse, QueueOp, QueueState as S, TaskAnchor, TaskOp, TaskReservation, TaskView,
    ThreadStatus,
};
use std::sync::Arc;

pub(crate) fn split_id(text: &str) -> (&str, Option<&str>) {
    if let Some((body, tail)) = text.trim_end().rsplit_once(" <!-- aaa-task:")
        && let Some(id) = tail.strip_suffix(" -->")
        && id.len() == 26
        && id.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return (body, Some(id));
    }
    (text, None)
}
pub(crate) fn id_suffix(id: Option<&str>) -> String {
    id.map(|id| format!(" <!-- aaa-task:{id} -->")).unwrap_or_default()
}
pub(crate) fn identify(text: &str) -> Result<String, ErrorBody> {
    let mut ids = std::collections::HashSet::new();
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        if !tasks::is_task(line) {
            out.push_str(line);
            continue;
        }
        if let Some(id) = split_id(line).1 {
            if !ids.insert(id.to_string()) {
                return Err(err(ErrorCode::BadRequest, "중복 task ID"));
            }
            out.push_str(line);
        } else {
            let body = line.trim_end_matches(['\r', '\n']);
            let id = aaa_common::util::new_id();
            ids.insert(id.clone());
            out.push_str(body);
            out.push_str(&id_suffix(Some(&id)));
            out.push_str(&line[body.len()..]);
        }
    }
    Ok(out)
}
/// 앞 할 일이 완료 없이 지워진 예약의 까닭 끝말. 되살리거나 끝내면 다시 판정한다.
const AFTER_MISSING: &str = "이 활성 목록과 완료 보관에 없다 · 예약 갱신 필요";
fn judged(r: &TaskReservation) -> bool {
    r.state == S::Queued || (r.state == S::Check && r.reason.ends_with(AFTER_MISSING))
}

fn at(t: &TaskView) -> TaskAnchor {
    TaskAnchor { list: t.list.clone(), title: t.title.clone(), block_sha256: t.block_sha256.clone(), line: t.line }
}

fn choices_changed(old: &TaskView, new: &TaskView) -> bool {
    old.owner != new.owner || old.review != new.review
}

/// 사용자가 직접 고친 편집(웹 기기, aaa 세션 밖 CLI). coordinator 일반 편집·파일 직접 수정은 아니다.
fn user_actor(actor: &str) -> bool {
    actor.starts_with("device:") || actor.starts_with("local:") && !crate::front::in_session(actor)
}

/// 사용자가 칸 편집으로 고친 담당·모델·머신: 기다리는 예약도 그 값으로 바뀐다(`record_task_choices`). 기동 선점과 직렬화한다.
/// 원문 저장은 무엇이 바뀌었는지 칸으로 알 수 없고, 검수·저장소는 예약 확인(저장소 등록 등)을 다시 거치므로 예전처럼 예약 갱신을 거친다.
pub(crate) fn refreshable_choice_edit(actor: &str, ops: &[TaskOp]) -> bool {
    user_actor(actor)
        && ops.iter().all(|op| match op {
            TaskOp::RawSave { .. } => false,
            TaskOp::Update { review, repo, .. } => review.is_none() && repo.is_none(),
            _ => true,
        })
        && ops.iter().any(|op| {
            matches!(
                op,
                TaskOp::Update { owner: Some(_), .. }
                    | TaskOp::Update { profile: Some(_), .. }
                    | TaskOp::Update { machine: Some(_), .. }
            )
        })
}

pub(crate) fn refreshable_content_edit(actor: &str, ops: &[TaskOp]) -> bool {
    (user_actor(actor) || actor.starts_with("coordinator:"))
        && ops.iter().any(|op| {
            matches!(
                op,
                TaskOp::AppendNotes { .. }
                    | TaskOp::Update { title: Some(_), .. }
                    | TaskOp::Update { notes: Some(_), .. }
            )
        })
}

pub(crate) struct TaskContentEdit<'a> {
    pub(crate) before: &'a TaskView,
    pub(crate) after: &'a TaskView,
}

impl TaskContentEdit<'_> {
    pub(crate) fn matches(&self, id: &str, block: &str) -> bool {
        self.before.id.as_deref() == Some(id) && self.before.block_sha256 == block
    }
}

fn update_review_pin(pin: &mut Option<aaa_proto::TaskReview>, old: &TaskView, new: &TaskView) {
    if old.review == new.review {
        return;
    }
    let before = old.review.clone().unwrap_or_default();
    let after = new.review.clone().unwrap_or_default();
    let mut choice = pin.take().unwrap_or_default();
    if before.profile != after.profile {
        choice.profile = after.profile;
    }
    if before.account != after.account {
        choice.account = after.account;
    }
    *pin = (choice.profile.is_some() || choice.account.is_some()).then_some(choice);
}

fn empty_ctx() -> crate::task_edit::Ctx<'static> {
    crate::task_edit::Ctx {
        owner_ok: &|_, _| Ok(()),
        profiles: &[],
        repo_ok: &|s| Ok(s.into()),
        removed: &|_| Err("삭제 복원 경로가 아니다".into()),
    }
}

pub(crate) fn model_selection(host: &Host, profile: &str) -> Result<(String, String, String), ErrorBody> {
    let FrontResponse::ProfileResolved { profile: p } = host.profile_resolve(Some(profile))? else {
        return Err(internal("모델 해석 응답이 아니다"));
    };
    let revision =
        tasks::sha256(&serde_json::to_string(&(&p.harness, &p.model, &p.effort, &p.args)).map_err(internal)?);
    Ok((p.model.unwrap_or_default(), p.effort.unwrap_or_default(), revision))
}

impl Host {
    pub(crate) fn check_task_reviews(
        &self,
        project: &str,
        before: &str,
        after: &str,
        profiles: &[String],
        keep_reservation_profile: bool,
    ) -> Result<(), ErrorBody> {
        let before = tasks::parse(before);
        let default = self.default_thread_profile(project);
        let pending =
            if keep_reservation_profile { self.db.queue_list(project).map_err(internal)? } else { Vec::new() };
        let implementation =
            |task: &TaskView| tasks::agent_parts(task.owner.as_deref(), profiles).and_then(|(profile, _)| profile);
        let effective_profile = |task: &TaskView, reserved: Option<&str>| {
            task.review
                .as_ref()
                .and_then(|r| r.profile.clone())
                .or_else(|| reserved.map(str::to_string))
                .or_else(|| implementation(task))
                .unwrap_or_else(|| default.clone())
        };
        let mut accounts = None;
        for task in tasks::parse(after) {
            let Some(review) = &task.review else { continue };
            let old = before.iter().find(|old| match &old.id {
                Some(id) => task.id.as_ref() == Some(id),
                None => task.title == old.title,
            });
            let previous = old.and_then(|t| t.review.as_ref());
            let profile_changed =
                review.profile.is_some() && previous.and_then(|r| r.profile.as_ref()) != review.profile.as_ref();
            let old_reserved = pending
                .iter()
                .find(|q| task.id.as_ref() == Some(&q.task_id) && matches!(q.state, S::Queued | S::Check))
                .map(|q| q.profile.as_str());
            let reserved = old_reserved.filter(|_| old.and_then(implementation) == implementation(&task));
            let name = effective_profile(&task, reserved);
            let account = review.account.as_ref().filter(|account| {
                previous.and_then(|r| r.account.as_ref()) != Some(*account)
                    || old.is_some_and(|old| effective_profile(old, old_reserved) != name)
            });
            if profile_changed || account.is_some() {
                let profile = self.configured_review_profile(project, &name)?;
                if let Some(account) = account {
                    let registered = match &accounts {
                        Some(list) => list,
                        None => accounts.insert(self.accounts.list()?),
                    };
                    if !registered.iter().any(|a| a.name == *account && a.harness == profile.harness) {
                        return Err(err(ErrorCode::BadRequest, "검수 모델과 맞는 등록 계정을 지정한다"));
                    }
                }
            }
        }
        Ok(())
    }

    /// 명시한 사용자 지시 없는 coordinator 편집은 선택 보호를 따른다. API 원문 쓰기도 같은 정책이다.
    pub(crate) fn protect_task_choices(&self, before: &str, after: &str, actor: &str) -> Result<(), ErrorBody> {
        if !actor.starts_with("coordinator:") {
            return Ok(());
        }
        let profiles: Vec<String> = self.projects().iter().flat_map(|p| self.known_profiles(&p.name)).collect();
        let newer = tasks::parse(after);
        let mut approved = Vec::new();
        for project in self.projects() {
            approved.extend(self.db.queue_list(&project.name).map_err(internal)?);
        }
        for old in tasks::parse(before) {
            let new = newer.iter().find(|t| match &old.id {
                Some(id) => t.id.as_ref() == Some(id),
                None => t.title == old.title,
            });
            let Some(new) = new.or_else(|| (newer.len() == 1).then(|| &newer[0])) else {
                continue;
            };
            // 빈 칸으로 승인한 기본 모델·자동 머신도 예약 뒤에는 고정 선택이다.
            if choices_changed(&old, new)
                && approved.iter().any(|q| {
                    old.id.as_ref() == Some(&q.task_id)
                        && matches!(q.state, S::Queued | S::Check | S::Starting | S::Running)
                })
            {
                return Err(err(
                    ErrorCode::Forbidden,
                    "예약에서 승인한 모델·머신은 사용자가 웹이나 aaa 밖 CLI에서 직접 바꾸거나, coordinator가 --user-request로 사용자 지시 근거를 남겨 바꾼다. 검수 모델·계정도 같은 절차로 바꾼다",
                ));
            }
            let (op, om) = tasks::agent_parts(old.owner.as_deref(), &profiles).unwrap_or_default();
            let (np, nm) = tasks::agent_parts(new.owner.as_deref(), &profiles).unwrap_or_default();
            if (op.is_some() && op != np) || (om.is_some() && om != nm) {
                return Err(err(
                    ErrorCode::Forbidden,
                    "정해진 모델·머신은 사용자가 웹이나 aaa 밖 CLI에서 직접 바꾸거나, coordinator가 --user-request로 사용자 지시 근거를 남겨 바꾼다",
                ));
            }
            if let Some(review) = &old.review
                && (review
                    .profile
                    .as_ref()
                    .is_some_and(|p| new.review.as_ref().and_then(|r| r.profile.as_ref()) != Some(p))
                    || review
                        .account
                        .as_ref()
                        .is_some_and(|a| new.review.as_ref().and_then(|r| r.account.as_ref()) != Some(a)))
            {
                return Err(err(
                    ErrorCode::Forbidden,
                    "정해진 검수 설정은 사용자가 직접 바꾸거나, coordinator가 --user-request로 사용자 지시 근거를 남겨 바꾼다",
                ));
            }
        }
        Ok(())
    }

    /// 사용자 지시는 선택 칸만 바꾼다. 다른 내용이 이미 바뀐 예약을 함께 승인하지 않는다.
    pub(crate) fn check_requested_task_choices(
        &self,
        project: &str,
        before: &str,
        after: &str,
        profile_thread: Option<&str>,
    ) -> Result<(), ErrorBody> {
        let new = tasks::parse(after);
        let rows = self.db.queue_list(project).map_err(internal)?;
        for old in tasks::parse(before) {
            let Some(t) = new.iter().find(|t| t.id == old.id) else { continue };
            if !(choices_changed(&old, t) || profile_thread.is_some() && t.thread != old.thread) {
                continue;
            }
            let Some(q) = rows.iter().find(|q| old.id.as_ref() == Some(&q.task_id)) else { continue };
            if profile_thread.is_some() && q.thread.as_deref() == profile_thread {
                continue;
            }
            if matches!(q.state, S::Starting | S::Running) || (q.state == S::Check && q.thread.is_some()) {
                return Err(err(
                    ErrorCode::Conflict,
                    "이미 기동한 예약의 선택은 바꾸지 않는다. thread 상태를 먼저 확인한다",
                ));
            }
            if matches!(q.state, S::Queued | S::Check) && old.block_sha256 != q.approved_block {
                return Err(err(
                    ErrorCode::Conflict,
                    "예약의 다른 내용이 바뀌었다. 내용을 확인해 먼저 예약을 갱신한다",
                ));
            }
        }
        Ok(())
    }

    /// 명시한 사용자 지시를 선택 출처로 남기고, 미기동 예약의 순서·생성 시각을 유지해 실행값을 갱신한다.
    pub(crate) fn record_requested_task_choices(
        &self,
        project: &str,
        before: &str,
        after: &str,
        actor: &str,
        profile_thread: Option<&str>,
    ) -> Result<(), ErrorBody> {
        let mut old = tasks::parse(before);
        tasks::fill_agent(&mut old, &self.known_profiles(project));
        let mut new = tasks::parse(after);
        tasks::fill_agent(&mut new, &self.known_profiles(project));
        self.db
            .queue_change(project, actor, |rows| {
                for q in rows {
                    let restarting = profile_thread.is_some() && q.thread.as_deref() == profile_thread;
                    let a = old.iter().find(|t| t.id.as_ref() == Some(&q.task_id));
                    let b = new.iter().find(|t| t.id.as_ref() == Some(&q.task_id));
                    if let (Some(a), Some(b)) = (a, b)
                        && (choices_changed(a, b) || (restarting && a.thread != b.thread))
                    {
                        let pending = matches!(q.state, S::Queued | S::Check) && !restarting;
                        let now = aaa_common::util::now_ms();
                        if a.owner != b.owner {
                            q.selection.owner.clone_from(&b.owner);
                            q.selection.machine.clone_from(&b.machine);
                            // 머신만 바꿀 때는 예약 당시 해석한 기본 모델과 설정 판을 유지한다.
                            if a.profile != b.profile {
                                let profile = b.profile.clone().unwrap_or_else(|| self.default_thread_profile(project));
                                if pending || restarting {
                                    let (model, effort, revision) = model_selection(self, &profile)
                                        .map_err(|e| std::io::Error::other(e.message))?;
                                    q.model = model;
                                    q.effort = effort;
                                    q.profile_revision = revision;
                                    q.profile.clone_from(&profile);
                                }
                                q.selection.profile = profile;
                            } else if pending {
                                q.selection.profile.clone_from(&q.profile);
                            }
                            if pending {
                                q.machine.clone_from(&b.machine);
                            }
                        }
                        update_review_pin(&mut q.selection.review, a, b);
                        q.selection.actor = actor.into();
                        q.selection.at_ms = now;
                        if restarting {
                            if let Some(thread) = &b.thread {
                                q.thread = Some(thread.clone());
                            }
                            q.task = b.clone();
                            q.approved_block.clone_from(&b.block_sha256);
                        }
                        if pending {
                            q.task = b.clone();
                            q.approved_block = b.block_sha256.clone();
                            q.state = S::Queued;
                            q.reason = if a.review != b.review {
                                "사용자 지시로 검수 설정 변경 · 자리 대기"
                            } else {
                                "사용자 지시로 모델·머신 변경 · 자리 대기"
                            }
                            .into();
                        }
                        q.updated_ms = now;
                    }
                }
                Ok(())
            })
            .map_err(internal)
    }

    /// 일반 사용자 API의 선택 변경을 새 출처로 인정한다. 파일 직접 수정·coordinator 일반 편집은 근거가 아니다.
    /// 사용자가 직접 고친 칸(모델·머신·검수·저장소)은 아직 기동하지 않은 예약의 실행값도 바꾼다(t-3208): 차례·생성 시각·
    /// 앞 할 일·지정 계정을 그대로 두고 새 승인판으로 자리를 기다린다. 편집 직전 판이 승인판과 같을 때만 옮긴다.
    /// 다른 내용이 이미 바뀐 예약(파일 직접 수정 등)이나 새 모델을 풀 수 없으면 예전처럼 다음 순회가 「확인 필요」로 둔다.
    /// `refresh`는 이 쓰기가 사용자의 칸 편집인가(`refreshable_choice_edit`, 호출자가 예약 문을 쥐고 있다)다.
    pub(crate) fn record_task_choices(
        &self,
        project: &str,
        before: &str,
        after: &str,
        actor: &str,
        refresh: bool,
    ) -> Result<(), ErrorBody> {
        if actor == "host" || actor.starts_with("coordinator:") {
            return Ok(());
        }
        let profiles = self.known_profiles(project);
        let mut old = tasks::parse(before);
        tasks::fill_agent(&mut old, &profiles);
        let mut new = tasks::parse(after);
        tasks::fill_agent(&mut new, &profiles);
        // 지정 계정은 바꾸지 않는다: 새 모델의 harness와 다르면 옮기지 않고 예약 갱신에서 계정을 다시 고르게 둔다
        let account_harness: std::collections::HashMap<String, String> = if refresh {
            self.accounts.list()?.into_iter().map(|a| (a.name, a.harness)).collect()
        } else {
            Default::default()
        };
        let refreshed = self
            .db
            .queue_change(project, actor, |rows| {
                let mut refreshed = Vec::new();
                for q in rows {
                    let a = old.iter().find(|t| t.id.as_ref() == Some(&q.task_id));
                    let b = new.iter().find(|t| t.id.as_ref() == Some(&q.task_id));
                    let (Some(a), Some(b)) = (a, b) else { continue };
                    let chosen = choices_changed(a, b);
                    if !chosen {
                        continue;
                    }
                    let now = aaa_common::util::now_ms();
                    if chosen {
                        if a.owner != b.owner {
                            q.selection.owner.clone_from(&b.owner);
                            q.selection.profile =
                                b.profile.clone().unwrap_or_else(|| self.default_thread_profile(project));
                            q.selection.machine.clone_from(&b.machine);
                        }
                        update_review_pin(&mut q.selection.review, a, b);
                        q.selection.actor = actor.into();
                        q.selection.at_ms = now;
                    }
                    let pending =
                        matches!(q.state, S::Queued | S::Check) && q.launch_id.is_none() && q.thread.is_none();
                    // 사람·me에게 넘긴 할 일은 agent 예약으로 옮기지 않는다(미할당은 기본 모델로 시작한다)
                    let agent = b.owner.is_none() || b.profile.is_some() || b.machine.is_some();
                    if !(refresh && pending && agent && a.block_sha256 == q.approved_block)
                        || b.done
                        // 예약할 때와 같은 조건(형식 문제 없음·설명 메모·저장소)이 아니면 예약 갱신에서 다시 확인한다
                        || !b.problems.is_empty()
                        || b.notes.is_empty()
                        || a.repo != b.repo
                        || a.review != b.review
                        || b.repo.is_none()
                        || b.thread.is_some()
                        || old.iter().filter(|t| t.id == b.id).count() != 1
                        || new.iter().filter(|t| t.id == b.id).count() != 1
                    {
                        continue;
                    }
                    // 머신만 바꿀 때는 예약 때 고정한 모델과 설정 판을 유지한다(사용자 지시 편집과 같다).
                    let model = if a.owner != b.owner && a.profile != b.profile {
                        let profile = b.profile.clone().unwrap_or_else(|| self.default_thread_profile(project));
                        let harness = match self.profile_resolve(Some(&profile)) {
                            Ok(FrontResponse::ProfileResolved { profile: p }) => p.harness,
                            _ => continue,
                        };
                        if q.account.as_ref().is_some_and(|name| account_harness.get(name) != Some(&harness)) {
                            continue;
                        }
                        match model_selection(self, &profile) {
                            Ok(m) => Some((profile, m)),
                            Err(_) => continue,
                        }
                    } else {
                        None
                    };
                    if let Some((profile, (model, effort, revision))) = model {
                        q.profile = profile;
                        q.model = model;
                        q.effort = effort;
                        q.profile_revision = revision;
                    }
                    if a.owner != b.owner {
                        q.selection.profile.clone_from(&q.profile);
                        q.machine.clone_from(&b.machine);
                    }
                    q.task = b.clone();
                    q.approved_block.clone_from(&b.block_sha256);
                    q.state = S::Queued;
                    q.reason = "모델·머신 등 변경 반영 · 자리 대기".into();
                    q.updated_ms = now;
                    refreshed.push((q.task_id.clone(), a.block_sha256.clone(), b.block_sha256.clone()));
                }
                Ok(refreshed)
            })
            .map_err(internal)?;
        for (id, before, after) in &refreshed {
            self.db.audit(actor, "task_reservation_choice_refresh", &format!("{project}/{id} {before}→{after}"));
        }
        if !refreshed.is_empty() {
            self.queue_changed(project);
        }
        Ok(())
    }

    /// 내용은 그대로 두고 식별 주석만 이행한다. 파일 잠금 안의 최신 판에 적용해 동시 첫 조회도 안전하다.
    pub(crate) fn task_identify(&self, project: &str) -> Result<(), ErrorBody> {
        let dir = self.project_dir(project)?;
        let path = dir.join("TASKS.md");
        let lock = self.file_locks.of(&path);
        let _guard = lock.lock().unwrap();
        let saved = file_rev::save(&path, |rev| {
            let text = identify(&rev.text)?;
            if text == rev.text { Ok(file_rev::Edit::Keep(())) } else { Ok(file_rev::Edit::Write(text, ())) }
        })
        .map_err(|e| match e {
            file_rev::SaveError::Edit(e) => e,
            file_rev::SaveError::Io(e) => internal(e),
        })?;
        let mut tasks = tasks::parse(saved.after.as_ref().unwrap_or(&saved.before).text.as_str());
        self.fill_task_ids(project, &mut tasks)?;
        if let Some(after) = saved.after {
            self.task_identity_seen(project, &saved.before.sha256, &after);
            self.db.audit("host", "task_identity_migrate", project);
            aaa_common::diagnostic::ignored(
                self.send_task_event((project.to_string(), after.sha256)),
                "수신자가 끝난 뒤에도 현재 작업은 마친다",
            );
            self.tick_wake.notify_one();
        }
        Ok(())
    }

    pub(crate) async fn task_queue(
        self: &Arc<Self>,
        project: &str,
        action: QueueOp,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        self.project_dir(project)?;
        if matches!(action, QueueOp::List) {
            return Ok(FrontResponse::TaskQueue { entries: self.db.queue_list(project).map_err(internal)? });
        }
        let by = self.task_writer(project, actor)?;
        self.task_identify(project)?;
        let action = match action {
            QueueOp::Cancel { task_id } => QueueOp::Cancel { task_id: self.task_selector(project, &task_id)? },
            QueueOp::Move { task_id, position } => {
                QueueOp::Move { task_id: self.task_selector(project, &task_id)?, position }
            }
            other => other,
        };
        self.check_active(project)?;
        let _gate = self.queue_gate.lock().await;
        let row = match action {
            QueueOp::List => unreachable!(),
            QueueOp::Reserve {
                task,
                block,
                profile,
                profile_revision: approved_profile,
                account,
                after,
                after_all,
            } => {
                let listed = self.task_list(project)?;
                let old = tasks::find(&listed, &task)
                    .or_else(|| listed.iter().find(|t| t.id.as_deref() == Some(&task)))
                    .ok_or_else(|| err(ErrorCode::NotFound, "task가 없다"))?;
                let explicit_all = after_all.is_some();
                let mut dependencies = Vec::new();
                for value in after_all.unwrap_or_else(|| after.into_iter().collect()) {
                    let id = self.after_id(project, &listed, &value)?;
                    if !dependencies.contains(&id) {
                        dependencies.push(id);
                    }
                }
                if let Some(id) = &old.id {
                    self.check_after_cycle(project, id, &dependencies)?;
                }
                let previous =
                    old.id.as_deref().map(|id| self.db.queue_get(project, id)).transpose().map_err(internal)?.flatten();
                if let Some(row) = &previous
                    && row.approved_block == block
                    && matches!(row.state, S::Starting | S::Running)
                {
                    return self.queue_change_response(project, row.clone());
                }
                if old.block_sha256 != block {
                    return Err(err(ErrorCode::Conflict, "예약할 task가 바뀌었다. 내용을 다시 확인한다"));
                }
                if old.done || !old.problems.is_empty() || old.repo.is_none() || old.notes.is_empty() {
                    return Err(err(
                        ErrorCode::BadRequest,
                        "예약 전에 설명·완료 범위 메모와 저장소(또는 작업 폴더)를 정하고 형식 문제를 고친다",
                    ));
                }
                if let Some(tid) = &old.thread
                    && self
                        .load(project, tid)
                        .inspect_err(|error| {
                            aaa_common::diagnostic::observe(error, "성공 여부만 쓰는 분기의 하위 오류")
                        })
                        .is_ok_and(|r| {
                            matches!(r.status, ThreadStatus::Open | ThreadStatus::Starting)
                                || r.resolve_pending.is_some()
                        })
                {
                    return Err(err(ErrorCode::Conflict, format!("이미 {tid}가 맡고 있다")));
                }
                if !explicit_all && previous.as_ref().is_some_and(|q| q.predecessors().len() > 1) {
                    return Err(err(
                        ErrorCode::Conflict,
                        "여러 앞 할 일이 있는 예약은 Front API 1.150 이상 클라이언트로 갱신한다",
                    ));
                }
                if by.starts_with("coordinator:")
                    && previous.as_ref().is_some_and(|q| {
                        q.selection.owner != old.owner
                            || q.selection.profile != profile
                            || q.selection.machine != old.machine
                            || q.selection.review != old.review
                    })
                {
                    return Err(err(
                        ErrorCode::Forbidden,
                        "모델·머신 또는 검수 설정 변경의 사용자 출처가 없다. 사용자가 직접 변경/예약한다",
                    ));
                }
                let expected = old.profile.clone().unwrap_or_else(|| self.default_thread_profile(project));
                if profile != expected {
                    return Err(err(ErrorCode::Conflict, "확인한 기본/고정 모델이 바뀌었다. 다시 확인한다"));
                }
                let (model, effort, profile_revision) = model_selection(self, &profile)?;
                if profile_revision != approved_profile {
                    return Err(err(ErrorCode::Conflict, "확인한 모델·effort 설정이 바뀌었다"));
                }
                if let Some(name) = &account {
                    let resolved = self.configured_thread_profile(Some(project), &profile)?;
                    if !self.accounts.list()?.iter().any(|a| &a.name == name && a.harness == resolved.harness) {
                        return Err(err(ErrorCode::BadRequest, "등록 계정과 profile의 harness가 다르거나 계정이 없다"));
                    }
                }
                let title = old.title.clone();
                self.task_identify(project)?;
                let listed = self.task_list(project)?;
                let mut t =
                    tasks::find(&listed, &title).ok_or_else(|| err(ErrorCode::Conflict, "task가 바뀌었다"))?.clone();
                // ID 이행 외에 내용이 바뀌었으면 이전 승인으로 등록하지 않는다.
                if (&old.title, &old.owner, &old.repo, &old.notes, &old.thread, old.done, &old.review)
                    != (&t.title, &t.owner, &t.repo, &t.notes, &t.thread, t.done, &t.review)
                {
                    return Err(err(ErrorCode::Conflict, "예약 중 task 내용이 바뀌었다"));
                }
                if t.thread.is_some() {
                    self.task_write(
                        project,
                        &self.project_dir(project)?,
                        &[TaskOp::Update {
                            at: at(&t),
                            title: None,
                            owner: None,
                            person: false,
                            profile: None,
                            machine: None,
                            review: None,
                            notes: None,
                            thread: Some(String::new()),
                            done: None,
                            repo: None,
                        }],
                        None,
                        "host",
                        &empty_ctx(),
                        false,
                    )?;
                    t = tasks::find(&self.task_list(project)?, &title)
                        .ok_or_else(|| internal("연결 해제 뒤 task가 없다"))?
                        .clone();
                }
                let now = aaa_common::util::now_ms();
                let id = t.id.clone().ok_or_else(|| internal("task ID가 없다"))?;
                self.db
                    .queue_change(project, &by, |rows| {
                        let position = rows
                            .iter()
                            .filter(|r| matches!(r.state, S::Queued | S::Check))
                            .map(|r| r.position)
                            .max()
                            .unwrap_or(0)
                            + 1;
                        let existing = rows.iter().position(|r| r.task_id == id);
                        if let Some(i) = existing
                            && matches!(rows[i].state, S::Starting | S::Running)
                        {
                            return Ok(rows[i].clone());
                        }
                        let updating = existing.filter(|i| matches!(rows[*i].state, S::Queued | S::Check));
                        let selection = if by.starts_with("coordinator:") {
                            previous.as_ref().map(|q| q.selection.clone())
                        } else {
                            None
                        }
                        .unwrap_or_else(|| aaa_proto::TaskChoicePin {
                            owner: t.owner.clone(),
                            profile: profile.clone(),
                            machine: t.machine.clone(),
                            review: t.review.clone(),
                            actor: by.clone(),
                            at_ms: now,
                        });
                        let row = TaskReservation {
                            selection,
                            task_id: id,
                            approved_block: t.block_sha256.clone(),
                            content_refreshed_ms: None,
                            profile,
                            account,
                            model,
                            effort,
                            profile_revision,
                            machine: t.machine.clone(),
                            task: t,
                            position: updating.map_or(position, |i| rows[i].position),
                            state: S::Queued,
                            reason: "자리 대기".into(),
                            launch_id: None,
                            thread: None,
                            after: dependencies.first().cloned(),
                            after_all: dependencies,
                            after_short_id: None,
                            after_all_short_ids: vec![],
                            stage: None,
                            actor: by.clone(),
                            created_ms: updating.map_or(now, |i| rows[i].created_ms),
                            updated_ms: now,
                        };
                        if let Some(i) = existing {
                            rows[i] = row.clone();
                        } else {
                            rows.push(row.clone());
                        }
                        Ok(row)
                    })
                    .map_err(internal)?
            }
            QueueOp::Cancel { task_id } => self
                .db
                .queue_change(project, &by, |rows| {
                    let row =
                        rows.iter_mut().find(|r| r.task_id == task_id).ok_or_else(|| anyhow::anyhow!("없는 예약"))?;
                    if matches!(row.state, S::Queued | S::Check) {
                        row.state = S::Cancelled;
                        row.reason = "예약 취소".into();
                        row.updated_ms = aaa_common::util::now_ms();
                    }
                    Ok(row.clone())
                })
                .map_err(internal)?,
            QueueOp::Move { task_id, position } => self
                .db
                .queue_change(project, &by, |rows| {
                    let mut pending: Vec<_> = rows
                        .iter()
                        .filter(|r| matches!(r.state, S::Queued | S::Check))
                        .map(|r| r.task_id.clone())
                        .collect();
                    let old = pending
                        .iter()
                        .position(|id| id == &task_id)
                        .ok_or_else(|| anyhow::anyhow!("차례를 바꿀 예약이 없다"))?;
                    let id = pending.remove(old);
                    pending.insert(position.saturating_sub(1).min(pending.len() as u32) as usize, id);
                    for (i, id) in pending.iter().enumerate() {
                        let row = rows.iter_mut().find(|r| &r.task_id == id).unwrap();
                        row.position = i as u32 + 1;
                        row.updated_ms = aaa_common::util::now_ms();
                    }
                    Ok(rows.iter().find(|row| row.task_id == task_id).unwrap().clone())
                })
                .map_err(internal)?,
        };
        self.queue_changed(project);
        self.tick_wake.notify_one();
        self.queue_change_response(project, row)
    }

    fn queue_change_response(&self, project: &str, mut row: TaskReservation) -> Result<FrontResponse, ErrorBody> {
        self.db.fill_queue_view(project, &mut row).map_err(internal)?;
        row.task.notes.clear();
        // 선행 조건도 아주 길 수 있다. 이 경우에도 성공한 예약의 ID·차례·상태를 돌려준다.
        let view = aaa_common::redact::to_value(&row).map_err(internal)?;
        if serde_json::to_vec(&view).map_err(internal)?.len() > aaa_proto::MAX_FRAME / 2 {
            row = TaskReservation {
                selection: aaa_proto::TaskChoicePin {
                    owner: None,
                    profile: String::new(),
                    machine: None,
                    review: None,
                    actor: String::new(),
                    at_ms: row.selection.at_ms,
                },
                task: TaskView {
                    id: Some(row.task_id.clone()),
                    short_id: row.task.short_id,
                    title: row.task.title.chars().take(120).collect(),
                    block_sha256: row.task.block_sha256,
                    ..Default::default()
                },
                profile: String::new(),
                model: String::new(),
                effort: String::new(),
                profile_revision: String::new(),
                machine: None,
                account: None,
                reason: "나머지 예약 정보는 aaa task queue에서 읽는다".into(),
                launch_id: None,
                after: None,
                after_short_id: None,
                after_all: vec![],
                after_all_short_ids: vec![],
                actor: String::new(),
                ..row
            };
        }
        Ok(FrontResponse::TaskQueue { entries: vec![row] })
    }

    /// 앞 할 일을 ULID로 정한다. 활성 목록이 먼저이고, 이미 완료 보관된 할 일도 받는다(바로 차례에 든다).
    fn after_id(&self, project: &str, active: &[TaskView], value: &str) -> Result<String, ErrorBody> {
        let value = self.task_selector(project, value)?;
        if let Some(id) = tasks::find(active, &value).and_then(|t| t.id.clone()) {
            return Ok(id);
        }
        self.db
            .archive_list(project)
            .map_err(internal)?
            .into_iter()
            .rev()
            .find(|r| !r.restored && (r.task_id == value || r.task.title.eq_ignore_ascii_case(value.trim())))
            .map(|r| r.task_id)
            .ok_or_else(|| err(ErrorCode::NotFound, "앞 할 일이 활성 목록과 완료 보관에 없다"))
    }

    /// 앞 할 일을 따라가 자기에게 돌아오면 서로 기다려 영영 시작하지 않는다.
    fn check_after_cycle(&self, project: &str, id: &str, after: &[String]) -> Result<(), ErrorBody> {
        let rows = self.db.queue_list(project).map_err(internal)?;
        let mut seen = std::collections::HashSet::new();
        let mut pending: Vec<_> = after.iter().collect();
        while let Some(cur) = pending.pop() {
            if cur == id {
                return Err(err(ErrorCode::BadRequest, "앞 할 일이 이 할 일을 기다린다(순환). 앞뒤를 다시 정한다"));
            }
            if !seen.insert(cur) {
                continue;
            }
            if let Some(row) = rows.iter().find(|r| &r.task_id == cur && matches!(r.state, S::Queued | S::Check)) {
                pending.extend(row.predecessors());
            }
        }
        Ok(())
    }

    /// 앞 할 일이 끝났나: 활성 목록에 있으면 기다리고, 없으면 완료 보관(복원 안 됨)에 있어야 끝난 것이다.
    /// 판정마다 묻는다. 완료 보관은 그 할 일 한 줄만 읽는다(수천 건을 풀지 않는다).
    fn after_done(&self, project: &str, active: &[TaskView], after: &str) -> Result<Option<bool>, ErrorBody> {
        if active.iter().any(|t| t.id.as_deref() == Some(after)) {
            return Ok(Some(false));
        }
        let archived = self.db.archive_get(project, after).map_err(internal)?;
        Ok(archived.is_some_and(|r| !r.restored).then_some(true))
    }

    fn queue_changed(&self, project: &str) {
        aaa_common::diagnostic::ignored(
            self.send_task_event((project.into(), "queue".into())),
            "수신자가 끝난 뒤에도 현재 작업은 마친다",
        );
    }

    /// 편집 직전 판이 실행 승인판과 같아야 한다. 직접 편집 뒤의 글을 끼워 승인하지 않는다.
    /// 호출자는 예약 gate와 할 일 파일 잠금을 쥐고 있다.
    pub(crate) fn refresh_task_content(
        &self,
        project: &str,
        before: &str,
        after: &str,
        actor: &str,
    ) -> Result<(), ErrorBody> {
        let old = tasks::parse(before);
        let mut new = tasks::parse(after);
        tasks::fill_agent(&mut new, &self.known_profiles(project));
        let edits: Vec<_> = new
            .iter()
            .filter_map(|new| {
                let id = new.id.as_ref()?;
                let mut before = old.iter().filter(|t| t.id.as_ref() == Some(id));
                let old = before.next()?;
                (!old.done
                    && !new.done
                    && before.next().is_none()
                    && (old.title != new.title || old.notes != new.notes)
                    && !choices_changed(old, new)
                    && old.repo == new.repo
                    && old.thread == new.thread)
                    .then_some(TaskContentEdit { before: old, after: new })
            })
            .collect();
        if edits.is_empty() {
            return Ok(());
        }
        let now = aaa_common::util::now_ms();
        let refreshed = self
            .db
            .queue_change(project, actor, |rows| {
                let mut refreshed = Vec::new();
                for row in
                    rows.iter_mut().filter(|r| r.state == S::Queued && r.launch_id.is_none() && r.thread.is_none())
                {
                    if let Some(edit) = edits.iter().find(|edit| edit.matches(&row.task_id, &row.approved_block)) {
                        row.task = edit.after.clone();
                        row.approved_block.clone_from(&edit.after.block_sha256);
                        row.content_refreshed_ms = Some(now);
                        row.updated_ms = now;
                        refreshed.push((
                            row.task_id.clone(),
                            edit.before.block_sha256.clone(),
                            row.approved_block.clone(),
                        ));
                    }
                }
                Ok(refreshed)
            })
            .map_err(internal)?;
        for (id, before, after) in refreshed {
            self.db.audit(actor, "task_reservation_content_refresh", &format!("{project}/{id} {before}→{after}"));
        }
        self.refresh_pool_task_content(project, &edits, actor)
    }
    /// 판정은 대개 앞과 같다. 그 줄만 읽어 같으면 끝내고, 다를 때만 모든 예약을 읽어 기록과 함께 바꾼다.
    fn queue_status(&self, project: &str, id: &str, state: S, reason: &str) -> Result<(), ErrorBody> {
        match self.db.queue_get(project, id).map_err(internal)? {
            Some(r) if r.state != state || r.reason != reason => {}
            _ => return Ok(()),
        }
        let changed = self
            .db
            .queue_change(project, "host", |rows| {
                let Some(r) = rows.iter_mut().find(|r| r.task_id == id) else { return Ok(false) };
                if r.state == state && r.reason == reason {
                    return Ok(false);
                }
                r.state = state;
                r.reason = reason.into();
                r.updated_ms = aaa_common::util::now_ms();
                Ok(true)
            })
            .map_err(internal)?;
        if changed {
            tracing::info!(
                project,
                task = id,
                ?state,
                reason = %aaa_common::redact::text(reason),
                "예약 판정 변경"
            );
            self.queue_changed(project);
        }
        Ok(())
    }

    /// 대기 예약의 수명은 승인 당시 사본이 아니라 현재 할 일·완료 보관을 따른다.
    /// 명시적으로 지운 일만 취소한다. 파일에서 근거 없이 사라진 일은 확인 경고를 남긴다.
    pub(crate) fn retire_task_queue(&self, project: &str, before: Option<&str>, after: &str) -> Result<(), ErrorBody> {
        let pending =
            self.db.queue_live_where(project, |r| matches!(r.state, S::Queued | S::Check)).map_err(internal)?;
        let active = tasks::parse(after);
        // 끝낼 예약은 할 일이 완료 체크됐거나 목록에서 빠진 것뿐이다. 없으면 완료 보관을 읽지 않는다(편집마다 부른다)
        if !pending.iter().any(|r| active.iter().find(|t| t.id.as_deref() == Some(&r.task_id)).is_none_or(|t| t.done)) {
            return Ok(());
        }
        let removed: std::collections::HashSet<_> = before
            .map(tasks::parse)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|t| t.id)
            .filter(|id| !active.iter().any(|t| t.id.as_ref() == Some(id)))
            .collect();
        // 목록에서 빠진 예약의 완료 보관만 한 줄씩 읽는다. 확인을 기다리는 예약이 남아 있으면 ticker마다 여기에 온다
        let mut archived = std::collections::HashSet::new();
        for row in pending.iter().filter(|r| !active.iter().any(|t| t.id.as_deref() == Some(&r.task_id))) {
            if self.db.archive_get(project, &row.task_id).map_err(internal)?.is_some_and(|a| a.committed && !a.restored)
            {
                archived.insert(row.task_id.clone());
            }
        }
        let changed = self
            .db
            .queue_change(project, "host", |rows| {
                let mut changed = false;
                for row in rows.iter_mut().filter(|r| matches!(r.state, S::Queued | S::Check)) {
                    let task = active.iter().find(|t| t.id.as_deref() == Some(&row.task_id));
                    let completed = task.is_some_and(|t| t.done) || (task.is_none() && archived.contains(&row.task_id));
                    let (state, reason) = if completed {
                        (S::Finished, "할 일 완료 · 예약 종료")
                    } else if removed.contains(&row.task_id) {
                        (S::Cancelled, "할 일 삭제 · 예약 취소")
                    } else {
                        continue;
                    };
                    row.state = state;
                    row.reason = reason.into();
                    row.updated_ms = aaa_common::util::now_ms();
                    changed = true;
                }
                Ok(changed)
            })
            .map_err(internal)?;
        if changed {
            tracing::info!(project, "완료·삭제한 할 일의 대기 예약 종료");
            self.queue_changed(project);
        }
        Ok(())
    }

    /// 예약 외 직접 시작도 같은 재연결 대조를 쓴다. 호출자가 thread 작업 잠금을 소유한다.
    pub(crate) fn recover_thread_start(
        &self,
        rec: &crate::orch::ThreadRec,
    ) -> Result<crate::orch::ThreadRec, ErrorBody> {
        // 목록을 읽은 뒤 실제 기동이 완료하고 잠금을 반환했을 수 있다.
        // 호출자가 얻은 claim 아래의 최신 상태로만 중단 여부를 판정한다.
        let rec = self.load(&rec.project, &rec.id)?;
        if rec.status != ThreadStatus::Starting {
            return Ok(rec);
        }
        if self.restoring.lock().unwrap().contains(&rec.machine_id) {
            return Ok(rec.clone());
        }
        let agy = rec.launch.as_ref().is_some_and(|l| l.harness == "agy");
        let run = format!("{}/{}", rec.project, rec.id);
        let matches: Vec<_> = {
            let i = self.inner.lock().unwrap();
            i.panes
                .iter()
                .filter(|(_, p)| {
                    p.machine_id == rec.machine_id
                        && p.info.name == run
                        && p.info.cwd == rec.cwd
                        && p.info.state.is_running()
                        && (!agy || p.info.harness.as_deref() == Some("agy"))
                })
                .map(|(id, _)| id.clone())
                .collect()
        };
        if matches.len() == 1 {
            // 기동 응답이 끊기거나 계정 기록 쓰기만 실패하면 선점한 인증 기록에도 같은 pane을 붙인다.
            if let Some(account) = &rec.account {
                let Some(_read) = self.account_rename_gate.try_read() else { return Ok(rec) };
                if let Some(mut binding) = self.account_run(&run)?
                    && binding.pane.is_none()
                    && binding.account == *account
                    && binding.machine == rec.machine_id
                    && binding.run == run
                    && rec.launch.as_ref().is_some_and(|l| l.harness == binding.harness)
                {
                    binding.pane = matches.first().cloned();
                    self.save_account_run(&binding)?;
                }
            }
            if agy {
                self.db.bind_agy_launch(&rec.machine_id, &run, &matches[0]).map_err(internal)?;
            }
            return self.update_rec(&rec.project, &rec.id, |r| {
                r.pane = matches.first().cloned();
                r.status = ThreadStatus::Open;
                r.error = None;
            });
        }
        if !rec.launch_sent {
            self.db.cancel_agy_launch(&rec.machine_id, &run).map_err(internal)?;
            return self.update_rec(&rec.project, &rec.id, |r| {
                r.status = if r.launch_existing_slot { ThreadStatus::Open } else { ThreadStatus::Failed };
                r.error = Some("host가 기동 전에 중단됨 · 원래 자리 보존 · 명시 재예약/재시작 필요".into());
            });
        }
        Ok(rec.clone())
    }

    pub(crate) fn recover_launches(self: &Arc<Self>, project: &str) {
        for text in self.db.threads_unfinished(Some(project)).unwrap_or_default() {
            let Ok(rec) = serde_json::from_str::<crate::orch::ThreadRec>(&text).inspect_err(|error| {
                aaa_common::diagnostic::observe(error, "선택 자료 실패 뒤 기존 복구·거부를 따른다")
            }) else {
                continue;
            };
            if rec.status != ThreadStatus::Starting {
                continue;
            }
            let Ok(_claim) = self.claim_thread(project, &rec.id).inspect_err(|error| {
                aaa_common::diagnostic::observe(error, "선택 자료 실패 뒤 기존 복구·거부를 따른다")
            }) else {
                continue;
            };
            if let Ok(r) = self.recover_thread_start(&rec)
                && r.status == ThreadStatus::Open
            {
                self.spawn_brief(project, &r.id);
            }
        }
    }

    // 호출자가 queue_gate를 잡고 있다. 일반 예약과 같은 DB 선점으로 기동 ID와 예약을 함께 기록한다.
    pub(crate) async fn force_reserved(
        self: &Arc<Self>,
        mut a: StartArgs,
        row: &TaskReservation,
        confirmed: Option<&[String]>,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        let project = a.project.clone();
        let t = a.start_task.as_ref().ok_or_else(|| internal("시작할 task가 없다"))?;
        if row.state != S::Queued
            || row.approved_block != t.block_sha256
            || t.thread.is_some()
            || model_selection(self, &row.profile)?.2 != row.profile_revision
        {
            return Err(err(ErrorCode::Conflict, "예약 내용이나 모델이 바뀌었다. 예약을 갱신한다"));
        }
        let tasks = self.task_list(&project)?;
        let mut waiting = Vec::new();
        for (i, id) in row.predecessors().iter().enumerate() {
            let label = row.predecessor_labels().get(i).unwrap_or(id);
            match self.after_done(&project, &tasks, id)? {
                Some(true) => {}
                Some(false) => waiting.push(label.clone()),
                None => return Err(err(ErrorCode::Conflict, format!("앞 할 일 {label}이 없다. 예약을 갱신한다"))),
            }
        }
        let seen = confirmed.unwrap_or_default();
        if waiting.iter().any(|id| !seen.contains(id)) {
            return Err(err(
                ErrorCode::Conflict,
                format!(
                    "앞 할 일 {} 미완료. 다시 열어 확인한다. CLI는 사용자 확인 후 --confirm-after {}",
                    waiting.join(", "),
                    waiting.join(",")
                ),
            ));
        }
        if a.account.is_some() && a.account != row.account {
            return Err(err(ErrorCode::Conflict, "예약 계정과 다르다. 예약 계정을 확인한다"));
        }
        a.account.clone_from(&row.account);
        a.profile.clone_from(&row.profile);
        a.machine.clone_from(&row.machine);
        a.reservation = Some((row.task_id.clone(), row.approved_block.clone()));
        // 계정 풀 대기 요청을 따로 만들지 않는다. 계정 자동 선택도 선점 트랜잭션에서 한다.
        a.pool = None;
        a.repo = None;
        a.kind = aaa_proto::ThreadKind::Dir;
        self.apply_task_repo(&mut a, row.task.repo.as_deref(), None)?;
        match self.thread_start(a, actor).await {
            Ok(v) => {
                self.queue_changed(&project);
                Ok(FrontResponse::Thread(Box::new(v)))
            }
            Err(e) => {
                if let Some(q) = self.db.queue_get(&project, &row.task_id).map_err(internal)?
                    && let Some(id) = &q.thread
                {
                    let rec = self.load(&project, id)?;
                    if rec.status == ThreadStatus::Starting {
                        return Err(err(ErrorCode::Conflict, format!("{id} 기동 결과 확인 중. 예약 상태를 확인한다")));
                    }
                    self.restore_force_failure(&project, &q, &rec)?;
                    return Err(err(e.code, format!("시작 실패 · 예약 유지. {}", rec.error.unwrap_or(e.message))));
                }
                Err(e)
            }
        }
    }

    // 응답 중단·host 재기동 뒤에도 확정 실패만 되돌린다. 결과를 모르는 Starting은 다시 띄우지 않는다.
    fn restore_force_failure(
        &self,
        project: &str,
        row: &TaskReservation,
        rec: &crate::orch::ThreadRec,
    ) -> Result<bool, ErrorBody> {
        if row.state != S::Starting || rec.status != ThreadStatus::Failed || rec.over_limit.is_none() {
            return Ok(false);
        }
        if let Some(t) = self.task_list(project)?.iter().find(|t| t.id.as_ref() == Some(&row.task_id))
            && t.thread.as_ref() == Some(&rec.id)
        {
            let op = TaskOp::Update {
                at: at(t),
                title: None,
                owner: None,
                person: false,
                profile: None,
                machine: None,
                review: None,
                notes: None,
                thread: Some(String::new()),
                done: None,
                repo: None,
            };
            let (conflict, _) =
                self.task_write(project, &self.project_dir(project)?, &[op], None, "host", &empty_ctx(), false)?;
            if let Some((_, reason, _)) = conflict {
                return Err(err(ErrorCode::Conflict, reason));
            }
        }
        self.db
            .queue_change(project, "host", |rows| {
                if let Some(r) = rows
                    .iter_mut()
                    .find(|r| r.task_id == row.task_id && r.thread == row.thread && r.state == S::Starting)
                {
                    r.thread = None;
                    r.launch_id = None;
                    r.state = S::Queued;
                    r.reason = "한도 무시 시작 실패 · 예약 유지".into();
                    r.updated_ms = aaa_common::util::now_ms();
                }
                Ok(())
            })
            .map_err(internal)?;
        self.queue_changed(project);
        Ok(true)
    }

    pub(crate) async fn queue_pass(self: &Arc<Self>, project: &str) -> Result<(), ErrorBody> {
        self.project_dir(project)?;
        // 빈 주기 조회가 rename의 try_lock을 밀어내지 않게 한다. 파일 제거 뒤
        // DB 완료 전에 중단된 보관 영수증은 예약이 없어도 잠금 아래에서 회수한다.
        // 새 예약은 다음 pass가 보며 실제 작업은 잠금 뒤 다시 읽는다.
        if self.db.queue_live(project).map_err(internal)?.is_empty()
            && !self.db.archive_uncommitted(project).map_err(internal)?
        {
            return Ok(());
        }
        let _gate = self.queue_gate.lock().await;
        // 구판의 보관 완료 예약과 파일 제거 직후 중단된 완료 영수증도 먼저 회수한다.
        self.archive_recover(project)?;
        let rows = self.db.queue_live(project).map_err(internal)?;
        if rows.is_empty() {
            return Ok(());
        }
        let owners = if rows.iter().any(judged) { self.assignable(project).await } else { Vec::new() };
        // 앞 예약이 한도 부족으로 멈춘 머신은 같은 순회의 뒤 예약이 추월하지 못하게 잠근다.
        // 다른 여유 머신을 쓰는 예약은 그대로 진행한다.
        let mut exhausted_machines: std::collections::HashSet<String> = std::collections::HashSet::new();
        // 예약마다 같은 판의 할 일 목록을 다시 풀지 않는다(이 순회는 예약 문을 쥐고 있다)
        let mut listed = None;
        for row in rows {
            if matches!(row.state, S::Cancelled | S::Finished) {
                continue;
            }
            if let Some(tid) = &row.thread {
                let mut r = self.load(project, tid)?;
                if r.status == ThreadStatus::Starting
                    && let Ok(_claim) = self.claim_thread(project, tid)
                {
                    r = self.recover_thread_start(&r)?;
                    if r.status == ThreadStatus::Open {
                        self.spawn_brief(project, tid);
                    }
                }
                if self.restore_force_failure(project, &row, &r)? {
                    continue;
                }
                let workspace = row.task.repo.as_deref().unwrap_or(tasks::REPO_DIR);
                let running_reason = if let Some(machine) = &row.machine {
                    match self.workspace_allowed(project, workspace, machine) {
                        Ok(false) => {
                            format!("시작한 thread · {machine}의 {workspace} 자동 허용은 꺼짐 · 고정 머신 지정 유지")
                        }
                        Ok(true) => "시작한 thread".into(),
                        Err(e) if e.code == ErrorCode::NotFound => "시작한 thread · 고정 머신 등록이 없다".into(),
                        Err(e) => return Err(e),
                    }
                } else {
                    "시작한 thread".into()
                };
                let (state, why) = match r.status {
                    ThreadStatus::Starting => (S::Starting, "기동 결과 대조 중 · 같은 기동을 다시 보내지 않음"),
                    ThreadStatus::Open if r.error.is_some() => (S::Check, r.error.as_deref().unwrap()),
                    ThreadStatus::Open => (S::Running, running_reason.as_str()),
                    ThreadStatus::Resolved if r.resolve_pending.is_some() => (S::Running, "resolve 정리 중"),
                    ThreadStatus::Resolved => (S::Finished, "resolve 완료"),
                    ThreadStatus::Parked => (S::Running, "보류 · 자리를 돌려주고 이어 하기를 기다린다"),
                    ThreadStatus::Failed => (S::Check, r.error.as_deref().unwrap_or("시작 실패 · 명시 재예약 필요")),
                };
                self.queue_status(project, &row.task_id, state, why)?;
                // 파일과 DB는 별개다. 기동 의도가 남아 있으면 같은 ID의 task에 연결을 복구한다.
                if matches!(state, S::Starting | S::Running)
                    && let Some(t) = self
                        .task_list_cached(project, &mut listed)?
                        .into_iter()
                        .find(|t| t.id.as_deref() == Some(&row.task_id))
                    && t.thread.is_none()
                    && let Some(reason) = self.link_started(project, &t, tid, "host").await
                {
                    tracing::warn!(error = %aaa_common::redact::text(&reason), "시작한 thread의 task 연결 실패");
                }
                continue;
            }
            // 지워진 앞 할 일은 되살릴 수 있다. 그 까닭의 확인 필요만 다시 판정하고, 나머지는 예약 갱신을 기다린다.
            if !judged(&row) {
                continue;
            }
            let tasks = self.task_list_cached(project, &mut listed)?;
            let Some(t) = tasks.iter().find(|t| t.id.as_deref() == Some(&row.task_id)) else {
                self.queue_status(
                    project,
                    &row.task_id,
                    S::Check,
                    "연결된 할 일이 없다 · 예약을 풀거나 할 일을 복원한다",
                )?;
                continue;
            };
            if tasks.iter().filter(|t| t.id.as_deref() == Some(&row.task_id)).count() != 1
                || t.block_sha256 != row.approved_block
            {
                self.queue_status(project, &row.task_id, S::Check, "예약 내용이 바뀌었다 · 내용을 확인해 예약 갱신")?;
                continue;
            }
            // 앞 할 일을 기다리는 예약은 자리 차례를 막지 않는다. 뒤의 예약은 그대로 자리를 얻는다.
            let mut waiting = Vec::new();
            let mut missing = Vec::new();
            for (i, after) in row.predecessors().iter().enumerate() {
                let name = row.predecessor_labels().get(i).unwrap_or(after);
                match self.after_done(project, &tasks, after)? {
                    Some(true) => {}
                    Some(false) => waiting.push(name.as_str()),
                    None => missing.push(name.as_str()),
                }
            }
            // 하나가 아직 진행 중이어도 다른 선행의 삭제를 숨기지 않는다.
            if !missing.is_empty() {
                self.queue_status(
                    project,
                    &row.task_id,
                    S::Check,
                    &format!("앞 할 일 {}{AFTER_MISSING}", missing.join(", ")),
                )?;
                continue;
            }
            if !waiting.is_empty() {
                self.queue_status(
                    project,
                    &row.task_id,
                    S::Queued,
                    &format!("앞 할 일 {} 완료 대기", waiting.join(", ")),
                )?;
                continue;
            }
            if row.state == S::Check {
                self.queue_status(project, &row.task_id, S::Queued, "자리 대기")?;
            }
            if !self.known_profiles(project).contains(&row.profile) {
                self.queue_status(project, &row.task_id, S::Check, "알려지지 않은 모델")?;
                continue;
            }
            if model_selection(self, &row.profile).map_or(true, |(_, _, revision)| revision != row.profile_revision) {
                self.queue_status(project, &row.task_id, S::Check, "모델·effort 설정이 바뀌었다 · 예약 갱신 필요")?;
                continue;
            }
            if let Some(repo) = t.repo.as_deref()
                && let Err(reason) = self.task_repo_ok(project, repo)
            {
                self.queue_status(project, &row.task_id, S::Check, &reason)?;
                continue;
            }
            let mut content = format!("{}\n{}", t.title, t.notes.join("\n"));
            let (_, missing) = self.task_attachments(project, &mut content);
            if let Some(reason) = missing.first() {
                self.queue_status(project, &row.task_id, S::Check, reason)?;
                continue;
            }
            let mut a = StartArgs {
                automatic_workspace: None,
                start_task: None,
                pool: None,
                over_limit: None,
                reservation: Some((row.task_id.clone(), row.approved_block.clone())),
                machine_override: None,
                account: row.account.clone(),
                holds: vec![],
                project: project.into(),
                title: String::new(),
                machine: row.machine.clone(),
                profile: row.profile.clone(),
                kind: aaa_proto::ThreadKind::Dir,
                repo: None,
                base: None,
                task: String::new(),
                role: aaa_proto::Role::Worker,
                attachments: vec![],
                design: None,
            };
            let usage = self.machine_slot_usage();
            let machine_has_slot = |name: &str| -> bool {
                if exhausted_machines.contains(name) {
                    return false;
                }
                let Ok(mid) = self.resolve_machine(Some(name)) else { return false };
                let (used, limit) =
                    usage.get(&mid).copied().unwrap_or((0, aaa_proto::MachineThreadLimit::Default.effective()));
                limit.is_none_or(|cap| used < cap)
            };
            if let Some(pinned) = row.machine.as_deref() {
                if !owners.iter().any(|o| o.machine == pinned && o.connected && o.profiles.contains(&row.profile)) {
                    self.queue_status(project, &row.task_id, S::Queued, "지정 조건의 머신 연결·모델 가용성 대기")?;
                    continue;
                }
                if !machine_has_slot(pinned) {
                    exhausted_machines.insert(pinned.to_string());
                    self.queue_status(project, &row.task_id, S::Queued, "자리 대기")?;
                    continue;
                }
            } else {
                let workspace = t.repo.as_deref().unwrap_or(tasks::REPO_DIR);
                a.automatic_workspace = Some(workspace.into());
                // workspace 허용 → 독점 예약·착지 중 제외 → 열린 thread÷비중(`auto_machine_order`) → 머신 한도 여유
                let (order, blocked) = self.auto_machine_order(project, Some(&row.task_id));
                let mut allowed = Vec::new();
                for m in order {
                    if self.workspace_allowed(project, workspace, &m)? {
                        allowed.push(m);
                    }
                }
                if allowed.is_empty() {
                    let blocked = if blocked.is_empty() {
                        String::new()
                    } else {
                        format!(" · 뺀 머신: {}", blocked.join(", "))
                    };
                    self.queue_status(
                        project,
                        &row.task_id,
                        S::Queued,
                        &format!("자리 대기: {workspace} 자동 배정이 허용된 연결 머신이 없다{blocked}"),
                    )?;
                    continue;
                }
                let local_machine = self.machine_order().1;
                let eligible: Vec<String> = allowed
                    .into_iter()
                    .filter(|m| {
                        owners.iter().any(|o| &o.machine == m && o.connected && o.profiles.contains(&row.profile))
                            && (t.repo.is_none()
                                || t.repo.as_deref() == Some(tasks::REPO_DIR)
                                || self.settings(project).repos.iter().any(|r| {
                                    crate::task_repo::repo_name(&r.path) == t.repo.as_deref()
                                        && r.machine.as_deref().or(local_machine.as_deref()) == Some(m.as_str())
                                }))
                    })
                    .collect();
                if eligible.is_empty() {
                    self.queue_status(project, &row.task_id, S::Queued, "지정 조건의 머신 연결·모델 가용성 대기")?;
                    continue;
                }
                if let Some(pick) = eligible.iter().find(|m| machine_has_slot(m)).cloned() {
                    a.machine = Some(pick);
                } else {
                    for m in eligible {
                        exhausted_machines.insert(m);
                    }
                    self.queue_status(project, &row.task_id, S::Queued, "자리 대기")?;
                    continue;
                }
            }
            let chosen_machine = a.machine.clone();
            let prep = async {
                let (warning, picked) = self.apply_from_task(&mut a, &t.title, Some(&row.approved_block)).await?;
                if let Some(w) = warning {
                    return Err(err(ErrorCode::BadRequest, w));
                }
                if let Some(warning) = self.apply_task_repo(&mut a, picked.repo.as_deref(), None)? {
                    tracing::warn!(project, task = %row.task_id, warning, "고정 머신 지정의 workspace 자동 배정 허용이 꺼져 있다");
                }
                self.thread_start_mode(a, "host", true).await
            }
            .await;
            match prep {
                Ok(v) => {
                    if let Some(reason) = self.link_started(project, t, &v.id, "host").await {
                        tracing::warn!(error = %aaa_common::redact::text(&reason), "시작한 thread의 task 연결 실패");
                    }
                    self.queue_changed(project);
                }
                Err(e) => {
                    // 사전 확인 뒤 직접 기동이 마지막 자리를 선점한 경우에도 같은 머신의 차례를 지킨다.
                    // 계정·머신 등 다른 start_wait는 뒤 예약의 실제 조건 판정을 막지 않는다.
                    if e.message.starts_with("start_wait:")
                        && e.message.contains("실행 한도")
                        && let Some(m) = chosen_machine
                    {
                        exhausted_machines.insert(m);
                    }
                    let transient = matches!(e.code, ErrorCode::AgentDisconnected | ErrorCode::Unavailable)
                        || e.message.starts_with("start_wait:");
                    let reason = e.message.strip_prefix("start_wait: ").unwrap_or(&e.message);
                    self.queue_status(project, &row.task_id, if transient { S::Queued } else { S::Check }, reason)?;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn archive_recover(&self, project: &str) -> Result<(), ErrorBody> {
        let rev = file_rev::read(&self.project_dir(project)?.join("TASKS.md")).map_err(internal)?;
        self.db.archive_commit_revision(project, &rev.sha256).map_err(internal)?;
        self.retire_task_queue(project, None, &rev.text)?;
        Ok(())
    }

    pub(crate) async fn task_archive(
        &self,
        project: &str,
        restore: Option<&str>,
        view: Option<aaa_proto::TaskArchiveQuery>,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        let _account_read = if restore.is_some() { Some(self.account_rename_gate.read().await) } else { None };
        self.project_dir(project)?;
        self.archive_recover(project)?;
        let restore = restore.map(|v| self.task_selector(project, v)).transpose()?;
        if let Some(id) = restore.as_deref() {
            let _by = self.task_writer(project, actor)?;
            let mut row = self
                .db
                .archive_list(project)
                .map_err(internal)?
                .into_iter()
                .find(|r| r.task_id == id || r.task.title.eq_ignore_ascii_case(id))
                .ok_or_else(|| err(ErrorCode::NotFound, "완료 보관에 없는 ID"))?;
            let id = row.task_id.as_str();
            let dir = self.project_dir(project)?;
            let path = dir.join("TASKS.md");
            let lock = self.file_locks.of(&path);
            let _lock = lock.lock().unwrap();
            file_rev::save(&path, |rev| {
                let all = tasks::parse(&rev.text);
                if all.iter().any(|t| t.id.as_deref() == Some(id)) {
                    return Ok(file_rev::Edit::Keep(()));
                }
                if all.iter().any(|t| t.title.eq_ignore_ascii_case(&row.task.title)) {
                    return Err(err(ErrorCode::Conflict, "같은 제목의 활성 task가 있다"));
                }
                // 연결을 해제하되 ID·메모·첨부는 보존한다. 예약/재기동은 복원하지 않는다.
                let op = TaskOp::Update {
                    at: at(&row.task),
                    title: None,
                    owner: None,
                    person: false,
                    profile: None,
                    machine: None,
                    review: None,
                    notes: None,
                    thread: Some(String::new()),
                    done: Some(false),
                    repo: None,
                };
                let block = crate::task_edit::apply(&row.body, &[op], &empty_ctx())
                    .map_err(|e| internal(format!("{e:?}")))?
                    .text;
                let removed = |_| Ok(crate::task_edit::Removed { list: row.task.list.clone(), text: block.clone() });
                let ctx = crate::task_edit::Ctx { removed: &removed, ..empty_ctx() };
                let text = crate::task_edit::apply(
                    &rev.text,
                    &[TaskOp::Restore { log_id: 0, list: Some(row.task.list.clone()) }],
                    &ctx,
                )
                .map_err(|e| internal(format!("{e:?}")))?
                .text;
                Ok(file_rev::Edit::Write(text, ()))
            })
            .map_err(|e| match e {
                file_rev::SaveError::Edit(e) => e,
                file_rev::SaveError::Io(e) => internal(e),
            })?;
            row.restored = true;
            self.db.archive_save(project, &row).map_err(internal)?;
            self.db.audit(actor, "task_archive_restore", id);
            self.queue_changed(project);
        }
        self.task_archive_page(project, view)
    }

    /// 완료 보관의 한 쪽. 아무것도 쓰지 않는다
    pub(crate) fn task_archive_page(
        &self,
        project: &str,
        view: Option<aaa_proto::TaskArchiveQuery>,
    ) -> Result<FrontResponse, ErrorBody> {
        let active =
            tasks::parse(&file_rev::read(&self.project_dir(project)?.join("TASKS.md")).map_err(internal)?.text);
        let view = view.unwrap_or_default();
        let mut rows = self.db.archive_list(project).map_err(internal)?;
        let known = self.known_profiles(project);
        for row in &mut rows {
            if row.task.profile.is_none() && row.task.machine.is_none() {
                tasks::fill_agent(std::slice::from_mut(&mut row.task), &known);
            }
        }
        let profiles = rows
            .iter()
            .map(|r| r.task.profile.clone().unwrap_or_default())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let machines = rows
            .iter()
            .map(|r| r.task.machine.clone().unwrap_or_default())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let repos = history_repos(rows.iter().map(|r| &r.task));
        let limit = view.limit.unwrap_or(50).clamp(1, 100) as usize;
        let sort = view.sort.unwrap_or_default();
        for row in &mut rows {
            row.started_ms = archive_started_ms(row);
        }
        rows.sort_by_key(|row| std::cmp::Reverse(archive_sort_key(row, sort)));
        let after = view.after.as_deref().map(archive_cursor).transpose()?;
        let mut entries = Vec::new();
        let mut bytes = 0;
        let mut next = None;
        for mut row in rows {
            if after.is_some_and(|cursor| archive_sort_key(&row, sort) >= cursor) {
                continue;
            }
            let restored = row.restored || active.iter().any(|t| t.id.as_deref() == Some(&row.task_id));
            let matches = match view.filter {
                Some(aaa_proto::TaskArchiveFilter::Restored) => restored,
                Some(aaa_proto::TaskArchiveFilter::MainMerged) => !restored && row.reason == "origin/main 병합",
                Some(aaa_proto::TaskArchiveFilter::ReportDone) => !restored && row.reason == "보고 [완료]",
                None => !restored,
            };
            if !matches
                || !history_matches(&row.task, view.search.as_ref())
                || view.profile.as_deref().is_some_and(|v| row.task.profile.as_deref().unwrap_or("") != v)
                || view.machine.as_deref().is_some_and(|v| row.task.machine.as_deref().unwrap_or("") != v)
                || view.since_ms.is_some_and(|v| row.completed_ms < v)
                || view.until_ms.is_some_and(|v| row.completed_ms >= v)
            {
                continue;
            }
            row.restored = restored;
            // 기록의 원문은 DB에 보존한다. 목록에는 중복된 전체 TASKS.md 스냅샷을 실어 보내지 않는다.
            row.history.clear();
            let size = serde_json::to_vec(&row).map_err(internal)?.len();
            if !entries.is_empty() && (entries.len() >= limit || bytes + size > HISTORY_PAGE_BYTES) {
                next = entries.last().map(|r: &aaa_proto::ArchivedTask| {
                    let (at, number) = archive_sort_key(r, sort);
                    format!("{at}:{number}")
                });
                break;
            }
            if size > HISTORY_PAGE_BYTES {
                return Err(err(
                    ErrorCode::TooLarge,
                    format!(
                        "{} 보관 한 건이 페이지 상한을 넘는다",
                        row.task.short_id.as_deref().unwrap_or(&row.task_id)
                    ),
                ));
            }
            bytes += size;
            entries.push(row);
        }
        Ok(FrontResponse::TaskArchive { entries, next, repos, profiles, machines })
    }
}

/// 처음 thread를 이은 이력의 시각. 다시 맡긴 일도 처음 시작한 때가 시작 날짜다.
fn archive_started_ms(row: &aaa_proto::ArchivedTask) -> Option<u64> {
    row.history.iter().filter(|h| h.thread.as_deref().is_some_and(|t| !t.is_empty())).map(|h| h.at_ms).min()
}

/// 정렬 값과 할 일 번호. 번호가 프로젝트 안에서 유일하므로 이 쌍이 곧 페이지 커서다. 시작 기록이 없으면 0으로 맨 끝이다.
fn archive_sort_key(row: &aaa_proto::ArchivedTask, sort: aaa_proto::TaskArchiveSort) -> (u64, u64) {
    let number = row.task.short_id.as_deref().and_then(|s| aaa_proto::short_id_number(s, 'd')).unwrap_or(0) as u64;
    match sort {
        aaa_proto::TaskArchiveSort::Completed => (row.completed_ms, number),
        aaa_proto::TaskArchiveSort::Started => (row.started_ms.unwrap_or(0), number),
        aaa_proto::TaskArchiveSort::Number => (number, number),
    }
}

fn archive_cursor(text: &str) -> Result<(u64, u64), ErrorBody> {
    text.split_once(':')
        .and_then(|(at, number)| Some((at.parse().ok()?, number.parse().ok()?)))
        .ok_or_else(|| err(ErrorCode::BadRequest, format!("완료 목록 커서가 아니다: {text}. 처음부터 다시 읽는다")))
}

/// frame 봉투와 저장소 선택지를 위한 여백을 둔다. 개수뿐 아니라 직렬화 바이트로 자른다.
pub(crate) const HISTORY_PAGE_BYTES: usize = aaa_proto::MAX_FRAME * 3 / 4;

pub(crate) fn history_matches(task: &TaskView, search: Option<&aaa_proto::TaskHistorySearch>) -> bool {
    let Some(search) = search else { return true };
    if search.repo.as_deref().is_some_and(|repo| task.repo.as_deref().unwrap_or("") != repo) {
        return false;
    }
    let needle = search.query.trim().to_lowercase();
    needle.is_empty()
        || task
            .short_id
            .iter()
            .chain(std::iter::once(&task.title))
            .chain(task.owner.iter())
            .chain(task.notes.iter())
            .any(|text| text.to_lowercase().contains(&needle))
}

pub(crate) fn history_repos<'a>(tasks: impl Iterator<Item = &'a TaskView>) -> Vec<aaa_proto::TaskHistoryRepo> {
    let mut counts = std::collections::BTreeMap::<String, u32>::new();
    let mut seen = std::collections::HashSet::new();
    for task in tasks {
        let repo = task.repo.clone().unwrap_or_default();
        if seen.insert((task.id.as_deref().unwrap_or(&task.title).to_owned(), repo.clone())) {
            *counts.entry(repo).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .map(|(key, n)| aaa_proto::TaskHistoryRepo {
            label: if key.is_empty() { "정하지 않음".into() } else { key.clone() },
            key,
            n,
        })
        .collect()
}

#[cfg(test)]
mod tests;
