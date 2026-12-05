//! 구독 사용량(plan 한도). herdr-web-ui `shared/protocol.ts`(aa624cb) 281~327줄의 `Usage` 형식을 그대로 옮겼다.
//!
//! `GET /api/v1/usage[?refresh=1]` → `UsageReport`: host 머신의 CLI가 로그인한 구독의 한도(5시간 세션·주·월)를
//! 그 CLI 자신의 로그인으로 읽는다(host `usage.rs`). 등록 Claude 계정이 있으면 계정별 상태줄 관측을 쓴다.
//! 그 밖은 host 머신의 로컬 로그인에서 읽는다. 계정마다 한 번 나온다.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const AGY_QUOTA_FEATURE: &str = "agy_quota.v1";
pub const AGY_USAGE_FEATURE: &str = "agy_usage.v1";
pub const AGY_USAGE_ACCOUNT_FEATURE: &str = "agy_usage_account.v1";
/// `Expired`는 공식 CLI의 개인 로그인 필요 응답이다. 구판의 부분 문자열 판정과 구별한다.
pub const AGY_USAGE_AUTH_FEATURE: &str = "agy_usage_auth.v1";

/// agy 상태줄이 알린 버킷. 비율과 절대량을 서로 환산하지 않는다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AgyQuotaBucket {
    pub id: String,
    pub remaining_fraction: Option<f64>,
    pub remaining_amount: Option<f64>,
    pub resets_at: Option<String>,
    pub observed_at: Option<String>,
    pub disabled: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AgyQuotaSample {
    pub session: String,
    pub at_ms: u64,
    pub plan: Option<String>,
    pub buckets: Vec<AgyQuotaBucket>,
}

/// 같은 구독을 쓰는 실행 머신의 마지막 표본이다.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AgySubscriptionUsage {
    pub subscription: String,
    pub machine: String,
    pub plan: Option<String>,
    pub buckets: Vec<AgyQuotaBucket>,
    pub received_at: String,
    pub stale: bool,
}

/// GET /api/v1/usage가 CLI 로그인으로 한도를 읽는 구독. 참고(claude·codex·cursor·copilot·grok·antigravity·opencode) 가운데
/// Claude·Codex만 둔다(사용자 요청 10-17).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UsageProviderId {
    Claude,
    Codex,
}

/// 한도가 세는 기간: 굴러가는 세션(5시간)·하루·주·결제 달
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UsageWindowKind {
    Session,
    Day,
    Week,
    Month,
}

/// plan의 한도 하나: 얼마나 썼고 언제 다시 시작하는지
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct UsageWindow {
    pub kind: UsageWindowKind,
    /// plan이 따로 거는 모델·몫("Sonnet", "Premium"). plan 전체 한도면 None
    pub scope: Option<String>,
    /// 0~100
    pub used_percent: f64,
    /// ISO 8601. 구독이 말하지 않으면 None
    pub resets_at: Option<String>,
    /// 이 창이 세기 시작한 때(ISO 8601). 구독이 그것도 창 길이도 말하지 않으면 None
    pub starts_at: Option<String>,
    /// 이 창 숫자의 실제 관측 시각. 구판·로컬 조회는 계정 checked_at을 쓴다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub observed_at: Option<String>,
    /// 창마다 다른 관측 실패·오래됨. 계정 전체 오류와 별개다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub problem: Option<UsageProblem>,
}

/// 숫자가 없거나 오래된 까닭: 로그인이 끝났거나 거절됨, 구독이 늦추라고 함, 요청 실패,
/// 로그인을 담은 macOS keychain을 이 host 세션에서 읽지 못함
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum UsageProblem {
    Expired,
    RateLimited,
    Failed,
    Locked,
    /// 등록 계정의 상태줄을 아직 관측하지 못함
    Unobserved,
    Stale,
    Disconnected,
    Unsupported,
    /// 인증 만료와 구별되는 사용량 API 접근 거부(403)
    Denied,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ProviderUsage {
    /// 요금제의 5시간 창 유무. 모르는 요금제는 생략한다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub session_limit: Option<bool>,
    /// Claude 입력에서 빠진 창 종류. 숫자의 오래됨과 별개다.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub input_missing: Option<Vec<UsageWindowKind>>,
    /// 실행 인증과 분리된 조회 경로 상태.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub query_status: Option<UsageProblem>,
    pub id: UsageProviderId,
    /// 한 구독의 한 계정. 읽을 때마다 같다: 구독과 계정 id, 누구 것인지 말하지 않는 로그인이면 구독과 찾은 곳(hash).
    /// 한 머신이 한 구독의 두 계정에 로그인했으면 둘 다 나온다.
    pub key: String,
    /// 주인이 아는 계정 이름(email, GitHub login). 모르면 None
    pub account: Option<String>,
    /// 구독이 말하는 plan 이름("max", "pro")
    pub plan: Option<String>,
    /// 마지막으로 읽은 숫자. 뒤에 실패해도 남고, 그때는 `problem`이 까닭을 말한다
    pub windows: Vec<UsageWindow>,
    pub problem: Option<UsageProblem>,
    /// 가장 최근 창을 관측한 때(ISO 8601). 창별 시각은 observed_at. 한 번도 못 읽었으면 None
    pub checked_at: Option<String>,
}

/// 실행 머신의 로컬 agy 로그인으로 읽은 Gemini 한도.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct AgyMachineUsage {
    pub key: String,
    pub machine: String,
    pub subscription: String,
    pub windows: Vec<UsageWindow>,
    pub problem: Option<UsageProblem>,
    pub checked_at: Option<String>,
}

/// GET /api/v1/usage: 등록 계정 및 로컬 CLI 로그인으로 관측한 구독 한도.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
pub struct UsageReport {
    pub providers: Vec<ProviderUsage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agy: Option<Vec<AgySubscriptionUsage>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<AgyMachineUsage>>")]
    pub agy_machines: Vec<AgyMachineUsage>,
}
