//! pane 입력: brief·안내·메시지를 치고 받았는지 확인한다.

use super::*;
use crate::answer_delivery::MessageOrigin;
use crate::prompt_box::{AgyDiff, AgyDraft, agy_generating, agy_idle_footer};

fn agy_busy_frame(screen: &aaa_proto::ScreenText, draft: Option<&AgyDraft>, activity: Option<AgentActivity>) -> bool {
    draft.is_none_or(AgyDraft::empty)
        && !limit_wait_screen(&screen.lines)
        && modal_of(&screen.lines).is_none()
        && (activity == Some(AgentActivity::Working) || agy_generating(screen, draft))
}

fn agy_frame(screen: Option<&aaa_proto::ScreenText>, draft: Option<&AgyDraft>, result: &str) -> String {
    let Some(screen) = screen else { return format!("result={result} screen=unavailable") };
    let size = format!("result={result} cols={} screen_rows={}", screen.cols, screen.rows);
    let Some(draft) = draft else { return format!("{size} prompt=unreadable") };
    format!(
        "{size} prompt={} start_row={} visible_rows={} range={}..{} total_rows={} above={} below={} mode_hint={} collapsed={}",
        if draft.empty() { "empty" } else { "draft" },
        draft.screen_start,
        draft.rows.len(),
        draft.above,
        draft.end(),
        draft.end() + draft.below,
        draft.above,
        draft.below,
        draft.mode_hint,
        draft.collapsed(),
    )
}

fn agy_prompt_detail(screen: Option<&aaa_proto::ScreenText>, phase: &str) -> (Option<AgyDraft>, String) {
    let inspected = screen.map(AgyDraft::inspect);
    let draft = inspected.as_ref().and_then(|result| result.as_ref().ok());
    let mut detail = agy_frame(screen, draft, phase);
    if let Some(Err(reason)) = inspected {
        use std::fmt::Write as _;
        let _ = write!(detail, " reason={}", reason.code());
    }
    (inspected.and_then(Result::ok), detail)
}

pub(super) fn agy_segmented_paste(modes: &aaa_vt::KeyModes, text: &str, screen_rows: u16) -> Option<Vec<u8>> {
    // agy는 큰 붙여넣기를 원문 대신 요약으로 표시하며, 각 붙여넣기 끝의 개행을 버린다.
    // 개행은 다음 조각의 시작에 둔다. 모든 조각은 같은 감시된 PTY 쓰기 한 번에 들어간다.
    const MAX_BYTES: usize = 512;
    // agy 1.6.4는 한 번에 붙인 줄이 화면 높이의 절반(최대 15줄)을 넘으면 접는다. 14행 화면은 8줄부터다(t-3449 실측).
    let max_newlines = usize::from(screen_rows / 2).clamp(2, 8) - 1;
    let mut parts = Vec::new();
    let mut start = 0;
    let mut newlines = 0;
    for (at, ch) in text.char_indices() {
        let newline = usize::from(ch == '\n');
        if at + ch.len_utf8() - start > MAX_BYTES || newlines + newline > max_newlines {
            let end = start + text[start..at].trim_end_matches(['\r', '\n']).len();
            // 긴 빈 행 묶음은 빈 조각 없이 나눌 수 없다. 원래 붙여넣기와 전체 대조를 유지한다.
            if end == start || at + ch.len_utf8() - end > MAX_BYTES {
                return None;
            }
            newlines = text[end..at].bytes().filter(|&b| b == b'\n').count();
            if newlines + newline > max_newlines {
                return None;
            }
            parts.extend(modes.paste(&text[start..end]));
            start = end;
        }
        newlines += newline;
    }
    if start == 0 {
        return None;
    }
    parts.extend(modes.paste(&text[start..]));
    Some(parts)
}

/// 한 초안을 확인하는 동안 보내는 이동 키 묶음의 상한. 정상 초안은 몇 번 안에 끝난다.
const AGY_MAX_MOVES: usize = 24;

/// agy 편집기의 행을 여러 화면에서 모은 것. 행 번호는 가려진 위쪽 행을 포함한 절대 번호다.
/// `linked[r]`은 r행과 r+1행을 한 화면에서 함께 봤다는 뜻이다. 모든 행이 있고 이웃 행이 모두 이어져야 전체로 본다.
struct AgyRows {
    cols: u16,
    total: usize,
    rows: Vec<Option<String>>,
    linked: Vec<bool>,
}

impl AgyRows {
    fn new(cols: u16, total: usize) -> Self {
        Self { cols, total, rows: vec![None; total], linked: vec![false; total.saturating_sub(1)] }
    }

    /// 이미 읽은 행과 다르면 아무것도 바꾸지 않고 false
    fn merge(&mut self, draft: &AgyDraft) -> bool {
        let at = draft.above;
        if draft.rows.iter().enumerate().any(|(i, row)| self.rows[at + i].as_ref().is_some_and(|known| known != row)) {
            return false;
        }
        for (i, row) in draft.rows.iter().enumerate() {
            self.rows[at + i] = Some(row.clone());
        }
        if draft.rows.len() > 1 {
            self.linked[at..draft.end() - 1].fill(true);
        }
        true
    }

    /// 아직 확인하지 못한 첫 행: 읽지 못했거나 바로 앞 행과 한 화면에서 이어 보지 못했다
    fn unresolved(&self) -> Option<usize> {
        (0..self.total).find(|&r| self.rows[r].is_none() || r > 0 && !self.linked[r - 1])
    }
}

/// 초안을 읽으려고 보내는 커서 이동. Up은 쓰지 않는다(첫 행의 Up은 이전 입력을 불러올 수 있다).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AgyMove {
    Home,
    End,
    Down { from: usize, to: usize },
}

impl AgyMove {
    /// 확인하지 못한 `row` 앞 두 행부터 보이도록 커서를 내린다. 창은 커서가 맨 아래 행을 넘을 때만 내려간다.
    /// 이미 지나온 행이면 맨 앞으로 돌아간다. 커서 위치를 모르면 움직이지 않는다.
    fn toward(row: usize, draft: &AgyDraft, cursor: Option<usize>) -> Option<Self> {
        let (from, visible) = (cursor?, draft.rows.len());
        if visible < 3 {
            return None;
        }
        if row - 1 < draft.above {
            return Some(Self::Home);
        }
        let to = (row.saturating_sub(2) + visible - 1).min(draft.end() + draft.below - 1);
        (to >= draft.end() && to > from).then_some(Self::Down { from, to })
    }

    fn arrived(self, draft: &AgyDraft, cursor: Option<usize>) -> bool {
        match self {
            Self::Home => draft.above == 0,
            Self::End => draft.below == 0,
            Self::Down { to, .. } => cursor == Some(to),
        }
    }

    fn keys(self, modes: &aaa_vt::KeyModes) -> Vec<u8> {
        match self {
            Self::Home => b"\x1b[1;5H".to_vec(),
            Self::End => b"\x1b[1;5F".to_vec(),
            Self::Down { from, to } => modes.key("down").unwrap().repeat(to - from),
        }
    }

    fn label(self) -> String {
        match self {
            Self::Home => "home".into(),
            Self::End => "end".into(),
            Self::Down { from, to } => format!("down{}", to - from),
        }
    }
}

impl Host {
    // ───────────── 입력(brief 안내·메시지) ─────────────

    fn log_agy_prompt(
        &self,
        pane: &str,
        trace: &str,
        event: &str,
        phase: &str,
        screen: Option<&aaa_proto::ScreenText>,
    ) -> Option<AgyDraft> {
        let (draft, detail) = agy_prompt_detail(screen, phase);
        self.input_event(pane, trace, event, &detail);
        draft
    }

    /// 글을 입력하고 Enter. harness가 받았다고 알리면 true. 프로그램이 bracketed paste를 켰으면 글을 감싼다.
    pub(crate) async fn send_prompt(self: &Arc<Self>, mid: &str, pane: &str, text: &str) -> Result<bool, String> {
        self.submit(mid, pane, Some(text), None).await
    }

    pub(crate) async fn send_nudge(
        self: &Arc<Self>,
        mid: &str,
        pane: &str,
        text: &str,
    ) -> (Result<bool, SubmitErr>, NudgeInput) {
        let id = aaa_common::util::new_id();
        let mut submission = Submission::new(&id);
        submission.nudge = true;
        let result = self.submit_traced(mid, pane, Some(text), None, &mut submission).await;
        let mut timing = submission.nudge_input;
        timing.id = id;
        (result, timing)
    }

    /// 음성 API의 말: 작업 중이면 harness가 줄 세운다. 사람이 쓰던 글이 있거나 치는 사이 다른 입력이 오면 섞지 않고 멈춘다.
    pub(crate) async fn send_voice(self: &Arc<Self>, mid: &str, pane: &str, text: &str) -> Result<bool, SubmitErr> {
        let id = aaa_common::util::new_id();
        let mut submission = Submission::new(&id);
        submission.voice = true;
        self.submit_traced(mid, pane, Some(text), None, &mut submission).await
    }

