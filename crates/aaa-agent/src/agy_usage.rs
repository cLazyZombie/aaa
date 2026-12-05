//! 실행 머신의 개인 agy 로그인에서 Gemini 한도를 조회한다.

use std::{io, path::Path, process::Stdio, time::Duration};

use aaa_common::{child_process::TokioCommandExt as _, util};
use aaa_proto::{AgentResponse, QuotaWindow, SecretText, UsageProblem};
use tokio::io::AsyncReadExt as _;

const MAX_OUTPUT: u64 = 16 * 1024;

impl crate::Agent {
    pub(crate) async fn agy_usage(
        &self,
        subscription: &str,
        match_key: Option<&SecretText>,
        wait: Duration,
    ) -> AgentResponse {
        let cfg = self.threads_cfg.lock().unwrap().clone();
        let Ok(cfg) = cfg.fresh() else {
            tracing::warn!("{}", crate::agy::REGISTRATION_UNREADABLE);
            return AgentResponse::AgyUsage {
                windows: Vec::new(),
                problem: Some(UsageProblem::Failed),
                account_tag: None,
                login_matches: None,
            };
        };
        let Some(registered) = cfg.agy.as_ref().filter(|account| account.subscription == subscription) else {
            return AgentResponse::AgyUsage {
                windows: Vec::new(),
                problem: Some(UsageProblem::Unsupported),
                account_tag: None,
                login_matches: None,
            };
        };
        let account_tag = match_key
            .and_then(|key| aaa_common::quota::agy_account_tag(&key.0, subscription, &registered.login_sha256));
        let started_at = util::now_ms();
        let observation = &self.agy_login_observation;
        let (generation, _) = observation.snapshot(registered, started_at);
        let read = if self.agy_login_active() { Err(UsageProblem::Unobserved) } else { read_usage(&cfg, wait).await };
        let (current, login_matches) = observation.snapshot(registered, util::now_ms());
        if generation != current || self.agy_login_active() {
            return AgentResponse::AgyUsage {
                windows: Vec::new(),
                problem: Some(UsageProblem::Unobserved),
                account_tag,
                login_matches: None,
            };
        }
        match read {
            Ok(windows) => AgentResponse::AgyUsage { windows, problem: None, account_tag, login_matches },
            Err(problem) => {
                if problem == UsageProblem::Expired {
                    observation.expire(generation, started_at);
                }
                AgentResponse::AgyUsage {
                    windows: Vec::new(),
                    problem: Some(problem),
                    account_tag,
                    login_matches: login_matches.filter(|_| problem != UsageProblem::Expired),
                }
            }
        }
    }
}

async fn read_usage(cfg: &crate::threads::ThreadsConfig, wait: Duration) -> Result<Vec<QuotaWindow>, UsageProblem> {
    let harness = cfg.harnesses.get("agy").ok_or(UsageProblem::Unsupported)?;
    aaa_config::profile_edit::validate_agy_command(&harness.command).map_err(|_| UsageProblem::Unsupported)?;
    let home = aaa_config::paths::home();
    crate::agy::check_local_settings(&home).map_err(|error| {
        tracing::warn!(%error, "agy usage 개인 구독 설정 확인 실패");
        UsageProblem::Failed
    })?;
    let wait = wait.min(crate::agy::QUERY_TIMEOUT);
    let (status, stdout, stderr) = tokio::time::timeout(wait, run(&harness.command[0], &home))
        .await
        .map_err(|_| {
            tracing::warn!(timeout_ms = wait.as_millis(), "agy usage 시간 초과");
            UsageProblem::Failed
        })?
        .map_err(|error| {
            tracing::warn!(%error, "agy usage 실행 또는 출력 읽기 실패");
            UsageProblem::Failed
        })?;
    if stdout.len() as u64 > MAX_OUTPUT || stderr.len() as u64 > MAX_OUTPUT {
        tracing::warn!("agy usage 출력 크기 초과");
        return Err(UsageProblem::Failed);
    }
    if !status.success() {
        tracing::warn!(%status, "agy usage 명령 실패");
        return Err(command_problem(&stdout, &stderr));
    }
    let windows = std::str::from_utf8(&stdout).map(|text| parse(text, util::now_ms())).unwrap_or_default();
    if windows.is_empty() {
        tracing::warn!("agy usage 출력에 유효한 Gemini 한도가 없다");
        return Err(command_problem(&stdout, &stderr));
    }
    Ok(windows)
}

async fn run(exe: &str, home: &Path) -> io::Result<(std::process::ExitStatus, Vec<u8>, Vec<u8>)> {
    let mut child = tokio::process::Command::new(exe)
        .arg("usage")
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn_guarded()?;
    let mut out = child.stdout.take().expect("stdout pipe").take(MAX_OUTPUT + 1);
    let mut err = child.stderr.take().expect("stderr pipe").take(MAX_OUTPUT + 1);
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    // 한 stream이 상한을 채우면 pipe를 닫아 자식이 더 쓰면서 멈추지 않게 한다.
    let (status, (), ()) =
        tokio::try_join!(child.wait(), async { out.read_to_end(&mut stdout).await.map(|_| drop(out)) }, async {
            err.read_to_end(&mut stderr).await.map(|_| drop(err))
        },)?;
    Ok((status, stdout, stderr))
}

