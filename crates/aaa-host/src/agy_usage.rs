//! 실행 머신마다 읽은 Gemini 한도를 웹과 thread 상세에 제공한다.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use aaa_common::{quota, util};
use aaa_proto::{
    AGY_LOGIN_FEATURE, AGY_SUBSCRIPTION_PREFIX, AGY_USAGE_ACCOUNT_FEATURE, AGY_USAGE_AUTH_FEATURE, AGY_USAGE_FEATURE,
    AgentRequest, AgentResponse, AgyAccountMachine, AgyAccountView, AgyMachineUsage, InboxItem, NoticeKind, NoticeView,
    QuotaWindow, SecretText, UsageProblem, UsageWindow, UsageWindowKind,
};

use crate::usage::{FRESH_MS, RETRY_MS, min_refresh_ms};
use crate::{AgentConn, Host, MachineRt};

const ACCOUNT_KEY_META: &str = "agy-usage-account-key-v1";
const LOGIN_NOTICE_KIND: &str = "agy-login";

#[derive(Default)]
pub(crate) struct AgyUsage {
    refresh: tokio::sync::Mutex<()>,
    entries: Mutex<HashMap<String, Entry>>,
}

struct Entry {
    generation: u64,
    subscription: String,
    account_tag: Option<[u8; 32]>,
    login_matches: Option<bool>,
    attempted_at: u64,
    checked_at: Option<u64>,
    windows: Vec<QuotaWindow>,
    problem: Option<UsageProblem>,
}

struct Target {
    mid: String,
    machine: String,
    subscription: String,
    supported: bool,
    can_login: bool,
    account_match: bool,
    auth_evidence: bool,
    conn: Option<AgentConn>,
}

impl Target {
    fn new(mid: &str, m: &MachineRt) -> Option<Self> {
        let mut subscriptions = m.features.iter().filter_map(|f| f.strip_prefix(AGY_SUBSCRIPTION_PREFIX));
        let subscription = subscriptions.next()?;
        if subscriptions.next().is_some() || aaa_config::profile_edit::validate_name(subscription).is_err() {
            return None;
        }
        Some(Self {
            mid: mid.into(),
            machine: m.name.clone(),
            subscription: subscription.into(),
            supported: m.features.iter().any(|f| f == AGY_USAGE_FEATURE),
            can_login: m.conn.is_some() && m.features.iter().any(|f| f == AGY_LOGIN_FEATURE),
            account_match: m.features.iter().any(|f| f == AGY_USAGE_ACCOUNT_FEATURE),
            auth_evidence: m.features.iter().any(|f| f == AGY_USAGE_AUTH_FEATURE),
            conn: m.conn.clone(),
        })
    }

    fn entry<'a>(&self, entries: &'a HashMap<String, Entry>) -> Option<&'a Entry> {
        entries.get(&self.mid).filter(|entry| {
            entry.subscription == self.subscription
                && self.conn.as_ref().is_none_or(|c| c.generation == entry.generation)
        })
    }

    fn report(&self, entries: &HashMap<String, Entry>, now: u64) -> AgyMachineUsage {
        let entry = self.entry(entries);
        let problem = if self.conn.is_none() {
            Some(UsageProblem::Disconnected)
        } else if !self.supported {
            Some(UsageProblem::Unsupported)
        } else {
            entry.map_or(Some(UsageProblem::Unobserved), |e| e.problem)
        };
        let mut windows: Vec<_> = entry
            .into_iter()
            .flat_map(|e| &e.windows)
            .filter_map(|w| {
                Some(UsageWindow {
                    kind: kind(w)?,
                    scope: None,
                    used_percent: w.used_percent,
                    resets_at: w.resets_at_ms.map(util::utc_iso),
                    starts_at: None,
                    observed_at: Some(util::utc_iso(w.observed_at_ms)),
                    problem: problem.or_else(|| {
                        (quota::freshness(w, now) == aaa_proto::QuotaFreshness::Unknown).then_some(UsageProblem::Stale)
                    }),
                })
            })
            .collect();
        windows.sort_by_key(|w| w.kind != UsageWindowKind::Session);
        let key = entry.and_then(|e| e.account_tag).map_or_else(
            || format!("agy:{}:{}", self.mid, self.subscription),
            |tag| format!("agy:account:{}:{}", self.subscription, hex::encode(tag)),
        );
        AgyMachineUsage {
            key,
            machine: self.machine.clone(),
            subscription: self.subscription.clone(),
            windows,
            problem,
            checked_at: entry.and_then(|e| e.checked_at).map(util::utc_iso),
        }
    }
}

