//! 아직 쓰지 않은 카드 답과 메시지를 같은 실행의 입력창에 전달한다.

use std::sync::Arc;

use aaa_proto::{
    AgentActivity, AnswerDelivery, BriefState, DeliveryState, ErrorBody, ErrorCode, MessageInput, MessageView,
    QuestionAnswerView, ThreadQuestion, ThreadStage, ThreadStatus,
};
use serde::{Deserialize, Serialize};

use crate::db::MessageWithdrawal;
use crate::orch::{ThreadRec, internal};
use crate::{Host, err};

const WAITING: &str = "answer_waiting";
// 구판 host의 일반 답 배달 루프도 전환 전 pane에 이 답을 쓰면 안 된다.
const RESTART: &str = "answer_restart";
pub(crate) const WAITING_EVENT: &str = "question answer waiting";
pub(crate) const MESSAGE_WAITING_EVENT: &str = "message waiting";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct DeliveryPane {
    pub(crate) machine: String,
    pub(crate) pane: String,
    pane_started_ms: u64,
    pane_boot_id: String,
    harness_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) codex_resume_session: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) require_receipt: bool,
}

impl DeliveryPane {
    pub(crate) fn thread_matches(&self, rec: &ThreadRec) -> bool {
        rec.status == ThreadStatus::Open
            && rec.brief == BriefState::Delivered
            && rec.machine_id == self.machine
            && rec.pane.as_deref() == Some(self.pane.as_str())
    }

