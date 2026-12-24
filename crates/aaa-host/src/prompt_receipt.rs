//! 작업 중인 harness의 이전 Working 상태를 새 본문의 수락 증거로 쓰지 않는다.
use aaa_proto::{AgentRequest, AgentResponse, ChatMessage, ChatRole};
use sha2::{Digest, Sha256};

use crate::Host;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PreviousMessage {
    None,
    Accepted,
    Unconfirmed,
}

#[derive(PartialEq, Eq)]
struct ReceiptExecution {
    machine: String,
    generation: u64,
    boot_id: String,
    harness: String,
    session: String,
    resumed_codex: bool,
}

#[derive(Debug)]
pub(crate) enum ReceiptUnavailable {
    PaneMissing,
    AgentStatusMissing,
    ExecutionInactive,
    UnsupportedHarness,
    SessionMissing,
    SessionChanged,
    AgentDisconnected,
    ChatUnsupported,
    HistoryMissing,
    UnexpectedResponse,
    RequestFailed(aaa_proto::ErrorCode),
    Timeout,
    ExecutionChanged,
    TranscriptChanged,
    ConnectionChanged,
}

impl ReceiptExecution {
    fn current(pane: &crate::PaneRt, resume: Option<&str>) -> Result<Self, ReceiptUnavailable> {
        use ReceiptUnavailable::*;
        let agent = pane.agent.as_ref().ok_or(AgentStatusMissing)?;
        if !pane.info.state.is_running() || pane.kill_sent || agent.activity == aaa_proto::AgentActivity::Exited {
            return Err(ExecutionInactive);
        }
        if !matches!(agent.harness.as_str(), "claude" | "codex") {
            return Err(UnsupportedHarness);
        }
        let session = agent.harness_session.as_deref();
        if resume.is_some_and(|expected| agent.harness != "codex" || session.is_some_and(|id| id != expected)) {
            return Err(SessionChanged);
        }
        Ok(Self {
            machine: pane.machine_id.clone(),
            generation: pane.info.started_at_ms,
            boot_id: pane.info.boot_id.clone(),
            harness: agent.harness.clone(),
            session: session.or(resume).ok_or(SessionMissing)?.to_owned(),
            resumed_codex: resume.is_some(),
        })
    }
}

pub(crate) struct ReceiptPage {
    execution: ReceiptExecution,
    history: String,
    messages: Vec<ChatMessage>,
}

pub(crate) struct ReceiptProbe {
    execution: ReceiptExecution,
    /// 비면 보낼 때 아직 기록이 없었다([`ReceiptProbe::fresh`])
    history: Option<String>,
    sha256: String,
    last_id: Option<String>,
    pending: usize,
}

impl ReceiptProbe {
    pub(crate) fn new(page: ReceiptPage, text: &str) -> Self {
        let sha256 = receipt_hash(text);
        let pending = page.messages.iter().filter(|m| m.pending && matches_hash(m, &sha256)).count();
        Self {
            execution: page.execution,
            history: Some(page.history),
            sha256,
            last_id: page.messages.iter().filter_map(|m| m.id.clone()).max(),
            pending,
        }
    }

    /// 갓 연 harness는 첫 말을 받을 때 기록을 만든다. 본문에 되풀이되지 않는 번호가 있을 때만 쓴다(음성): 앞에 같은 글이 없다
    pub(crate) fn fresh(host: &Host, pane: &str, text: &str) -> Option<Self> {
        let execution = ReceiptExecution::current(host.inner.lock().unwrap().panes.get(pane)?, None).ok()?;
        Some(Self { execution, history: None, sha256: receipt_hash(text), last_id: None, pending: 0 })
    }