    /// 입력창에 남은 글을 Enter로만 보낸다(다시 치지 않는다). 받았다고 알리면 true.
    pub(crate) async fn send_enter(self: &Arc<Self>, mid: &str, pane: &str) -> Result<bool, String> {
        self.submit(mid, pane, None, None).await
    }

    pub(super) async fn submit(
        self: &Arc<Self>,
        mid: &str,
        pane: &str,
        text: Option<&str>,
        on_accept: Option<OnFire>,
    ) -> Result<bool, String> {
        self.submit_checked(mid, pane, text, on_accept).await.map_err(|e| e.msg)
    }

    /// `on_accept`는 받았다고 알게 된 그 자리에서 한 번 돈다(Ok(true)일 때만): hook이면 그 hook 처리 안에서.
    /// 실패는 입력하기 전인지(`typed = false`, herdr-projects `refused_before_typing`) 함께 알린다.
    pub(crate) async fn submit_checked(
        self: &Arc<Self>,
        mid: &str,
        pane: &str,
        text: Option<&str>,
        on_accept: Option<OnFire>,
    ) -> Result<bool, SubmitErr> {
        let id = aaa_common::util::new_id();
        self.submit_traced(mid, pane, text, on_accept, &mut Submission::new(&id)).await
    }

    pub(super) async fn submit_traced(
        self: &Arc<Self>,
        mid: &str,
        pane: &str,
        text: Option<&str>,
        on_accept: Option<OnFire>,
        submission: &mut Submission<'_>,
    ) -> Result<bool, SubmitErr> {
        let trace = submission.id;
        self.input_event(
            pane,
            trace,
            "preparing",
            &text.map(|t| crate::input_log::submit_meta(t, false)).unwrap_or_else(|| "enter_only=true".into()),
        );
        // 화면·입력·대화 기록을 함께 기다리는 상태가 모든 상위 전달 future에 포함되지 않게 한다.
        let result = Box::pin(self.submit_steps(mid, pane, text, on_accept, submission)).await;
        match &result {
            Ok(false) => self.input_event(pane, trace, "unknown", "수락 증거 없음; 재전송하지 않음"),
            Err(_) if submission.restart_wait => {}
            Err(error) => self.input_event(pane, trace, "failed", &format!("typed={}", error.typed)),
            Ok(true) => {}
        }
        result
    }