fn kind(w: &QuotaWindow) -> Option<UsageWindowKind> {
    match (w.limit_id.as_str(), w.window_id.as_str(), w.duration_mins, &w.scope) {
        ("gemini", "five_hour", Some(300), None) => Some(UsageWindowKind::Session),
        ("gemini", "weekly", Some(10080), None) => Some(UsageWindowKind::Week),
        _ => None,
    }
}

fn due(entry: &Entry, now: u64, refresh: bool) -> bool {
    let interval = if refresh {
        min_refresh_ms()
    } else if entry.problem.is_some() {
        RETRY_MS
    } else {
        FRESH_MS
    };
    now.saturating_sub(entry.attempted_at) >= interval
}

struct Reading {
    account_tag: Option<[u8; 32]>,
    login_matches: Option<bool>,
    result: Result<Vec<QuotaWindow>, UsageProblem>,
}

async fn read(target: &Target, conn: &AgentConn, match_key: Option<SecretText>) -> Reading {
    let match_requested = match_key.is_some();
    let request = AgentRequest::AgyUsage { subscription: target.subscription.clone(), match_key };
    let (account_tag, login_matches, result) = match conn.request(request).await {
        Ok(AgentResponse::AgyUsage { windows, problem, account_tag, login_matches }) => {
            let result = if let Some(problem) = problem {
                Err(if problem == UsageProblem::Expired && !target.auth_evidence {
                    UsageProblem::Failed
                } else {
                    problem
                })
            } else if !windows.is_empty()
                && windows.len() <= 2
                && windows.iter().all(|w| kind(w).is_some() && quota::valid(w))
                && (windows.len() == 1 || windows[0].duration_mins != windows[1].duration_mins)
            {
                Ok(windows)
            } else {
                tracing::warn!(machine = %target.machine, "agy usage agent 응답 형식 오류");
                Err(UsageProblem::Failed)
            };
            (account_tag.filter(|_| match_requested), login_matches, result)
        }
        Err(error) => {
            tracing::warn!(machine = %target.machine, code = ?error.code, "agy usage agent 응답 실패");
            (None, None, Err(UsageProblem::Failed))
        }
        _ => {
            tracing::warn!(machine = %target.machine, "agy usage agent 응답 형식 오류");
            (None, None, Err(UsageProblem::Failed))
        }
    };
    Reading { account_tag, login_matches, result }
}

pub(super) fn newest_per_account(mut report: Vec<AgyMachineUsage>) -> Vec<AgyMachineUsage> {
    report.sort_by(|a, b| {
        a.key
            .cmp(&b.key)
            .then_with(|| b.checked_at.cmp(&a.checked_at))
            .then_with(|| (a.problem.is_some(), &a.machine).cmp(&(b.problem.is_some(), &b.machine)))
    });
    report.dedup_by(|a, b| a.key == b.key);
    report.sort_by(|a, b| (a.problem.is_some(), &a.machine).cmp(&(b.problem.is_some(), &b.machine)));
    report
}

impl Host {
    fn agy_account_match_key(&self) -> anyhow::Result<SecretText> {
        if let Some(key) = self.db.meta(ACCOUNT_KEY_META)? {
            return Ok(SecretText(key));
        }
        let key = hex::encode(rand::random::<[u8; 32]>());
        if self.db.insert_meta(ACCOUNT_KEY_META, &key)? {
            return Ok(SecretText(key));
        }
        self.db
            .meta(ACCOUNT_KEY_META)?
            .map(SecretText)
            .ok_or_else(|| anyhow::anyhow!("저장한 Gemini 계정 일치 키를 읽지 못했다"))
    }

    fn agy_usage_targets(&self) -> Vec<Target> {
        self.inner.lock().unwrap().machines.iter().filter_map(|(mid, m)| Target::new(mid, m)).collect()
    }

    pub(crate) async fn refresh_agy_after_login(&self, machine: &str, generation: u64, signed_in: bool) {
        self.refresh_agy_usage_for(false, Some((machine, generation, signed_in))).await;
    }

