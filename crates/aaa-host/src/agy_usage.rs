//! 실행 머신마다 읽은 Gemini 한도를 웹과 thread 상세에 제공한다.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;

use aaa_common::{quota, util};
use aaa_proto::{
    AGY_LOGIN_FEATURE, AGY_SUBSCRIPTION_PREFIX, AGY_USAGE_ACCOUNT_FEATURE, AGY_USAGE_FEATURE, AgentRequest,
    AgentResponse, AgyAccountMachine, AgyAccountView, AgyMachineUsage, QuotaWindow, SecretText, UsageProblem,
    UsageWindow, UsageWindowKind,
};

use crate::usage::{FRESH_MS, RETRY_MS, min_refresh_ms};
use crate::{AgentConn, Host, MachineRt};

const ACCOUNT_KEY_META: &str = "agy-usage-account-key-v1";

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
                Err(problem)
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

    pub(crate) async fn refresh_agy_after_login(&self, machine: &str, generation: u64) {
        {
            let _refresh = self.agy_usage.refresh.lock().await;
            let mut entries = self.agy_usage.entries.lock().unwrap();
            if let Some(entry) = entries.get_mut(machine).filter(|entry| entry.generation == generation) {
                entry.attempted_at = 0;
                entry.login_matches = None;
                entry.problem = Some(UsageProblem::Unobserved);
            }
        }
        self.refresh_agy_usage(false).await;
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
        let _refresh = self.agy_usage.refresh.lock().await;
        let targets = self.agy_usage_targets();
        let now = util::now_ms();
        let reads: Vec<_> = {
            let entries = self.agy_usage.entries.lock().unwrap();
            targets
                .iter()
                .filter(|t| t.supported && t.conn.is_some() && t.entry(&entries).is_none_or(|e| due(e, now, refresh)))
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
                changed.push(target.mid.clone());
            }
            (targets.iter().map(|t| t.report(&entries, now)).collect::<Vec<_>>(), changed)
        };
        if !changed.is_empty() {
            self.accounts_bump();
            let panes: Vec<_> = self
                .inner
                .lock()
                .unwrap()
                .panes
                .iter()
                .filter(|(_, p)| p.info.harness.as_deref() == Some("agy") && changed.contains(&p.machine_id))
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
    use aaa_common::conn::{FrameOut, frame_channel};
    use aaa_proto::{AGENT_LINK, AgentHello, DeviceRole, FrontRequest, FrontResponse, LinkMsg, Outcome};

    struct Temp(std::path::PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn connect(host: &std::sync::Arc<Host>, mid: &str, name: &str, supported: bool) -> (AgentConn, FrameOut) {
        let (tx, frames) = frame_channel();
        let conn = AgentConn::new(tx, host.next_gen());
        let mut features = vec![format!("{AGY_SUBSCRIPTION_PREFIX}personal")];
        if supported {
            features.push(AGY_LOGIN_FEATURE.into());
            features.push(AGY_USAGE_FEATURE.into());
            features.push(AGY_USAGE_ACCOUNT_FEATURE.into());
        }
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