    fn bind_codex_resume(&mut self, rec: &ThreadRec) {
        if self.codex_resume_session.is_none()
            && self.require_receipt
            && rec.profile_restart_pane.as_deref() == Some(&self.pane)
            && let Some(launch) = rec.launch.as_ref().filter(|l| l.harness == "codex")
            && let Some(key) = launch.session_key.as_ref().filter(|key| aaa_common::util::harness_session_ok(key))
            && self.harness_session.as_ref().is_none_or(|observed| observed == key)
        {
            self.codex_resume_session = Some(key.clone());
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct PendingMessage {
    #[serde(flatten)]
    pub(crate) message: MessageView,
    pub(crate) target: DeliveryPane,
    pub(crate) input_stamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct CarriedAnswer {
    pub(crate) report: String,
    pub(crate) report_changed_ms: Option<u64>,
    pub(crate) report_id: Option<String>,
    pub(crate) items: Vec<ThreadQuestion>,
    pub(crate) answer: QuestionAnswerView,
}

impl CarriedAnswer {
    pub(crate) fn original(&self, rec: &ThreadRec) -> ThreadRec {
        ThreadRec {
            report_hash: Some(self.report.clone()),
            report_changed_ms: self.report_changed_ms,
            questions: self.items.clone(),
            question_answer: Some(self.answer.clone()),
            ..rec.clone()
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct AnswerTarget {
    report: String,
    project: String,
    thread: String,
    report_changed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    report_id: Option<String>,
    #[serde(flatten)]
    pub(crate) delivery_pane: DeliveryPane,
    answer_at_ms: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    require_idle_prompt: bool,
}

impl AnswerTarget {
    pub(crate) fn same_report(&self, rec: &ThreadRec) -> bool {
        rec.report_hash.as_deref() == Some(self.report.as_str()) && rec.report_changed_ms == self.report_changed_ms
    }

    pub(crate) fn landing_changed_before_enter(&self, rec: &ThreadRec, input: Option<MessageInput>) -> bool {
        rec.report_stage == Some(ThreadStage::Landing)
            && !self.same_report(rec)
            && !self.same_answer(rec)
            && matches!(
                input,
                Some(MessageInput::NotWritten | MessageInput::PasteUnconfirmed | MessageInput::DraftWritten)
            )
    }

    fn matches_receipt(&self, receipt: &CarriedAnswer) -> bool {
        receipt.report == self.report
            && receipt.report_changed_ms == self.report_changed_ms
            && receipt.answer.at_ms == self.answer_at_ms
    }

    fn receipt<'a>(&self, rec: &'a ThreadRec) -> Option<&'a CarriedAnswer> {
        rec.carried_answers.iter().find(|r| self.matches_receipt(r))
    }

    fn same_answer(&self, rec: &ThreadRec) -> bool {
        self.receipt(rec).is_some()
            || self.same_report(rec) && rec.question_answer.as_ref().is_some_and(|a| a.at_ms == self.answer_at_ms)
    }

    pub(crate) fn thread_matches(&self, rec: &ThreadRec) -> bool {
        self.same_answer(rec) && self.thread_pane_matches(rec)
    }

    fn thread_pane_matches(&self, rec: &ThreadRec) -> bool {
        self.delivery_pane.thread_matches(rec)
    }
}

/// 즉시 전환은 미답 카드, 대기 뒤 전환은 이미 접수한 그 답에만 허용한다.
pub(crate) enum CardRestart {
    Initial(String),
    Pending(Box<AnswerTarget>),
}

impl CardRestart {
    pub(crate) fn report(&self) -> &str {
        match self {
            Self::Initial(report) => report,
            Self::Pending(target) => &target.report,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct PendingAnswer {
    #[serde(flatten)]
    pub(crate) message: MessageView,
    pub(crate) answer_target: AnswerTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) input_stamp: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    restart_actor: Option<String>,
}

#[derive(Clone, Copy)]
pub(crate) enum CardSend<'a> {
    Initial(&'a AnswerTarget, &'a str),
    Resume(&'a PendingAnswer),
}

pub(crate) enum MessageOrigin<'a> {
    Ordinary,
    Coordinator,
    Card(CardSend<'a>),
}

impl CardSend<'_> {
    pub(crate) fn target(&self) -> &AnswerTarget {
        match self {
            Self::Initial(target, _) => target,
            Self::Resume(pending) => &pending.answer_target,
        }
    }

    pub(crate) fn requires_idle_prompt(&self) -> bool {
        self.target().require_idle_prompt
    }
}

impl Host {
    pub(crate) fn answer_target(
        &self,
        rec: &ThreadRec,
        report: &str,
        answer_at_ms: u64,
    ) -> Result<AnswerTarget, ErrorBody> {
        let pane = rec.pane.as_ref().ok_or_else(|| err(ErrorCode::BadRequest, "thread 세션이 없다"))?;
        self.check_running(pane)?;
        Ok(AnswerTarget {
            report: report.into(),
            project: rec.project.clone(),
            thread: rec.id.clone(),
            report_changed_ms: rec.report_changed_ms,
            report_id: self.question_report_version(rec),
            delivery_pane: self.thread_delivery_pane(rec, pane)?,
            answer_at_ms,
            require_idle_prompt: false,
        })
    }

    pub(crate) fn delivery_pane(&self, machine: &str, pane: &str) -> Result<DeliveryPane, ErrorBody> {
        let inner = self.inner.lock().unwrap();
        let record = inner.panes.get(pane).ok_or_else(|| err(ErrorCode::NotFound, "pane이 없다"))?;
        Ok(DeliveryPane {
            machine: machine.into(),
            pane: pane.into(),
            pane_started_ms: record.info.started_at_ms,
            pane_boot_id: record.info.boot_id.clone(),
            harness_session: record.agent.as_ref().and_then(|agent| agent.harness_session.clone()),
            codex_resume_session: None,
            require_receipt: false,
        })
    }

    pub(crate) fn thread_delivery_pane(&self, rec: &ThreadRec, pane: &str) -> Result<DeliveryPane, ErrorBody> {
        let mut target = self.delivery_pane(&rec.machine_id, pane)?;
        target.require_receipt = rec.profile_restart_pane.as_deref() == Some(pane);
        target.bind_codex_resume(rec);
        Ok(target)
    }

    pub(crate) async fn restarted_answer_target(
        &self,
        rec: &ThreadRec,
        report: &str,
        answer_at_ms: u64,
    ) -> Result<AnswerTarget, ErrorBody> {
        let first = self.answer_target(rec, report, answer_at_ms)?;
        let mut events = self.pane_events(&first.delivery_pane.pane)?;
        let wait = async {
            loop {
                let current = self.load(&rec.project, &rec.id)?;
                if !first.same_report(&current)
                    || !first.thread_pane_matches(&current)
                    || current.question_answer.is_some()
                    || self.delivery_pane_matches(&first.delivery_pane) == Some(false)
                {
                    return Err(err(ErrorCode::Conflict, "재시작 뒤 질문이나 세션이 바뀌었다"));
                }
                if self
                    .screen(&first.delivery_pane.machine, &first.delivery_pane.pane)
                    .await
                    .is_some_and(|screen| self.implementation_prompt_ready(&first.delivery_pane.pane, &screen))
                {
                    let mut target = self.answer_target(&current, report, answer_at_ms)?;
                    target.require_idle_prompt = true;
                    target.delivery_pane.require_receipt = self
                        .pane_agent(&first.delivery_pane.pane)
                        .is_some_and(|agent| matches!(agent.harness.as_str(), "claude" | "codex"));
                    return Ok(target);
                }
                if matches!(events.recv().await, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                    return Err(err(ErrorCode::Unavailable, "재시작한 세션이 닫혔다"));
                }
            }
        };
        tokio::time::timeout(std::time::Duration::from_millis(self.cfg.projects.accept_wait_ms), wait)
            .await
            .map_err(|_| err(ErrorCode::Timeout, "재시작한 모델의 빈 입력창이 준비되지 않았다"))?
    }

    // 연결이 끊겼거나 재연결 뒤 아직 pane 목록을 못 받았으면 기다린다. 다른 실행이나 종료를 확인하면 보류한다.
    pub(crate) fn delivery_pane_matches(&self, target: &DeliveryPane) -> Option<bool> {
        let inner = self.inner.lock().unwrap();
        if inner.panes.values().any(|pane| pane.replaced.iter().any(|old| old == &target.pane)) {
            return Some(false);
        }
        let pane = inner.panes.get(&target.pane)?;
        let agent = pane.agent.as_ref();
        if pane.machine_id != target.machine
            || pane.info.started_at_ms != target.pane_started_ms
            || pane.info.boot_id != target.pane_boot_id
            || !pane.info.state.is_running()
            || pane.kill_sent
            || agent.is_some_and(|a| a.activity == AgentActivity::Exited)
        {
            return Some(false);
        }
        let current = agent.and_then(|a| a.harness_session.as_deref());
        if let Some(expected) = target.codex_resume_session.as_deref() {
            return Some(current.is_none_or(|current| current == expected));
        }
        match target.harness_session.as_deref() {
            Some(expected) => current.map(|current| current == expected),
            None => Some(true),
        }
    }

    pub(crate) fn card_submission_current(&self, card: CardSend<'_>, machine: &str, pane: &str) -> bool {
        let target = card.target();
        target.delivery_pane.machine == machine
            && target.delivery_pane.pane == pane
            && self.load(&target.project, &target.thread).is_ok_and(|r| target.thread_matches(&r))
            && self.delivery_pane_matches(&target.delivery_pane) == Some(true)
    }

    fn save_pending_answer(&self, pending: &PendingAnswer, state: &str) -> Result<(), ErrorBody> {
        let m = &pending.message;
        let data = serde_json::to_string(pending).map_err(internal)?;
        self.db.rec_put("messages", &m.id, state, &data, (&m.project, &m.thread)).map_err(internal)
    }

    /// 같은 메시지 ID를 유지한다. 재개 전 이 행을 옮겨야 host 재시작 때 이미 시작한 입력을 다시 보내지 않는다.
    pub(crate) fn claim_pending_answer(&self, pending: &PendingAnswer) -> Result<bool, ErrorBody> {
        self.db.advance_waiting_answer(&pending.message.id, WAITING, "queued").map_err(internal)
    }

    pub(crate) fn defer_card_answer(
        &self,
        m: &MessageView,
        target: &AnswerTarget,
        inbox_body: &str,
        input_stamp: Option<String>,
    ) -> Result<(), ErrorBody> {
        let pending =
            PendingAnswer { message: m.clone(), answer_target: target.clone(), input_stamp, restart_actor: None };
        self.wait_for_card(&pending, inbox_body)
    }

    pub(crate) fn defer_implementation_restart(
        &self,
        rec: &ThreadRec,
        target: &AnswerTarget,
        text: String,
        inbox_body: &str,
        actor: &str,
    ) -> Result<MessageView, ErrorBody> {
        if !self.card_submission_current(
            CardSend::Initial(target, inbox_body),
            &rec.machine_id,
            &target.delivery_pane.pane,
        ) {
            return Err(err(ErrorCode::Conflict, "질문이나 세션이 바뀌었다. 카드를 다시 연다"));
        }
        let message = self.queue_thread_message(rec, text, aaa_proto::MessageMode::Queue, actor, false)?;
        let pending = PendingAnswer {
            message,
            answer_target: target.clone(),
            input_stamp: None,
            restart_actor: Some(actor.into()),
        };
        self.wait_for_card(&pending, inbox_body)?;
        Ok(pending.message)
    }

    fn wait_for_card(&self, pending: &PendingAnswer, inbox_body: &str) -> Result<(), ErrorBody> {
        let m = &pending.message;
        self.save_pending_answer(pending, if pending.restart_actor.is_some() { RESTART } else { WAITING })?;
        self.set_answer_delivery(pending, Some(AnswerDelivery::Waiting));
        self.inbox_add_body(
            &m.project,
            "thread-state",
            &m.thread,
            WAITING_EVENT,
            &format!("{}: {} · 카드 답 전달 대기", m.thread, m.id),
            inbox_body,
        );
        self.tick_wake.notify_one();
        Ok(())
    }

    fn set_answer_delivery(&self, pending: &PendingAnswer, delivery: Option<AnswerDelivery>) {
        let m = &pending.message;
        let target = &pending.answer_target;
        if let Err(e) = self.update_rec(&m.project, &m.thread, |r| {
            if target.same_answer(r)
                && let Some(answer) = &mut r.question_answer
                && answer.at_ms == target.answer_at_ms
            {
                answer.delivery = delivery;
            }
            r.carried_answers.retain_mut(|receipt| {
                if !target.matches_receipt(receipt) {
                    return true;
                }
                receipt.answer.delivery = delivery;
                delivery != Some(AnswerDelivery::Held)
            });
        }) {
            tracing::warn!(message = %m.id, "카드 답 전달 상태를 저장하지 못했다: {}", e.message);
        }
    }

    pub(crate) fn finish_pending_answer(&self, pending: &PendingAnswer, state: DeliveryState) {
        self.set_answer_delivery(pending, None);
        // 수락을 확인하지 못했으면 기존 message_unknown 사건으로 같은 항목을 갱신한다.
        if state == DeliveryState::Accepted {
            self.update_answer_notice(pending, "question answered", "카드 답 전달됨");
        }
    }

    fn hold_pending_answer(&self, pending: &PendingAnswer, reason: &str) -> Result<(), ErrorBody> {
        let state = if pending.restart_actor.is_some() { RESTART } else { WAITING };
        if !self.db.advance_waiting_answer(&pending.message.id, state, "answer_held").map_err(internal)? {
            return Ok(());
        }
        self.set_answer_delivery(pending, Some(AnswerDelivery::Held));
        self.update_answer_notice(pending, "question answer held", &format!("카드 답 전달 보류 · {reason}"));
        Ok(())
    }

    fn update_answer_notice(&self, pending: &PendingAnswer, event: &str, summary: &str) {
        let m = &pending.message;
        self.revise_waiting_input_notice(
            &m.project,
            &m.thread,
            &m.id,
            event,
            &format!("{}: {} · {summary}", m.thread, m.id),
        );
    }

    pub(crate) async fn pending_delivery_pass(self: &Arc<Self>, project: &str) {
        let rows = match self.db.pending_deliveries(project) {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(project, "대기 중인 입력을 읽지 못했다: {e:#}");
                return;
            }
        };
        for (state, row) in rows {
            let result = if state == WAITING || state == RESTART {
                match serde_json::from_str::<PendingAnswer>(&row) {
                    Ok(pending) if state == RESTART && pending.restart_actor.is_some() => {
                        Box::pin(self.resume_implementation_restart(pending)).await
                    }
                    Ok(pending) if state == WAITING && pending.restart_actor.is_none() => {
                        self.resume_pending_answer(&pending).await
                    }
                    Ok(_) => Err(internal("모델 전환 대기 기록과 상태가 다르다")),
                    Err(e) => Err(internal(e)),
                }
            } else {
                match serde_json::from_str(&row) {
                    Ok(pending) => self.resume_pending_message(pending).await,
                    Err(e) => Err(internal(e)),
                }
            };
            if let Err(e) = result {
                tracing::warn!(project, "대기 중인 입력을 확인하지 못했다: {}", e.message);
            }
        }
    }

    async fn resume_implementation_restart(self: &Arc<Self>, mut pending: PendingAnswer) -> Result<(), ErrorBody> {
        let m = &pending.message;
        let target = &pending.answer_target;
        let pane = &target.delivery_pane;
        let Ok(_guard) = self.claim_thread(&m.project, &m.thread) else { return Ok(()) };
        let rec = match self.load(&m.project, &m.thread) {
            Ok(rec) => rec,
            Err(e) if e.code == ErrorCode::NotFound => return self.hold_pending_answer(&pending, "thread가 사라졌다"),
            Err(e) => return Err(e),
        };
        let same_pane = self.delivery_pane_matches(pane);
        if !target.thread_matches(&rec) || same_pane == Some(false) {
            return self.hold_pending_answer(&pending, "질문이나 실행 중인 pane이 바뀌었다");
        }
        if same_pane.is_none()
            || self.pane_agent(&pane.pane).is_none_or(|a| a.activity != AgentActivity::Idle)
            || !self.pending_report_current(&pending).await?
        {
            return Ok(());
        }
        // 보고가 진행 상황만 갱신했으면 접수한 원래 질문과 선택을 쓴다.
        let asked = target.receipt(&rec).map_or_else(|| rec.clone(), |receipt| receipt.original(&rec));
        let Some(answer) = &asked.question_answer else {
            return self.hold_pending_answer(&pending, "접수한 답이 없다");
        };
        let Some(model) = &answer.implementation_model else {
            return self.hold_pending_answer(&pending, "선택한 모델이 없다");
        };
        let actor = pending.restart_actor.as_deref().unwrap();
        let restart = async {
            if !self
                .check_implementation_model(&asked, model, &answer.picks, answer.text.as_deref(), &answer.comments)
                .await?
            {
                return Err(err(ErrorCode::Conflict, "모델을 바꿀 답이 아니다"));
            }
            self.restart_for_implementation_answer(&rec, model, actor, CardRestart::Pending(Box::new(target.clone())))
                .await
        }
        .await;
        match restart {
            Ok(false) => return Ok(()),
            Err(e) => return self.hold_pending_answer(&pending, &e.message),
            Ok(true) => {}
        }
        let resumed = self.load(&m.project, &m.thread)?;
        if resumed.profile != model.profile || !target.same_answer(&resumed) || resumed.pane == rec.pane {
            return self.hold_pending_answer(&pending, "재시작 뒤 모델이나 질문이 달라졌다");
        }
        // 같은 메시지와 알림을 유지한다. 새 실행의 입력창과 대화 기록은 기존 배달 루프에서 확인한다.
        let pane = resumed.pane.as_deref().ok_or_else(|| internal("재시작한 pane이 없다"))?;
        let delivery = self.thread_delivery_pane(&resumed, pane)?;
        pending.input_stamp = Some(self.live_conn(&delivery.machine)?.input_stamp(pane));
        pending.answer_target.delivery_pane = delivery;
        pending.answer_target.require_idle_prompt = true;
        pending.restart_actor = None;
        let data = serde_json::to_string(&pending).map_err(internal)?;
        self.db.bind_restarted_answer(&m.id, &data).map_err(internal)?;
        self.tick_wake.notify_one();
        Ok(())
    }

    async fn resume_pending_answer(self: &Arc<Self>, pending: &PendingAnswer) -> Result<(), ErrorBody> {
        let m = &pending.message;
        let target = &pending.answer_target;
        let rec = match self.load(&m.project, &m.thread) {
            Ok(rec) => rec,
            Err(e) if e.code == ErrorCode::NotFound => return self.hold_pending_answer(pending, "thread가 사라졌다"),
            Err(e) => return Err(e),
        };
        let same_pane = self.delivery_pane_matches(&target.delivery_pane);
        if !target.thread_matches(&rec) || same_pane == Some(false) {
            return self.hold_pending_answer(pending, "보고나 실행 중인 pane이 바뀌었다");
        }
        let pane = &target.delivery_pane;
        if same_pane != Some(true) {
            return Ok(());
        }
        if self.pending_input_changed(pane, pending.input_stamp.as_deref()) {
            return self.hold_pending_answer(pending, "대기 중 pane에 직접 입력했거나 연결이 바뀌었다");
        }
        if !self.delivery_prompt_ready(&pane.machine, &pane.pane).await {
            return Ok(());
        }
        let Ok(_guard) = self.deliver_lock.try_lock() else { return Ok(()) };
        let asked = target.receipt(&rec).map_or_else(|| rec.clone(), |receipt| receipt.original(&rec));
        let mut message = m.clone();
        // 대기 표지는 입력을 시작하기 직전에만 제거한다. 화면이 다시 막힌 경우 다음 tick에서 본다.
        self.deliver(&mut message, &pane.machine, &pane.pane, Some(CardSend::Resume(pending)), None, None).await?;
        if message.state != DeliveryState::Queued {
            if target.landing_changed_before_enter(&self.load(&m.project, &m.thread)?, message.input) {
                return Ok(());
            }
            if let Some(answer) = &asked.question_answer {
                let mut answer = answer.clone();
                answer.delivery = None;
                self.finish_card_answer(target, &asked, &answer)?;
            }
            self.reconcile_question_requests(&m.project)?;
        }
        Ok(())
    }

    pub(crate) async fn pending_report_current(self: &Arc<Self>, pending: &PendingAnswer) -> Result<bool, ErrorBody> {
        let m = &pending.message;
        let target = &pending.answer_target;
        let rec = self.load(&m.project, &m.thread)?;
        let conn = self.live_conn(&target.delivery_pane.machine)?;
        let hash = self.current_report_hash(&rec, &conn).await?;
        let rec = self.load(&m.project, &m.thread)?;
        if !target.thread_matches(&rec) {
            self.hold_pending_answer(pending, "보고나 실행 중인 pane이 바뀌었다")?;
            return Ok(false);
        }
        if rec.report_hash.as_deref() == Some(&hash) || rec.rejected_question_report_hash.as_deref() == Some(&hash) {
            return Ok(true);
        }
        // 회수기가 첨부까지 대조해야 같은 질문인지 판단할 수 있다.
        self.refresh_report(&m.project, &m.thread);
        Ok(false)
    }

    pub(crate) fn finish_card_answer(
        &self,
        target: &AnswerTarget,
        asked: &ThreadRec,
        answer: &QuestionAnswerView,
    ) -> Result<(), ErrorBody> {
        self.update_rec(&asked.project, &asked.id, |r| {
            let report_id =
                target.report_id.clone().or_else(|| target.receipt(r).and_then(|receipt| receipt.report_id.clone()));
            self.record_answer_at(asked, answer, report_id);
            r.carried_answers.retain(|receipt| !target.matches_receipt(receipt));
        })?;
        Ok(())
    }

    pub(crate) fn release_card_answer(rec: &mut ThreadRec, target: &AnswerTarget) {
        if target.same_answer(rec) && rec.question_answer.as_ref().is_some_and(|a| a.at_ms == target.answer_at_ms) {
            rec.question_answer = None;
        }
        rec.carried_answers.retain(|receipt| !target.matches_receipt(receipt));
    }

    pub(crate) fn pending_input_changed(&self, pane: &DeliveryPane, stamp: Option<&str>) -> bool {
        stamp.is_some_and(|stamp| {
            self.conn_of(&pane.machine).is_some_and(|conn| !conn.input_stamp_current(&pane.pane, stamp))
        })
    }

    pub(crate) fn defer_message(
        &self,
        m: &MessageView,
        target: DeliveryPane,
        input_stamp: String,
    ) -> Result<(), ErrorBody> {
        let data =
            serde_json::to_string(&PendingMessage { message: m.clone(), target, input_stamp }).map_err(internal)?;
        // 철회가 대기 알림의 생성과 파일 쓰기 사이에 끼지 않게 한다.
        let _projection = self.inbox_projection.lock().unwrap();
        self.db.rec_put("messages", &m.id, "message_waiting", &data, (&m.project, &m.thread)).map_err(internal)?;
        self.inbox_add(
            &m.project,
            "thread-state",
            &m.thread,
            MESSAGE_WAITING_EVENT,
            &format!("{}: {} · 메시지 전달 대기", m.thread, m.id),
        );
        self.tick_wake.notify_one();
        Ok(())
    }

    pub(crate) fn withdraw_thread_message(&self, project: &str, id: &str, actor: &str) -> Result<(), ErrorBody> {
        if self.coordinator_project_of_actor(actor).as_deref() != Some(project) {
            return Err(err(ErrorCode::Forbidden, "이 프로젝트의 coordinator만 대기 지시를 거둔다"));
        }
        let _projection = self.inbox_projection.lock().unwrap();
        match self.db.withdraw_waiting_message(project, id).map_err(internal)? {
            MessageWithdrawal::Withdrawn(item) => {
                self.db.audit(actor, "thread_message_withdraw", &format!("{project} {id}"));
                if let Some(item) = item {
                    self.update_inbox_projection(&item);
                }
                Ok(())
            }
            MessageWithdrawal::Ineligible => {
                Err(err(ErrorCode::NotFound, "철회 가능한 coordinator 지시를 찾지 못했다"))
            }
            MessageWithdrawal::NotWaiting(state) => {
                let reason = match state.as_str() {
                    "queued" => "전송 처리가 이미 시작됐다",
                    "accepted" => "이미 전달됐다",
                    "unknown" => "수락 여부를 확인하지 못했다",
                    "message_withdrawn" => "이미 철회됐다",
                    _ => "전달 대기 중인 지시가 아니다",
                };
                Err(err(ErrorCode::Conflict, format!("{id}: {reason}")))
            }
        }
    }

    async fn resume_pending_message(self: &Arc<Self>, mut pending: PendingMessage) -> Result<(), ErrorBody> {
        let m = &pending.message;
        let same_thread = match self.load(&m.project, &m.thread) {
            Ok(rec) if pending.target.thread_matches(&rec) => {
                // 이전 버전이 남긴 대기 행에도 같은 pane에 저장된 재개 ID를 적용한다.
                pending.target.bind_codex_resume(&rec);
                true
            }
            Ok(_) => false,
            Err(e) if e.code == ErrorCode::NotFound => false,
            Err(e) => return Err(e),
        };
        let target = &pending.target;
        let same_pane = self.delivery_pane_matches(target);
        let hold = if !same_thread || same_pane == Some(false) {
            Some("실행 중인 pane이 바뀌었다")
        } else if self.pending_input_changed(target, Some(&pending.input_stamp)) {
            Some("대기 중 pane에 직접 입력했거나 연결이 바뀌었다")
        } else {
            None
        };
        if let Some(reason) = hold {
            let _projection = self.inbox_projection.lock().unwrap();
            if let Some(item) = self
                .db
                .hold_waiting_message(
                    &m.project,
                    &m.thread,
                    &m.id,
                    &format!("{}: {} · 메시지 전달 보류 · {reason}", m.thread, m.id),
                )
                .map_err(internal)?
            {
                self.update_inbox_projection(&item);
            }
        } else if same_pane == Some(true)
            && let Some(screen) = self.screen(&target.machine, &target.pane).await
            && (if target.require_receipt {
                self.restart_screen_ready(target, &screen, m.mode == aaa_proto::MessageMode::Interrupt)
            } else {
                self.delivery_screen_ready(&target.pane, &screen)
            })
            && let Ok(_guard) = self.deliver_lock.try_lock()
        {
            let mut message = m.clone();
            self.deliver(&mut message, &target.machine, &target.pane, None, Some(&pending), None).await?;
        }
        Ok(())
    }

    async fn delivery_prompt_ready(&self, machine: &str, pane: &str) -> bool {
        let Some(screen) = self.screen(machine, pane).await else { return false };
        self.delivery_screen_ready(pane, &screen)
    }

    pub(crate) fn restart_screen_ready(
        &self,
        target: &DeliveryPane,
        screen: &aaa_proto::ScreenText,
        interrupt: bool,
    ) -> bool {
        self.pane_agent(&target.pane).is_some_and(|agent| {
            (matches!(agent.activity, AgentActivity::Idle | AgentActivity::Working)
                || target.codex_resume_session.is_some() && agent.activity == AgentActivity::Started)
                && crate::trust_screen::detect(&agent.harness, &screen.ansi).is_none()
                && crate::harness::modal_of(&screen.lines).is_none()
                && !crate::harness::limit_wait_screen(&screen.lines)
                && codex_main_focused(&agent.harness, screen)
                && (interrupt && agent.activity == AgentActivity::Working
                    || crate::prompt_box::check(&agent.harness, &screen.ansi) == crate::prompt_box::Draft::Empty)
        })
    }

    pub(crate) fn delivery_screen_ready(&self, pane: &str, screen: &aaa_proto::ScreenText) -> bool {
        self.pane_agent(pane).is_some_and(|agent| {
            (agent.activity == AgentActivity::Idle
                || (agent.harness != "agy" && agent.activity == AgentActivity::Working))
                && crate::harness::modal_of(&screen.lines).is_none()
                && !crate::harness::limit_wait_screen(&screen.lines)
                && codex_main_focused(&agent.harness, screen)
                && if agent.harness == "agy" {
                    crate::prompt_box::AgyDraft::read(screen)
                        .is_some_and(|draft| draft.empty() && !crate::prompt_box::agy_generating(screen, Some(&draft)))
                } else {
                    crate::prompt_box::check(&agent.harness, &screen.ansi) == crate::prompt_box::Draft::Empty
                }
        })
    }

    pub(crate) fn implementation_prompt_ready(&self, pane: &str, screen: &aaa_proto::ScreenText) -> bool {
        self.delivery_screen_ready(pane, screen)
            && self.pane_agent(pane).is_some_and(|agent| agent.activity == AgentActivity::Idle)
    }
}

/// 사이드 대화가 초점을 가진 Codex에는 대기 중인 답·메시지를 보내지 않는다(t-3140). 대기는 그대로 두고 다음 확인에서 다시 본다.
fn codex_main_focused(harness: &str, screen: &aaa_proto::ScreenText) -> bool {
    harness != "codex" || crate::codex_focus::focus(screen) == crate::codex_focus::Focus::Main
}