    pub(crate) fn observed(&self, page: &ReceiptPage) -> Option<&'static str> {
        self.observe(page, false)
    }

    pub(crate) fn same_execution(&self, page: &ReceiptPage) -> bool {
        self.execution == page.execution && self.history.as_ref().is_none_or(|history| *history == page.history)
    }

    pub(crate) fn still_running(&self, host: &Host, pane: &str) -> bool {
        host.inner.lock().unwrap().panes.get(pane).is_some_and(|pane| {
            ReceiptExecution::current(pane, self.resume_session()).is_ok_and(|current| current == self.execution)
        })
    }

    pub(crate) fn resume_session(&self) -> Option<&str> {
        self.execution.resumed_codex.then_some(self.execution.session.as_str())
    }

    /// 대기열에서도 새 행의 식별자를 확인한다.
    pub(crate) fn observed_identified(&self, page: &ReceiptPage) -> Option<&'static str> {
        self.observe(page, true)
    }

    fn observe(&self, page: &ReceiptPage, require_id: bool) -> Option<&'static str> {
        if !self.same_execution(page) {
            return None;
        }
        let delivered = page
            .messages
            .iter()
            .filter(|m| {
                !m.pending
                    && matches_hash(m, &self.sha256)
                    && m.id.as_ref().is_some_and(|id| self.last_id.as_ref().is_none_or(|last| id > last))
            })
            .count();
        // 같은 본문이 이미 큐에 있었으면 그것의 소비를 이번 보내기의 수락으로 세지 않는다.
        if delivered > self.pending {
            return Some("transcript");
        }
        // Claude enqueue는 파일 위치 ID가 있다. 같은 본문이 이미 큐에 있어도
        // 기준 뒤에 새로 추가된 항목이면 이번 입력의 수락 증거다.
        page.messages
            .iter()
            .any(|m| {
                m.pending
                    && matches_hash(m, &self.sha256)
                    && match &m.id {
                        Some(id) => self.last_id.as_ref().is_none_or(|last| id > last),
                        None => !require_id && self.pending == 0,
                    }
            })
            .then_some("queued_receipt")
    }
}

pub(crate) fn receipt_hash(text: &str) -> String {
    let text: String = text.chars().filter(|c| !matches!(c, '\x1b' | '\u{9b}')).collect();
    format!("{:x}", Sha256::digest(aaa_proto::input::receipt_text(&text).as_bytes()))
}

fn matches_hash(message: &ChatMessage, sha256: &str) -> bool {
    message.role == ChatRole::User && message.receipt.as_ref().is_some_and(|r| r.sha256 == sha256)
}