    fn agy_login_notice(&self, project: &str, target: &Target, required: bool) -> anyhow::Result<()> {
        let key = format!("agy-login-notice:{}", target.mid);
        if required {
            let item = InboxItem {
                id: util::new_id(),
                short_id: None,
                project: project.into(),
                item_kind: LOGIN_NOTICE_KIND.into(),
                subject: target.mid.clone(),
                event: "로그인 필요".into(),
                summary: format!(
                    "Gemini {} · {} 로그인 필요. 설정 → 계정에서 다시 로그인한다",
                    target.subscription, target.machine
                ),
                body: String::new(),
                seen: false,
                done: false,
                created_at_ms: util::now_ms(),
                done_at_ms: None,
            };
            // 직접 닫거나 host를 다시 시작해도 동일한 로그인 필요 상태는 한 번만 알린다.
            if self.db.inbox_insert_marked(&item, &key, "required", false)? {
                if !project.is_empty() {
                    self.inbox_publish(&item);
                }
                self.send_notice(NoticeView {
                    kind: NoticeKind::AgyLoginRequired,
                    pane: None,
                    machine: target.mid.clone(),
                    project: (!project.is_empty()).then(|| project.to_string()),
                    thread: None,
                    title: format!("Gemini · {}", target.machine),
                    agent: None,
                    turn_ms: None,
                    long: true,
                    at_ms: item.created_at_ms,
                });
            }
        } else if self.db.meta(&key)?.is_some() {
            if let Some(item) = self.db.inbox_latest(None, LOGIN_NOTICE_KIND, &target.mid)?.filter(|item| !item.done) {
                if item.project.is_empty() {
                    self.db.inbox_finish("", &item.id, util::now_ms(), None)?;
                } else {
                    let project = item.project.clone();
                    self.inbox_finish(&project, vec![item], "host", false)?;
                }
            }
            self.db.del_meta(&key)?;
        }
        Ok(())
    }

    pub(crate) fn agy_accounts(&self, show_login_command: bool) -> Vec<AgyAccountView> {
        let targets = self.agy_usage_targets();
        let entries = self.agy_usage.entries.lock().unwrap();
        let now = util::now_ms();
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for target in targets {
            let usage = target.report(&entries, now);
            let login_matches = target.conn.as_ref().and_then(|_| target.entry(&entries)?.login_matches);
            let machine = AgyAccountMachine {
                machine_id: Some(target.mid),
                machine: target.machine,
                login_matches,
                problem: usage.problem,
                can_login: show_login_command && target.can_login,
            };
            groups.entry(usage.key.clone()).or_default().push((machine, usage));
        }
        let mut accounts = Vec::new();
        for mut group in groups.into_values() {
            group.sort_by(|(a, _), (b, _)| a.machine.cmp(&b.machine));
            let subscription = group[0].1.subscription.clone();
            let latest = group
                .iter()
                .filter(|(machine, usage)| machine.login_matches != Some(false) && !usage.windows.is_empty())
                .max_by_key(|(machine, usage)| {
                    let current = usage.windows.iter().any(|window| window.problem.is_none());
                    (current, machine.login_matches == Some(true), &usage.checked_at)
                });
            let (usage_machine, windows) = latest
                .map_or_else(|| (None, vec![]), |(_, usage)| (Some(usage.machine.clone()), usage.windows.clone()));
            accounts.push(AgyAccountView {
                subscription,
                machines: group.into_iter().map(|(machine, _)| machine).collect(),
                usage_machine,
                windows,
            });
        }
        accounts
            .sort_by(|a, b| (&a.subscription, &a.machines[0].machine).cmp(&(&b.subscription, &b.machines[0].machine)));
        accounts
    }

    pub(crate) async fn refresh_agy_usage(&self, refresh: bool) -> Vec<AgyMachineUsage> {
        self.refresh_agy_usage_for(refresh, None).await
    }

