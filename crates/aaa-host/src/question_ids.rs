//! 사람이 읽는 질문 ID. 원래 thread·post·확인창 ID는 내부 대상/호환 별칭으로 남긴다.
use crate::{
    Host, err,
    orch::{ThreadRec, internal},
};
use aaa_proto::{
    ErrorBody, ErrorCode, FrontResponse, QuestionAnswerView, QuestionState, QuestionView, QuestionWrittenAnswer,
    ThreadQuestion,
};
use std::{collections::HashSet, sync::Arc};

pub(crate) struct Target {
    pub project: String,
    pub id: String,
    pub kind: String,
    pub subject: String,
    pub revision: String,
    pub position: usize,
    pub draft: Option<QuestionAnswerView>,
}

fn source_position(item: &ThreadQuestion, index: usize) -> usize {
    item.source_number.and_then(|n| n.checked_sub(1)).map_or(index, |n| n as usize)
}

impl Host {
    /// 이전 보고에 경고가 있으면 검증한 원문에서 카드마다 이어 갈 수 있는지 확인한다.
    pub(crate) fn previous_question_materials(&self, rec: &ThreadRec) -> Result<Vec<Option<Vec<String>>>, ErrorBody> {
        if rec.questions.is_empty() || self.default_review_for(rec) {
            return Ok(Vec::new());
        }
        let mut materials = self.pending_question_materials(rec, &rec.questions)?;
        if rec.question_warning.is_some() {
            let Some(report) = self.verified_report(rec) else {
                return Ok(Vec::new());
            };
            let parsed = aaa_proto::parse_report_questions(&report);
            for (index, (item, material)) in rec.questions.iter().zip(&mut materials).enumerate() {
                let original = source_position(item, index);
                if parsed.invalid_items.contains(&original)
                    || !parsed.items.get(original).is_some_and(|q| crate::question_repeat::same_question(item, q))
                {
                    *material = None;
                }
            }
        }
        Ok(materials)
    }

    /// 사본 교체 전에 읽는다. 자료가 없거나 읽지 못하면 같은 자료로 간주하지 않는다.
    fn pending_question_materials(
        &self,
        rec: &ThreadRec,
        questions: &[ThreadQuestion],
    ) -> Result<Vec<Option<Vec<String>>>, ErrorBody> {
        let dir = self.project_dir(&rec.project)?;
        Ok(questions
            .iter()
            .map(|q| {
                let mut hashes = Vec::new();
                for text in q.body.iter().chain(q.after.iter()).chain(q.choices.iter().filter_map(|c| c.body.as_ref()))
                {
                    for rel in crate::asks::library_refs(text) {
                        let (path, _) = crate::library::local_file(&dir, &rec.id, &rel).ok()?;
                        hashes.push(aaa_common::util::sha256_file(&path).ok()?);
                    }
                }
                Some(hashes)
            })
            .collect())
    }

    /// 미완료 묶음에서 같은 질문만 한 번씩 대응한다. 순서·원문 번호가 바뀌어도 답은 질문을 따른다.
    pub(crate) fn carry_pending_questions(
        &self,
        previous: &ThreadRec,
        materials: &[Option<Vec<String>>],
        revision: &str,
        items: &mut Vec<ThreadQuestion>,
        carry_only: bool,
    ) -> Result<(), ErrorBody> {
        let current_materials = self.pending_question_materials(previous, items)?;
        let matching_id = |position: usize, old_position: usize| {
            let old = previous.questions.get(old_position)?;
            let material = materials.get(old_position)?.as_ref()?;
            // 전달 완료 답의 재사용은 repeated_answer가 맡는다.
            let item = &items[position];
            if item.id.is_none()
                && current_materials[position].as_ref() == Some(material)
                && crate::question_repeat::same_question(item, old)
            {
                old.id.as_deref()
            } else {
                None
            }
        };
        let same_revision = previous.report_hash.as_deref() == Some(revision);
        let mut matched = vec![None; items.len()];
        let mut used = HashSet::new();
        if same_revision || previous.question_warning.is_some() {
            // 고친 카드가 정상 카드와 같아져도 원문에서 같은 위치인 정상 카드에 먼저 대응한다.
            for (position, id) in matched.iter_mut().enumerate() {
                let old_position = if same_revision {
                    Some(position)
                } else {
                    let original = source_position(&items[position], position);
                    previous.questions.iter().enumerate().position(|(n, item)| source_position(item, n) == original)
                };
                *id = old_position.and_then(|n| matching_id(position, n)).filter(|&id| used.insert(id));
            }
        }
        if !same_revision {
            for (position, id) in matched.iter_mut().enumerate().filter(|(_, id)| id.is_none()) {
                *id = (0..previous.questions.len())
                    .find_map(|old_position| matching_id(position, old_position).filter(|&id| used.insert(id)));
            }
        }
        let mut retained = Vec::new();
        let mut carried = Vec::new();
        for (position, (mut item, id)) in std::mem::take(items).into_iter().zip(matched).enumerate() {
            if let Some(id) = id {
                let id = id.to_owned();
                item.id = Some(id.clone());
                retained.push((id, carried.len()));
                if carry_only {
                    item.source_number.get_or_insert(position as u32 + 1);
                }
                carried.push(item);
            } else if !carry_only {
                carried.push(item);
            }
        }
        *items = carried;
        self.db
            .refresh_thread_question_ids(
                &previous.project,
                &previous.id,
                previous.report_hash.as_deref().unwrap_or_default(),
                revision,
                &retained,
            )
            .map_err(internal)
    }