    pub(super) async fn submit_steps(
        self: &Arc<Self>,
        mid: &str,
        pane: &str,
        text: Option<&str>,
        on_accept: Option<OnFire>,
        submission: &mut Submission<'_>,
    ) -> Result<bool, SubmitErr> {
        let trace = submission.id;
        let before = |msg: String| SubmitErr { typed: false, msg };
        let after = |msg: String| SubmitErr { typed: true, msg };
        // 웹 제출이 먼저 쓰고 있으면 다음 판정으로 미룬다. 잠금 안에서 새로 빈 입력창을 확인한다.
        let exclusive = submission.nudge || submission.voice;
        let nudge_gate = if exclusive {
            let gate = self.submission_gate(pane).map_err(|e| before(e.message))?;
            Some(gate.try_lock_owned().map_err(|_| {
                submission.nudge_input.reason = Some("pane_submit_busy");
                before("지금 다른 글을 제출하는 중이다".into())
            })?)
        } else {
            None
        };
        let conn = self.live_conn(mid).map_err(|e| before(e.message))?;
        // 화면 조회·입력보다 먼저 구독한다. 응답 처리 중 도착한 출력도 놓치지 않는다.
        let mut changes = Some(self.pane_events(pane).map_err(|e| before(e.message))?);
        // 친 글에 프로그램이 반응하고 Enter 뒤 harness가 받았다고 알리기까지 기다리는 시간(설정 `accept_wait_ms`, 기본 10초)
        let accept_wait = Duration::from_millis(self.cfg.projects.accept_wait_ms);
        // 선택 창에 글을 치면 Enter가 엉뚱한 선택지를 고른다(Claude 폴더 신뢰 창의 기본은 「No, exit」)
        let nudge_watch = exclusive.then(|| conn.watch_input(pane, true));
        let agy = self.pane_agent(pane).is_some_and(|a| a.harness == "agy")
            || self.inner.lock().unwrap().panes.get(pane).is_some_and(|p| p.info.harness.as_deref() == Some("agy"));
        let watch = nudge_watch.or_else(|| agy.then(|| conn.watch_input(pane, true)));
        let codex = !agy && self.codex_pane(pane);
        let agy_pane = if agy { Some(self.delivery_pane(mid, pane).map_err(|e| before(e.message))?) } else { None };
        let message_thread = submission.message_thread;
        let input_stamp = (agy && message_thread.is_some()).then(|| conn.input_stamp(pane));
        let agy_wait = |screen: &aaa_proto::ScreenText, draft: Option<&AgyDraft>, watch: Option<&crate::InputWatch>| {
            if watch.is_some_and(|w| *w.borrow())
                && agy_busy_frame(screen, draft, self.pane_agent(pane).map(|a| a.activity))
            {
                agy_pane.clone().zip(input_stamp.clone())
            } else {
                None
            }
        };
        let mut screen = self.screen(mid, pane).await;
        let mut agy_draft =
            if agy { self.log_agy_prompt(pane, trace, "agy_prompt_check", "initial", screen.as_ref()) } else { None };
        if agy && text.is_some() && !submission.nudge {
            // 쉬는 agy의 편집기를 읽지 못하면 바로 포기하지 않는다. 일을 마친 직후에는 마지막 화면을 그리는 중일 수 있고,
            // agy의 부분 다시 그리기가 어긋나 편집기 상자가 지워진 채 남기도 한다(12-16 t-3059), Esc 한 번 뒤 안내 줄도 남는다.
            // 맨 아래가 빈 편집기의 단축키 안내일 때만 Ctrl+L로 전체 다시 그리기를 한 번 요청한다. 쓰기는 빈 편집기를 다시 읽은 뒤에만 한다.
            let settle = tokio::time::Instant::now() + accept_wait;
            let mut redrawn = false;
            let mut last = String::new();
            while agy_draft.is_none()
                && let Some(shown) = screen.as_ref()
                && !limit_wait_screen(&shown.lines)
                && modal_of(&shown.lines).is_none()
                && !agy_generating(shown, None)
                && self.pane_agent(pane).is_some_and(|a| a.activity == AgentActivity::Idle)
                && watch.as_ref().is_some_and(|w| *w.borrow())
                && tokio::time::Instant::now() < settle
            {
                if !redrawn && agy_idle_footer(shown) {
                    redrawn = true;
                    conn.request_watched(
                        AgentRequest::Input { session: pane.to_string(), data: B64(vec![0x0c]) },
                        crate::REQUEST_TIMEOUT,
                        watch.as_ref(),
                        true,
                    )
                    .await
                    .map_err(|e| before(e.message))?
                    .ok_or_else(|| before("다른 입력이 와 agy 화면 다시 그리기를 멈췄다".into()))?;
                    self.input_event(pane, trace, "agy_redraw", "key=ctrl+l");
                }
                crate::text::pane_change(
                    &mut changes,
                    settle.min(tokio::time::Instant::now() + Duration::from_millis(250)),
                )
                .await;
                screen = self.screen(mid, pane).await;
                let detail;
                (agy_draft, detail) = agy_prompt_detail(screen.as_ref(), "settle");
                if detail != last {
                    self.input_event(pane, trace, "agy_prompt_check", &detail);
                    last = detail;
                }
            }
        }
        if submission.nudge {
            let agent = self.pane_agent(pane);
            let empty = screen.as_ref().is_some_and(|s| crate::inbox::nudge_prompt_empty(s, agent.as_ref()));
            if !empty || agent.is_some_and(|a| !matches!(a.activity, AgentActivity::Idle | AgentActivity::Started)) {
                submission.nudge_input.reason =
                    Some(if screen.is_none() { "screen_unavailable_before_input" } else { "prompt_changed" });
                return Err(before("알림을 보내기 전에 입력창이 바뀌었다".into()));
            }
        }
        if submission.voice {
            let agent = self.pane_agent(pane);
            if !screen.as_ref().is_some_and(|s| crate::inbox::nudge_prompt_empty(s, agent.as_ref())) {
                return Err(before("입력창이 비어 있지 않거나 읽을 수 없다".into()));
            }
        }
        let shown = screen.as_ref().map(|s| s.lines.as_slice());
        if shown.is_some_and(limit_wait_screen) {
            submission.limit_wait = true;
            submission.nudge_input.reason = Some("usage_limit");
            return Err(before("사용량 한도 대기 화면에 입력하지 않았다".into()));
        }
        if let Some((_, q)) = shown.and_then(modal_of) {
            submission.nudge_input.reason = Some("modal");
            if agy {
                self.input_event(pane, trace, "agy_prompt_blocked", "result=modal");
                return Err(before("agy에 선택 창이 떠 있어 입력하지 않았다".into()));
            }
            return Err(before(format!("선택 창이 떠 있어 입력하지 않았다: {q}")));
        }
        let agent = self.pane_agent(pane);
        // 확인창(권한·질문)이 떠 있으면 친 글과 Enter를 그 창이 받는다
        if agent.as_ref().is_some_and(|a| a.activity == AgentActivity::Question) {
            submission.nudge_input.reason = Some("agent_question");
            return Err(before("확인창이 떠 있어 입력하지 않았다".into()));
        }
        // 사이드 대화 초점(t-3140)은 카드 답·대기 메시지를 차지하기 전에 본다. 화면을 읽지 못했으면 쓰기 직전 확인이 막는다.
        if codex && let Some(why) = screen.as_ref().and_then(|s| crate::codex_focus::focus(s).refusal()) {
            submission.nudge_input.reason = Some("side_conversation");
            self.input_event(pane, trace, "codex_focus_blocked", "stage=initial");
            return Err(before(format!("{why}: 입력하지 않았다")));
        }
        if agy {
            let activity = agent.as_ref().map(|a| a.activity);
            let generating = screen.as_ref().is_some_and(|s| agy_generating(s, agy_draft.as_ref()));
            if let Some(pending) = screen.as_ref().and_then(|s| agy_wait(s, agy_draft.as_ref(), watch.as_ref())) {
                submission.agy_busy = Some(pending);
                return Err(before("agy가 작업 중이라 입력을 시작하지 않았다".into()));
            }
            let blocked = if text.is_none() {
                Some("enter_only")
            } else if activity != Some(AgentActivity::Idle) {
                Some("activity")
            } else if generating {
                Some("generating")
            } else {
                match agy_draft {
                    None => Some("unreadable"),
                    Some(draft) if !draft.empty() => Some("draft"),
                    Some(_) => None,
                }
            };
            if let Some(reason) = blocked {
                self.input_event(pane, trace, "agy_prompt_blocked", &format!("result={reason} activity={activity:?}"));
                return Err(before("agy의 빈 입력창을 확인하지 못했다".into()));
            }
        }
        let hooked = agent.as_ref().is_some_and(|a| a.harness != "report");
        // 이미 작업 중이면 새 본문의 대화·큐 영수증을 우선한다. 이전 Working 상태는 수락 증거가 아니다.
        let busy = hooked && agent.as_ref().is_some_and(|a| a.activity == AgentActivity::Working);
        // herdr-projects progress::respond(UserPromptSubmit)와 같은 정리다. 전역 hook이 없는 Codex도
        // 입력 받음(working·question·화면 변화)을 확인한 바로 그 자리에서 직전 기다림을 끝낸다.
        // 전송 전에 거부되거나 받음이 unknown이면 지우지 않으며, 그 사이 새로 온 보고도 지키도록 시각을 묶는다.
        let waiting_at = agent
            .as_ref()
            .filter(|a| a.progress.as_deref() == Some(crate::orch::WAITING))
            .and_then(|a| a.progress_at_ms);
        let watch = watch.or_else(|| message_thread.map(|_| conn.watch_input(pane, false)));
        let input_watch = watch.as_ref().map(Arc::downgrade);
        // unknown으로 끝난 대기자가 남아도 host 자체를 붙잡지 않는다.
        let me = Arc::downgrade(self);
        let target = pane.to_string();
        let accepted_trace = trace.to_owned();
        let on_accept: Option<OnFire> = Some(Box::new(move || {
            if input_watch.is_some_and(|watch| !watch.upgrade().is_some_and(|watch| *watch.borrow())) {
                return;
            }
            if let Some(me) = me.upgrade() {
                me.input_event(&target, &accepted_trace, "accepted", "method=post_enter_evidence");
                me.input_accepted(&target, waiting_at);
            }
            if let Some(f) = on_accept {
                f();
            }
        }));
        // 프로그램이 bracketed paste를 켰을 때만 감싸고 Enter도 그 터미널 모드대로 쓴다(herdr `encode_api_submission_parts`,
        // src/app/api_helpers.rs). 켜지 않은 프로그램에 감싸 보내면 `^[[200~`가 글로 남는다.
        let modes = self.key_modes(pane);
        if agy && !modes.bracketed_paste {
            return Err(before("agy 붙여넣기 모드를 확인하지 못했다".into()));
        }
        let restart_input = submission.restart_input;
        let resume_session = restart_input.and_then(|(target, _)| target.codex_resume_session.as_deref());
        let guard_input = exclusive || agy || restart_input.is_some();
        // 비동기 대기와 같은 시계다. 운영의 단조 시각은 그대로이며, 시험은
        // 실제 10초 받음 시한을 줄이지 않고 Tokio 시각으로 경계를 넘긴다.
        let mut deadline = tokio::time::Instant::now() + accept_wait;
        // 음성은 쉬는 중에도 본문으로 확인한다: 짧은 턴은 작업 중 화면이 감지되기 전에 끝난다
        let probe = if (busy || message_thread.is_some() || submission.voice)
            && let Some(text) = text
        {
            match self.prompt_receipt_page(mid, pane, deadline, resume_session).await {
                Ok(page) => Some(crate::prompt_receipt::ReceiptProbe::new(page, text)),
                Err(reason) if restart_input.is_some() => {
                    use crate::prompt_receipt::ReceiptUnavailable::RequestFailed;
                    let detail = match reason {
                        RequestFailed(code) => format!("reason=RequestFailed code={code:?}"),
                        reason => format!("reason={reason:?}"),
                    };
                    self.input_event(pane, trace, "receipt_baseline_unavailable", &detail);
                    None
                }
                Err(crate::prompt_receipt::ReceiptUnavailable::HistoryMissing) if submission.voice => {
                    crate::prompt_receipt::ReceiptProbe::fresh(self, pane, text)
                }
                Err(reason) => {
                    tracing::debug!(?reason, "입력 수락 대화 기록 조회 실패");
                    None
                }
            }
        } else {
            None
        };
        if restart_input.is_some() && probe.is_none() {
            submission.restart_wait = true;
            return Err(before("재시작한 pane의 대화 기록을 기다린다".into()));
        }
        let restart_current = || {
            restart_input.is_none_or(|(target, stamp)| {
                self.delivery_pane_matches(target) == Some(true)
                    && conn.input_stamp_current(pane, stamp)
                    && watch.as_ref().is_some_and(|w| *w.borrow())
                    && probe.as_ref().is_some_and(|probe| probe.still_running(self, pane))
                    && message_thread.is_some_and(|(project, thread)| {
                        self.load(project, thread).is_ok_and(|r| target.thread_matches(&r))
                    })
            })
        };
        if tokio::time::Instant::now() >= deadline {
            return Err(before("입력 수락 확인 준비가 시한 안에 끝나지 않아 입력하지 않았다".into()));
        }
        let windows_codex = agent.as_ref().is_some_and(|a| a.harness == "codex")
            && self.inner.lock().unwrap().machines.get(mid).is_some_and(|m| m.os.as_deref() == Some("windows"));
        self.input_event(
            pane,
            trace,
            "input_modes",
            &format!(
                "bracketed_paste={} application_cursor={} modify_other_keys={} windows_codex={} receipt={} codex_resume={}",
                modes.bracketed_paste,
                modes.application_cursor,
                modes.modify_other_keys,
                windows_codex,
                probe.is_some(),
                resume_session.is_some(),
            ),
        );
        let mut agy_rows = 0;
        if agy && submission.card.is_none() {
            let latest = tokio::time::timeout_at(deadline, self.screen(mid, pane)).await.ok().flatten();
            if !latest.as_ref().is_some_and(|s| self.delivery_screen_ready(pane, s)) {
                let draft = self.log_agy_prompt(pane, trace, "agy_prompt_blocked", "before_paste", latest.as_ref());
                submission.agy_busy = latest.as_ref().and_then(|s| agy_wait(s, draft.as_ref(), watch.as_ref()));
                return Err(before("입력하기 전에 agy의 빈 입력창이 바뀌었다".into()));
            }
            agy_rows = latest.map_or(0, |s| s.rows);
        }
        if let Some(card) = submission.card {
            if let CardSend::Resume(pending) = card
                && !self.pending_report_current(pending).await.map_err(|e| before(e.message))?
            {
                return Err(before("새 보고가 와 카드 답을 보류했다".into()));
            }
            let screen =
                self.screen(mid, pane).await.ok_or_else(|| before("카드 답을 보낼 화면을 읽지 못했다".into()))?;
            agy_rows = screen.rows;
            if limit_wait_screen(&screen.lines) {
                submission.limit_wait = true;
                return Err(before("사용량 한도 대기 화면에 입력하지 않았다".into()));
            }
            if modal_of(&screen.lines).is_some()
                || self.pane_agent(pane).is_some_and(|a| a.activity == AgentActivity::Question)
            {
                return Err(before("카드 답을 보내기 전에 확인창이 열렸다".into()));
            }
            if agy && !self.delivery_screen_ready(pane, &screen) {
                let draft = self.log_agy_prompt(pane, trace, "agy_prompt_blocked", "before_card_paste", Some(&screen));
                submission.agy_busy = agy_wait(&screen, draft.as_ref(), watch.as_ref());
                return Err(before("카드 답을 보내기 전에 agy의 빈 입력창이 바뀌었다".into()));
            }
            if !self.card_submission_current(card, mid, pane) {
                return Err(before("카드 답의 보고나 실행 중인 pane이 바뀌었다".into()));
            }
            if card.requires_idle_prompt() && !self.implementation_prompt_ready(pane, &screen) {
                return Err(before("재시작한 모델의 빈 입력창이 바뀌어 카드 답을 보내지 않았다".into()));
            }
            if let CardSend::Resume(pending) = card {
                if !self.delivery_screen_ready(pane, &screen)
                    || watch.as_ref().is_some_and(|w| !*w.borrow())
                    || pending.input_stamp.as_ref().is_some_and(|stamp| !conn.input_stamp_current(pane, stamp))
                {
                    return Err(before("카드 답을 다시 보낼 입력창이 준비되지 않았다".into()));
                }
                if !self.claim_pending_answer(pending).map_err(|e| before(e.message))? {
                    return Err(before("이미 처리한 카드 답이다".into()));
                }
                submission.resume_claimed = true;
            }
        }
        if let Some(target) = agy_pane.as_ref()
            && self.delivery_pane_matches(target) != Some(true)
        {
            return Err(before("입력하기 전에 agy pane이 바뀌었다".into()));
        }
        if !restart_current() {
            return Err(before("대화 기준점을 확인하는 동안 입력이나 실행이 바뀌었다".into()));
        }
        let interrupt = submission.interrupt;
        let should_interrupt =
            || interrupt && self.pane_agent(pane).is_some_and(|a| a.activity == AgentActivity::Working);
        let mut fresh_screen = if let Some((target, _)) = restart_input.filter(|_| submission.card.is_none()) {
            let screen = self.screen(mid, pane).await.filter(|s| self.restart_screen_ready(target, s, interrupt));
            if !restart_current() {
                return Err(before("입력창을 확인하는 동안 입력이나 실행이 바뀌었다".into()));
            }
            if screen.is_none() {
                submission.restart_wait = true;
                self.input_event(pane, trace, "restart_prompt_wait", "reason=PromptUnavailable");
                return Err(before("대화 기준점을 확인한 뒤 입력할 수 있는 화면을 찾지 못했다".into()));
            }
            screen
        } else {
            None
        };
        if let Some(pending) = submission.pending_message {
            if self.delivery_pane_matches(&pending.target) != Some(true)
                || !conn.input_stamp_current(pane, &pending.input_stamp)
                || watch.as_ref().is_none_or(|w| !*w.borrow())
                || !self
                    .load(&pending.message.project, &pending.message.thread)
                    .is_ok_and(|r| pending.target.thread_matches(&r))
            {
                return Err(before("메시지를 대기시킨 agy 실행이 바뀌었다".into()));
            }
            if !self.db.advance_waiting_message(trace, "queued").map_err(|e| before(e.to_string()))? {
                return Err(before("이미 처리한 메시지다".into()));
            }
            submission.resume_claimed = true;
        }
        // 사이드 대화가 초점을 가졌으면 Esc·글·Enter가 모두 그쪽으로 간다(t-3140). 창은 그대로 두고 아무 키도 쓰지 않는다.
        if codex && let Some(why) = self.codex_side(mid, pane).await {
            submission.nudge_input.reason = Some("side_conversation");
            self.input_event(pane, trace, "codex_focus_blocked", "stage=before_input");
            return Err(before(format!("{why}: 입력하지 않았다")));
        }
        if let Some((target, _)) = restart_input
            && fresh_screen.is_some()
            && should_interrupt()
        {
            let stop_started = tokio::time::Instant::now();
            self.interrupt_for_message(&conn, pane, watch.as_ref()).await.map_err(|e| before(e.message))?;
            deadline += stop_started.elapsed();
            fresh_screen = self.screen(mid, pane).await.filter(|s| self.restart_screen_ready(target, s, false));
            if !restart_current() || fresh_screen.is_none() {
                return Err(before("작업을 중단한 뒤 빈 입력창을 찾지 못했다".into()));
            }
            if codex && let Some(why) = fresh_screen.as_ref().and_then(|s| crate::codex_focus::focus(s).refusal()) {
                self.input_event(pane, trace, "codex_focus_blocked", "stage=after_interrupt");
                return Err(before(format!("{why}: 작업을 중단한 뒤 입력하지 않았다")));
            }
        }
        let shown = fresh_screen.as_ref().map(|s| s.lines.as_slice()).or(shown);
        if let Some(text) = text {
            let text = text.trim_end();
            let paste = modes.paste(text);
            let meta = crate::input_log::submit_meta(&String::from_utf8_lossy(&paste), false);
            let segmented = agy.then(|| agy_segmented_paste(&modes, text, agy_rows)).flatten();
            let separated = segmented.is_some();
            submission.input = MessageInput::PasteUnconfirmed;
            conn.request_watched(
                AgentRequest::Input { session: pane.to_string(), data: B64(segmented.unwrap_or(paste)) },
                crate::REQUEST_TIMEOUT,
                watch.as_ref(),
                guard_input,
            )
            .await
            .map_err(|e| after(e.message))?
            .ok_or_else(|| {
                submission.input = MessageInput::NotWritten;
                before("다른 입력이 와 붙여넣지 않았다".into())
            })?;
            submission.input = MessageInput::DraftWritten;
            if submission.nudge {
                submission.nudge_input.pasted = Some(Instant::now());
            }
            self.input_event(pane, trace, "paste_written", &meta);
            if separated {
                self.input_event(pane, trace, "agy_paste_segmented", "one_write=true");
            }
        }
        let typed = if agy {
            Some(
                Box::pin(self.wait_agy_draft(
                    mid,
                    pane,
                    &conn,
                    text.unwrap(),
                    deadline,
                    &mut changes,
                    watch.as_ref().unwrap(),
                    trace,
                ))
                .await
                .map_err(after)?,
            )
        } else {
            crate::text::submission_gap().await;
            // 치는 동안 뜬 확인창(t-0340 보안 감사): Enter가 사람이 보지 않은 선택지(권한 창의 기본은 「Yes」)를 고른다.
            // Enter 바로 전에 화면과 harness 상태를 다시 본다. 친 글은 남으니 받았는지 모르는 것으로 둔다(다시 보내지 않는다).
            // 입력 상자에 친 글을 보이는 harness(hook·화면 감지가 있는 Claude 등)는 그 검사를 프로그램이 친 글을 읽은 뒤(화면이
            // 바뀐 뒤)에 한다: 부하 아래 300ms(참고 herdr) 안에 글을 읽지 못한 프로그램은 아직 친 글 앞 상태라, 검사 뒤에 그린
            // 확인창이 Enter를 받았다(ci-local m13 race). 바뀌지 않으면 받음 시한까지 기다려 보낸다(시한은 친 때부터 센다).
            // 그 밖의 프로그램(custom·보고만)은 Enter 전에 글을 보이지 않을 수 있어 참고처럼 300ms 뒤에 본다
            loop {
                let now = self.screen_lines(mid, pane).await;
                if now.as_deref().is_some_and(limit_wait_screen) {
                    submission.nudge_input.reason = Some("usage_limit_after_paste");
                    return Err(after("치는 동안 사용량 한도 대기 화면이 떠 Enter를 보내지 않았다".into()));
                }
                if let Some((_, q)) = now.as_deref().and_then(modal_of) {
                    submission.nudge_input.reason = Some("modal_after_paste");
                    return Err(after(format!("치는 동안 선택 창이 떠 Enter를 보내지 않았다: {q}")));
                }
                if self.pane_agent(pane).is_some_and(|a| a.activity == AgentActivity::Question) {
                    submission.nudge_input.reason = Some("question_after_paste");
                    return Err(after("치는 동안 확인창이 떠 Enter를 보내지 않았다".into()));
                }
                if text.is_none() || !hooked || now.as_deref() != shown || tokio::time::Instant::now() >= deadline {
                    break now;
                }
                crate::text::pane_change(
                    &mut changes,
                    deadline.min(tokio::time::Instant::now() + Duration::from_millis(100)),
                )
                .await;
            }
        };
        if windows_codex && text.is_some() {
            if !restart_current() {
                return Err(after("입력이나 실행이 바뀌어 붙여넣기를 확정하지 않았다".into()));
            }
            if let Some(why) = self.codex_side(mid, pane).await {
                submission.nudge_input.reason = Some("side_conversation_after_paste");
                self.input_event(pane, trace, "codex_focus_blocked", "stage=before_boundary");
                return Err(after(format!("치는 동안 {why}: 붙여넣기를 확정하지 않았다")));
            }
            // ConPTY의 실제 Codex는 긴 입력을 key burst로 읽는다. 비문자 키가 버퍼와
            // Enter 억제 상태를 확정한다. 새 입력 끝의 Right는 본문을 바꾸지 않으며 제출하지 않는다.
            let boundary = modes.key("right").unwrap();
            conn.request_watched(
                AgentRequest::Input { session: pane.to_string(), data: B64(boundary) },
                crate::REQUEST_TIMEOUT,
                watch.as_ref(),
                exclusive || restart_input.is_some(),
            )
            .await
            .map_err(|e| after(e.message))?
            .ok_or_else(|| after("알림을 쓰는 동안 다른 입력이 와 제출하지 않았다".into()))?;
            self.input_event(pane, trace, "paste_boundary", "key=right; enter_count=0");
            let shown = self.screen_lines(mid, pane).await;
            if shown.as_deref().and_then(modal_of).is_some()
                || self.pane_agent(pane).is_some_and(|a| a.activity == AgentActivity::Question)
            {
                return Err(after("붙여넣기 확정 중 확인창이 떠 Enter를 보내지 않았다".into()));
            }
        }
        if (agy || restart_input.is_some())
            && let Some(CardSend::Resume(pending)) = submission.card
        {
            if !self.pending_report_current(pending).await.map_err(|e| after(e.message))? {
                return Err(after("새 보고가 와 카드 답에 Enter를 보내지 않았다".into()));
            }
            if self.screen_lines(mid, pane).await != typed {
                return Err(after("보고 판을 확인하는 동안 화면이 바뀌어 Enter를 보내지 않았다".into()));
            }
        }
        if let Some(card) = submission.card
            && !self.card_submission_current(card, mid, pane)
        {
            return Err(after("카드 답의 보고나 pane이 바뀌어 Enter를 보내지 않았다".into()));
        }
        if !restart_current() {
            return Err(after("입력이나 실행이 바뀌어 Enter를 보내지 않았다".into()));
        }
        if let Some(target) = agy_pane.as_ref()
            && (self.delivery_pane_matches(target) != Some(true)
                || !self.pane_agent(pane).is_some_and(|a| a.activity == AgentActivity::Idle))
        {
            self.input_event(pane, trace, "agy_draft_blocked", "activity_changed");
            return Err(after("Enter를 보내기 전에 agy 상태나 pane이 바뀌었다".into()));
        }
        if codex && let Some(why) = self.codex_side(mid, pane).await {
            submission.nudge_input.reason = Some("side_conversation_after_paste");
            self.input_event(pane, trace, "codex_focus_blocked", "stage=before_enter");
            return Err(if text.is_some() {
                after(format!("치는 동안 {why}: Enter를 보내지 않았다"))
            } else {
                before(format!("{why}: Enter를 보내지 않았다"))
            });
        }
        let left = || deadline.saturating_duration_since(tokio::time::Instant::now());
        // 받음은 Enter가 일으킨 사건으로만 센다: 보내기 바로 전에 기다린다. 치는 동안 뜬 확인창(질문)도 받음 사건이라
        // 그 전부터 기다리면 Enter를 보내지 않은 글을 받았다고 적는다
        let uses_receipt = restart_input.is_some() || (busy || submission.voice) && probe.is_some();
        let prior_unknown = submission.previous_message == PreviousMessage::Unconfirmed;
        let (hook_accept, mut screen_accept) =
            if hooked && !busy && !uses_receipt { (on_accept, None) } else { (None, on_accept) };
        // 쉬던 pane의 음성은 보통 말처럼 상태 사건도 증거다: 기록이 늦거나 없을 수 있어 먼저 온 것으로 친다
        let either = submission.voice && hooked && !busy;
        let mut accepted =
            ((!uses_receipt || either) && !prior_unknown).then(|| self.wait_kind_then(pane, ACCEPTED, hook_accept));
        let enter = modes.key("enter").unwrap_or_else(|| b"\r".to_vec());
        submission.input = MessageInput::EnterUnconfirmed;
        conn.request_watched(
            AgentRequest::Input { session: pane.to_string(), data: B64(enter) },
            crate::REQUEST_TIMEOUT,
            watch.as_ref(),
            guard_input,
        )
        .await
        .map_err(|e| after(e.message))?
        .ok_or_else(|| {
            submission.input = MessageInput::DraftWritten;
            after("다른 입력이 와 Enter를 보내지 않았다".into())
        })?;
        submission.input = MessageInput::Submitted;
        if submission.nudge {
            submission.nudge_input.entered = Some(Instant::now());
        }
        self.input_event(pane, trace, "enter_written", "key=enter bytes=0d enter_count=1");
        drop(nudge_gate);
        let valid = || watch.as_ref().is_none_or(|watch| *watch.borrow());
        if prior_unknown || !valid() {
            return Ok(false);
        }
        if let Some(probe) = probe.as_ref().filter(|_| uses_receipt) {
            while tokio::time::Instant::now() < deadline && valid() {
                if accepted.as_mut().is_some_and(|r| r.try_recv().is_ok()) && valid() {
                    if let Some(f) = screen_accept.take() {
                        f();
                    }
                    return Ok(true);
                }
                if let Ok(page) = self.prompt_receipt_page(mid, pane, deadline, resume_session).await
                    && let Some(method) =
                        if restart_input.is_some() { probe.observed_identified(&page) } else { probe.observed(&page) }
                    && valid()
                {
                    self.input_event(pane, trace, "receipt", &format!("method={method}"));
                    if let Some(f) = screen_accept.take() {
                        f();
                    }
                    return Ok(true);
                }
                if self.pane_agent(pane).is_some_and(|a| a.activity == AgentActivity::Question) {
                    break;
                }
                crate::text::pane_change(
                    &mut changes,
                    deadline.min(tokio::time::Instant::now() + Duration::from_millis(100)),
                )
                .await;
            }
        } else if hooked {
            // Enter 뒤 확인창이면 그 Enter가 창에 갔을 수 있다: 받은 것으로 치지 않는다(t-0340 보안 감사)
            // 이전부터 Working이라는 사실만으로 새 본문이 수락됐다고 보지 않는다.
            let ok = tokio::time::timeout(left(), accepted.expect("영수증 대신 상태 사건을 기다린다"))
                .await
                .inspect_err(|error| aaa_common::diagnostic::observe(error, "성공 여부만 쓰는 분기의 하위 오류"))
                .is_ok_and(|r| {
                    r.as_ref()
                        .inspect_err(|error| {
                            aaa_common::diagnostic::observe(*error, "성공 여부만 쓰는 분기의 하위 오류")
                        })
                        .is_ok()
                });
            let ok = ok && valid();
            if ok && let Some(f) = screen_accept.take() {
                f();
            }
            if ok {
                return Ok(true);
            }
        } else {
            // hook이 없는 harness: Enter 뒤 화면이 바뀌면 받았다고 본다
            while tokio::time::Instant::now() < deadline && valid() {
                if self.screen_lines(mid, pane).await != typed && valid() {
                    if let Some(f) = screen_accept.take() {
                        f();
                    }
                    return Ok(true);
                }
                crate::text::pane_change(
                    &mut changes,
                    deadline.min(tokio::time::Instant::now() + Duration::from_millis(250)),
                )
                .await;
            }
        }
        if submission.previous_message == PreviousMessage::None
            && let (Some(watch), Some(probe)) = (watch.filter(|watch| *watch.borrow()), probe)
        {
            submission.late = Some(LateReceipt { watch, probe, waiting_at });
        }
        Ok(false)
    }