    async fn refresh_agy_usage_for(
        &self,
        refresh: bool,
        after_login: Option<(&str, u64, bool)>,
    ) -> Vec<AgyMachineUsage> {
        let _refresh = self.agy_usage.refresh.lock().await;
        let targets = self.agy_usage_targets();
        let now = util::now_ms();
        let reads: Vec<_> = {
            let entries = self.agy_usage.entries.lock().unwrap();
            targets
                .iter()
                .filter(|t| {
                    t.supported
                        && t.conn.as_ref().is_some_and(|conn| match after_login {
                            Some((mid, generation, _)) => t.mid == mid && conn.generation == generation,
                            None => t.entry(&entries).is_none_or(|e| due(e, now, refresh)),
                        })
                })
                .collect()
        };
        let match_key = reads.iter().any(|t| t.account_match).then(|| self.agy_account_match_key()).and_then(|key| {
            key.inspect_err(|error| tracing::warn!(%error, "Gemini 계정 일치 확인 키를 준비하지 못했다")).ok()
        });
        let match_key = match_key.as_ref();
        let finished = futures_util::future::join_all(reads.into_iter().map(|target| async move {
            let conn = target.conn.as_ref().expect("조회 대상은 연결되어 있다");
            let key = match_key.filter(|_| target.account_match).cloned();
            let reading = read(target, conn, key).await;
            (target, conn.generation, reading, util::now_ms())
        }))
        .await;
        let targets = self.agy_usage_targets();
        let now = util::now_ms();
        let (report, changed) = {
            let mut entries = self.agy_usage.entries.lock().unwrap();
            entries.retain(|mid, entry| targets.iter().any(|t| &t.mid == mid && t.subscription == entry.subscription));
            let mut changed = Vec::new();
            for (target, generation, Reading { account_tag, login_matches, result }, received_at) in finished {
                let current = targets.iter().any(|t| {
                    t.mid == target.mid
                        && t.subscription == target.subscription
                        && t.conn.as_ref().is_some_and(|c| c.generation == generation)
                });
                if !current {
                    continue;
                }
                let previous = entries.remove(&target.mid).filter(|e| {
                    e.subscription == target.subscription
                        && e.generation == generation
                        && account_tag.is_none_or(|tag| e.account_tag == Some(tag))
                });
                let account_tag = account_tag.or_else(|| previous.as_ref().and_then(|e| e.account_tag));
                let (windows, checked_at, problem) = match result {
                    _ if login_matches == Some(false) => (Vec::new(), None, result.err()),
                    Ok(windows) => (windows, Some(received_at), None),
                    Err(problem) => {
                        let (old, checked_at) = previous.map(|e| (e.windows, e.checked_at)).unwrap_or_default();
                        (old, checked_at, Some(problem))
                    }
                };
                entries.insert(
                    target.mid.clone(),
                    Entry {
                        generation,
                        subscription: target.subscription.clone(),
                        account_tag,
                        login_matches,
                        attempted_at: received_at,
                        checked_at,
                        windows,
                        problem,
                    },
                );
                let notice = match problem {
                    Some(UsageProblem::Expired) => Some(true),
                    _ if login_matches != Some(false)
                        && (problem.is_none() || after_login.is_some_and(|(_, _, signed_in)| signed_in)) =>
                    {
                        Some(false)
                    }
                    _ => None,
                };
                changed.push((target, notice));
            }
            (targets.iter().map(|t| t.report(&entries, now)).collect::<Vec<_>>(), changed)
        };
        if !changed.is_empty() {
            let project = self.instance_project().unwrap_or_default();
            for (target, notice) in &changed {
                if let Some(required) = notice
                    && let Err(error) = self.agy_login_notice(&project, target, *required)
                {
                    tracing::warn!(machine = %target.machine, %error, "Gemini 로그인 알림 갱신 실패");
                }
            }
            self.accounts_bump();
            let panes: Vec<_> = self
                .inner
                .lock()
                .unwrap()
                .panes
                .iter()
                .filter(|(_, p)| {
                    p.info.harness.as_deref() == Some("agy")
                        && changed.iter().any(|(target, _)| target.mid == p.machine_id)
                })
                .map(|(id, _)| id.clone())
                .collect();
            for pane in panes {
                self.thread_changed(&pane);
            }
        }
        report
    }

    pub(crate) fn thread_agy_account_selection(&self, r: &crate::orch::ThreadRec) -> Option<String> {
        let pane = r.pane.as_deref()?;
        r.launch.as_ref().filter(|p| p.harness == "agy")?;
        let target = Target::new(&r.machine_id, self.inner.lock().unwrap().machines.get(&r.machine_id)?)?;
        let subscription = self.db.agy_pane_subscription(&r.machine_id, pane).ok()??;
        if subscription != target.subscription {
            return None;
        }
        let usage = target.report(&self.agy_usage.entries.lock().unwrap(), util::now_ms());
        Some(selection(&usage))
    }
}