    pub(crate) fn identify_questions(
        &self,
        project: &str,
        kind: &str,
        subject: &str,
        revision: &str,
        items: &[ThreadQuestion],
    ) -> Result<Vec<ThreadQuestion>, ErrorBody> {
        items
            .iter()
            .enumerate()
            .map(|(position, q)| {
                let mut q = q.clone();
                if q.id.is_none() {
                    q.id = Some(self.db.question_id(project, kind, subject, revision, position).map_err(internal)?);
                }
                Ok(q)
            })
            .collect()
    }

    pub(crate) fn question_draft(&self, project: &str, items: &[ThreadQuestion]) -> Option<QuestionAnswerView> {
        let answers: Vec<_> = items
            .iter()
            .map(|q| {
                q.id.as_ref()
                    .and_then(|id| {
                        self.db
                            .question_target(Some(project), id)
                            .inspect_err(|error| {
                                aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                            })
                            .ok()
                            .flatten()
                    })
                    .and_then(|t| t.draft)
            })
            .collect();
        if answers.iter().all(Option::is_none) {
            return None;
        }
        let picks = answers.iter().map(|a| a.as_ref().and_then(|a| a.picks.first().copied().flatten())).collect();
        let comments = answers.iter().map(|a| a.as_ref().and_then(|a| a.text.clone())).collect();
        let last = answers.iter().flatten().max_by_key(|a| a.at_ms)?;
        Some(QuestionAnswerView {
            delivery: None,
            delivery_reason: None,
            implementation_model: None,
            picks,
            text: None,
            comments,
            summary: "일부 답함".into(),
            by: last.by.clone(),
            at_ms: last.at_ms,
        })
    }