fn command_problem(stdout: &[u8], stderr: &[u8]) -> UsageProblem {
    if [stdout, stderr].iter().any(|bytes| {
        let text = String::from_utf8_lossy(bytes).to_ascii_lowercase();
        text.lines().any(|line| {
            let line = line.trim();
            let line = line.strip_prefix("error: ").unwrap_or(line);
            let line = line.strip_prefix("welcome back! ").unwrap_or(line);
            let sentence = line.split_once(". ").map_or(line, |(first, _)| first);
            let sentence = sentence.split_once(": ").map_or(sentence, |(first, _)| first);
            matches!(
                sentence.trim_end_matches(['.', ':']),
                "not logged in"
                    | "not signed in"
                    | "login required"
                    | "authentication required"
                    | "you are not logged into antigravity"
                    | "you are currently not signed in"
            )
        })
    }) {
        UsageProblem::Expired
    } else {
        UsageProblem::Failed
    }
}

fn parse(text: &str, now: u64) -> Vec<QuotaWindow> {
    let mut windows = Vec::with_capacity(2);
    for (label, window_id, duration) in
        [("Five Hour Limit Remaining", "five_hour", 300), ("Weekly Limit Remaining", "weekly", 10080)]
    {
        let mut candidates = text.lines().filter_map(|line| {
            let mut fields = line.split('\t').map(str::trim);
            let [family, kind, percent, reset] = [fields.next()?, fields.next()?, fields.next()?, fields.next()?];
            if family != "Gemini Models" || kind != label || fields.next().is_some() {
                return None;
            }
            let remaining = percent.trim().strip_suffix('%')?.parse::<f64>().ok()?;
            let reset = util::parse_iso(reset)?;
            let window = QuotaWindow {
                limit_id: "gemini".into(),
                window_id: window_id.into(),
                scope: None,
                duration_mins: Some(duration),
                used_percent: 100.0 - remaining,
                observed_at_ms: now,
                resets_at_ms: (reset != 0).then_some(reset),
            };
            aaa_common::quota::valid(&window).then_some(window)
        });
        if let Some(window) = candidates.next()
            && candidates.next().is_none()
        {
            windows.push(window);
        }
    }
    windows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tsv_preserves_both_gemini_windows_and_ignores_unrelated_models() {
        let now = util::parse_iso("2026-12-05T01:10:00Z").unwrap();
        let windows = parse(
            concat!(
                "Gemini Models\tWeekly Limit Remaining\t82.5%\t2026-12-12T01:08:42Z\r\n",
                "Gemini Models\tFive Hour Limit Remaining\t0%\t1970-01-01T00:00:00Z\r\n",
                "Claude and GPT models\tWeekly Limit Remaining\t100%\t1970-01-01T00:00:00Z\r\n",
            ),
            now,
        );
        assert_eq!(windows.len(), 2);
        assert_eq!(
            (windows[0].duration_mins, windows[0].used_percent, windows[0].resets_at_ms),
            (Some(300), 100.0, None)
        );
        assert_eq!((windows[1].duration_mins, windows[1].used_percent), (Some(10080), 17.5));
        assert_eq!(windows[1].resets_at_ms, util::parse_iso("2026-12-12T01:08:42Z"));
        assert_eq!(windows[1].observed_at_ms, now);
    }

    #[test]
    fn invalid_and_ambiguous_values_cannot_create_a_remaining_percentage() {
        let now = util::parse_iso("2026-12-05T01:10:00Z").unwrap();
        for remaining in ["NaN%", "101%", "-1%", "%", "80"] {
            assert!(
                parse(&format!("Gemini Models\tWeekly Limit Remaining\t{remaining}\t2026-12-12T01:08:42Z"), now)
                    .is_empty()
            );
        }
        let line = "Gemini Models\tWeekly Limit Remaining\t100%\t2026-12-12T01:08:42Z";
        assert!(parse(&format!("{line}\n{line}"), now).is_empty());
    }

    #[test]
    fn distinguishes_official_sign_in_from_lookup_failures() {
        for message in [
            "Not logged in",
            "You are not logged into Antigravity.",
            "Error: authentication required. Run 'agy' to log in.",
        ] {
            assert_eq!(command_problem(b"", message.as_bytes()), UsageProblem::Expired);
        }
        for message in ["command failed", "HTTP 407 Proxy Authentication Required", "Not signed in to github.com."] {
            assert_eq!(command_problem(b"", message.as_bytes()), UsageProblem::Failed);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn usage_subprocess_runs_in_local_home_and_reads_output_and_status() {
        use std::os::unix::fs::PermissionsExt as _;
        struct Temp(std::path::PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let home = Temp(std::env::temp_dir().join(format!("aaa-agy-usage-{}", util::new_id())));
        std::fs::create_dir(&home.0).unwrap();
        std::fs::write(home.0.join("fixture"), "").unwrap();
        let source = home.0.join("script");
        std::fs::write(&source, "#!/bin/sh\ntest -f fixture && test \"$#\" = 1 && test \"$1\" = usage || exit 19\nprintf 'Gemini Models\\tWeekly Limit Remaining\\t82%%\\t1970-01-01T00:00:00Z\\n'\n").unwrap();
        let path = home.0.join("agy");
        assert!(
            tokio::process::Command::new("/bin/cp").arg(source).arg(&path).status_guarded().await.unwrap().success()
        );
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let (status, stdout, stderr) =
            tokio::time::timeout(Duration::from_secs(5), run(path.to_str().unwrap(), &home.0)).await.unwrap().unwrap();
        assert!(status.success());
        assert!(stderr.is_empty());
        let windows = parse(std::str::from_utf8(&stdout).unwrap(), util::now_ms());
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].used_percent, 18.0);
    }
}