    #[allow(clippy::too_many_arguments)]
    async fn wait_agy_draft(
        &self,
        mid: &str,
        pane: &str,
        conn: &crate::AgentConn,
        text: &str,
        deadline: tokio::time::Instant,
        changes: &mut Option<tokio::sync::broadcast::Receiver<crate::PaneEvent>>,
        watch: &crate::InputWatch,
        trace: &str,
    ) -> Result<Vec<String>, String> {
        // 여러 화면에서 읽은 행을 절대 행 번호로 모은다. 이동 키를 보낸 뒤에는 그 자리에 도착한 화면만 쓴다.
        let mut known = None::<AgyRows>;
        let mut pending = None::<AgyMove>;
        // 원문이 요약 문구를 그대로 담고 있으면 화면의 문구만으로는 접혔는지 모른다. 멈추지 않고 행 전체를 대조한다.
        let quotes_summary = AgyDraft::folded([&text.to_owned()]);
        let mut moves = 0;
        let mut last = ("no_frame", String::new());
        loop {
            let (reason, detail) = if !*watch.borrow() {
                self.input_event(pane, trace, "agy_draft_blocked", "result=manual_input");
                return Err("다른 입력이 와 agy에 Enter를 보내지 않았다".into());
            } else if tokio::time::Instant::now() >= deadline {
                return Err(format!("agy 입력 확인 시한이 지나 Enter를 보내지 않았다 ({})", last.0));
            } else if let Ok(Some(screen)) = tokio::time::timeout_at(deadline, self.screen(mid, pane)).await {
                let draft = AgyDraft::read(&screen);
                let frame = |result| agy_frame(Some(&screen), draft.as_ref(), result);
                if limit_wait_screen(&screen.lines)
                    || modal_of(&screen.lines).is_some()
                    || self.pane_agent(pane).is_some_and(|a| a.activity == AgentActivity::Question)
                {
                    self.input_event(pane, trace, "agy_draft_blocked", &frame("modal"));
                    return Err("치는 동안 agy 확인창이 떠 Enter를 보내지 않았다".into());
                }
                let cursor = draft.as_ref().and_then(|d| d.cursor(&screen));
                let mut send = None;
                let mut diff = None::<AgyDiff>;
                let reason = if !self.pane_agent(pane).is_some_and(|a| a.activity == AgentActivity::Idle)
                    || agy_generating(&screen, draft.as_ref())
                {
                    (known, pending) = (None, None);
                    "activity_changed"
                } else if let Some(draft) = draft.as_ref() {
                    if draft.empty() {
                        "empty_editor"
                    } else if draft.collapsed() && !quotes_summary {
                        "collapsed_preview"
                    } else if draft.above == 0 && draft.below == 0 {
                        diff = AgyDraft::compare(&draft.rows, text, screen.cols).err();
                        if diff.is_none() { "full_match" } else { "body_mismatch" }
                    } else {
                        let total = draft.end() + draft.below;
                        // 열 수나 전체 행 수가 바뀌면 행 배치가 달라진 것이다. 앞서 읽은 행과 이동을 버린다.
                        let changed = known.as_ref().is_some_and(|k| k.cols != screen.cols || k.total != total);
                        if changed {
                            (known, pending) = (None, None);
                        }
                        if pending.is_some_and(|target| !target.arrived(draft, cursor)) {
                            "move_pending"
                        } else {
                            pending = None;
                            let rows = known.get_or_insert_with(|| AgyRows::new(screen.cols, total));
                            // 겹친 행이 다르면 앞서 읽은 행을 버리고 지금 화면부터 다시 모은다.
                            let conflict = !rows.merge(draft);
                            if conflict {
                                *rows = AgyRows::new(screen.cols, total);
                                rows.merge(draft);
                            }
                            let decided = match rows.unresolved() {
                                None => {
                                    let read = || rows.rows.iter().flatten();
                                    diff = AgyDraft::compare(read(), text, screen.cols).err();
                                    match diff {
                                        None => "joined_match",
                                        // 요약이 화면 경계에 걸쳐 한 화면에서는 보이지 않았다
                                        Some(_) if AgyDraft::folded(read()) => "collapsed_preview",
                                        Some(_) => "body_mismatch",
                                    }
                                }
                                Some(_) if moves >= AGY_MAX_MOVES => "no_progress",
                                Some(0) => {
                                    send = Some(AgyMove::Home);
                                    "reading_head"
                                }
                                Some(_) if rows.rows.last().is_some_and(Option::is_none) => {
                                    send = Some(AgyMove::End);
                                    "reading_tail"
                                }
                                Some(row) => {
                                    send = AgyMove::toward(row, draft, cursor);
                                    "no_overlap"
                                }
                            };
                            match decided {
                                "joined_match" | "body_mismatch" | "collapsed_preview" | "no_progress" => decided,
                                _ if changed => "range_changed",
                                _ if conflict => "overlap_mismatch",
                                _ => decided,
                            }
                        }
                    }
                } else {
                    "prompt_unreadable"
                };
                let mut detail = frame(reason);
                {
                    use std::fmt::Write as _;
                    if let Some(rows) = known.as_ref() {
                        let read = rows.rows.iter().filter(|row| row.is_some()).count();
                        let _ = write!(detail, " known={read}/{}", rows.total);
                    }
                    if draft.is_some() {
                        match cursor {
                            Some(row) => {
                                let _ = write!(detail, " cursor={row}");
                            }
                            None => detail.push_str(" cursor=unknown"),
                        }
                    }
                    // 본문 없이 첫 차이의 행과 종류만 남긴다
                    if let Some(diff) = diff {
                        let _ = write!(detail, " diff_row={} diff={}", diff.row, diff.kind);
                    }
                    if let Some(target) = send.or(pending) {
                        let _ = write!(detail, " move={}", target.label());
                    }
                }
                if matches!(reason, "full_match" | "joined_match") {
                    self.input_event(pane, trace, "agy_draft_verified", &detail);
                    return Ok(screen.lines);
                }
                if let Some(target) = send {
                    // 같은 초안 안에서만 커서를 옮긴다(Ctrl+Home·Ctrl+End·마지막 행을 넘지 않는 Down).
                    // 이동 키도 Enter와 같은 직접 입력 감시를 받는다.
                    conn.request_watched(
                        AgentRequest::Input { session: pane.into(), data: B64(target.keys(&self.key_modes(pane))) },
                        deadline.saturating_duration_since(tokio::time::Instant::now()),
                        Some(watch),
                        true,
                    )
                    .await
                    .map_err(|e| e.message)?
                    .ok_or("다른 입력이 와 agy 초안 확인을 멈췄다")?;
                    pending = Some(target);
                    moves += 1;
                }
                (reason, detail)
            } else {
                ("screen_unavailable", agy_frame(None, None, "screen_unavailable"))
            };
            if last.1 != detail {
                self.input_event(pane, trace, "agy_draft_wait", &detail);
                last = (reason, detail);
            }
            crate::text::pane_change(changes, deadline.min(tokio::time::Instant::now() + Duration::from_millis(100)))
                .await;
        }
    }