    /// 확인창 목록도 같은 짧은 별칭으로 읽는다. 내부 확인창 ID·menu는 바꾸지 않는다.
    pub(crate) fn question_catalog(&self, all: bool) -> Result<Vec<QuestionView>, ErrorBody> {
        let mut out = self.questions(all);
        for q in &mut out {
            let project = q
                .project
                .clone()
                .or_else(|| {
                    self.sole_project()
                        .inspect_err(|error| {
                            aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                        })
                        .ok()
                        .flatten()
                })
                .unwrap_or_default();
            q.short_id = Some(self.db.question_id(&project, "harness", &q.id, "", 0).map_err(internal)?);
        }
        let threads = if all { self.threads_of(None, None)? } else { self.unresolved_threads_of(None, None)? };
        for t in threads {
            if let Some(q) = t.questions.as_ref().filter(|q| all || q.answer.is_none()) {
                for (n, item) in q.items.iter().enumerate() {
                    let mut entry = catalog_item(
                        &t.project,
                        "thread",
                        &t.id,
                        item,
                        q.answer.as_ref().or(q.draft.as_ref()),
                        n,
                        t.updated_at_ms,
                    );
                    // 구판 상세에는 질문 원문이 남아도 미답 카드를 다시 열지 않는다.
                    if t.status == aaa_proto::ThreadStatus::Resolved && entry.state == QuestionState::Open {
                        entry.state = QuestionState::Gone;
                    }
                    out.push(entry);
                }
            }
        }
        for project in self.projects_all().into_iter().map(|p| p.name) {
            for r in self.user_requests(&project)? {
                if let Some(q) = r.questions.as_ref() {
                    for (n, item) in q.items.iter().enumerate() {
                        out.push(catalog_item(&project, "coordinator", "", item, q.draft.as_ref(), n, r.created_ms));
                    }
                } else if let Some(id) = r.question_id {
                    out.push(catalog_item(
                        &project,
                        "coordinator",
                        "",
                        &ThreadQuestion {
                            source_number: None,
                            after: None,
                            id: Some(id),
                            text: r.title,
                            body: None,
                            choices: Vec::new(),
                        },
                        None,
                        0,
                        r.created_ms,
                    ));
                }
            }
            if all {
                for r in self.db.ask_list(&project).map_err(internal)? {
                    if r.items.is_empty()
                        && let Some(id) = r.question_id.as_ref()
                        && !out.iter().any(|q| &q.id == id)
                    {
                        let mut q = catalog_item(
                            &project,
                            "coordinator",
                            "",
                            &ThreadQuestion {
                                source_number: None,
                                after: None,
                                id: Some(id.clone()),
                                text: r.title.clone(),
                                body: None,
                                choices: Vec::new(),
                            },
                            None,
                            0,
                            r.asked_ms,
                        );
                        q.state = QuestionState::Gone;
                        out.push(q);
                    }
                    for (n, item) in r.items.iter().enumerate().filter(|(_, q)| q.id.is_some()) {
                        if out.iter().any(|q| q.project.as_deref() == Some(&project) && Some(&q.id) == item.id.as_ref())
                        {
                            continue;
                        }
                        let mut q = catalog_item(
                            &project,
                            if r.kind == aaa_proto::AskKind::Question { "thread" } else { "coordinator" },
                            if r.kind == aaa_proto::AskKind::Question { &r.subject } else { "" },
                            item,
                            r.answer.as_ref(),
                            n,
                            r.asked_ms,
                        );
                        q.state = if r.answer.is_some() { QuestionState::Answered } else { QuestionState::Gone };
                        q.withdrawal = r.withdrawal_reason.as_ref().map(|reason| {
                            Box::new(aaa_proto::QuestionWithdrawal {
                                by: r.by.clone(),
                                at_ms: r.done_ms,
                                reason: reason.clone(),
                            })
                        });
                        out.push(q);
                    }
                }
            }
        }
        for q in &mut out {
            if q.pane.is_empty()
                && let Some(t) = self.db.question_target(q.project.as_deref(), &q.id).map_err(internal)?
                && let Some(a) = t.draft
            {
                q.state = QuestionState::Answered;
                if q.written_answer.is_none() {
                    // 개별 답이 목록을 읽는 동안 접수됐어도 선택과 의견 표지를 함께 보인다.
                    let choice = a
                        .picks
                        .first()
                        .copied()
                        .flatten()
                        .and_then(|pick| q.options.get(pick as usize))
                        .and_then(|option| option.split_once(' ').map(|(letter, _)| letter.to_owned()));
                    q.written_answer = catalog_written_answer(&a, 0, choice);
                }
                q.answer = Some(a.summary);
            }
        }
        if !all {
            out.retain(|q| q.state == QuestionState::Open);
        }
        Ok(out)
    }

    pub(crate) async fn reply_by_id(
        self: &Arc<Self>,
        project: &str,
        id: &str,
        choice: Option<&str>,
        text: Option<String>,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        self.reply_by_id_inner(project, id, choice, text, actor, None).await
    }

