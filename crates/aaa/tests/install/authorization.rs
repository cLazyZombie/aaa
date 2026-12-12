//! 실제 CLI/PTY·private 발급 파일 owner. 시험용 발급 flag나 엔진 export를 쓰지 않는다.
use super::*;
#[path = "../support/terminal_queries.rs"]
mod terminal_queries;
use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use sha2::Digest;
use std::io::{Read, Write};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use terminal_queries::TerminalQueries;

pub(super) fn redact_private(text: &str) -> String {
    text.lines()
        .map(|line| {
            for marker in ["확인 코드: ", "pairing 코드: "] {
                if let Some((prefix, _)) = line.split_once(marker) {
                    return format!("{prefix}{marker}[private]");
                }
            }
            line.replace(CANARY, "[private]")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn terminal(lab: &Lab, args: &[String], answer: Option<&str>, session: bool) -> (u32, String) {
    let steps: Vec<_> = answer.into_iter().map(|answer| ("정확히 yes", answer)).collect();
    terminal_steps(lab, args, &steps, session)
}
pub(super) fn terminal_steps(lab: &Lab, args: &[String], steps: &[(&str, &str)], session: bool) -> (u32, String) {
    terminal_observed(lab, args, steps, session, |_| {})
}
pub(super) fn terminal_observed(
    lab: &Lab,
    args: &[String],
    steps: &[(&str, &str)],
    session: bool,
    mut observe: impl FnMut(&str),
) -> (u32, String) {
    terminal_controlled(lab, args, steps, session, |_, text| observe(text))
}
pub(super) fn terminal_controlled(
    lab: &Lab,
    args: &[String],
    steps: &[(&str, &str)],
    session: bool,
    observe: impl FnMut(&mut dyn portable_pty::Child, &str),
) -> (u32, String) {
    let mut command = {
        #[cfg(target_os = "macos")]
        {
            // 기존 lab::terminal_command와 같은 XNU 제어 TTY drain 경계다.
            let mut command = CommandBuilder::new("/bin/sh");
            command.args(["-c", "exec 3<>/dev/tty || exit 125; exec 3>&-; exec \"$@\"", "aaa-test-pty"]);
            command.arg(BIN);
            command
        }
        #[cfg(not(target_os = "macos"))]
        {
            CommandBuilder::new(BIN)
        }
    };
    command.env_clear();
    let inherited = lab.command(&[]);
    for (name, value) in inherited.get_envs() {
        if let Some(value) = value {
            command.env(name, value);
        }
    }
    command.env("TERM", "xterm-256color");
    // 실제 Windows API의 준비/호출/반환만 관측한다. 질문과 입력 원문은 로그하지 않는다.
    command.env("AAA_LOG", "aaa::install::prompt=debug");
    #[cfg(target_os = "macos")]
    if macos_snapshot::enabled() {
        command.env("AAA_LOG", "aaa::install::pty=debug");
    }
    #[cfg(windows)]
    command.env("AAA_TEST_INSTALL_CONSOLE_TRACE", "1");
    if session {
        command.env("AAA_SESSION_ID", "session-example");
    }
    command.args(args);
    drive_terminal(command, steps, observe)
}
/// PowerShell 입구가 실제 설치 CLI의 외부 콘솔을 물려주는 Windows 경계다.
#[cfg(windows)]
pub(super) fn terminal_program(command: &Command, steps: &[(&str, &str)]) -> (u32, String) {
    let mut builder = CommandBuilder::new(command.get_program());
    builder.env_clear();
    for (name, value) in command.get_envs() {
        if let Some(value) = value {
            builder.env(name, value);
        }
    }
    builder.env("TERM", "xterm-256color");
    builder.args(command.get_args());
    drive_terminal(builder, steps, |_, _| {})
}
enum TerminalEvent {
    Output(Vec<u8>),
    ReaderDone(std::io::Result<()>),
    ChildExited(std::io::Result<()>),
}
#[cfg(target_os = "macos")]
#[path = "macos_snapshot.rs"]
pub(super) mod macos_snapshot;
#[cfg(windows)]
#[path = "../support/read_state_probe.rs"]
mod read_state_probe;
#[cfg(windows)]
#[path = "../../src/install/prompt/windows_state.rs"]
mod read_state_product;
#[cfg(windows)]
#[path = "read_state_tests.rs"]
mod read_state_tests;
#[path = "terminal_exit.rs"]
mod terminal_exit;
#[cfg(windows)]
#[path = "terminal_snapshot.rs"]
mod terminal_snapshot;

fn terminal_fixture_succeeded(output: &str) -> bool {
    // ConPTY는 같은 문장 사이에도 cursor·입력 mode 제어열을 보낸다.
    // OSC 제목이나 지운 글이 아닌 실제 화면의 libtest 결과를 확인한다.
    let mut terminal = aaa_vt::Vt::new(36, 120);
    terminal.feed(output.as_bytes());
    terminal.unwrapped_all().contains("test result: ok. 1 passed")
}

#[test]
fn terminal_fixture_result_uses_the_screen_and_rejects_missing_failed_or_hidden_results() {
    // CI 원문의 결과 구간. mode 제어열이 두 단어 사이에 끼어 원시 contains는 실패했다.
    let result = "test result: \x1b[?25h\x1b[?25l\x1b[?9001l\x1b[?1004lok. 1 passed; 0 failed";
    assert!(!result.contains("test result: ok. 1 passed"));
    assert!(terminal_fixture_succeeded(result));
    for output in [
        "",
        "test result: ok. 0 passed; 0 failed",
        "test result: FAILED. 0 passed; 1 failed",
        "\x1b]0;test result: ok. 1 passed\x07",
        "test result: ok. 1 passed\r\x1b[2Ktest result: FAILED. 0 passed; 1 failed",
    ] {
        assert!(!terminal_fixture_succeeded(output), "실제 통과한 한 시험이 필요하다");
    }
}

fn drive_terminal(
    command: CommandBuilder,
    steps: &[(&str, &str)],
    observe: impl FnMut(&mut dyn portable_pty::Child, &str),
) -> (u32, String) {
    drive_terminal_as(command, steps, observe, Path::new(BIN))
}
fn drive_terminal_as(
    command: CommandBuilder,
    steps: &[(&str, &str)],
    observe: impl FnMut(&mut dyn portable_pty::Child, &str),
    image: &Path,
) -> (u32, String) {
    let pair = native_pty_system().openpty(PtySize { rows: 36, cols: 120, pixel_width: 0, pixel_height: 0 }).unwrap();
    drive_terminal_on(pair, command, steps, observe, image)
}
fn drive_terminal_on(
    pair: portable_pty::PtyPair,
    command: CommandBuilder,
    steps: &[(&str, &str)],
    observe: impl FnMut(&mut dyn portable_pty::Child, &str),
    image: &Path,
) -> (u32, String) {
    #[cfg(windows)]
    let probe = read_state_probe::Probe::new();
    #[cfg(windows)]
    {
        let mut command = command;
        probe.configure(&mut command);
        // plain 입력에서 read 진입 표지를 기다리는 경우에만 직전 로그 I/O와 실제 읽기를 구별한다.
        let event = (!steps.is_empty() && steps.iter().all(|(needle, _)| *needle == "[console-read-call]"))
            .then(|| read_state_tests::CallEvent::configure(&mut command));
        drive_terminal_inner(pair, command, steps, observe, image, &probe, event.as_ref())
    }
    #[cfg(not(windows))]
    drive_terminal_inner(pair, command, steps, observe, image)
}

fn drive_terminal_inner(
    pair: portable_pty::PtyPair,
    command: CommandBuilder,
    steps: &[(&str, &str)],
    mut observe: impl FnMut(&mut dyn portable_pty::Child, &str),
    _snapshot_image: &Path,
    #[cfg(windows)] probe: &read_state_probe::Probe,
    #[cfg(windows)] event: Option<&read_state_tests::CallEvent>,
) -> (u32, String) {
    struct OwnedChild {
        child: Box<dyn portable_pty::Child + Send + Sync>,
        finished: bool,
    }
    impl Drop for OwnedChild {
        fn drop(&mut self) {
            if !self.finished {
                let _ = self.child.kill();
                let _ = self.child.wait();
            }
        }
    }
    #[cfg(target_os = "macos")]
    let snapshot = macos_snapshot::Probe::new(&command);
    let mut child = OwnedChild { child: pair.slave.spawn_command(command).unwrap(), finished: false };
    let pid = child.child.process_id().expect("소유한 PTY 자식 PID");
    drop(pair.slave);
    let mut master = Some(pair.master);
    let mut reader = master.as_ref().unwrap().try_clone_reader().unwrap();
    let mut writer = master.as_ref().unwrap().take_writer().unwrap();
    let (tx, rx) = mpsc::channel();
    let exited = terminal_exit::watch(child.child.as_mut(), tx.clone());
    let reader = std::thread::spawn(move || {
        let mut buf = [0; 4096];
        let result = loop {
            match reader.read(&mut buf) {
                Ok(0) => break Ok(()),
                Ok(n) => {
                    if tx.send(TerminalEvent::Output(buf[..n].to_vec())).is_err() {
                        return;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => break Err(e),
            }
        };
        let _ = tx.send(TerminalEvent::ReaderDone(result));
    });
    let started = Instant::now();
    let deadline = started + Duration::from_secs(60);
    let mut terminal = TerminalQueries::new(36, 120);
    let mut seen = Vec::new();
    let mut answered = 0;
    let mut cursor = 0;
    let mut status = None;
    let mut reader_end = None;
    #[cfg(target_os = "macos")]
    let mut last_output = None;
    #[cfg(target_os = "macos")]
    let mut reader_done_at = None;
    #[cfg(target_os = "macos")]
    let mut child_exited_at = None;
    let mut input_writes = Vec::new();
    let mut query_events = Vec::new();
    let mut queries_omitted = 0usize;
    while status.is_none() || reader_end.is_none() {
        match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            Ok(TerminalEvent::Output(bytes)) => {
                #[cfg(target_os = "macos")]
                {
                    last_output = Some(started.elapsed());
                }
                let mut query_note = |kind, stage, code| {
                    if query_events.len() < 256 {
                        query_events.push((started.elapsed().as_micros(), answered, kind, stage, code));
                    } else {
                        queries_omitted += 1;
                    }
                };
                let visible = if status.is_none() {
                    terminal.feed_observed(&bytes, &mut writer, &mut query_note)
                } else {
                    // 종료 뒤에는 응답을 쓰지 않는다. sink의 flush를 실제 회신으로 기록하지 않는다.
                    terminal.feed_observed(&bytes, &mut std::io::sink(), |kind, stage, code| {
                        query_note(kind, if stage == "flushed" { "after_exit" } else { stage }, code);
                    })
                }
                .unwrap_or_else(|error| {
                    panic!(
                        "PTY query I/O: kind={:?}, os_code={:?}, events={query_events:?}, omitted={queries_omitted}",
                        error.kind(),
                        error.raw_os_error()
                    );
                });
                seen.extend(visible);
                observe(child.child.as_mut(), &String::from_utf8_lossy(&seen));
                if status.is_none()
                    && let Some((needle, keys)) = steps.get(answered)
                {
                    let text = String::from_utf8_lossy(&seen[cursor..]);
                    if let Some(at) = text.find(needle) {
                        cursor += at + needle.len();
                        #[cfg(windows)]
                        if let Some(event) = event {
                            event.wait_pending(pid, &text);
                        }
                        let sent_at = started.elapsed().as_micros();
                        let utc_us =
                            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros();
                        writer.write_all(keys.as_bytes()).unwrap();
                        writer.flush().unwrap();
                        input_writes.push((answered, sent_at, started.elapsed().as_micros(), utc_us));
                        answered += 1;
                    }
                }
            }
            Ok(TerminalEvent::ReaderDone(result)) => {
                #[cfg(target_os = "macos")]
                {
                    reader_done_at = Some(started.elapsed());
                }
                reader_end = Some(result);
            }
            Ok(TerminalEvent::ChildExited(result)) => {
                #[cfg(target_os = "macos")]
                {
                    child_exited_at = Some(started.elapsed());
                }
                result.expect("소유한 PTY 자식 종료 사건");
                status = Some(child.child.wait().unwrap());
                child.finished = true;
                // ConPTY의 출력 pipe는 자식 종료만으로 EOF가 되지 않는다.
                // 실제 자식 종료 뒤 소유자를 닫고 reader가 끝 출력까지 수집하게 한다.
                drop(master.take());
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => panic!("PTY 사건 채널이 종료/출력 완료 전에 닫혔다"),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // 직접 띄운 실제 child handle만 종료한다. 다른 PID/이름으로 찾지 않는다.
                let child_exit = status
                    .as_ref()
                    .map(portable_pty::ExitStatus::exit_code)
                    .or_else(|| child.child.try_wait().unwrap().map(|status| status.exit_code()));
                let failed_after = started.elapsed();
                #[cfg(windows)]
                let failure_unix_us = read_state_probe::unix_us();
                eprintln!(
                    "PTY failure decided: elapsed={failed_after:?}, input_writes(step,before_us,flushed_us,utc_us)={input_writes:?}"
                );
                eprintln!(
                    "PTY queries(elapsed_us,answered,kind,stage,os_code)={query_events:?}, omitted={queries_omitted}"
                );
                #[cfg(windows)]
                if child_exit.is_none() {
                    terminal_snapshot::record(pid, _snapshot_image, probe, failure_unix_us);
                }
                #[cfg(target_os = "macos")]
                if let Some(snapshot) = snapshot {
                    let reader = match &reader_end {
                        None => "pending",
                        Some(Ok(())) => "eof",
                        Some(Err(_)) => "read_error",
                    };
                    let os_code = match &reader_end {
                        Some(Err(error)) => error.raw_os_error(),
                        _ => None,
                    };
                    eprintln!(
                        "PTY macOS reader={reader} os_code={os_code:?} last_output_elapsed={last_output:?} reader_done_elapsed={reader_done_at:?} child_exited_elapsed={child_exited_at:?} child_exit={child_exit:?}"
                    );
                    snapshot.record(pid, child_exit.is_none());
                }
                if child_exit.is_none() {
                    child.child.kill().unwrap();
                    child.child.wait().unwrap();
                }
                child.finished = true;
                let output = redact_private(&String::from_utf8_lossy(&seen));
                let waiting = if answered < steps.len() {
                    "prompt"
                } else if status.is_none() {
                    "child_exit"
                } else {
                    "reader_done"
                };
                let needle = steps.get(answered).map(|(needle, _)| *needle);
                let reader_done = reader_end.is_some();
                // 비밀값을 먼저 가린 뒤 마지막 네 줄을 줄마다 200자로 제한한다.
                let mut tail: Vec<_> = output.lines().rev().take(4).collect();
                tail.reverse();
                let tail = tail
                    .into_iter()
                    .map(|line| {
                        let mut chars: Vec<_> = line.chars().rev().take(200).collect();
                        chars.reverse();
                        chars.into_iter().collect::<String>()
                    })
                    .collect::<Vec<_>>()
                    .join(" | ");
                panic!(
                    "install 승인 PTY({pid}) 사건 상한(elapsed={:?}): {output}\nPTY stalled: answered={answered}/{}, waiting={waiting}, needle={needle:?}, child_exit={child_exit:?}, reader_done={reader_done}, tail={tail:?}",
                    failed_after,
                    steps.len()
                );
            }
        }
    }
    let status = status.unwrap();
    drop(writer);
    reader.join().unwrap();
    exited.join().unwrap();
    let text = String::from_utf8_lossy(&seen).to_string();
    assert!(!text.contains(CANARY), "승인 비밀 원문 출력");
    assert!(
        answered == steps.len(),
        "승인 물음 없이 끝나면 검토 성공이 아니다: status={status:?}, output={}\nPTY early exit: answered={answered}/{}, needle={:?}, child_exit={}",
        redact_private(&text),
        steps.len(),
        steps.get(answered).map_or("<PTY EOF>", |(needle, _)| *needle),
        status.exit_code()
    );
    (status.exit_code(), text)
}
fn authorize_args(lab: &Lab, output: &Path, plain: bool) -> Vec<String> {
    let mut args = lab.args();
    args.retain(|a| a != "--dry-run");
    if plain {
        args.extend(["--prompt".into(), "plain".into()]);
    }
    args.extend(["authorize".into(), "--out".into(), output.to_string_lossy().into_owned()]);
    args
}

#[test]
fn external_tty_reviews_the_same_real_plan_and_issues_private_bound_authorization() {
    for plain in [true, false] {
        let lab = Lab::new();
        let output = lab.0.join("approval.json");
        let (code, text) = terminal(&lab, &authorize_args(&lab, &output, plain), Some("yes\r"), false);
        assert_eq!(code, 0, "{}", redact_private(&text));
        let value: Value = serde_json::from_slice(&std::fs::read(&output).unwrap()).unwrap();
        let claims = &value["claims"];
        assert_eq!(claims["instance"], lab.instance());
        assert!(claims["permissions"].as_array().unwrap().iter().any(|p| p["operation"] == "stage_binary"));
        assert!(text.contains(claims["plan_sha256"].as_str().unwrap()));
        assert!(!text.contains(value["signature"].as_str().unwrap()), "승인서는 공개 출력에 넣지 않는다");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&output).unwrap().permissions().mode() & 0o777, 0o600);
        }
        assert!(!lab.0.join("config").exists());
        assert!(!lab.0.join("작업 root").exists());
        assert!(!lab.0.join("state/install/jobs").exists(), "발급은 적용이 아니다");
    }
}

#[test]
fn cancelled_or_automated_or_session_review_creates_no_issuer_or_approval() {
    let lab = Lab::new();
    let output = lab.0.join("approval.json");
    let args = authorize_args(&lab, &output, true);
    let before = snapshot(&lab.0);
    let (code, _) = terminal(&lab, &args, Some("no\r"), false);
    assert_eq!(code, 3);
    assert_eq!(snapshot(&lab.0), before);
    let (code, _) = terminal(&lab, &args, Some(" yes \r"), false);
    assert_eq!(code, 3, "정확한 yes만 승인이다. plain이 앞뒤 공백을 지워 승인하면 안 된다");
    assert_eq!(snapshot(&lab.0), before);
    let (code, _) = terminal(&lab, &args, None, true);
    assert_eq!(code, 3);
    assert_eq!(snapshot(&lab.0), before);
    // OS의 실제 console EOF를 보낸다. Windows stdio는 Ctrl+Z, Unix canonical TTY는 Ctrl+D다.
    let eof = if cfg!(windows) { "\x1a" } else { "\x04" };
    let (code, text) = terminal(&lab, &args, Some(eof), false);
    assert_eq!(code, 130, "동의 전 EOF는 cancelled/130이다");
    #[cfg(windows)]
    for stage in ["install_console_input_prepared", "install_console_read_call", "install_console_read_returned"] {
        assert!(text.contains(stage), "취소의 실제 console API 경계를 관측해야 한다: {}", redact_private(&text));
    }
    #[cfg(not(windows))]
    let _ = text;
    assert_eq!(snapshot(&lab.0), before, "취소는 issuer와 승인 파일을 만들지 않는다");
    let (code, _) = terminal(&lab, &args, Some("\x03"), false);
    assert_eq!(code, 130, "외부 plain Ctrl+C도 cancelled/130 계약이다");
    assert_eq!(snapshot(&lab.0), before);
    let mut automated = args;
    automated.splice(1..1, ["--non-interactive".into(), "--yes".into(), "--json".into()]);
    assert_eq!(lab.run(&automated).status.code(), Some(2));
    assert_eq!(snapshot(&lab.0), before);
}

#[test]
fn protected_stdin_resumes_the_signed_plan_and_rejects_an_unused_password_before_writes() {
    let lab = Lab::new();
    let approval = lab.0.join("approval.json");
    assert_eq!(terminal(&lab, &authorize_args(&lab, &approval, true), Some("yes\r"), false).0, 0);
    let authorization: Value = serde_json::from_slice(&std::fs::read(&approval).unwrap()).unwrap();
    let id = authorization["claims"]["installation_id"].as_str().unwrap();
    let run = |password: bool| {
        let auth = serde_json::to_vec(&authorization).unwrap();
        let mut input = b"aaa.install.input.v1\0".to_vec();
        input.push(1);
        input.extend((auth.len() as u32).to_le_bytes());
        input.extend(auth);
        if password {
            input.push(2);
            input.extend((CANARY.len() as u32).to_le_bytes());
            input.extend(CANARY.as_bytes());
        }
        let mut child = lab
            .command(&["install", "--resume", id, "--non-interactive", "--yes", "--json-stream", "--secrets-stdin"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(&input).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(!String::from_utf8_lossy(&output.stdout).contains(CANARY));
        assert!(!String::from_utf8_lossy(&output.stderr).contains(CANARY));
        let result: Value =
            serde_json::from_slice(output.stdout.split(|b| *b == b'\n').rfind(|l| !l.is_empty()).unwrap()).unwrap();
        (output.status.code(), result["result"].clone())
    };
    let before = snapshot(&lab.0);
    let (code, rejected) = run(true);
    assert_eq!(code, Some(2), "{rejected}");
    assert_eq!(rejected["error"]["code"], "installation_unexpected_secret_input");
    assert_eq!(snapshot(&lab.0), before, "미사용 암호는 nonce·파일 쓰기 전에 거부한다");
    let (code, installed) = run(false);
    assert_eq!(code, Some(0), "{installed}");
    assert_eq!(installed["installation_id"], id);
    assert_eq!(installed["plan_sha256"], authorization["claims"]["plan_sha256"]);
    assert!(lab.0.join("config/agent.toml").is_file());
}

#[test]
fn issued_approval_runs_the_real_file_worker_and_status_keeps_the_public_id() {
    let lab = Lab::new();
    let approval = lab.0.join("approval.json");
    assert_eq!(terminal(&lab, &authorize_args(&lab, &approval, true), Some("yes\r"), false).0, 0);
    let authorization: Value = serde_json::from_slice(&std::fs::read(&approval).unwrap()).unwrap();
    let id = authorization["claims"]["installation_id"].as_str().unwrap();
    let before = snapshot(&lab.0);
    let issued_status = json(&lab.cmd(&["install", "--status", id, "--json"]));
    assert_eq!(issued_status["exit_code"], 0, "{issued_status}");
    assert_eq!(issued_status["status"], "planned");
    assert!(snapshot(&lab.0) == before, "발급만 된 설치의 status도 읽기 전용이다");
    let worker_sha = hex::encode(sha2::Sha256::digest(std::fs::read(BIN).unwrap()));
    for kind in [2u8, 99u8] {
        let before = snapshot(&lab.0);
        let mut framed = b"aaa.install.input.v1\0".to_vec();
        let auth = serde_json::to_vec(&authorization).unwrap();
        for (kind, bytes) in [(1u8, auth.as_slice()), (kind, CANARY.as_bytes())] {
            framed.push(kind);
            framed.extend((bytes.len() as u32).to_le_bytes());
            framed.extend(bytes);
        }
        let state = lab.0.join("state").canonicalize().unwrap();
        let mut worker = lab
            .command(&[
                "--state-dir",
                state.to_str().unwrap(),
                "install-worker",
                "--id",
                id,
                "--executor-sha256",
                &worker_sha,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        {
            let mut stdin = worker.stdin.take().unwrap();
            stdin.write_all(&framed).unwrap();
        }
        let output = worker.wait_with_output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(2),
            "worker must reject unused password / malformed private frame before nonce/file writes, kind={kind}"
        );
        assert!(output.stdout.is_empty() && output.stderr.is_empty(), "private input errors have no raw output");
        assert_eq!(snapshot(&lab.0), before, "private input rejection must leave approval/nonce/tree untouched");
    }
    let mut args = lab.args();
    args.retain(|a| a != "--dry-run");
    args.extend([
        "--non-interactive".into(),
        "--yes".into(),
        "--json".into(),
        "--authorization-file".into(),
        approval.to_string_lossy().into_owned(),
    ]);
    #[cfg(unix)]
    {
        // UDS 주소가 이미 일반 사용자 파일이면 지우지 않는다. Named Pipe에는 unlink 경로가 없다.
        let state = lab.0.join("state").canonicalize().unwrap();
        let key = hex::encode(sha2::Sha256::digest(format!("{}:{id}", state.display()).as_bytes()));
        let directory = PathBuf::from("/tmp").canonicalize().unwrap().join(format!(
            "aaa-i-{}-{}",
            unsafe { libc::getuid() },
            &key[..20]
        ));
        aaa_common::private_file::directory(&directory).unwrap();
        let socket = directory.join("b.sock");
        aaa_common::private_file::write(&socket, CANARY.as_bytes()).unwrap();
        let result = json(&lab.run(&args));
        assert_eq!(result["exit_code"], 4, "{result}");
        assert!(
            aaa_common::private_file::read(&socket, 65536).unwrap() == CANARY.as_bytes(),
            "기존 일반 파일은 bootstrap socket이 아니다"
        );
        std::fs::remove_file(socket).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }
    let event_file = lab.0.join("events.ndjson");
    let mut stream_args = args.clone();
    let at = stream_args.iter().position(|a| a == "--json").unwrap();
    stream_args[at] = "--json-stream".into();
    stream_args.extend(["--events-file".into(), event_file.to_string_lossy().into_owned()]);
    let output = lab.run(&stream_args);
    let lines: Vec<Value> =
        String::from_utf8(output.stdout).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(
        output.status.code(),
        Some(0),
        "worker 진입 결과: {}, stderr={}",
        lines.last().unwrap(),
        redact_private(&String::from_utf8_lossy(&output.stderr))
    );
    let trace: Vec<Value> = String::from_utf8(aaa_common::private_file::read(&event_file, 1024 * 1024).unwrap())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(lines, trace, "private 사건 사본은 stdout과 같은 기록이다");
    assert_eq!(lines.iter().filter(|line| line["type"] == "result").count(), 1);
    assert!(
        lines
            .iter()
            .any(|line| line["type"] == "event" && line["phase"] == "configure" && line["state"] == "completed")
    );
    for (index, line) in lines.iter().enumerate() {
        assert_eq!(line["seq"], index as u64 + 1);
        assert_eq!(line["installation_id"], id);
    }
    let result = lines.last().unwrap()["result"].clone();
    assert_eq!(output.status.code(), Some(result["exit_code"].as_u64().unwrap() as i32));
    assert_eq!(result["exit_code"], 0, "발급받은 정확한 승인은 실제 고정 worker에 닿아야 한다: {result}");
    assert_eq!(result["installation_id"], id);
    assert_eq!(result["status"], "configured");
    assert_eq!(result["service"]["manager"], "none");
    assert_eq!(result["service"]["application_ready"], "not_requested");
    assert_eq!(result["web"]["tailscale_serve"]["state"], "not_requested");
    assert_eq!(result["web"]["pairing"]["state"], "not_requested");
    assert!(lab.0.join("작업 root/.aaa-root-owner.json").is_file());
    let before = snapshot(&lab.0);
    let observed = json(&lab.cmd(&["install", "--status", id, "--json"]));
    assert_eq!(observed["installation_id"], id, "{observed}");
    assert_eq!(observed["exit_code"], 0);
    assert_eq!(snapshot(&lab.0), before, "읽기 status는 worker/lock/권한을 만들지 않는다");
    let repeated = json(&lab.run(&args));
    assert_ne!(repeated["exit_code"], 0, "사용 nonce를 새로운 apply로 쓰지 않는다");
    assert_eq!(snapshot(&lab.0), before);
    let resumed = json(&lab.cmd(&["install", "--resume", id, "--yes", "--json"]));
    assert_eq!(resumed["exit_code"], 0);
    assert_eq!(resumed["installation_id"], id);
    for public in [&result, &observed, &resumed] {
        assert!(
            !serde_json::to_string(public).unwrap().contains(authorization["signature"].as_str().unwrap()),
            "실제 전송한 서명은 공개 결과에 없다"
        );
    }
}

#[test]
fn ssh_environment_and_helper_hash_flags_do_not_bootstrap_a_new_trust_root() {
    let lab = Lab::new();
    let before = snapshot(&lab.0);
    let state = lab.0.join("state");
    let out = lab
        .command(&[
            "--state-dir",
            state.to_str().unwrap(),
            "install-bootstrap",
            "--executor-sha256",
            &"0".repeat(64),
            "--issuer-sha256",
            &"0".repeat(64),
        ])
        .env("SSH_CONNECTION", "example peer")
        .env("SSH_CLIENT", "example peer")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stdout.is_empty() && out.stderr.is_empty());
    assert_eq!(snapshot(&lab.0), before, "자기 신고 SSH env와 입력 hash는 pin 발급 권한이 아니다");
}

#[test]
fn private_tty_enrollment_waits_on_the_real_tls_connection_and_codes_never_enter_public_events() {
    private_enrollment(false);
}
#[test]
fn pin_edited_while_sas_waits_is_preserved_as_a_conflict() {
    private_enrollment(true);
}
fn private_enrollment(edit_pin: bool) {
    use aaa_proto::{DeviceRole, FrontRequest};
    let mut phases = aaa_test_support::phases::Phases::new(if edit_pin {
        "pin_edited_while_sas_waits_is_preserved_as_a_conflict"
    } else {
        "private_tty_enrollment_waits_on_the_real_tls_connection_and_codes_never_enter_public_events"
    });
    let lab = Lab::new();
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let host = rt.block_on(async {
        let mut cfg = aaa_config::HostConfig::default();
        cfg.notify.web_push = false;
        cfg.host.agent_listen = "127.0.0.1:0".into();
        let host = aaa_host::Host::open(cfg, lab.0.join("control-host")).unwrap();
        aaa_host::link::start(&host).await.unwrap();
        host.call(DeviceRole::Local, "local:cli", FrontRequest::EnrollOpen { minutes: 10 }).await.unwrap();
        host
    });
    let address = host.agent_listen.lock().unwrap().clone().unwrap();
    phases.mark("contract", "private-enrollment-and-sas");
    let relay = rt.block_on(super::network::ReplyLoss::start(address));
    let address = relay.address.clone();
    let mut base = lab.args();
    base.retain(|a| a != "--dry-run");
    let at = base.iter().position(|a| a == "--host").unwrap();
    base[at + 1] = address;
    let at = base.iter().position(|a| a == "--enroll").unwrap();
    base[at + 1] = "wait".into();
    let event_file = lab.0.join("tty-events.ndjson");
    let (apply, steps, id) = if edit_pin && cfg!(unix) {
        // Unix pin 충돌 owner는 한 실제 대화형 설치에서 동의→TLS/SAS를 지난다.
        // 별도 승인 파일→공개 표시 거부→resume은 아래 다른 owner가 그대로
        // 검사하므로 그 세 CLI 준비를 이 pin 충돌에서도 반복하지 않는다.
        let mut apply = base.clone();
        apply.extend([
            "--prompt".into(),
            "plain".into(),
            "--mode".into(),
            "fresh".into(),
            "--login".into(),
            "defer".into(),
            "--path".into(),
            "preserve".into(),
            "--events-file".into(),
            event_file.to_string_lossy().into_owned(),
        ]);
        (apply, vec![("검토 후 승인할까요", "review\r"), ("정확히 yes", "yes\r")], String::new())
    } else {
        let approval = lab.0.join("approval.json");
        let mut issue = base.clone();
        issue.extend([
            "--prompt".into(),
            "plain".into(),
            "authorize".into(),
            "--out".into(),
            approval.to_string_lossy().into_owned(),
        ]);
        phases.mark("contract", "authorize-private-tty");
        assert_eq!(terminal(&lab, &issue, Some("yes\r"), false).0, 0);
        let authorization: Value = serde_json::from_slice(&std::fs::read(&approval).unwrap()).unwrap();
        let id = authorization["claims"]["installation_id"].as_str().unwrap().to_owned();
        let mut automated = base.clone();
        automated.extend([
            "--authorization-file".into(),
            approval.to_string_lossy().into_owned(),
            "--non-interactive".into(),
            "--yes".into(),
            "--json-stream".into(),
        ]);
        phases.mark("contract", "reject-public-display");
        let output = lab.run(&automated);
        assert_eq!(output.status.code(), Some(3));
        let public_attempt: Vec<Value> =
            String::from_utf8(output.stdout).unwrap().lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        let result = &public_attempt.last().unwrap()["result"];
        assert_eq!(result["installation_id"], id);
        assert!(
            result["needs_user"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n["code"] == "installation_private_display_required"),
            "private enrollment result: {}, stderr={}",
            redact_private(&result.to_string()),
            redact_private(&String::from_utf8_lossy(&output.stderr))
        );
        let aaa_proto::FrontResponse::Pending { pending, .. } =
            rt.block_on(host.call(DeviceRole::Local, "local:cli", FrontRequest::EnrollPending)).unwrap()
        else {
            panic!("pending view")
        };
        assert!(pending.is_empty(), "JSON 모드는 SAS/TLS 수동 대기를 시작하지 않는다");
        let apply = vec![
            "install".into(),
            "--resume".into(),
            id.clone(),
            "--events-file".into(),
            event_file.to_string_lossy().into_owned(),
        ];
        (apply, Vec::new(), id)
    };
    let mut approved = false;
    let mut actual_code = String::new();
    phases.mark("contract", "tls-sas-and-pin-conflict");
    let (code, text) = terminal_observed(&lab, &apply, &steps, false, |text| {
        if approved {
            return;
        }
        if let Some((_, rest)) = text.split_once("확인 코드: ") {
            let code = rest.chars().take(7).filter(char::is_ascii_digit).collect::<String>();
            if code.len() == 6 {
                // host가 commit하기 전에 응답 방향을 먼저 멈췄다는 사건을 확인한다.
                if edit_pin {
                    aaa_common::private_file::write(&lab.0.join("state/agent/host.json"), CANARY.as_bytes()).unwrap();
                } else {
                    rt.block_on(relay.pause());
                }
                rt.block_on(host.call(
                    DeviceRole::Local,
                    "local:cli",
                    FrontRequest::EnrollApprove { name: "mac-a".into(), code: code.clone() },
                ))
                .unwrap();
                if !edit_pin {
                    rt.block_on(relay.disconnect());
                }
                approved = true;
                actual_code = code;
            }
        }
    });
    if edit_pin {
        assert!(approved, "실제 SAS/host 승인을 지나야 한다");
        assert_eq!(code, 4, "{}", redact_private(&text));
        assert!(
            aaa_common::private_file::read(&lab.0.join("state/agent/host.json"), 65536).unwrap() == CANARY.as_bytes(),
            "동의 뒤 편집된 pin을 보존해야 한다"
        );
        phases.mark("cleanup", "owned-resources");
        return;
    }
    assert_eq!(code, 3, "{}", redact_private(&text));
    assert!(approved, "실제 SAS 표시·host 승인 사건이 있어야 한다");
    assert!(
        !lab.0.join("state/agent/host.json").exists(),
        "host commit 뒤 실제 TLS 응답을 잃어 pin을 아직 저장하지 못해야 한다"
    );
    let mut recover = apply.clone();
    let at = recover.iter().position(|a| a == "--events-file").unwrap();
    recover[at + 1] = lab.0.join("recovered-events.ndjson").to_string_lossy().into_owned();
    let (code, text) = terminal_steps(&lab, &recover, &[], false);
    assert_eq!(code, 0, "{}", redact_private(&text));
    assert!(
        !text.contains("확인 코드:"),
        "이미 소비한 등록은 같은 ID·TLS 신원으로 조회하며 옛 SAS를 재사용하지 않는다"
    );
    let machines = host.db.machines().unwrap();
    assert_eq!(machines.len(), 1);
    let pin = aaa_agent::identity::load_pin(&lab.0.join("state/agent")).unwrap();
    assert_eq!(pin.fingerprint, host.identity.fingerprint);
    let agent_identity: aaa_agent::identity::AgentIdentity = serde_json::from_slice(
        &aaa_common::private_file::read(&lab.0.join("state/agent/identity.json"), 65536).unwrap(),
    )
    .unwrap();
    assert_eq!(machines[0].id, agent_identity.machine_id);
    let cert = aaa_common::private_file::read(&lab.0.join("state/agent/tls/cert.der"), 1024 * 1024).unwrap();
    assert_eq!(machines[0].fingerprint, Some(aaa_common::tls::fingerprint(&cert)));
    let public = String::from_utf8(aaa_common::private_file::read(&event_file, 1024 * 1024).unwrap()).unwrap();
    for line in public.lines() {
        let value: Value = serde_json::from_str(line).unwrap();
        for key in ["message", "code"] {
            assert!(!value[key].as_str().unwrap_or_default().contains(&actual_code), "SAS가 공개 사건에 들어갔다");
        }
        assert!(value.get("sas").is_none());
    }
    // 새 repair 승인에서도 이미 신뢰한 같은 key/name을 조회한다. 새 SAS/등록을 요구하지 않는다.
    let mut repair = base.clone();
    repair.extend(["--mode".into(), "repair".into()]);
    let approval2 = lab.0.join("repair-approval.json");
    let mut issue2 = repair.clone();
    issue2.extend([
        "--prompt".into(),
        "plain".into(),
        "authorize".into(),
        "--out".into(),
        approval2.to_string_lossy().into_owned(),
    ]);
    assert_eq!(terminal(&lab, &issue2, Some("yes\r"), false).0, 0);
    repair.extend([
        "--authorization-file".into(),
        approval2.to_string_lossy().into_owned(),
        "--non-interactive".into(),
        "--yes".into(),
        "--json".into(),
    ]);
    let output = lab.run(&repair);
    let repaired = json(&output);
    assert_eq!(repaired["exit_code"], 0, "{repaired}");
    assert_eq!(repaired["status"], "unchanged", "{repaired}");
    assert_eq!(host.db.machines().unwrap().len(), 1);
    let before = snapshot(&lab.0);
    let observed = json(&lab.cmd(&["install", "--status", &id, "--json"]));
    assert_eq!(observed["exit_code"], 0, "{observed}");
    assert_eq!(snapshot(&lab.0), before);
    phases.mark("cleanup", "owned-resources");
}

#[test]
fn unknown_required_harness_auth_cannot_be_completed_and_explicit_defer_reuses_the_real_file_job() {
    let lab = Lab::new();
    let mut base = lab.args();
    base.retain(|a| a != "--dry-run");
    let at = base.iter().position(|a| a == "--harness").unwrap();
    base[at + 1] = "claude".into();
    base.extend(["--claude-path".into(), BIN.into(), "--login".into(), "require".into()]);
    let approval = lab.0.join("required-approval.json");
    let mut issue = base.clone();
    issue.extend([
        "--prompt".into(),
        "plain".into(),
        "authorize".into(),
        "--out".into(),
        approval.to_string_lossy().into_owned(),
    ]);
    assert_eq!(terminal(&lab, &issue, Some("yes\r"), false).0, 0);
    let authorization: Value = serde_json::from_slice(&std::fs::read(&approval).unwrap()).unwrap();
    let first_id = authorization["claims"]["installation_id"].as_str().unwrap();
    let mut apply = base.clone();
    apply.extend([
        "--authorization-file".into(),
        approval.to_string_lossy().into_owned(),
        "--non-interactive".into(),
        "--yes".into(),
        "--json".into(),
    ]);
    let output = lab.run(&apply);
    let result = json(&output);
    assert_eq!(result["exit_code"], 3, "{result}");
    assert!(
        result["needs_user"].as_array().unwrap().iter().any(|n| n["code"] == "harness_auth_runtime_unverified"),
        "required harness result: {}, stderr={}",
        redact_private(&result.to_string()),
        redact_private(&String::from_utf8_lossy(&output.stderr))
    );
    let before = snapshot(&lab.0);
    let observed = json(&lab.cmd(&["install", "--status", first_id, "--json"]));
    assert_eq!(observed["exit_code"], 3, "{observed}");
    assert!(snapshot(&lab.0) == before, "인증 unknown status가 설정/토큰을 만들지 않는다");
    let at = base.iter().position(|a| a == "--login").unwrap();
    base[at + 1] = "defer".into();
    base.extend(["--mode".into(), "repair".into()]);
    let approval = lab.0.join("deferred-approval.json");
    let mut issue = base.clone();
    issue.extend([
        "--prompt".into(),
        "plain".into(),
        "authorize".into(),
        "--out".into(),
        approval.to_string_lossy().into_owned(),
    ]);
    let (code, output) = terminal(&lab, &issue, Some("yes\r"), false);
    assert_eq!(code, 0, "{}", redact_private(&output));
    #[cfg(target_os = "macos")]
    if macos_snapshot::enabled() {
        let mut rest = output.as_str();
        for event in [
            "install_plain_read_returned",
            "install_approval_accepted",
            "install_approval_tty_rechecked",
            "install_approval_plan_rebuilt",
            "install_approval_preview_rechecked",
            "install_authorization_scope_rechecked",
            "install_authorization_authority_ready",
            "install_authorization_record_written",
            "install_authorization_output_synced",
        ] {
            rest = rest.split_once(event).unwrap_or_else(|| panic!("설치 승인 진단 사건 누락: {event}")).1;
        }
    }
    let authorization: Value = serde_json::from_slice(&std::fs::read(&approval).unwrap()).unwrap();
    let id = authorization["claims"]["installation_id"].as_str().unwrap();
    base.extend([
        "--authorization-file".into(),
        approval.to_string_lossy().into_owned(),
        "--non-interactive".into(),
        "--yes".into(),
        "--json".into(),
    ]);
    let result = json(&lab.run(&base));
    assert_eq!(result["exit_code"], 0, "{result}");
    assert_eq!(result["status"], "unchanged", "파일/서비스 문맥을 다시 만들지 않는 명시적 configured 목표다");
    assert!(
        result["checks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|check| check["name"] == "claude_login" && check["state"] == "not_requested")
    );
    let record: Value = serde_json::from_slice(
        &aaa_common::private_file::read(&lab.0.join("state/install/executions").join(format!("{id}.json")), 128 * 1024)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(record["files"], first_id, "인증 처리 선택만 바뀌면 같은 실제 파일 receipt를 재사용한다");
}

// POSIX fixture는 실제 PTY에서 DSR 응답 전에는 다음 승인 물음을 출력하지 않는다.
// Windows는 기존 install owner들이 실제 ConPTY 시작 질의로 같은 경계를 검증한다.
#[cfg(unix)]
#[test]
fn terminal_answers_cursor_query_before_application_prompt() {
    let mut command = CommandBuilder::new("/bin/sh");
    command.env_remove("ENV");
    command.env_remove("BASH_ENV");
    command.args([
        "-c",
        r#"stty -echo -icanon min 1; printf '\033[2J\033[Habc\033[6n'; reply=$(dd bs=1 count=6 2>/dev/null); [ "$reply" = "$(printf '\033[1;4R')" ] || exit 41; printf '정확히 yes: '; IFS= read -r answer; [ "$answer" = yes ]"#,
    ]);
    let (code, text) = drive_terminal(command, &[("정확히 yes", "yes\r")], |_, _| {});
    assert_eq!(code, 0, "{}", redact_private(&text));
}

#[cfg(unix)]
#[path = "terminal_lifecycle.rs"]
mod terminal_lifecycle;

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn console_stack_snapshot_records_the_owned_reader_without_private_values() {
    check_console_stack_snapshot(Path::new(BIN));
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn console_stack_snapshot_accepts_cargo_target_path_separators() {
    // CI의 Git Bash CARGO_TARGET_DIR 표기를 실기의 기본 Cargo 호출에서도 재현한다.
    let exe = Path::new(BIN);
    let alternate = exe.parent().unwrap().join(".").join(exe.file_name().unwrap());
    check_console_stack_snapshot(Path::new(&alternate.to_string_lossy().replace('\\', "/")));
}

#[cfg(all(windows, target_arch = "x86_64"))]
#[test]
fn console_stack_snapshot_rejects_a_different_image_with_typed_error() {
    // 이미지 검사보다 먼저 직계 자식 소유권을 확인한다. 자신은 자신의 자식이 아니다.
    assert_eq!(
        terminal_snapshot::capture(std::process::id(), Path::new(BIN)).unwrap_err(),
        "snapshot_helper_failed: exit=Some(1), phase=child_owner_mismatch, type=Rejected, os_code=Some(0)"
    );
    let lab = Lab::new();
    let args = authorize_args(&lab, &lab.0.join("diagnostic-approval.json"), true);
    // 이름이 같은 다른 위치의 파일도 소유한 CLI의 실행 파일로 인정하지 않는다.
    let wrong_exe = lab.0.join(Path::new(BIN).file_name().unwrap());
    let mut checked = false;
    let (code, text) = terminal_controlled(&lab, &args, &[("[console-read-call]", "yes\r")], false, |child, text| {
        if !checked && text.contains("[console-read-call]") {
            let error = terminal_snapshot::capture(child.process_id().unwrap(), &wrong_exe).unwrap_err();
            assert_eq!(
                error,
                "snapshot_helper_failed: exit=Some(1), phase=child_image_mismatch, type=Rejected, os_code=Some(0)"
            );
            checked = true;
        }
    });
    assert_eq!(code, 0, "{}", redact_private(&text));
    assert!(checked);
}

#[cfg(all(windows, target_arch = "x86_64"))]
fn check_console_stack_snapshot(expected_exe: &Path) {
    let lab = Lab::new();
    let approval = lab.0.join("diagnostic-approval.json");
    let args = authorize_args(&lab, &approval, true);
    let mut captured = None;
    let (code, text) = terminal_controlled(&lab, &args, &[("[console-read-call]", "yes\r")], false, |child, text| {
        if captured.is_none() && text.contains("[console-read-call]") {
            let snapshot = terminal_snapshot::capture(child.process_id().unwrap(), expected_exe).unwrap();
            let read_thread: u32 = text
                .rsplit("install_console_read_call thread_id=")
                .next()
                .unwrap()
                .chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
                .parse()
                .unwrap();
            assert!(snapshot.has_reader_stack(read_thread), "ReadConsoleW 대기 자식의 실제 frame: {snapshot:?}");
            assert!(snapshot.has_console_host_view(), "소유한 시스템 ConPTY 호스트의 상태: {snapshot:?}");
            assert!(snapshot.has_console_input_view(), "소유한 콘솔의 읽기 전용 입력 view: {snapshot:?}");
            let encoded = serde_json::to_string(&snapshot).unwrap();
            assert!(!encoded.contains(CANARY));
            assert!(!encoded.contains(&lab.0.to_string_lossy().to_string()));
            captured = Some(snapshot);
        }
    });
    assert_eq!(code, 0, "{}", redact_private(&text));
    assert!(captured.is_some());
    assert!(text.contains("install_console_observer_ready"), "{text}");
    assert!(text.contains("install_console_read_returned"), "{text}");
}

#[cfg(all(windows, target_arch = "x86_64"))]
pub(super) fn check_worker_stack_snapshot(child: &dyn portable_pty::Child, worker_pid: u32, lab: &Path) {
    let snapshot = terminal_snapshot::capture(child.process_id().unwrap(), Path::new(BIN)).unwrap();
    assert!(snapshot.has_child_stack(worker_pid), "소유한 detached worker의 실제 frame: {snapshot:?}");
    let encoded = serde_json::to_string(&snapshot).unwrap();
    assert!(!encoded.contains(CANARY));
    assert!(!encoded.contains(&lab.to_string_lossy().to_string()));
}