    pub(super) fn input_accepted(&self, pane: &str, waiting_at: Option<u64>) {
        let changed = {
            let mut i = self.inner.lock().unwrap();
            let st = i.panes.get_mut(pane).and_then(|p| p.agent.as_mut());
            if let Some(st) = st
                && waiting_at.is_some()
                && st.progress_at_ms == waiting_at
                && st.progress.as_deref() == Some(crate::orch::WAITING)
            {
                st.progress = None;
                st.progress_at_ms = None;
                st.progress_since_ms = None;
                true
            } else {
                false
            }
        };
        if changed {
            self.bump();
            self.tick_wake.notify_one();
            if let Some(r) = self.thread_of_pane(pane) {
                aaa_common::diagnostic::ignored(
                    self.thread_events.send(self.thread_view(&r)),
                    "수신자가 끝난 뒤에도 현재 작업은 마친다",
                );
            }
        }
    }

    /// `threads/<id>.task.md`의 `## Follow-ups` 아래에 시각과 함께 덧붙인다(herdr-projects `append_follow_up`)
    pub(super) fn append_follow_up(&self, project: &str, id: &str, text: &str) -> std::io::Result<()> {
        let dir = self.project_dir(project).map_err(|e| std::io::Error::other(e.message))?;
        let path = dir.join("threads").join(format!("{id}.task.md"));
        let _guard = self.follow_up_lock.lock().unwrap();
        let mut task = std::fs::read_to_string(&path)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 파일을 읽지 못해 기본값을 쓴다"))
            .unwrap_or_default();
        if !task.ends_with('\n') && !task.is_empty() {
            task.push('\n');
        }
        if !task.lines().any(|l| l.trim() == "## Follow-ups") {
            task.push_str("\n## Follow-ups\n");
        }
        task.push_str(&format!(
            "\n### {}\n\n{}\n",
            aaa_common::util::utc_text(aaa_common::util::now_ms()),
            text.trim()
        ));
        crate::orch::write_atomic(&path, task.as_bytes())?;
        // 작업 요약 표지: 요약 뒤 지시가 하나 늘었다(plan §8.259)
        self.summary_follow_ups(project, id, &task);
        drop(_guard);
        if let Ok(r) = self.load(project, id) {
            aaa_common::diagnostic::ignored(
                self.thread_events.send(self.thread_view(&r)),
                "수신자가 끝난 뒤에도 현재 작업은 마친다",
            );
        }
        Ok(())
    }

