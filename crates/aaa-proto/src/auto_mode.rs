//! 할 일·thread별 auto mode의 자동 결정 원장과 예외 기준. harness 권한·safety 설정과 독립이다.
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// 질문 답 전달 전부터 보존한다. outcome=pending이면 전달 여부를 확인하고 자동 재전송하지 않는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct AutoDecision {
    pub id: String,
    #[serde(default)]
    #[ts(type = "number")]
    pub run: u64,
    pub subject: String,
    pub question: crate::ThreadQuestion,
    pub choice: String,
    pub pick: Option<u32>,
    pub reason: String,
    pub action: String,
    /// 답을 바꿔도 이미 실행한 작업은 host가 되돌리지 않는다. 아직 알 수 없으면 null.
    pub reversible: Option<bool>,
    pub decided_by: String,
    #[ts(type = "number")]
    pub at_ms: u64,
    pub outcome: String,
    pub error: Option<String>,
    pub reviewed: bool,
    pub reconsideration: Option<String>,
    pub files_base: Option<String>,
    /// 결정할 때 thread 보고 판(`r-NNNN`). 카드의 「보고서 열기」가 그 판을 연다. 옛 기록은 같은 질문의 답 기록에서 채운다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub report_id: Option<String>,
    /// 결정할 때 thread 제목.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub title: Option<String>,
    /// Questions 없는 검수 대기에 host가 만든 기본 검수 카드였다(`ThreadQuestions.review`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub review: bool,
}

/// `post user --data --topic auto-decision`의 JSON 본문.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct AutoDecisionNote {
    /// auto mode가 켜진 대상 thread ID(`t-NNNN`).
    pub thread: String,
    /// 카드 제목이 되는 한 줄 질문.
    pub question: String,
    /// 무엇을 정해야 했나(후보·범위·고를 수 있던 안). Markdown, 카드에서 질문 아래에 보인다. 없으면 제목만.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
    pub answer: String,
    pub reason: String,
    pub action: String,
    pub reversible: bool,
}

pub const AUTO_MODE_EXCEPTIONS: &str = "비밀값·암호·토큰 입력; 로그인·OAuth·키체인 해제·GUI·실기 확인·청취; 폴더 신뢰·도구 권한 확인창; 되돌릴 수 없는 삭제(미병합 branch·사용자 파일·uploads·미push 작업); force push·main 기록 수정·check-public 우회; safety·profile·권한·시스템 설정·~/.config/aaa·자동화 승인; 결제·구독·유료 한도; release 게시·외부 이슈 글·메일; host 재시작·사용자 기기 서비스 설치; [사람] 표지·사용자가 직접 정한다고 지정한 질문";

/// 구조화 질문의 사용자 전용 표지. 비밀값은 이 API에 넣지 않고 전용 가림 입력칸을 쓴다.
pub fn auto_question_exception(q: &crate::ThreadQuestion) -> bool {
    let text =
        format!("{}\n{}\n{}", q.text, q.body.as_deref().unwrap_or_default(), q.after.as_deref().unwrap_or_default());
    ["[사람]", "[비밀값]", "[암호]", "[사용자 전용]", "[확인창]"].iter().any(|mark| text.contains(mark))
}