    pub(crate) async fn reply_by_id_inner(
        self: &Arc<Self>,
        project: &str,
        id: &str,
        choice: Option<&str>,
        text: Option<String>,
        actor: &str,
        auto_revision: Option<&str>,
    ) -> Result<FrontResponse, ErrorBody> {
        let auto = auto_revision.is_some();
        let target = self.db.question_target((!project.is_empty()).then_some(project), id).map_err(internal)?;
        let Some(target) = target else {
            // 숫자로만 된 옛 무작위 확인창 ID도 기존 경로로 받는다.
            return self
                .answer(id, choice.or(text.as_deref()).unwrap_or_default(), actor)
                .await
                .map(FrontResponse::Question);
        };
        let id = target.id.as_str();
        if target.kind == "harness" {
            return self.answer(&target.subject, choice.or(text.as_deref()).unwrap_or_default(), actor).await.map(
                |mut q| {
                    q.short_id = Some(id.into());
                    FrontResponse::Question(q)
                },
            );
        }
        if target.revision.starts_with("withdrawn:") {
            return Err(err(ErrorCode::Conflict, "이미 거둔 질문이다"));
        }
        if target.draft.is_some() {
            return Err(err(ErrorCode::BadRequest, "이미 답한 질문이다"));
        }
        let project = &target.project;
        let (items, hash) = if target.kind == "thread" {
            let t = self.thread_show(project, &target.subject)?;
            if t.report_hash.as_deref() != Some(target.revision.as_str()) {
                return Err(err(ErrorCode::BadRequest, "이미 닫혔거나 바뀐 질문이다"));
            }
            let q = t
                .questions
                .filter(|q| q.answer.is_none())
                .ok_or_else(|| err(ErrorCode::BadRequest, "이미 닫혔거나 바뀐 질문이다"))?;
            (q.items, q.report_hash)
        } else {
            let r = self
                .user_requests(project)?
                .into_iter()
                .find(|r| r.id == target.subject)
                .ok_or_else(|| err(ErrorCode::BadRequest, "이미 닫힌 질문이다"))?;
            match r.questions {
                Some(q) if q.report_hash == target.revision => (q.items, q.report_hash),
                Some(_) => return Err(err(ErrorCode::BadRequest, "질문이 바뀌었다")),
                None => (
                    vec![ThreadQuestion {
                        source_number: None,
                        after: None,
                        id: Some(id.into()),
                        text: r.title,
                        body: Some(r.body),
                        choices: Vec::new(),
                    }],
                    target.revision.clone(),
                ),
            }
        };
        if auto_revision.is_some_and(|revision| revision != hash) {
            return Err(err(ErrorCode::Conflict, "자동 결정 뒤 질문의 보고 판이 바뀌었다"));
        }
        let item = items.get(target.position).ok_or_else(|| err(ErrorCode::NotFound, "질문이 없다"))?;
        if item.id.as_deref() != Some(id) {
            return Err(err(ErrorCode::BadRequest, "이미 닫혔거나 바뀐 질문이다"));
        }
        let choice = choice.map(str::trim).filter(|s| !s.is_empty());
        let pick = choice
            .filter(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic())
            .map(|s| item.choice_index(s).ok_or_else(|| err(ErrorCode::BadRequest, "없는 선택지다")))
            .transpose()?;
        if pick.is_some_and(|p| p as usize >= item.choices.len()) {
            return Err(err(ErrorCode::BadRequest, "없는 선택지다"));
        }
        let text = text.or_else(|| if pick.is_none() { choice.map(str::to_string) } else { None });
        let text = text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
        if pick.is_none() && text.is_none() {
            return Err(err(ErrorCode::BadRequest, "선택지 글자나 직접 답이 필요하다"));
        }
        let answer = QuestionAnswerView {
            delivery: None,
            delivery_reason: None,
            implementation_model: None,
            comments: Vec::new(),
            picks: vec![pick],
            text,
            summary: choice.unwrap_or("직접").to_string(),
            by: if auto { "coordinator(auto)".into() } else { self.answered_by(actor) },
            at_ms: aaa_common::util::now_ms(),
        };
        // 마지막 선택은 부분 답으로 공개하지 않는다. 이전 선택과 합친 뒤 완성된 답으로만 저장한다.
        // 같은 묶음의 다른 선택이 이 검사와 부분 답 저장 사이에 끼지 못하게 한다.
        let complete = {
            let _guard = self.rec_lock.lock().unwrap();
            if target.kind == "thread" {
                let current = self.load(project, &target.subject)?;
                if current.question_answer.is_some()
                    || self.thread_question_revision(&current).as_deref() != Some(&hash)
                {
                    return Err(err(ErrorCode::Conflict, "이미 답했거나 바뀐 질문이다"));
                }
            }
            let mut picks = Vec::new();
            let mut comments = Vec::new();
            for q in &items {
                let key = q.id.as_deref().ok_or_else(|| internal("질문 번호가 없다"))?;
                let saved = self
                    .db
                    .question_target(Some(project), key)
                    .map_err(internal)?
                    .ok_or_else(|| err(ErrorCode::Conflict, "질문이 바뀌었다"))?;
                let part = if key == id {
                    if saved.draft.is_some() || saved.revision != target.revision || saved.position != target.position {
                        return Err(err(ErrorCode::Conflict, "이미 답했거나 바뀐 질문이다"));
                    }
                    Some(&answer)
                } else {
                    saved.draft.as_ref()
                };
                if let Some(part) = part {
                    picks.push(part.picks.first().copied().flatten());
                    comments.push(part.text.clone());
                }
            }
            let complete = picks.len() == items.len();
            if (!complete || target.kind != "thread")
                && !self.db.question_claim_draft(&target, &answer).map_err(internal)?
            {
                return Err(err(ErrorCode::Conflict, "이미 답했거나 바뀐 질문이다"));
            }
            complete.then_some((picks, comments))
        };
        let Some((picks, comments)) = complete else {
            self.asks_bump();
            if target.kind == "thread" {
                let rec = self.load(project, &target.subject)?;
                if let Some(pane) = rec.pane {
                    self.thread_changed(&pane);
                }
            }
            self.inbox_add_body(
                project,
                "thread-state",
                "coordinator",
                "question answered",
                &format!("{id} 질문에 일부 답함({}): {}", answer.by, answer.summary),
                answer.text.as_deref().unwrap_or_default(),
            );
            return Ok(if auto {
                FrontResponse::QuestionAnswered { id: id.into(), complete: false }
            } else {
                FrontResponse::Done
            });
        };
        let result = if target.kind == "thread" {
            self.thread_answer(project, &target.subject, &hash, picks, None, comments, actor)
                .await
                .map(Box::new)
                .map(FrontResponse::Thread)
        } else if auto {
            self.ask_answer_apply(project, &target.subject, &hash, picks, None, comments, actor)
                .map(|()| FrontResponse::Done)
        } else {
            self.ask_answer(project, &target.subject, &hash, picks, None, comments, actor)
        };
        if target.kind != "thread"
            && result
                .as_ref()
                .inspect_err(|error| aaa_common::diagnostic::observe(*error, "성공 여부만 쓰는 분기의 하위 오류"))
                .is_err()
        {
            self.db.question_set_draft(&target, target.draft.as_ref()).map_err(internal)?;
        }
        result.map(
            |response| {
                if auto { FrontResponse::QuestionAnswered { id: id.into(), complete: true } } else { response }
            },
        )
    }
}

