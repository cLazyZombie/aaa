//! thread의 사용량 한도 표지(plan §8.267, t-0403). t3code(MIT, 1451e7cb2)는 provider SDK가 주는 구조화된 신호
//! (Claude 응답 `error == "rate_limit"`·429, Codex `usageLimitExceeded`)로 run을 `usage_limit` 실패로 닫고 목록 줄을
//! 「Limited」로 칠한다(`apps/web/src/components/Sidebar.logic.ts:939`). aaa는 harness를 PTY로 돌려 그 신호가 없다.
//! 대신 host가 이미 읽어 둔 구독 사용량(usage.rs `cached`)에서
//! 이 thread harness의 창이 다 찼고 아직 다시 차오르지 않았으면 그때까지 한도로 본다.
//!
//! - host 머신의 thread만이다: 사용량은 host 머신 CLI 로그인만 읽는다. 한 구독에 계정이 둘 이상이면 어느 것인지 단정하지 않는다.
//! - ticker가 별도 task로 캐시를 갱신한다(§8.299). 웹이 없어도 새 숫자를 읽는다.
//!   조회 중에는 마지막 완료된 값을 쓰며 다시 차오르는 때가 지나면 표지가 걷힌다.
//! - 알림은 다시 차오를 때만이다(사용자 10-19 결정, 참고는 한도에 막힐 때 알린다 `ThreadNotificationCoordinator.tsx:141`).
//!   coordinator inbox 항목 하나(`usage`·`usage reset`)이고, 웹은 같은 thread 사건의 바뀜으로 앱 안 알림을 띄운다. 외부 push는
//!   아니다(§8.249). 저절로 잇지 않는다(참고 `UsageLimitRecoveryBanner`의 예약 다시 시작은 들이지 않았다).
use std::collections::HashMap;
use std::sync::Mutex;

use aaa_proto::{UsageProviderId as P, UsageReport};

/// (프로젝트, thread id) → 한도가 풀리는 때(ms)
pub(crate) type LimitMap = Mutex<HashMap<(String, String), u64>>;

/// 다 찼다고 보는 사용률(%). 구독 API는 다 쓴 창을 100으로 말한다
const FULL_PERCENT: f64 = 100.0;

/// 이 harness·model의 구독 창 가운데 다 찼고 `now` 뒤에 다시 차오르는 것의 가장 늦은 때. 계정이 하나가 아니거나
/// 다 찬 창이 없으면 None. plan이 따로 거는 모델 몫(`scope`)은 그 모델일 때만 본다
pub(crate) fn limited_until(harness: &str, model: &str, report: &UsageReport, now: u64) -> Option<u64> {
    let provider = match harness {
        "claude" => P::Claude,
        "codex" => P::Codex,
        _ => return None,
    };
    let model = model.to_lowercase();
    let mut found = report.providers.iter().filter(|p| p.id == provider);
    let first = found.next()?;
    if found.next().is_some() {
        return None;
    }
    first
        .windows
        .iter()
        .filter(|w| crate::usage::active_window(first, w) && w.used_percent >= FULL_PERCENT)
        .filter(|w| w.scope.as_ref().is_none_or(|s| model.contains(&s.to_lowercase())))
        .filter_map(|w| aaa_common::util::parse_iso(w.resets_at.as_deref()?))
        .filter(|until| *until > now)
        .max()
}

/// 표지가 걷힌 까닭이 다시 차오름인가: 앞 셈의 풀리는 때가 지났다. 숫자가 내려가 일찍 걷힌 것(다른 계정이 붙음·profile 바뀜도
/// 같다)은 다시 차오름으로 단정하지 않는다
fn reset_due(prev: Option<u64>, next: Option<u64>, now: u64) -> bool {
    next.is_none() && prev.is_some_and(|until| until <= now)
}

/// 다 찬 창이 하나라도 있나: 없으면 thread마다 profile을 풀지 않는다
fn any_full(report: &UsageReport, now: u64) -> bool {
    report.providers.iter().any(|p| {
        p.windows.iter().filter(|w| crate::usage::active_window(p, w)).any(|w| {
            w.used_percent >= FULL_PERCENT
                && w.resets_at.as_deref().and_then(aaa_common::util::parse_iso).is_some_and(|until| until > now)
        })
    })
}

impl crate::Host {
    pub(crate) fn usage_limit(&self, project: &str, id: &str) -> Option<u64> {
        self.usage_limits.lock().unwrap().get(&(project.to_string(), id.to_string())).copied()
    }