    pub(super) fn save_message(&self, m: &MessageView) {
        let state = match m.state {
            DeliveryState::Queued => "queued",
            DeliveryState::Accepted => "accepted",
            DeliveryState::Unknown => "unknown",
        };
        aaa_common::diagnostic::ignored(
            self.db.rec_put("messages", &m.id, state, &serde_json::to_string(m).unwrap(), (&m.project, &m.thread)),
            "보조 작업 실패 뒤 기존 처리를 계속한다",
        );
    }

    fn codex_pane(&self, pane: &str) -> bool {
        self.pane_agent(pane).is_some_and(|a| a.harness == "codex")
            || self.inner.lock().unwrap().panes.get(pane).is_some_and(|p| p.info.harness.as_deref() == Some("codex"))
    }

    /// Codex 본 작업 입력칸에 초점이 없으면 그 까닭(t-3140). 화면을 읽지 못해도 초점을 모르니 보류한다.
    async fn codex_side(&self, mid: &str, pane: &str) -> Option<&'static str> {
        match self.screen(mid, pane).await {
            Some(screen) => crate::codex_focus::focus(&screen).refusal(),
            None => Some("화면을 읽지 못해 본 작업 입력칸의 초점을 확인하지 못했다"),
        }
    }

    /// 메시지 API(herdr-projects threads.rs `prompt`): 작업 중이어도 바로 입력한다(harness가 다음 턴으로 줄 세운다).
    /// interrupt는 작업 중이면 Esc로 멈춘 뒤 보낸다: 참고의 `thread stop` 뒤 `thread prompt`를 멈춤까지 기다려 한 번에 한다(aaa).
    pub(crate) async fn thread_message(
        self: &Arc<Self>,
        project: &str,
        id: &str,
        text: String,
        mode: MessageMode,
        actor: &str,
    ) -> Result<MessageView, ErrorBody> {
        self.thread_message_inner(project, id, text, mode, actor, MessageOrigin::Ordinary).await
    }

    #[allow(clippy::too_many_arguments)] // 카드 답도 같은 메시지 입력·수락 경로를 쓴다.
    pub(crate) async fn thread_message_inner(
        self: &Arc<Self>,
        project: &str,
        id: &str,
        text: String,
        mode: MessageMode,
        actor: &str,
        origin: MessageOrigin<'_>,
    ) -> Result<MessageView, ErrorBody> {
        let card = match origin {
            MessageOrigin::Card(card) => Some(card),
            _ => None,
        };
        let rec = self.thread_show(project, id)?;
        if rec.status != ThreadStatus::Open {
            return Err(err(ErrorCode::BadRequest, "열린 thread에만 보낸다"));
        }
        if text.trim().is_empty() {
            return Err(err(ErrorCode::BadRequest, "글이 비었다"));
        }
        // brief보다 먼저 가지 않게 한다(herdr-projects threads.rs `prompt`: prompt_pending이면 거부)
        if rec.brief != BriefState::Delivered {
            return Err(err(
                ErrorCode::BadRequest,
                format!(
                    "{id}는 아직 brief를 받지 않았다. 준비되면 aaa가 보내고, 지금 보내려면 `aaa thread brief {project} {id}`"
                ),
            ));
        }
        let pane = rec.pane.clone().ok_or_else(|| err(ErrorCode::BadRequest, "thread 세션이 없다"))?;
        let (pid, mid) = self.resolve_pane(&pane)?;
        self.check_running(&pid)?;
        let rec = self.load(project, id)?;
        let target = if let Some(card) = card {
            Some(card.target().delivery_pane.clone())
        } else if rec.profile_restart_pane.as_deref() == Some(&pid) {
            Some(self.thread_delivery_pane(&rec, &pid)?)
        } else {
            None
        };
        let restart_input = target
            .as_ref()
            .filter(|target| target.require_receipt)
            .map(|target| {
                if target.codex_resume_session.is_some()
                    && !self.machine_feature(&mid, aaa_proto::CODEX_RESUME_RECEIPT_FEATURE)
                {
                    return Err(err(
                        ErrorCode::Unavailable,
                        "그 머신 agent가 Codex 재개 수락 확인을 지원하지 않는다. agent를 갱신한다",
                    ));
                }
                if !self.machine_feature(&mid, "chat_pages.v1") {
                    return Err(err(
                        ErrorCode::Unavailable,
                        "그 머신 agent가 대화 기록을 제공하지 않는다. agent를 갱신한다",
                    ));
                }
                self.live_conn(&mid).map(|conn| (target, conn.input_stamp(&pid)))
            })
            .transpose()?;
        let restart_input = restart_input.as_ref().map(|(target, stamp)| (*target, stamp.as_str()));
        // 확인창에 친 글은 그 창이 받는다(Enter가 선택지를 고르고, interrupt의 Esc는 「아니오」다): 먼저 답한다.
        // 기록하기 전에 거부한다(herdr-projects threads.rs `prompt_state` agent_blocked)
        let card_screen = if card.is_some() { self.screen(&mid, &pid).await } else { None };
        let limit_wait = card_screen.as_ref().is_some_and(|screen| limit_wait_screen(&screen.lines));
        if !limit_wait && self.pane_agent(&pid).map(|a| a.activity) == Some(AgentActivity::Question) {
            return Err(err(
                ErrorCode::BadRequest,
                format!(
                    "agent_blocked: {id}가 pane({pid})의 확인창을 기다린다. `aaa thread read {project} {id}`로 보고 \
                     `aaa thread keys {project} {id}`(또는 `aaa question answer`)로 먼저 답한다"
                ),
            ));
        }
        // herdr-projects threads.rs `prompt`: 신뢰 창은 Enter가 받아들이고, 사람이 입력창에 쓰던 글은 보낸 글과 섞여
        // 보내진다. 둘 다 입력하지 않고 기록하기 전에 거부한다. 읽을 수 없는 입력창(모르는 harness)은 전처럼 보낸다.
        let kind = rec.launch.as_ref().map(|l| l.harness.as_str()).unwrap_or_default();
        let screen = if card.is_some() { card_screen } else { self.screen(&mid, &pid).await };
        let codex = kind == "codex" || self.codex_pane(&pid);
        if let Some(screen) = screen.filter(|_| !limit_wait) {
            if let Some(phrase) = crate::trust_screen::detect(kind, &screen.ansi) {
                let by_user = self.trust_screens(project) == crate::trust_screen::USER;
                return Err(err(
                    ErrorCode::BadRequest,
                    crate::trust_screen::refusal(project, id, &pid, phrase, by_user),
                ));
            }
            // 사이드 대화가 초점을 가졌으면 사이드 입력칸의 글을 본 작업 입력칸의 글로 알리지 않는다: 먼저 까닭을 알린다(t-3140).
            if codex && let Some(why) = crate::codex_focus::focus(&screen).refusal() {
                return Err(err(
                    ErrorCode::BadRequest,
                    format!(
                        "side_conversation: {id}의 Codex pane({pid})에 {why}. 글을 치지 않았다. 사이드 대화를 닫거나 \
                         본 작업으로 돌아간 뒤 다시 보낸다(`aaa pane read {pid}`로 본다)"
                    ),
                ));
            }
            if crate::prompt_box::has_draft(kind, &screen) {
                return Err(err(
                    ErrorCode::BadRequest,
                    format!(
                        "draft_in_box: {id}의 입력창에 누가 쓰던 글이 있다({pid}). 그 글에 섞이지 않게 보내지 않는다. \
                         입력창이 빈 뒤에 다시 보낸다(`aaa pane read {pid}`로 본다)"
                    ),
                ));
            }
        }
        let coordinator_instruction = matches!(origin, MessageOrigin::Coordinator) && mode == MessageMode::Queue;
        let mut m = self.queue_thread_message(&rec, text, mode, actor, coordinator_instruction)?;
        // 보내기는 host 전체에서 하나씩 한다(같은 pane에 두 글이 섞이지 않게). 머신 몇 대 규모에서는 충분하다.
        let _guard = self.deliver_lock.lock().await;
        let activity = self.pane_agent(&pid).map(|a| a.activity);
        match mode {
            // 잠금을 기다리는 동안 확인창이 떴으면 치지 않는다(질문이 열린 채로 둔다)
            _ if card.is_none() && activity == Some(AgentActivity::Question) => {
                m.state = DeliveryState::Unknown;
                self.save_message(&m);
                self.flow(
                    &rec,
                    "message_unknown",
                    Some(m.id.clone()),
                    format!("{} 입력 안 함 · 확인창이 떠 입력하지 않았다", m.id),
                );
            }
            MessageMode::Interrupt if restart_input.is_none() => {
                if activity == Some(AgentActivity::Working) {
                    // 중단의 Esc도 초점이 있는 칸이 받는다(t-3140)
                    if codex && let Some(why) = self.codex_side(&mid, &pid).await {
                        m.state = DeliveryState::Unknown;
                        self.save_message(&m);
                        self.flow(&rec, "message_unknown", Some(m.id.clone()), format!("{} 입력 안 함 · {why}", m.id));
                        return Ok(m);
                    }
                    let conn = self.live_conn(&mid)?;
                    self.interrupt_for_message(&conn, &pid, None).await?;
                }
                self.deliver(&mut m, &mid, &pid, card, None, None).await?;
            }
            _ => self.deliver(&mut m, &mid, &pid, card, None, restart_input).await?,
        }
        Ok(m)
    }

    pub(crate) fn queue_thread_message(
        &self,
        rec: &ThreadRec,
        text: String,
        mode: MessageMode,
        actor: &str,
        coordinator_instruction: bool,
    ) -> Result<MessageView, ErrorBody> {
        let (project, id) = (&rec.project, &rec.id);
        let m = MessageView {
            id: short_id("m"),
            project: project.to_string(),
            thread: id.to_string(),
            mode,
            state: DeliveryState::Queued,
            input: Some(MessageInput::NotWritten),
            text,
            created_at_ms: aaa_common::util::now_ms(),
        };
        self.db.insert_queued_message(&m, coordinator_instruction).map_err(crate::orch::internal)?;
        self.db.audit(actor, "thread_message", &format!("{project}/{id} {} {} bytes", m.id, m.text.len()));
        self.flow(
            rec,
            "message_queued",
            None,
            format!("{} {}", m.id, if mode == MessageMode::Interrupt { "interrupt" } else { "queue" }),
        );
        Ok(m)
    }

    async fn interrupt_for_message(
        &self,
        conn: &crate::AgentConn,
        pane: &str,
        watch: Option<&crate::InputWatch>,
    ) -> Result<(), ErrorBody> {
        let stopped = self.wait_kind(pane, &["turn_end", "idle"]);
        conn.request_watched(
            AgentRequest::Input { session: pane.into(), data: B64(b"\x1b".to_vec()) },
            crate::REQUEST_TIMEOUT,
            watch,
            watch.is_some(),
        )
        .await?
        .ok_or_else(|| err(ErrorCode::Conflict, "다른 입력이 와 작업을 중단하지 않았다"))?;
        aaa_common::diagnostic::ignored_nested(
            tokio::time::timeout(Duration::from_millis(self.cfg.projects.stop_wait_ms), stopped).await,
            "중단 확인 실패 뒤 기존 전달 판정을 따른다",
        );
        Ok(())
    }

    pub(crate) async fn deliver(
        self: &Arc<Self>,
        m: &mut MessageView,
        mid: &str,
        pane: &str,
        card: Option<CardSend<'_>>,
        pending_message: Option<&PendingMessage>,
        restart_input: Option<(&DeliveryPane, &str)>,
    ) -> Result<(), ErrorBody> {
        // 「받았다」는 받았다고 안 그 자리에서 기록한다: 받자마자 뜬 확인창(question_shown)보다 앞에 남게(CI m13)
        let on_accept: Option<OnFire> = self
            .load(&m.project, &m.thread)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
            .ok()
            .map(|rec| {
                let me = self.clone();
                let id = m.id.clone();
                Box::new(move || me.flow(&rec, "message_accepted", None, id)) as OnFire
            });
        let mut submission = Submission::new(&m.id);
        submission.message_thread = Some((&m.project, &m.thread));
        submission.card = card;
        submission.pending_message = pending_message;
        submission.restart_input = restart_input
            .or_else(|| match card {
                Some(CardSend::Resume(pending)) if pending.answer_target.delivery_pane.require_receipt => {
                    pending.input_stamp.as_deref().map(|stamp| (&pending.answer_target.delivery_pane, stamp))
                }
                _ => None,
            })
            .or_else(|| {
                pending_message
                    .filter(|pending| pending.target.require_receipt)
                    .map(|pending| (&pending.target, pending.input_stamp.as_str()))
            });
        submission.interrupt = m.mode == MessageMode::Interrupt;
        submission.previous_message = self.db.previous_message(m).unwrap_or_else(|error| {
            tracing::warn!("앞선 메시지 수락 기록을 읽지 못했다: {error:#}");
            PreviousMessage::Unconfirmed
        });
        let r = self.submit_traced(mid, pane, Some(&m.text), on_accept, &mut submission).await.map_err(|e| e.msg);
        if let Some(CardSend::Initial(target, inbox_body)) = card
            && submission.input == MessageInput::NotWritten
        {
            if !self.card_submission_current(CardSend::Initial(target, inbox_body), mid, pane) {
                m.state = DeliveryState::Unknown;
                self.save_message(m);
                return Err(err(ErrorCode::Conflict, "카드 답의 보고나 실행 중인 pane이 바뀌었다"));
            }
            if submission.restart_wait || submission.limit_wait || submission.agy_busy.is_some() {
                let stamp =
                    restart_input.map(|(_, stamp)| stamp.to_owned()).or(submission.agy_busy.map(|(_, stamp)| stamp));
                return self.defer_card_answer(m, target, inbox_body, stamp);
            }
        }
        if card.is_none() && pending_message.is_none() && submission.input == MessageInput::NotWritten {
            if submission.restart_wait
                && let Some((target, stamp)) = restart_input
            {
                return self.defer_message(m, target.clone(), stamp.to_owned());
            }
            if m.mode == MessageMode::Queue
                && let Some((target, stamp)) = submission.agy_busy
            {
                return self.defer_message(m, target, stamp);
            }
        }
        if (matches!(card, Some(CardSend::Resume(_))) || pending_message.is_some()) && !submission.resume_claimed {
            if let Err(e) = r {
                tracing::debug!(message = %m.id, "입력 전달 대기 유지: {e}");
            }
            return Ok(());
        }
        m.state = if r == Ok(true) { DeliveryState::Accepted } else { DeliveryState::Unknown };
        m.input = Some(submission.input);
        if let Some(CardSend::Resume(pending)) = card {
            self.finish_pending_answer(pending, m.state);
        }
        self.save_message(m);
        if pending_message.is_some() && m.state == DeliveryState::Accepted {
            self.revise_waiting_input_notice(
                &m.project,
                &m.thread,
                &m.id,
                "message accepted",
                &format!("{}: {} · 메시지 전달됨", m.thread, m.id),
            );
        }
        // 입력한 글은(받았는지 몰라도) task 기록에 남겨 다시 시작하면 brief와 함께 읽게 한다(herdr-projects
        // thread.rs `append_follow_up`). 입력 전에 거부됐으면(Err) 남기지 않는다.
        if r.as_ref()
            .inspect_err(|error| aaa_common::diagnostic::observe(*error, "성공 여부만 쓰는 분기의 하위 오류"))
            .is_ok()
            && !m.text.starts_with("[aaa ")
            && let Err(e) = self.append_follow_up(&m.project, &m.thread, &m.text)
        {
            tracing::warn!(project = %m.project, thread = %m.thread, "Follow-ups를 쓰지 못했다: {e}");
        }
        if m.state != DeliveryState::Accepted
            && let Ok(rec) = self.load(&m.project, &m.thread)
        {
            let why = match r {
                Ok(_) => submission.input.label().to_string(),
                Err(e) => format!("{} · {e}", submission.input.label()),
            };
            self.flow(&rec, "message_unknown", Some(m.id.clone()), format!("{} {why}", m.id));
            if let Some(late) = submission.late {
                let (me, mid, pane, id) = (self.clone(), mid.to_owned(), pane.to_owned(), m.id.clone());
                tokio::spawn(async move {
                    me.watch_late_message(&mid, &pane, &rec, &id, late).await;
                });
            }
        }
        Ok(())
    }

    pub(super) async fn watch_late_message(
        self: &Arc<Self>,
        mid: &str,
        pane: &str,
        rec: &ThreadRec,
        id: &str,
        late: LateReceipt,
    ) {
        let Ok(mut changes) = self.pane_events(pane) else { return };
        let mut chat = self.chat_notes();
        let mut watch = late.watch.subscribe();
        let push = self
            .inner
            .lock()
            .unwrap()
            .machines
            .get(mid)
            .is_some_and(|m| m.features.iter().any(|f| f == "chat_watch.v1"));
        self.chat_watch(pane, true);
        'observe: while *watch.borrow() && late.probe.still_running(self, pane) {
            let deadline = tokio::time::Instant::now() + crate::REQUEST_TIMEOUT;
            let page = tokio::select! {
                biased;
                _ = watch.wait_for(|valid| !*valid) => break,
                page = self.prompt_receipt_page(mid, pane, deadline, late.probe.resume_session()) => page,
            };
            if let Ok(page) = page {
                if !late.probe.same_execution(&page) {
                    break;
                }
                if let Some(method) = late.probe.observed_identified(&page)
                    && *watch.borrow()
                    && late.probe.still_running(self, pane)
                {
                    self.input_event(pane, id, "accepted", &format!("method={method}; late=true"));
                    self.input_accepted(pane, late.waiting_at);
                    self.flow(rec, "message_accepted_late", Some(id.to_owned()), id);
                    break;
                }
            }
            loop {
                tokio::select! {
                    biased;
                    _ = watch.wait_for(|valid| !*valid) => break 'observe,
                    event = changes.recv() => match event {
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break 'observe,
                        Ok(crate::PaneEvent::Output(..)) if push => {}
                        _ => break,
                    },
                    note = chat.recv() => match note {
                        Ok(crate::chatwatch::ChatNote::Changed { pane: changed, .. }) if changed == pane => break,
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                        _ => {}
                    }
                }
            }
        }
        self.chat_watch(pane, false);
    }

    /// 옛 host가 턴 끝을 기다리며 대기열에 둔 메시지, 또는 보내던 중 host가 끝난 메시지: 보냈는지 모른다고 남긴다
    /// (다시 보내지 않는다, §8.5 a). 입력을 시작하지 않은 한도 대기 카드 답은 `answer_waiting`에 남는다.
    pub(crate) fn forget_queued_messages(&self) {
        let left = self.db.rec_list("messages", Some("queued")).unwrap_or_default();
        for row in left {
            let parsed = serde_json::from_str::<MessageView>(&row)
                .inspect_err(|error| {
                    aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                })
                .ok();
            let Some(mut m) = parsed else { continue };
            if let Ok(pending) = serde_json::from_str::<PendingAnswer>(&row) {
                self.finish_pending_answer(&pending, DeliveryState::Unknown);
            }
            m.state = DeliveryState::Unknown;
            // 중간에 멈춘 host에서 실제로 어디까지 썼는지는 응답으로 확인하지 못했다.
            m.input = None;
            self.save_message(&m);
            if let Ok(rec) = self.load(&m.project, &m.thread) {
                self.flow(
                    &rec,
                    "message_unknown",
                    Some(m.id.clone()),
                    format!("{} host가 다시 시작돼 입력 단계를 확인하지 못했다", m.id),
                );
            }
        }
    }
}
