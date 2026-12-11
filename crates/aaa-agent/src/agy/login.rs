//! 실행 OS 사용자의 공식 agy 로그인. OAuth 자료를 pane·작업 원장에 적지 않는다.

use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use aaa_common::child_process::TokioCommandExt as _;
use aaa_proto::{AgyLoginAction, AgyLoginState as State, ErrorBody, ErrorCode, SecretText};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::{oneshot, watch};

use crate::threads::ThreadsConfig;
use crate::{Agent, detect};

const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);
const STATUS_WAIT: Duration = Duration::from_secs(1);
const MAX_OUTPUT: u64 = 64 * 1024;

pub(crate) struct Job {
    id: String,
    state: watch::Receiver<State>,
    input: Option<oneshot::Sender<SecretText>>,
    cancel: Option<oneshot::Sender<()>>,
}

impl Job {
    fn active(&self) -> bool {
        matches!(*self.state.borrow(), State::Starting | State::Authorize { .. } | State::Finishing)
            && self.state.has_changed().is_ok()
    }
}

impl Agent {
    pub(crate) fn agy_login_active(&self) -> bool {
        self.agy_login.lock().unwrap().as_ref().is_some_and(Job::active)
    }

    pub(crate) async fn agy_login(&self, id: &str, action: AgyLoginAction) -> Result<State, ErrorBody> {
        if matches!(action, AgyLoginAction::Start) {
            return self.start_agy_login(id).await;
        }
        let cancelling = matches!(action, AgyLoginAction::Cancel);
        let (mut state, submitted) = {
            let mut jobs = self.agy_login.lock().unwrap();
            let job = jobs
                .as_mut()
                .filter(|job| job.id == id)
                .ok_or_else(|| error(ErrorCode::NotFound, "이 연결의 agy 로그인이 없다"))?;
            if !job.active() {
                let state = job.state.borrow();
                return Ok(match &*state {
                    State::Starting | State::Authorize { .. } | State::Finishing => {
                        failed("agy 로그인 프로세스 상태를 잃었다")
                    }
                    result => result.clone(),
                });
            }
            match action {
                AgyLoginAction::Submit { code } => {
                    if !valid_code(&code.0) {
                        return Err(error(ErrorCode::BadRequest, "Google 완료 화면에 나온 일회용 코드만 입력한다"));
                    }
                    if !matches!(*job.state.borrow(), State::Authorize { .. }) {
                        return Err(error(ErrorCode::Conflict, "이 agy 로그인은 코드 입력을 기다리지 않는다"));
                    }
                    let input = job.input.take().ok_or_else(|| error(ErrorCode::Conflict, "코드는 이미 제출했다"))?;
                    input.send(code).map_err(|_| error(ErrorCode::Conflict, "agy가 코드 입력 전에 종료됐다"))?;
                }
                AgyLoginAction::Cancel => {
                    if let Some(cancel) = job.cancel.take() {
                        let _ = cancel.send(());
                    }
                }
                AgyLoginAction::Status => {}
                AgyLoginAction::Start => unreachable!(),
            }
            (job.state.clone(), job.input.is_none())
        };
        let ready = |state: &State| match state {
            State::Starting | State::Finishing => false,
            State::Authorize { .. } => !cancelling && !submitted,
            _ => true,
        };
        let response = tokio::time::timeout(STATUS_WAIT, state.wait_for(ready)).await.map(|r| r.map(|s| s.clone()));
        match response {
            Ok(Ok(state)) => Ok(state),
            Ok(Err(_)) if !ready(&state.borrow()) => Ok(failed("agy 로그인 프로세스 상태를 잃었다")),
            _ if submitted && matches!(*state.borrow(), State::Authorize { .. }) => Ok(State::Finishing),
            _ => Ok(state.borrow().clone()),
        }
    }