    /// ticker 한 번: 열린 thread마다 한도를 다시 셈하고, 바뀐 thread만 다시 알린다
    pub(crate) async fn usage_limit_pass(&self, project: &str) {
        let threads = self.open_threads(project);
        let report = self.usage.cached().await;
        let now = aaa_common::util::now_ms();
        let full = any_full(&report, now);
        let mut seen = Vec::new();
        for r in &threads {
            let next = if full && self.machine_is_local(&r.machine_id) {
                self.resolved_profile(Some(project), &r.machine_id, &r.profile)
                    .inspect_err(|error| {
                        aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                    })
                    .ok()
                    .and_then(|p| limited_until(&p.harness, &p.model, &report, now))
            } else {
                None
            };
            let key = (project.to_string(), r.id.clone());
            seen.push(key.clone());
            let prev = {
                let mut map = self.usage_limits.lock().unwrap();
                match next {
                    Some(until) => map.insert(key, until),
                    None => map.remove(&key),
                }
            };
            if prev != next {
                tracing::debug!(project, thread = %r.id, ?next, "사용량 한도 표지");
                aaa_common::diagnostic::ignored(
                    self.thread_events.send(self.thread_view(r)),
                    "수신자가 끝난 뒤에도 현재 작업은 마친다",
                );
            }
            if reset_due(prev, next, now) && r.role != aaa_proto::Role::Evaluator {
                self.inbox_once(
                    project,
                    "usage",
                    &r.id,
                    "usage reset",
                    &format!(
                        "사용량 한도가 풀렸다({}에 다시 차오름). 저절로 잇지 않았다: 이을지는 사람·coordinator가 정한다",
                        aaa_common::util::utc_iso(prev.unwrap_or(now))
                    ),
                );
            }
        }
        self.usage_limits.lock().unwrap().retain(|k, _| k.0 != project || seen.contains(k));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aaa_proto::{ProviderUsage, UsageProblem, UsageWindow, UsageWindowKind as W};

    const NOW: u64 = 1_800_000_000_000;

    fn window(kind: W, used: f64, scope: Option<&str>, resets_ms: Option<u64>) -> UsageWindow {
        UsageWindow {
            observed_at: None,
            problem: None,
            kind,
            scope: scope.map(str::to_string),
            used_percent: used,
            resets_at: resets_ms.map(aaa_common::util::utc_iso),
            starts_at: None,
        }
    }

    fn account(id: P, key: &str, windows: Vec<UsageWindow>) -> ProviderUsage {
        ProviderUsage {
            session_limit: None,
            input_missing: None,
            query_status: None,
            id,
            key: key.into(),
            account: None,
            plan: None,
            windows,
            problem: None,
            checked_at: None,
        }
    }

    #[test]
    fn full_window_limits_until_it_resets() {
        let hour = 3_600_000;
        let r = UsageReport {
            providers: vec![account(
                P::Claude,
                "a",
                vec![
                    window(W::Session, 100.0, None, Some(NOW + hour)),
                    window(W::Week, 40.0, None, Some(NOW + 9 * hour)),
                ],
            )],
            ..Default::default()
        };
        assert_eq!(limited_until("claude", "opus", &r, NOW), Some(NOW + hour));
        // 다시 차오르는 때가 지나면 오래된 숫자라도 한도가 아니다
        assert_eq!(limited_until("claude", "opus", &r, NOW + hour), None);
        // 다른 harness는 그 구독을 보지 않는다
        assert_eq!(limited_until("codex", "gpt-5", &r, NOW), None);
        assert_eq!(limited_until("bash", "", &r, NOW), None);
    }

    #[test]
    fn not_full_or_unknown_reset_is_not_limited() {
        let r = UsageReport {
            providers: vec![account(
                P::Codex,
                "a",
                vec![window(W::Session, 99.9, None, Some(NOW + 1)), window(W::Week, 100.0, None, None)],
            )],
            ..Default::default()
        };
        assert_eq!(limited_until("codex", "gpt-5", &r, NOW), None);
    }

    #[test]
    fn two_full_windows_wait_for_the_later() {
        let r = UsageReport {
            providers: vec![account(
                P::Claude,
                "a",
                vec![window(W::Session, 100.0, None, Some(NOW + 10)), window(W::Week, 100.0, None, Some(NOW + 20))],
            )],
            ..Default::default()
        };
        assert_eq!(limited_until("claude", "sonnet", &r, NOW), Some(NOW + 20));
    }

    #[test]
    fn scoped_window_only_for_that_model() {
        let r = UsageReport {
            providers: vec![account(P::Claude, "a", vec![window(W::Week, 100.0, Some("Sonnet"), Some(NOW + 10))])],
            ..Default::default()
        };
        assert_eq!(limited_until("claude", "claude-sonnet-5-5", &r, NOW), Some(NOW + 10));
        assert_eq!(limited_until("claude", "opus", &r, NOW), None);
    }

    #[test]
    fn reset_only_when_the_reset_time_passed() {
        assert!(reset_due(Some(NOW), None, NOW));
        assert!(!reset_due(Some(NOW + 1), None, NOW));
        assert!(!reset_due(Some(NOW), Some(NOW + 10), NOW));
        assert!(!reset_due(None, None, NOW));
    }

    #[test]
    fn two_accounts_are_not_guessed() {
        let full = || vec![window(W::Session, 100.0, None, Some(NOW + 10))];
        let mut stale = account(P::Claude, "b", full());
        stale.problem = Some(UsageProblem::Failed);
        let r = UsageReport { providers: vec![account(P::Claude, "a", full()), stale], ..Default::default() };
        assert_eq!(limited_until("claude", "opus", &r, NOW), None);
        // 한 계정의 오래된(읽기 실패) 숫자는 그대로 쓴다: 다시 차오르는 때까지는 줄지 않는다
        let r = UsageReport { providers: vec![r.providers[1].clone()], ..Default::default() };
        assert_eq!(limited_until("claude", "opus", &r, NOW), Some(NOW + 10));
        assert!(any_full(&r, NOW));
        assert!(!any_full(&r, NOW + 10));
    }
}
