//! coordinator가 거둔 질문과 작성 thread에 보낼 알림.
use crate::{
    AgentConn, Host, err,
    orch::{ThreadRec, internal},
};
use aaa_proto::{AskKind, AskRecord, ErrorBody, ErrorCode, MessageMode, ThreadQuestion, ThreadStatus};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct WithdrawalNotice {
    id: String,
    reason: String,
}

impl Host {
    pub(crate) async fn withdraw_question(
        self: &Arc<Self>,
        project: &str,
        id: &str,
        reason: &str,
        actor: &str,
    ) -> Result<(), ErrorBody> {
        if self.coordinator_project_of_actor(actor).as_deref() != Some(project) {
            return Err(err(ErrorCode::Forbidden, "이 프로젝트의 coordinator만 보고 질문을 거둔다"));
        }
        let reason = reason.trim();
        if reason.is_empty() || reason.len() > aaa_proto::CHOICE_BODY_MAX {
            return Err(err(ErrorCode::BadRequest, "철회 까닭을 1~4096바이트로 적는다"));
        }
        let reason = aaa_common::redact::text(reason);
        let target = self
            .db
            .question_target(Some(project), id)
            .map_err(internal)?
            .filter(|target| target.kind == "thread")
            .ok_or_else(|| err(ErrorCode::NotFound, "보고 질문을 찾지 못했다"))?;
        if target.revision.starts_with("withdrawn:") {
            return Err(err(ErrorCode::Conflict, format!("{}: 이미 거둔 질문이다", target.id)));
        }
        let _thread_guard = self.claim_thread(project, &target.subject)?;
        let lock = self.report_collect_lock(project, &target.subject);
        let report_guard = lock.lock().await;
        let dir = self.project_dir(project)?;
        let rec = {
            let _rec_guard = self.rec_lock.lock().unwrap();
            let mut rec = self.load(project, &target.subject)?;
            let changed = || err(ErrorCode::Conflict, format!("{}: 이미 닫혔거나 바뀐 질문이다", target.id));
            if rec.status != ThreadStatus::Open || rec.report_hash.as_deref() != Some(target.revision.as_str()) {
                return Err(changed());
            }
            rec.questions = self.identify_questions(project, "thread", &rec.id, &target.revision, &rec.questions)?;
            if !rec.questions.get(target.position).is_some_and(|q| q.id.as_deref() == Some(&target.id)) {
                return Err(changed());
            }
            if let Some(answer) = &rec.question_answer {
                return Err(err(ErrorCode::Conflict, format!("{}: 이미 답함({})", target.id, answer.by)));
            }
            for (position, q) in rec.questions.iter_mut().enumerate() {
                q.source_number.get_or_insert(position as u32 + 1);
            }
            if target.draft.is_some() {
                return Err(err(ErrorCode::Conflict, format!("{}: 이미 일부 답을 받은 질문이다", target.id)));
            }
            let question = rec.questions.remove(target.position);
            let now = aaa_common::util::now_ms();
            let mut record = AskRecord {
                id: aaa_common::util::new_id(),
                report_id: self.thread_report_id(project, &rec.id, rec.report_hash.as_deref()),
                question_id: Some(target.id.clone()),
                kind: AskKind::Question,
                subject: rec.id.clone(),
                title: rec.title.clone(),
                asked_ms: rec.report_changed_ms.unwrap_or(rec.updated_at_ms),
                done_ms: now,
                by: "coordinator".into(),
                summary: "질문 철회".into(),
                items: vec![question.clone()],
                answer: None,
                withdrawal_reason: Some(reason.clone()),
                body: None,
                files_base: None,
                revisions: Vec::new(),
                thread: None,
                correction: None,
            };
            rec.withdrawn_questions.push(question);
            if rec.work_dir.is_some() {
                rec.withdrawal_notices.push(WithdrawalNotice { id: target.id.clone(), reason });
            }
            // 같은 본문에서 카드 묶음이 달라졌다. 이미 열린 웹 답 입력과 거부했던 보고를 다시 확인한다.
            rec.updated_at_ms = now;
            rec.rejected_question_report_hash = None;
            if rec.questions.is_empty() {
                rec.question_warning = None;
                rec.question_evidence = None;
                rec.question_missing.clear();
            }
            let clean = aaa_common::redact::json(rec.clone()).map_err(|_| internal("thread 기록 가림 거부"))?;
            let json = serde_json::to_string(&clean).map_err(internal)?;
            let root = dir.join("asks").join(&record.id);
            match Self::snapshot_question_at(&dir, &rec.id, &record.items, &root, record.report_id.as_deref()) {
                Ok(()) => record.files_base = Some(crate::asks::record_files_base(project, &record.id)),
                Err(e) => tracing::warn!(thread = %rec.id, "거둔 질문의 사본을 다 두지 못했다: {e:#}"),
            }
            let saved =
                aaa_common::redact::json(record).map_err(|_| internal("질문 철회 기록 가림 거부")).and_then(|record| {
                    self.db.withdraw_question(&target, &rec.questions, &json, &record, actor).map_err(internal)
                });
            if !matches!(saved, Ok(true)) {
                aaa_common::diagnostic::ignored(
                    std::fs::remove_dir_all(root),
                    "저장하지 않은 철회 사본을 정리하지 못했다",
                );
                saved?;
                return Err(err(ErrorCode::Conflict, format!("{}: 이미 답했거나 바뀐 질문이다", target.id)));
            }
            rec
        };
        self.asks_bump();
        self.bump();
        aaa_common::diagnostic::ignored(
            self.thread_events.send(self.thread_view(&rec)),
            "수신자가 끝난 뒤에도 질문 철회는 마친다",
        );
        self.flow(&rec, "question_withdrawn", None, target.id);
        aaa_common::diagnostic::ignored(
            self.reconcile_question_requests(project),
            "질문 철회 뒤 연결된 요청을 정리하지 못했다",
        );
        drop(report_guard);
        self.refresh_report(project, &rec.id);
        Ok(())
    }