fn selection(usage: &AgyMachineUsage) -> String {
    let mut parts = vec![format!("{} · 로컬 로그인", usage.subscription)];
    if !usage.windows.is_empty() {
        let latest = usage.windows.iter().any(|w| w.problem.is_none());
        let label = if latest { "최신 관측 잔량" } else { "마지막 관측 잔량" };
        let windows = usage
            .windows
            .iter()
            .map(|w| {
                let name = if w.kind == UsageWindowKind::Session { "5시간" } else { "주간" };
                let reset = w
                    .resets_at
                    .as_deref()
                    .and_then(util::parse_iso)
                    .map(|ms| format!(" ({} 초기화)", util::utc_text(ms)))
                    .unwrap_or_default();
                let last = if latest && w.problem.is_some() { " (마지막 관측)" } else { "" };
                format!("{name} {:.1}%{reset}{last}", 100.0 - w.used_percent)
            })
            .collect::<Vec<_>>()
            .join(" · ");
        parts.push(format!("{label} {windows}"));
    }
    if let Some(problem) = usage.problem {
        let status = match problem {
            UsageProblem::Expired => "로그인 필요",
            UsageProblem::Disconnected => "연결 끊김",
            UsageProblem::Unsupported => "수집 미지원",
            UsageProblem::Unobserved => "관측 대기",
            _ => "조회 실패",
        };
        parts.push(status.into());
    }
    parts.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::front::agy_login::{Login, Machine};
    use aaa_common::conn::{FrameOut, frame_channel};
    use aaa_proto::{
        AGENT_LINK, AgentHello, AgyLoginAction, AgyLoginState, DeviceRole, FrontRequest, FrontResponse, LinkMsg,
        Outcome,
    };

    struct Temp(std::path::PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn connect(host: &std::sync::Arc<Host>, mid: &str, name: &str, supported: bool) -> (AgentConn, FrameOut) {
        let supported_features =
            [AGY_LOGIN_FEATURE, AGY_USAGE_FEATURE, AGY_USAGE_ACCOUNT_FEATURE, AGY_USAGE_AUTH_FEATURE];
        connect_with_features(host, mid, name, if supported { &supported_features } else { &[] })
    }

    fn connect_with_features(
        host: &std::sync::Arc<Host>,
        mid: &str,
        name: &str,
        extra: &[&str],
    ) -> (AgentConn, FrameOut) {
        let (tx, frames) = frame_channel();
        let conn = AgentConn::new(tx, host.next_gen());
        let mut features = vec![format!("{AGY_SUBSCRIPTION_PREFIX}personal")];
        features.extend(extra.iter().map(|feature| feature.to_string()));
        host.agent_connected(
            &AgentHello {
                proto: AGENT_LINK,
                machine_id: mid.into(),
                machine_name: name.into(),
                boot_id: "boot".into(),
                os: "test".into(),
                arch: "test".into(),
                software: "test".into(),
                features,
                dev_mode: true,
                sha256: None,
                selfcheck: None,
                sessions: vec![],
                identity: None,
                harness: vec![],
            },
            false,
            conn.clone(),
        );
        (conn, frames)
    }

    async fn reply(
        frames: &mut FrameOut,
        conn: &AgentConn,
        used: Option<f64>,
        login: &str,
        login_matches: Option<bool>,
    ) {
        let (_, frame) = frames.recv().await.unwrap();
        let LinkMsg::Req { id, body: AgentRequest::AgyUsage { subscription, match_key }, .. } =
            serde_json::from_slice(&frame).unwrap()
        else {
            panic!("Gemini 한도 조회를 기대했다");
        };
        assert_eq!(subscription, "personal");
        let now = util::now_ms();
        let windows = used
            .into_iter()
            .map(|used_percent| QuotaWindow {
                limit_id: "gemini".into(),
                window_id: "weekly".into(),
                scope: None,
                duration_mins: Some(10080),
                used_percent,
                observed_at_ms: now,
                resets_at_ms: Some(now + 600_000),
            })
            .collect();
        let hash = aaa_config::AgyAccount::hash_login(login);
        let account_tag = quota::agy_account_tag(&match_key.unwrap().0, &subscription, &hash);
        assert!(account_tag.is_some());
        let response = AgentResponse::AgyUsage {
            windows,
            problem: used.is_none().then_some(UsageProblem::Expired),
            account_tag,
            login_matches,
        };
        conn.pending.lock().unwrap().remove(&id).unwrap().send(Outcome::Ok(response)).unwrap();
    }

    async fn reply_login(
        frames: &mut FrameOut,
        conn: &AgentConn,
        expect: AgyLoginAction,
        login: AgyLoginState,
    ) -> String {
        let (_, frame) = frames.recv().await.unwrap();
        let LinkMsg::Req { id, body: AgentRequest::AgyLogin { id: flow, action }, .. } =
            serde_json::from_slice(&frame).unwrap()
        else {
            panic!("agy 로그인 요청을 기대했다");
        };
        assert_eq!(action, expect);
        conn.pending.lock().unwrap().remove(&id).unwrap().send(Outcome::Ok(AgentResponse::AgyLogin { login })).unwrap();
        flow
    }

    #[test]
    fn one_account_uses_the_newest_observed_machine_and_keeps_other_accounts() {
        let sample = |key: &str, machine: &str, observed: Option<&str>, used_percent: f64| AgyMachineUsage {
            key: key.into(),
            machine: machine.into(),
            subscription: "personal".into(),
            windows: observed
                .into_iter()
                .map(|at| UsageWindow {
                    kind: UsageWindowKind::Week,
                    scope: None,
                    used_percent,
                    resets_at: None,
                    starts_at: None,
                    observed_at: Some(at.into()),
                    problem: None,
                })
                .collect(),
            problem: observed.is_none().then_some(UsageProblem::Failed),
            checked_at: observed.map(str::to_owned),
        };
        let old = "2026-12-05T01:08:42.000Z";
        let new = "2026-12-05T01:10:42.000Z";
        let report = newest_per_account(vec![
            sample("account", "mac-a", Some(old), 3.0),
            sample("account", "mac-b", Some(new), 4.0),
            sample("account", "mac-c", None, 0.0),
            sample("other-account", "mac-d", Some(old), 18.0),
        ]);
        assert_eq!(report.len(), 2);
        assert_eq!(report[0].machine, "mac-b");
        assert_eq!(report[0].windows[0].used_percent, 4.0);
        assert_eq!(report[0].checked_at.as_deref(), Some(new));
        assert_eq!(report[1].machine, "mac-d");
    }

    #[tokio::test]
    async fn caches_each_machine_and_keeps_the_previous_window_after_expired_login() {
        let temp = Temp(std::env::temp_dir().join(format!("aaa-agy-usage-{}", util::new_id())));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = temp.0.join("projects").to_string_lossy().into();
        cfg.notify.web_push = false;
        let host = Host::open(cfg, temp.0.join("host")).unwrap();
        let (a, mut a_frames) = connect(&host, "machine-a", "mac-a", true);
        let (b, mut b_frames) = connect(&host, "machine-b", "mac-b", true);
        let (_old, _old_frames) = connect(&host, "old", "mac-c", false);
        let (report, (), ()) = tokio::join!(
            host.refresh_agy_usage(false),
            reply(&mut a_frames, &a, Some(18.0), "a@example.com", None),
            reply(&mut b_frames, &b, Some(57.0), "b@example.com", None),
        );
        let report = newest_per_account(report);
        assert_eq!(report.len(), 3);
        assert_eq!(report[0].windows[0].used_percent, 18.0);
        assert_eq!(report[1].windows[0].used_percent, 57.0);
        assert_eq!(report[2].problem, Some(UsageProblem::Unsupported));
        assert_eq!(newest_per_account(host.refresh_agy_usage(false).await), report);
        assert_ne!(report[0].key, report[1].key);
        assert!(report[0].key.starts_with("agy:account:personal:"));
        host.agy_usage.entries.lock().unwrap().get_mut("machine-a").unwrap().attempted_at = 0;
        let (after, ()) =
            tokio::join!(host.refresh_agy_usage(false), reply(&mut a_frames, &a, None, "a@example.com", None));
        let previous = after.iter().find(|u| u.machine == "mac-a").unwrap();
        assert_eq!(previous.windows[0].used_percent, 18.0);
        assert_eq!(previous.windows[0].observed_at, report[0].windows[0].observed_at);
        assert_eq!(previous.problem, Some(UsageProblem::Expired));
        let reason = selection(previous);
        assert!(reason.contains("마지막 관측 잔량 주간 82.0%"), "{reason}");
        assert!(reason.contains("초기화") && reason.ends_with("로그인 필요"), "{reason}");
        assert_eq!(after.iter().find(|u| u.machine == "mac-b"), Some(&report[1]));
    }

    #[tokio::test]
    async fn login_notice_is_once_per_machine_until_recovery() {
        let temp = Temp(std::env::temp_dir().join(format!("aaa-agy-notice-{}", util::new_id())));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = temp.0.join("projects").to_string_lossy().into();
        let host = Host::open(cfg, temp.0.join("host")).unwrap();
        let (a, mut a_frames) = connect(&host, "machine-a", "mac-a", true);
        let (b, mut b_frames) = connect(&host, "machine-b", "mac-b", true);
        let (old, mut old_frames) = connect_with_features(
            &host,
            "old-machine",
            "mac-c",
            &[AGY_LOGIN_FEATURE, AGY_USAGE_FEATURE, AGY_USAGE_ACCOUNT_FEATURE],
        );
        let mut events = host.notice_events.subscribe();
        let login = "same@example.com";
        let (report, (), (), ()) = tokio::join!(
            host.refresh_agy_usage(false),
            reply(&mut a_frames, &a, None, login, None),
            reply(&mut b_frames, &b, None, login, None),
            reply(&mut old_frames, &old, None, login, None),
        );
        assert_eq!(report.iter().find(|m| m.machine == "mac-c").unwrap().problem, Some(UsageProblem::Failed));
        assert!(host.db.inbox_latest(None, LOGIN_NOTICE_KIND, "old-machine").unwrap().is_none());
        let mut machines = [events.try_recv().unwrap(), events.try_recv().unwrap()].map(|event| {
            assert_eq!(event.kind, NoticeKind::AgyLoginRequired);
            event.machine
        });
        machines.sort();
        assert_eq!(machines, ["machine-a", "machine-b"]);

        let item = host.db.inbox_latest(None, LOGIN_NOTICE_KIND, "machine-a").unwrap().unwrap();
        host.db.inbox_finish("", &item.id, util::now_ms(), None).unwrap();
        host.agent_disconnected("machine-a", a.generation);
        let report = host.refresh_agy_usage(false).await;
        assert_eq!(report.iter().find(|m| m.machine == "mac-a").unwrap().problem, Some(UsageProblem::Disconnected));
        let (a, mut a_frames) = connect(&host, "machine-a", "mac-a", true);
        tokio::join!(host.refresh_agy_usage(false), reply(&mut a_frames, &a, None, login, None));
        assert!(events.try_recv().is_err(), "알림을 직접 닫거나 다시 연결해도 같은 오류는 한 번만 알린다");

        tokio::select! {
            biased;
            _ = b_frames.recv() => panic!("재로그인한 머신만 바로 다시 읽는다"),
            _ = async {
                tokio::join!(
                    host.refresh_agy_after_login("machine-a", a.generation, true),
                    reply(&mut a_frames, &a, Some(18.0), login, Some(true)),
                );
            } => {}
        }
        assert!(!host.db.inbox_latest(None, LOGIN_NOTICE_KIND, "machine-b").unwrap().unwrap().done);
        tokio::join!(
            host.refresh_agy_after_login("machine-a", a.generation, false),
            reply(&mut a_frames, &a, None, login, None),
        );
        let event = events.try_recv().unwrap();
        assert_eq!(event.machine, "machine-a");
        assert_eq!(event.kind, NoticeKind::AgyLoginRequired);
        let new = host.db.inbox_latest(None, LOGIN_NOTICE_KIND, "machine-a").unwrap().unwrap();
        assert_ne!(new.id, item.id);
        assert!(!new.done);
    }

    #[tokio::test]
    async fn agy_login_uses_machine_id_and_refreshes_when_close_receives_signed_in() {
        let temp = Temp(std::env::temp_dir().join(format!("aaa-agy-close-{}", util::new_id())));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = temp.0.join("projects").to_string_lossy().into();
        let host = Host::open(cfg, temp.0.join("host")).unwrap();
        let (agent, mut frames) = connect(&host, "machine-a", "new-name", true);
        let email = "same@example.com";
        tokio::join!(host.refresh_agy_usage(false), reply(&mut frames, &agent, None, email, None));
        assert!(!host.db.inbox_latest(None, LOGIN_NOTICE_KIND, "machine-a").unwrap().unwrap().done);
        let (_other, mut other_frames) = connect(&host, "machine-b", "machine-a", true);
        let mut events = host.accounts_changed.subscribe();
        let mut login = Login::default();
        let flow = tokio::select! {
            biased;
            _ = other_frames.recv() => panic!("머신 ID와 같은 이름의 다른 머신에서 로그인을 시작했다"),
            flow = async {
                let (started, flow) = tokio::join!(
                    login.call(&host, "device:control", Some(Machine::Id("machine-a")), AgyLoginAction::Start),
                    reply_login(&mut frames, &agent, AgyLoginAction::Start, AgyLoginState::Starting),
                );
                assert!(matches!(started.unwrap(), FrontResponse::AgyLogin { login: AgyLoginState::Starting }));
                flow
            } => flow,
        };
        tokio::time::timeout(std::time::Duration::from_secs(3), async {
            tokio::join!(login.close(&host), async {
                assert_eq!(
                    reply_login(&mut frames, &agent, AgyLoginAction::Cancel, AgyLoginState::SignedIn).await,
                    flow
                );
                reply(&mut frames, &agent, Some(12.5), email, Some(true)).await;
                events.changed().await.unwrap();
            });
        })
        .await
        .expect("연결 종료가 수신한 로그인 완료 뒤 머신 사용량을 다시 읽는다");
        assert!(host.db.inbox_latest(None, LOGIN_NOTICE_KIND, "machine-a").unwrap().unwrap().done);
    }

    #[tokio::test]
    async fn account_list_keeps_each_machine_and_excludes_mismatched_or_reset_usage() {
        let temp = Temp(std::env::temp_dir().join(format!("aaa-agy-accounts-{}", util::new_id())));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = temp.0.join("projects").to_string_lossy().into();
        cfg.notify.web_push = false;
        let host = Host::open(cfg, temp.0.join("host")).unwrap();
        for (mid, name) in [("machine-a", "mac-a"), ("machine-b", "mac-b"), ("machine-c", "mac-c")] {
            host.db.upsert_machine(mid, name, None, false).unwrap();
        }
        let (a, mut a_frames) = connect(&host, "machine-a", "mac-a", true);
        let (b, mut b_frames) = connect(&host, "machine-b", "mac-b", true);
        let (c, mut c_frames) = connect(&host, "machine-c", "mac-c", true);
        let login = "test-account@example.com";
        let (_, (), (), ()) = tokio::join!(
            host.refresh_agy_usage(false),
            reply(&mut a_frames, &a, Some(18.0), login, Some(true)),
            reply(&mut b_frames, &b, Some(57.0), login, None),
            reply(&mut c_frames, &c, Some(96.0), login, Some(false)),
        );
        {
            let mut entries = host.agy_usage.entries.lock().unwrap();
            assert!(entries["machine-c"].windows.is_empty(), "불일치한 로그인의 잔량은 보관하지 않는다");
            let past = util::now_ms() - 60_000;
            let expired = &mut entries.get_mut("machine-a").unwrap().windows[0];
            expired.observed_at_ms = past;
            expired.resets_at_ms = Some(past + 1000);
        }

        let list = host.call(DeviceRole::Controller, "device:c", FrontRequest::AccountList).await.unwrap();
        let wire = serde_json::to_string(&list).unwrap();
        assert!(!wire.contains(login));
        assert!(!wire.contains(&aaa_config::AgyAccount::hash_login(login)));
        assert!(!wire.contains("agy:account:"));
        let FrontResponse::Accounts { gemini, .. } = list else { panic!("{list:?}") };
        assert_eq!(gemini.len(), 1);
        let account = &gemini[0];
        assert_eq!(account.subscription, "personal");
        assert_eq!(
            account.machines.iter().map(|m| m.login_matches).collect::<Vec<_>>(),
            [Some(true), None, Some(false)]
        );
        assert!(account.machines.iter().all(|m| m.can_login));
        assert_eq!(account.usage_machine.as_deref(), Some("mac-b"));
        assert_eq!(account.windows[0].used_percent, 57.0);
        let FrontResponse::Accounts { gemini, .. } =
            host.call(DeviceRole::Reader, "device:r", FrontRequest::AccountList).await.unwrap()
        else {
            panic!("계정 목록을 기대했다")
        };
        assert!(gemini[0].machines.iter().all(|m| !m.can_login));

        let events = host.accounts_changed.subscribe();
        host.call(DeviceRole::Controller, "device:c", FrontRequest::MachineRevoke { name: "mac-c".into() })
            .await
            .unwrap();
        assert!(events.has_changed().unwrap());
        assert_eq!(host.agy_accounts(true)[0].machines.len(), 2);
    }
}