fn catalog_written_answer(
    answer: &QuestionAnswerView,
    position: usize,
    choice: Option<String>,
) -> Option<QuestionWrittenAnswer> {
    answer
        .comments
        .get(position)
        .and_then(|comment| comment.as_deref())
        .into_iter()
        .chain(answer.text.as_deref())
        .any(|text| !text.trim().is_empty())
        .then_some(QuestionWrittenAnswer { choice })
}

fn catalog_item(
    project: &str,
    kind: &str,
    thread: &str,
    item: &ThreadQuestion,
    answer: Option<&QuestionAnswerView>,
    n: usize,
    at: u64,
) -> QuestionView {
    let pick = answer.and_then(|a| a.picks.get(n)).copied().flatten();
    let comment = answer.and_then(|a| a.comments.get(n)).and_then(|c| c.as_deref());
    let letter = pick.and_then(|p| item.choices.get(p as usize).map(|c| c.letter_at(p as usize)));
    let written_answer = answer.and_then(|a| catalog_written_answer(a, n, letter.clone()));
    QuestionView {
        short_id: item.id.clone(),
        id: item.id.clone().unwrap_or_default(),
        pane: String::new(),
        machine: "host".into(),
        project: Some(project.into()),
        thread: (!thread.is_empty()).then(|| thread.into()),
        question_kind: kind.into(),
        text: item.text.clone(),
        options: item.choices.iter().enumerate().map(|(i, c)| format!("{} {}", c.letter_at(i), c.label)).collect(),
        state: if pick.is_some() || comment.is_some() || answer.is_some_and(|a| a.summary != "일부 답함") {
            QuestionState::Answered
        } else {
            QuestionState::Open
        },
        answer: match (letter, comment) {
            (Some(letter), Some(text)) => Some(format!("{letter} + 의견: {text}")),
            (None, Some(text)) => Some(format!("직접: {text}")),
            (letter, None) => letter,
        },
        written_answer,
        withdrawal: None,
        created_at_ms: at,
        menu: None,
    }
}

#[cfg(test)]
mod tests;