    pub(crate) async fn deliver_withdrawal_notices(self: &Arc<Self>, rec: &ThreadRec, work: &str, conn: &AgentConn) {
        for notice in &rec.withdrawal_notices {
            let data = serde_json::json!({
                "kind": "question-withdrawn",
                "thread": rec.id,
                "question": notice.id,
                "reason": notice.reason,
                "note": "coordinator가 질문을 거뒀다. 이 알림에는 답이나 승인이 없다."
            });
            if let Err(e) = crate::automation_thread::write_inputs(
                conn,
                work,
                [(format!("question-withdrawn-{}", notice.id), data.to_string())],
            )
            .await
            {
                tracing::warn!(thread = %rec.id, "질문 철회 알림 파일 저장 실패: {}", e.message);
                return;
            }
            if let Err(e) = self.update_rec(&rec.project, &rec.id, |r| {
                r.withdrawal_notices.retain(|n| n.id != notice.id);
            }) {
                tracing::warn!(thread = %rec.id, "질문 철회 알림의 완료 기록 실패: {}", e.message);
                return;
            }
            let host = self.clone();
            let project = rec.project.clone();
            let thread = rec.id.clone();
            let body = format!(
                "[aaa 질문 철회]\n{}를 coordinator가 거뒀다. 답이나 승인은 없다.\n까닭: {}",
                notice.id, notice.reason
            );
            tokio::spawn(async move {
                aaa_common::diagnostic::ignored(
                    Box::pin(host.thread_message(&project, &thread, body, MessageMode::Queue, "host")).await,
                    "질문 철회 알림은 thread inbox에 남아 있다",
                );
            });
        }
    }
}

/// 새 보고에 그대로 남은 철회 카드만 뺀다. 내용이 같은 다른 열린 카드는 먼저 보존한다.
pub(crate) fn suppress_withdrawn(rec: &ThreadRec, items: &mut Vec<ThreadQuestion>) -> Vec<ThreadQuestion> {
    if rec.withdrawn_questions.is_empty() {
        return Vec::new();
    }
    let same = crate::question_repeat::same_question;
    let mut matched = vec![false; items.len()];
    for open in &rec.questions {
        if let Some(n) = items.iter().enumerate().position(|(n, item)| !matched[n] && same(open, item)) {
            matched[n] = true;
        }
    }
    let mut suppressed = vec![false; items.len()];
    let mut retained = Vec::new();
    for withdrawn in &rec.withdrawn_questions {
        if let Some(n) =
            items.iter().enumerate().position(|(n, item)| !matched[n] && !suppressed[n] && same(withdrawn, item))
        {
            suppressed[n] = true;
            retained.push(withdrawn.clone());
        }
    }
    if !retained.is_empty() {
        *items = std::mem::take(items)
            .into_iter()
            .enumerate()
            .filter(|(n, _)| !suppressed[*n])
            .map(|(n, mut item)| {
                item.source_number.get_or_insert(n as u32 + 1);
                item
            })
            .collect();
    }
    retained
}
