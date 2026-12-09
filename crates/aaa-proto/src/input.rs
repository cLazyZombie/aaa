//! 입력 진단: 원문·화면 사본 없이 한 보내기의 사건을 잇는다.
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum InputTraceEvent {
    Receipt,
    Preparing,
    CtrlEnterBlocked,
    Unlocked,
    Slow,
    Unlock,
    Cancel,
    Failed,
    Pending,
    Stuck,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum InputReceiptMethod {
    Normal,
    PastedContent,
    QueueOperation,
    CodexDelivery,
    NoTranscript,
    Connection,
    Rejected,
    Unknown,
    HeldDraft,
    Composing,
    Readonly,
    Locked,
    Uploading,
    NoRoom,
    /// 대화 정리 중이라 보내지 않았다(plan §8.309, FRONT_API 1.61)
    Compacting,
    /// harness 명령(`/compact` 등)은 사람 글로 기록되지 않아 host의 전달이 보내짐이다(plan §8.321, FRONT_API 1.67)
    SlashCommand,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct InputEvent {
    pub at_ms: u64,
    pub id: String,
    pub pane: String,
    pub thread: Option<String>,
    pub harness: Option<String>,
    pub working: bool,
    pub event: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct InputSubmitMeta {
    pub pasted: bool,
    pub attachments: u16,
    #[serde(default)]
    pub ctrl_enter: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ChatReceipt {
    pub sha256: String,
    pub method: InputReceiptMethod,
}

// pane에 쓰는 알림의 선택 안내. 대화 기록을 읽을 때도 같은 끝을 찾아야 한다.
pub const INBOX_QUESTION_REMINDER: &str = "사용자 답을 구하는 표현과 연결된 질문 카드를 확인하지 못했습니다. 실제 답이 필요한 요청이면 aaa post user --request --needs-user --topic user-action --title '<질문 제목>' --body-file <질문 파일>로 카드를 만드세요. 기존 카드 안내라면 해당 q-ID와 상태를 확인하세요.";
pub const INBOX_STALE_QUESTION_REMINDER: &str = "안내한 질문 카드에 이미 답했거나 카드가 닫혔습니다. 최신 카드와 이미 받은 답을 확인해 안내를 갱신하세요. 같은 질문을 새로 만들지 마세요.";

/// 웹 receiptText와 같은 wire 계약. 온전한 전체 봉투만 걷고 본문의 공백은 바꾸지 않는다.
pub fn receipt_text(text: &str) -> String {
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut value = normalized.trim().to_owned();
    loop {
        let Some(rest) = value.strip_prefix("<pasted_content id=\"") else { return value };
        let Some((id, body)) = rest.split_once("\">") else { return value };
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-') {
            return value;
        }
        let close = format!("</pasted_content id=\"{id}\">");
        let Some(body) = body.strip_suffix(&close) else { return value };
        if body.contains(&format!("</pasted_content id=\"{id}\">"))
            || body.contains(&format!("<pasted_content id=\"{id}\">"))
        {
            return value;
        }
        value = body.trim().to_owned();
    }
}
