//! 할 일·thread별 auto mode의 자동 결정 원장. 웹은 사본을 그릴 뿐이다.
use crate::{
    Host,
    asks::ASK_KEEP_DAYS,
    err,
    orch::{ThreadRec, internal},
};
use aaa_common::util::now_ms;
use aaa_proto::{AutoDecision, AutoDecisionNote, ErrorBody, ErrorCode, FrontResponse, ThreadQuestion};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Default, Serialize, Deserialize)]
struct Document {
    #[serde(default)]
    decisions: Vec<AutoDecision>,
    /// 지운 기록 중 답을 전달하지 못했거나 전달 여부를 모르는 ID. 지운 뒤에도 같은 질문에 자동 재전송하지 않는다.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    forgotten: Vec<String>,
}
fn key(project: &str) -> String {
    format!("auto-mode:{project}")
}
fn decode(raw: Option<String>) -> anyhow::Result<Document> {
    raw.map(|s| serde_json::from_str(&s)).transpose().map(|v| v.unwrap_or_default()).map_err(Into::into)
}
fn nonempty(s: &str, field: &str) -> Result<(), ErrorBody> {
    if s.trim().is_empty() || s.len() > 16384 {
        return Err(err(ErrorCode::BadRequest, format!("{field}: 비어 있거나 16KiB를 넘는다")));
    }
    Ok(())
}
impl Host {
    fn auto_document(&self, project: &str) -> Result<Document, ErrorBody> {
        decode(self.db.meta(&key(project)).map_err(internal)?).map_err(internal)
    }
    /// 원장 그대로(채우기 없음, 저장 순서).
    pub(crate) fn auto_decisions_raw(&self, project: &str) -> Result<Vec<AutoDecision>, ErrorBody> {
        Ok(self.auto_document(project)?.decisions)
    }
    pub(crate) fn auto_decisions(&self, project: &str) -> Result<Vec<AutoDecision>, ErrorBody> {
        let mut records = self.auto_document(project)?.decisions;
        self.auto_fill_reports(project, &mut records)?;
        self.auto_fill_copies(project, &mut records);
        records.reverse();
        Ok(records)
    }
    /// 보고 사본 없이 저장한 옛 auto-decision post 결정에 그때 판의 보고를 `asks/<결정 ID>/report.md`로 한 번 떠 두고 그 주소를 채운다.
    /// 원장은 고치지 않는다. 사본은 결정을 지울 때 함께 지워진다. 판 원문이 없으면 비워 둔다.
    fn auto_fill_copies(&self, project: &str, records: &mut [AutoDecision]) {
        if !records.iter().any(|d| d.files_base.is_none() && d.report_id.is_some()) {
            return;
        }
        let Ok(dir) = self
            .project_dir(project)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "보고 사본 없이 카드를 보인다"))
        else {
            return;
        };
        for d in records.iter_mut().filter(|d| d.files_base.is_none()) {
            let Some(report) = d.report_id.as_deref() else { continue };
            if !crate::library::safe_rel(&d.id) || d.id.contains('/') || !crate::library::safe_rel(report) {
                continue;
            }
            let root = dir.join("asks").join(&d.id);
            let copy = root.join("report.md");
            let from = dir.join("threads").join(format!("{report}.md"));
            if copy.is_file() {
                d.files_base = Some(crate::asks::record_files_base(project, &d.id));
                continue;
            }
            if !from.is_file() {
                continue;
            }
            // 다른 읽기가 반쯤 쓴 사본을 보지 않게 임시 파일에 쓰고 이름을 바꾼다.
            let part = root.join(format!(".report.md.{}", aaa_common::util::new_id()));
            let made = std::fs::create_dir_all(&root)
                .and_then(|_| std::fs::copy(&from, &part))
                .and_then(|_| std::fs::rename(&part, &copy))
                .inspect_err(|error| aaa_common::diagnostic::observe(error, "보고 사본 없이 카드를 보인다"));
            if made.is_err() {
                aaa_common::diagnostic::ignored(
                    std::fs::remove_file(&part),
                    "정리 실패가 본 작업의 결과를 덮지 않게 한다",
                );
                continue;
            }
            // 읽는 사이 결정이 지워졌으면(지우기·보존 기간 정리) 되살린 사본을 남기지 않는다.
            if !self.auto_document(project).is_ok_and(|doc| doc.decisions.iter().any(|r| r.id == d.id)) {
                aaa_common::diagnostic::ignored(
                    std::fs::remove_dir_all(&root),
                    "정리 실패가 본 작업의 결과를 덮지 않게 한다",
                );
                continue;
            }
            d.files_base = Some(crate::asks::record_files_base(project, &d.id));
        }
    }
    /// 보고 판을 기록하기 전(FRONT_API 1.210 이전)의 결정은 같은 질문 ID의 답 기록에서 그때 판과 thread 제목을 채운다.
    /// 원장은 고치지 않는다. 묶음 질문을 다 답하기 전이라 답 기록이 없으면 비워 둔다. 「답할 것」 쪽 읽기처럼 기록 본문은 풀지 않는다.
    fn auto_fill_reports(&self, project: &str, records: &mut [AutoDecision]) -> Result<(), ErrorBody> {
        if !records.iter().any(|d| d.report_id.is_none() && d.question.id.is_some()) {
            return Ok(());
        }
        let mut found: std::collections::HashMap<(String, String), (String, String)> = Default::default();
        for (subject, question, report, title) in self.db.ask_question_reports(project).map_err(internal)? {
            found.entry((subject, question)).or_insert((report, title));
        }
        for d in records.iter_mut().filter(|d| d.report_id.is_none()) {
            let Some(q) = d.question.id.clone() else { continue };
            if let Some((report, title)) = found.get(&(d.subject.clone(), q)) {
                d.report_id = Some(report.clone());
                if d.title.is_none() && !title.is_empty() {
                    d.title = Some(title.clone());
                }
            }
        }
        Ok(())
    }
    /// 장시간 켜 둬도 일반 질문·CLI 응답의 1MiB frame을 자동 기록이 채우지 않는다.
    pub(crate) fn auto_decision_page(
        &self,
        project: &str,
        before: Option<&str>,
        id: Option<&str>,
    ) -> Result<(Vec<AutoDecision>, Option<String>), ErrorBody> {
        let records = self.auto_decisions(project)?;
        if let Some(id) = id {
            return Ok((records.into_iter().filter(|d| d.id == id).collect(), None));
        }
        let start = match before {
            Some(id) => records
                .iter()
                .position(|d| d.id == id)
                .map(|n| n + 1)
                .ok_or_else(|| err(ErrorCode::BadRequest, "자동 결정 목록의 기준 ID가 없다"))?,
            None => 0,
        };
        let mut page = Vec::new();
        let mut bytes = 0;
        let mut next = None;
        for d in records.into_iter().skip(start) {
            let size = serde_json::to_vec(&d).map_err(internal)?.len();
            if !page.is_empty() && (page.len() >= 50 || bytes + size > 128 * 1024) {
                next = page.last().map(|r: &AutoDecision| r.id.clone());
                break;
            }
            bytes += size;
            page.push(d);
        }
        Ok((page, next))
    }
    fn auto_authorize_thread(&self, project: &str, thread: &str, actor: &str) -> Result<ThreadRec, ErrorBody> {
        if self.coordinator_project_of_actor(actor).as_deref() != Some(project) {
            return Err(err(ErrorCode::Forbidden, "해당 프로젝트의 검증된 coordinator pane만 자동으로 답한다"));
        }
        let tid = aaa_proto::canonical_short_id(thread, 't').unwrap_or_else(|| thread.to_string());
        let rec = self.load(project, &tid)?;
        if !self.thread_auto_mode(&rec) {
            return Err(err(ErrorCode::BadRequest, format!("{}의 auto mode가 꺼져 있다", rec.id)));
        }
        Ok(rec)
    }
    /// 저장·켜짐 확인·중복 예약을 같은 SQLite transaction에서 한다. 끄기 뒤 새 답은 들어가지 않는다.
    pub(crate) fn auto_reserve(&self, project: &str, rec: &ThreadRec, decision: AutoDecision) -> Result<(), ErrorBody> {
        if !self.thread_auto_mode(rec) {
            return Err(err(ErrorCode::BadRequest, format!("{}의 auto mode가 꺼져 있다", rec.id)));
        }
        self.db
            .update_meta(&key(project), |raw| {
                let mut d = decode(raw)?;
                anyhow::ensure!(
                    !d.decisions.iter().any(|r| r.id == decision.id) && !d.forgotten.contains(&decision.id),
                    "이미 자동 답을 시도했다. 전달 기록을 확인하고 자동 재전송하지 않는다"
                );
                d.decisions.push(decision);
                Ok(serde_json::to_string(&d)?)
            })
            .map_err(internal)?;
        self.asks_bump();
        Ok(())
    }
    pub(crate) fn auto_finish(&self, project: &str, id: &str, failure: Option<String>) -> Result<(), ErrorBody> {
        self.db
            .update_meta(&key(project), |raw| {
                let mut d = decode(raw)?;
                let r = d
                    .decisions
                    .iter_mut()
                    .find(|r| r.id == id)
                    .ok_or_else(|| anyhow::anyhow!("자동 결정 원장이 없다: {id}"))?;
                if r.outcome == "pending" {
                    r.outcome = if failure.is_some() { "failed" } else { "answered" }.into();
                    r.error = failure;
                }
                Ok(serde_json::to_string(&d)?)
            })
            .map_err(internal)?;
        self.asks_bump();
        Ok(())
    }
    pub(crate) async fn auto_answer(
        self: &Arc<Self>,
        project: &str,
        id: &str,
        choice: Option<String>,
        text: Option<String>,
        reason: String,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        if self.coordinator_project_of_actor(actor).as_deref() != Some(project) {
            return Err(err(ErrorCode::Forbidden, "해당 프로젝트의 검증된 coordinator pane만 자동으로 답한다"));
        }
        nonempty(&reason, "까닭")?;
        let t = self
            .db
            .question_target(Some(project), id)
            .map_err(internal)?
            .ok_or_else(|| err(ErrorCode::NotFound, "자동 답은 현재 질문 ID(q-NNNN)에만 보낸다"))?;
        let id = t.id.as_str();
        if t.kind == "harness" {
            return Err(err(ErrorCode::Forbidden, "확인창·권한·신뢰 질문은 사용자만 답한다"));
        }
        if t.kind != "thread" {
            return Err(err(ErrorCode::BadRequest, "자동 답은 auto mode가 켜진 thread의 질문에만 보낸다"));
        }
        let rec = self.auto_authorize_thread(project, &t.subject, actor)?;
        if t.draft.is_some() {
            return Err(err(ErrorCode::BadRequest, "이미 답한 질문이다"));
        }
        let thread = self.thread_show(project, &t.subject)?;
        if thread.report_hash.as_deref() != Some(t.revision.as_str()) {
            return Err(err(ErrorCode::BadRequest, "질문이 바뀌었거나 닫혔다"));
        }
        let qs = thread
            .questions
            .filter(|q| q.answer.is_none())
            .ok_or_else(|| err(ErrorCode::BadRequest, "질문이 바뀌었거나 닫혔다"))?;
        let question = qs.items.get(t.position).cloned().ok_or_else(|| err(ErrorCode::NotFound, "질문 위치가 없다"))?;
        if aaa_proto::auto_question_exception(&question) {
            return Err(err(ErrorCode::Forbidden, "사용자 전용 질문이다. 예외 카드에서 사용자가 답해야 한다"));
        }
        let value = choice.as_deref().or(text.as_deref()).unwrap_or_default().trim();
        nonempty(value, "답")?;
        let pick = (value.len() == 1 && value.as_bytes()[0].is_ascii_alphabetic())
            .then(|| question.choice_index(value).ok_or_else(|| err(ErrorCode::BadRequest, "없는 선택지다")))
            .transpose()?;
        if pick.is_some_and(|n| n as usize >= question.choices.len()) {
            return Err(err(ErrorCode::BadRequest, "없는 선택지다"));
        }
        let decision_id = format!("auto-{id}");
        let doc = self.auto_document(project)?;
        if doc.decisions.iter().any(|d| d.id == decision_id) || doc.forgotten.contains(&decision_id) {
            return Err(err(ErrorCode::BadRequest, "이미 자동 답을 시도했다. 기록을 확인한다"));
        }
        let dir = self.project_dir(project)?;
        let snapshot = dir.join("asks").join(&decision_id);
        Self::snapshot_question_at(&dir, &rec.id, &qs.items, &snapshot, thread.report_id.as_deref())
            .map_err(internal)?;
        let files_base = Some(format!("/api/v1/projects/{project}/asks/{decision_id}/"));
        self.auto_reserve(
            project,
            &rec,
            AutoDecision {
                id: decision_id.clone(),
                run: 0,
                subject: rec.id.clone(),
                question,
                choice: value.into(),
                pick,
                reason: reason.trim().into(),
                action: "질문 답을 기록함(묶음 질문은 모두 답한 뒤 전달)".into(),
                reversible: None,
                decided_by: "coordinator(auto)".into(),
                at_ms: now_ms(),
                outcome: "pending".into(),
                error: None,
                reviewed: false,
                reconsideration: None,
                files_base,
                report_id: thread.report_id.clone(),
                title: Some(thread.title.clone()),
                review: qs.review,
            },
        )?;
        let result = self.reply_by_id_inner(project, id, choice.as_deref(), text, actor, Some(&qs.report_hash)).await;
        self.auto_finish(project, &decision_id, result.as_ref().err().map(|e| e.message.clone()))?;
        result
    }
    pub(crate) fn auto_decision_review(
        &self,
        project: &str,
        id: &str,
        answer: Option<String>,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        self.project_dir(project)?;
        if let Some(s) = &answer {
            nonempty(s, "새 답")?;
        }
        let mut changed = false;
        self.db
            .update_meta(&key(project), |raw| {
                let mut d = decode(raw)?;
                let r = d
                    .decisions
                    .iter_mut()
                    .find(|r| r.id == id)
                    .ok_or_else(|| anyhow::anyhow!("자동 결정이 없다: {id}"))?;
                changed = if answer.is_some() { r.reconsideration != answer } else { !r.reviewed };
                r.reviewed = true;
                if answer.is_some() {
                    r.reconsideration = answer.clone();
                }
                Ok(serde_json::to_string(&d)?)
            })
            .map_err(internal)?;
        if changed {
            if let Some(answer) = answer {
                self.inbox_add_body(
                    project,
                    "auto-decision",
                    "coordinator",
                    "auto decision reconsider",
                    &format!("{id} 사용자가 다른 답으로 다시 정함"),
                    &format!(
                        "새 답: {answer}\n이미 실행한 작업은 host가 되돌리지 않았다. 기존 결정과 실행 상태를 확인하고 되돌릴 수 있는지 판단한다."
                    ),
                );
            }
            self.db.audit(actor, "auto_decision_review", &format!("{project} {id}"));
            self.asks_bump();
        }
        let (decisions, next) = self.auto_decision_page(project, None, Some(id))?;
        Ok(FrontResponse::AutoDecisions { decisions, next })
    }
    /// 자동 결정 기록을 지운다(모든 기기). 이미 실행한 일은 되돌리지 않는다.
    pub(crate) fn auto_decision_forget(
        &self,
        project: &str,
        ids: &[String],
        all: bool,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        self.project_dir(project)?;
        if ids.is_empty() && !all {
            return Err(err(ErrorCode::BadRequest, "지울 자동 결정 ID나 all이 필요하다"));
        }
        let gone = self.auto_decision_remove(project, |r| all || ids.contains(&r.id))?;
        if gone == 0 {
            return self.asks_after(project);
        }
        self.db.audit(actor, "auto_decision_forget", &format!("{project} {gone}"));
        self.asks_bump();
        self.asks_after(project)
    }
    /// 결정한 지 [`ASK_KEEP_DAYS`]일이 지난 자동 결정을 지우고(ticker, 「답한 것」과 같은 기준), 질문이 닫혀 더는 자동 답을 받을 수
    /// 없는 `forgotten` ID를 뺀다.
    pub(crate) fn auto_prune_pass(&self, now_ms: u64) {
        let cutoff = now_ms.saturating_sub(u64::from(ASK_KEEP_DAYS) * 86_400_000);
        let Ok(projects) = self
            .db
            .meta_suffixes("auto-mode:")
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "다음 ticker에서 다시 정리한다"))
        else {
            return;
        };
        let mut changed = false;
        for project in projects {
            let pruned = self.auto_document(&project).and_then(|d| {
                let gone = if d.decisions.iter().any(|r| r.at_ms < cutoff) {
                    self.auto_decision_remove(&project, |r| r.at_ms < cutoff)?
                } else {
                    0
                };
                let left = self.auto_forgotten_prune(&project)?;
                Ok(gone > 0 || left)
            });
            match pruned {
                Ok(c) => changed |= c,
                Err(e) => tracing::warn!(project=%project, "자동 결정 보존 기간 정리 실패: {}", e.message),
            }
        }
        if changed {
            self.asks_bump();
        }
    }
    /// 고른 결정을 원장에서 빼고 질문 사본과, 자동 답만으로 된 「답한 것」 기록도 지워 다른 목록에 다시 나타나지 않게 한다. 답을
    /// 전달하지 못했거나 전달 여부를 모르는 ID는 `forgotten`에 남겨 같은 질문에 자동 재전송하지 않는다(§8.479). 지운 수를 준다.
    fn auto_decision_remove(&self, project: &str, pick: impl Fn(&AutoDecision) -> bool) -> Result<usize, ErrorBody> {
        let mut gone = Vec::new();
        let mut kept = std::collections::BTreeSet::new();
        self.db
            .update_meta(&key(project), |raw| {
                let mut d = decode(raw)?;
                let (out, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut d.decisions).into_iter().partition(&pick);
                for r in out.iter().filter(|r| r.outcome != "answered") {
                    if !d.forgotten.contains(&r.id) {
                        d.forgotten.push(r.id.clone());
                    }
                }
                kept = keep.iter().filter(|r| r.outcome == "answered").filter_map(|r| r.question.id.clone()).collect();
                d.decisions = keep;
                gone = out;
                Ok(serde_json::to_string(&d)?)
            })
            .map_err(internal)?;
        if gone.is_empty() {
            return Ok(0);
        }
        let Ok(dir) = self.project_dir(project) else {
            return Ok(gone.len());
        };
        for r in &gone {
            aaa_common::diagnostic::ignored(
                std::fs::remove_dir_all(dir.join("asks").join(&r.id)),
                "정리 실패가 본 작업의 결과를 덮지 않게 한다",
            );
        }
        let removed: std::collections::BTreeSet<String> =
            gone.iter().filter(|r| r.outcome == "answered").filter_map(|r| r.question.id.clone()).collect();
        let records: Vec<String> = self
            .db
            .ask_list(project)
            .map_err(internal)?
            .into_iter()
            .filter(|a| {
                let qs: Vec<&str> = a.items.iter().filter_map(|q| q.id.as_deref()).collect();
                !a.items.is_empty()
                    && qs.len() == a.items.len()
                    && qs.iter().all(|q| removed.contains(*q) || kept.contains(*q))
                    && qs.iter().any(|q| removed.contains(*q))
            })
            .map(|a| a.id)
            .collect();
        if !records.is_empty() {
            for id in self.db.ask_delete(project, Some(&records)).map_err(internal)? {
                aaa_common::diagnostic::ignored(
                    std::fs::remove_dir_all(dir.join("asks").join(id)),
                    "정리 실패가 본 작업의 결과를 덮지 않게 한다",
                );
            }
        }
        Ok(gone.len())
    }
    fn auto_forgotten_prune(&self, project: &str) -> Result<bool, ErrorBody> {
        let forgotten = self.auto_document(project)?.forgotten;
        if forgotten.is_empty() {
            return Ok(false);
        }
        let open = match self.project_dir(project) {
            Ok(_) => self.auto_open_questions(project)?,
            Err(_) => Default::default(),
        };
        let stale = |id: &String| !id.strip_prefix("auto-").is_some_and(|q| open.contains(q));
        if !forgotten.iter().any(stale) {
            return Ok(false);
        }
        let mut changed = false;
        self.db
            .update_meta(&key(project), |raw| {
                let mut d = decode(raw)?;
                let before = d.forgotten.len();
                d.forgotten.retain(|id| !stale(id));
                changed = d.forgotten.len() != before;
                Ok(serde_json::to_string(&d)?)
            })
            .map_err(internal)?;
        Ok(changed)
    }
    /// 지금 답을 기다리는 thread 질문 ID(`auto_answer`가 받는 범위). 끝난 thread도 다시 열릴 수 있어 넣는다.
    fn auto_open_questions(&self, project: &str) -> Result<std::collections::BTreeSet<String>, ErrorBody> {
        let mut ids = std::collections::BTreeSet::new();
        for t in self.threads_of(Some(project), None)? {
            if let Some(q) = t.questions.as_ref().filter(|q| q.answer.is_none()) {
                if q.items.iter().any(|q| q.id.is_none()) {
                    return Err(err(
                        ErrorCode::Internal,
                        format!("{} 질문 ID를 읽지 못해 forgotten을 그대로 둔다", t.id),
                    ));
                }
                ids.extend(q.items.iter().filter_map(|q| q.id.clone()));
            }
        }
        Ok(ids)
    }
    pub(crate) fn auto_exception_count(&self, project: &str) -> Result<u32, ErrorBody> {
        let mut ids = std::collections::BTreeSet::new();
        for q in self.questions(false).iter().filter(|q| q.project.as_deref() == Some(project)) {
            ids.insert(format!("harness:{}", q.id));
        }
        let mut add = |q: &ThreadQuestion| -> Result<(), ErrorBody> {
            if aaa_proto::auto_question_exception(q)
                && let Some(id) = q.id.as_ref()
                && self.db.question_target(Some(project), id).map_err(internal)?.is_some_and(|t| t.draft.is_none())
            {
                ids.insert(id.clone());
            }
            Ok(())
        };
        for t in self
            .threads_of(Some(project), None)?
            .iter()
            .filter(|t| t.status != aaa_proto::ThreadStatus::Resolved && t.auto_mode)
        {
            if let Some(q) = t.questions.as_ref().filter(|q| q.answer.is_none()) {
                for q in &q.items {
                    add(q)?;
                }
            }
        }
        Ok(ids.len() as u32)
    }
    pub(crate) fn auto_post_decision(
        &self,
        project: &str,
        input: &aaa_proto::PostInput,
        id: &str,
        actor: &str,
    ) -> Result<(ThreadRec, AutoDecision), ErrorBody> {
        if self.coordinator_project_of_actor(actor).as_deref() != Some(project) {
            return Err(err(ErrorCode::Forbidden, "해당 프로젝트의 검증된 coordinator pane만 자동으로 답한다"));
        }
        let note: AutoDecisionNote = serde_json::from_str(&input.body)
            .map_err(|e| err(ErrorCode::BadRequest, format!("auto-decision JSON 본문: {e}")))?;
        for (name, value) in [
            ("thread", &note.thread),
            ("질문", &note.question),
            ("답", &note.answer),
            ("까닭", &note.reason),
            ("진행함", &note.action),
        ] {
            nonempty(value, name)?;
        }
        let detail = note.detail.map(|d| d.trim().to_string()).filter(|d| !d.is_empty());
        if let Some(d) = &detail {
            nonempty(d, "자세히")?;
        }
        let rec = self.auto_authorize_thread(project, &note.thread, actor)?;
        let question = ThreadQuestion {
            source_number: None,
            id: None,
            text: note.question,
            body: detail,
            after: None,
            choices: vec![],
        };
        if aaa_proto::auto_question_exception(&question) {
            return Err(err(ErrorCode::Forbidden, "사용자 전용 질문은 auto-decision으로 대신할 수 없다"));
        }
        // 자동 답처럼 그때 thread 보고와 `detail`이 가리킨 library 파일을 떠 둔다. 카드는 이 사본의 첫 줄·요약·전체를 보인다.
        let thread = self.thread_show(project, &rec.id)?;
        // post 원장 저장이 실패한 번호는 다시 쓰일 수 있다. 이미 원장에 있는 결정의 사본을 덮거나 지우지 않게 먼저 거절한다.
        let doc = self.auto_document(project)?;
        if doc.decisions.iter().any(|d| d.id == id) || doc.forgotten.iter().any(|f| f == id) {
            return Err(err(ErrorCode::BadRequest, "이미 자동 결정 원장에 있는 번호다. 기록을 확인한다"));
        }
        let dir = self.project_dir(project)?;
        let root = dir.join("asks").join(id);
        if let Err(e) = Self::snapshot_question_at(
            &dir,
            &rec.id,
            std::slice::from_ref(&question),
            &root,
            thread.report_id.as_deref(),
        ) {
            aaa_common::diagnostic::ignored(
                std::fs::remove_dir_all(&root),
                "정리 실패가 본 작업의 결과를 덮지 않게 한다",
            );
            return Err(internal(e));
        }
        let decision = AutoDecision {
            id: id.into(),
            run: 0,
            subject: rec.id.clone(),
            question,
            choice: note.answer,
            pick: None,
            reason: note.reason,
            action: note.action,
            reversible: Some(note.reversible),
            decided_by: "coordinator(auto)".into(),
            at_ms: now_ms(),
            outcome: "pending".into(),
            error: None,
            reviewed: false,
            reconsideration: None,
            files_base: Some(crate::asks::record_files_base(project, id)),
            report_id: thread.report_id,
            title: Some(thread.title),
            review: false,
        };
        Ok((rec, decision))
    }
}

#[cfg(test)]
mod tests;