impl Host {
    pub(crate) async fn prompt_receipt_page(
        &self,
        mid: &str,
        pane: &str,
        deadline: tokio::time::Instant,
        resume: Option<&str>,
    ) -> Result<ReceiptPage, ReceiptUnavailable> {
        use ReceiptUnavailable::*;
        let (execution, transcript, conn) = {
            let inner = self.inner.lock().unwrap();
            let pane = inner.panes.get(pane).ok_or(PaneMissing)?;
            let execution = ReceiptExecution::current(pane, resume)?;
            if execution.machine != mid {
                return Err(ExecutionChanged);
            }
            let machine = inner.machines.get(mid).ok_or(AgentDisconnected)?;
            let feature = if resume.is_some() { aaa_proto::CODEX_RESUME_RECEIPT_FEATURE } else { "chat_pages.v1" };
            if !machine.features.iter().any(|f| f == feature) {
                return Err(ChatUnsupported);
            }
            (execution, pane.transcript.clone(), machine.conn.clone().ok_or(AgentDisconnected)?)
        };
        let request = if let Some(session) = resume {
            AgentRequest::CodexResumeReceipt {
                session: pane.into(),
                harness_session: session.into(),
                transcript: transcript.clone(),
            }
        } else {
            AgentRequest::Chat {
                session: Some(pane.into()),
                harness: execution.harness.clone(),
                transcript: transcript.clone(),
                harness_session: Some(execution.session.clone()),
                thinking: false,
                compact: false,
                commands: false,
                before: None,
            }
        };
        let response = tokio::time::timeout_at(deadline, conn.request(request)).await;
        let (history, messages) = match response {
            Ok(Ok(AgentResponse::Chat { messages, history: Some(history), .. })) => (history, messages),
            Ok(Ok(AgentResponse::Chat { history: None, .. })) => return Err(HistoryMissing),
            Ok(Ok(_)) => return Err(UnexpectedResponse),
            Ok(Err(error)) => return Err(RequestFailed(error.code)),
            Err(_) => return Err(Timeout),
        };
        // 응답을 기다리는 동안 실행이 바뀌면 옛 본문이 새 보내기를 수락하지 못한다.
        let inner = self.inner.lock().unwrap();
        let pane = inner.panes.get(pane).ok_or(PaneMissing)?;
        if ReceiptExecution::current(pane, resume)? != execution {
            return Err(ExecutionChanged);
        }
        if pane.transcript != transcript {
            return Err(TranscriptChanged);
        }
        let current = inner.machines.get(mid).and_then(|m| m.conn.as_ref()).ok_or(AgentDisconnected)?;
        if current.generation != conn.generation {
            return Err(ConnectionChanged);
        }
        Ok(ReceiptPage { execution, history, messages })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aaa_proto::{ChatReceipt, InputReceiptMethod};

    #[test]
    fn only_new_matching_receipts_in_the_same_execution_accept_a_submission() {
        let message = |id: &str, text: &str, pending| ChatMessage {
            id: (!id.is_empty()).then(|| id.into()),
            role: ChatRole::User,
            text: "표시 축약".into(),
            pending,
            receipt: Some(ChatReceipt {
                sha256: format!("{:x}", Sha256::digest(text.as_bytes())),
                method: InputReceiptMethod::Normal,
            }),
        };
        let page = |session: &str, history: &str, messages| ReceiptPage {
            execution: ReceiptExecution {
                machine: "m".into(),
                generation: 1,
                boot_id: "boot".into(),
                harness: "codex".into(),
                session: session.into(),
                resumed_codex: false,
            },
            history: history.into(),
            messages,
        };
        let old = message("file:0001", "같은 본문", false);
        let probe = ReceiptProbe::new(page("s1", "file", vec![old.clone()]), "같은 본문");
        assert_eq!(probe.observed(&page("s1", "file", vec![old.clone()])), None);
        assert_eq!(probe.observed(&page("s1", "file", vec![message("file:0002", "다른 본문", false)])), None);
        assert_eq!(probe.observed(&page("s2", "file", vec![message("file:0002", "같은 본문", false)])), None);
        assert_eq!(probe.observed(&page("s1", "other", vec![message("file:0002", "같은 본문", false)])), None);
        assert_eq!(
            probe.observed(&page("s1", "file", vec![message("file:0002", "같은 본문", false)])),
            Some("transcript")
        );
        assert_eq!(
            probe.observed(&page("s1", "file", vec![old, message("", "같은 본문", true)])),
            Some("queued_receipt")
        );
        let mut next_generation = page("s1", "file", vec![message("file:0002", "같은 본문", false)]);
        next_generation.execution.generation = 2;
        assert_eq!(probe.observed(&next_generation), None);
        let prior = message("file:0001:queue", "같은 본문", true);
        let identified_queue = ReceiptProbe::new(page("s1", "file", vec![prior.clone()]), "같은 본문");
        assert_eq!(identified_queue.observed(&page("s1", "file", vec![prior.clone()])), None);
        assert_eq!(
            identified_queue.observed(&page("s1", "file", vec![prior, message("file:0002:queue", "같은 본문", true)])),
            Some("queued_receipt")
        );
        let queued = ReceiptProbe::new(page("s1", "file", vec![message("", "같은 본문", true)]), "같은 본문");
        assert_eq!(queued.observed(&page("s1", "file", vec![message("file:0002", "같은 본문", false)])), None);
        assert_eq!(
            queued.observed(&page(
                "s1",
                "file",
                vec![message("file:0002", "같은 본문", false), message("", "같은 본문", true)]
            )),
            None
        );
        assert_eq!(
            queued.observed(&page(
                "s1",
                "file",
                vec![message("file:0002", "같은 본문", false), message("file:0003", "같은 본문", false)]
            )),
            Some("transcript")
        );
    }
}