    async fn start_agy_login(&self, id: &str) -> Result<State, ErrorBody> {
        let _gate = self.agy_start_gate.lock().await;
        if self.sessions().iter().any(|s| {
            s.state.is_running()
                && detect::Harness::of_session(s.harness.as_deref(), &s.argv) == Some(detect::Harness::Agy)
        }) {
            return Err(error(ErrorCode::Conflict, "이 머신에서 실행 중인 agy 작업을 닫고 로그인한다"));
        }
        let mut slot = self.agy_login.lock().unwrap();
        if slot.as_ref().is_some_and(Job::active) {
            return Err(error(ErrorCode::Conflict, "이 머신에서 agy 로그인이 진행 중이다"));
        }
        let cfg = self.threads_cfg.lock().unwrap().clone();
        let cfg = cfg.fresh().map_err(|_| error(ErrorCode::BadRequest, super::REGISTRATION_UNREADABLE))?;
        let Some(registered) = cfg.agy.as_ref() else {
            return Err(error(ErrorCode::BadRequest, "실행 머신에서 먼저 aaa config agy를 실행한다"));
        };
        let argv = cfg.harnesses.get("agy").map(|h| h.command.as_slice()).unwrap_or_default();
        aaa_config::profile_edit::validate_agy_command(argv).map_err(|e| error(ErrorCode::BadRequest, e))?;
        aaa_common::agy_settings::check_login_environment().map_err(|e| error(ErrorCode::BadRequest, e.to_string()))?;
        let home = aaa_config::paths::home();
        let child = Command::new(&argv[0])
            .args(["acp", "--login"])
            .current_dir(home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn_guarded()
            .map_err(|e| error(ErrorCode::Unavailable, format!("agy acp --login 실행 실패: {e}")))?;
        self.agy_login_observation.begin_login(registered);
        *slot = Some(spawn(child, id.to_string(), cfg, self.agy_login_observation.clone()));
        Ok(State::Starting)
    }
}

fn error(code: ErrorCode, text: impl Into<String>) -> ErrorBody {
    ErrorBody::new(code, text)
}

fn failed(error: impl Into<String>) -> State {
    State::Failed { error: error.into() }
}

fn valid_code(code: &str) -> bool {
    (8..=1024).contains(&code.len())
        && code.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.'))
}

fn auth_url(line: &str) -> Option<&str> {
    // agy acp --login은 링크를 안내 문구 뒤 또는 독립된 줄로 쓴다.
    let url = line.trim().strip_prefix("Open this link in a browser to log in with Google:").unwrap_or(line).trim();
    let query = url
        .strip_prefix("https://accounts.google.com/o/oauth2/auth?")
        .or_else(|| url.strip_prefix("https://accounts.google.com/o/oauth2/v2/auth?"))?;
    let redirects: Vec<_> = query.split('&').filter_map(|part| part.strip_prefix("redirect_uri=")).collect();
    (url.len() <= 4096
        && url.bytes().all(|b| b.is_ascii_graphic() && !matches!(b, b'#' | b'"' | b'\''))
        && redirects.as_slice() == ["https%3A%2F%2Fantigravity.google%2Foauth-callback"])
    .then_some(url)
}

fn login_email(line: &str) -> Option<&str> {
    let email = line.trim().strip_prefix("Logged in as ")?.trim();
    let email = email.strip_suffix('.').unwrap_or(email);
    (email.len() <= 254
        && email.bytes().all(|b| b.is_ascii_graphic())
        && email
            .split_once('@')
            .is_some_and(|(user, host)| !user.is_empty() && !host.is_empty() && !host.contains('@')))
    .then_some(email)
}

fn spawn(mut child: Child, id: String, cfg: ThreadsConfig, observation: Arc<super::LoginObservation>) -> Job {
    let (state, view) = watch::channel(State::Starting);
    let (input, mut code) = oneshot::channel();
    let (cancel, stop) = oneshot::channel();
    tokio::spawn(async move {
        let result = tokio::select! {
            _ = stop => State::Cancelled,
            result = tokio::time::timeout(LOGIN_TIMEOUT, exchange(&mut child, &state, &mut code, &cfg, &observation)) => {
                result.unwrap_or_else(|_| failed("agy 로그인 시간이 만료됐다"))
            }
        };
        // 실패·취소·시한 모두 같은 프로세스만 끝내고 회수한 뒤 상태를 확정한다.
        let result = match child.try_wait() {
            Ok(Some(_)) => result,
            _ => match child.kill().await {
                Ok(()) => result,
                Err(e) => failed(format!("agy 로그인 프로세스 종료 실패: {}", e.kind())),
            },
        };
        state.send_replace(result);
    });
    Job { id, state: view, input: Some(input), cancel: Some(cancel) }
}

async fn exchange(
    child: &mut Child,
    state: &watch::Sender<State>,
    code: &mut oneshot::Receiver<SecretText>,
    cfg: &ThreadsConfig,
    observation: &super::LoginObservation,
) -> State {
    let mut stdin = child.stdin.take();
    let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout").take(MAX_OUTPUT)).lines();
    let mut stderr = BufReader::new(child.stderr.take().expect("piped stderr").take(MAX_OUTPUT)).lines();
    let mut stdout_open = true;
    let mut stderr_open = true;
    let mut link = None;
    let mut login = None;

    while stdout_open || stderr_open {
        let (line, open) = tokio::select! {
            data = &mut *code, if stdin.is_some() => {
                let Some(mut input) = stdin.take() else { unreachable!() };
                let Ok(SecretText(data)) = data else { return State::Cancelled };
                state.send_replace(State::Finishing);
                if input.write_all(format!("{data}\n").as_bytes()).await.is_err() {
                    return failed("agy에 일회용 코드를 전달하지 못했다");
                }
                continue;
            }
            line = stdout.next_line(), if stdout_open => (line, &mut stdout_open),
            line = stderr.next_line(), if stderr_open => (line, &mut stderr_open),
        };
        let line = match line {
            Ok(Some(line)) => line,
            Ok(None) => {
                *open = false;
                continue;
            }
            Err(e) => return failed(format!("agy 로그인 응답을 읽지 못했다: {}", e.kind())),
        };
        if let Some(url) = auth_url(&line) {
            match link.as_deref() {
                None => {
                    link = Some(url.to_string());
                    state.send_replace(State::Authorize { url: SecretText(url.into()) });
                }
                Some(previous) if previous == url => {}
                Some(_) => return failed("agy가 로그인 링크를 두 개 이상 보냈다"),
            }
        }
        if let Some(email) = login_email(&line) {
            login = Some(email.to_owned());
        }
    }
    match child.wait().await {
        Ok(status) if status.success() => match login {
            Some(email) => {
                observation.observe(&email, aaa_common::util::now_ms());
                match super::verify_login(cfg, &email) {
                    Ok(()) => State::SignedIn,
                    Err(message) => failed(message),
                }
            }
            None => failed("agy가 종료됐으나 로그인한 Google 계정을 확인하지 못했다"),
        },
        Ok(status) => failed(format!("agy acp --login 실패({status})")),
        Err(e) => failed(format!("agy 로그인 프로세스 대기 실패: {}", e.kind())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_login_forwards_only_a_google_authorization_link_and_a_single_code() {
        let url = "https://accounts.google.com/o/oauth2/v2/auth?redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback";
        assert_eq!(auth_url(url), Some(url));
        assert!(auth_url(&url.replace("accounts.google.com", "accounts.google.com.example.com")).is_none());
        assert!(auth_url(&url.replace("antigravity.google", "example.com")).is_none());
        assert!(auth_url(&format!("{url}&redirect_uri=https%3A%2F%2Fexample.com")).is_none());
        assert!(valid_code("4/example-Code_23"));
        assert!(!valid_code("4/example\nCode"));
        assert!(!valid_code(url));
        assert_eq!(login_email("Logged in as operator@example.com."), Some("operator@example.com"));
    }
}
