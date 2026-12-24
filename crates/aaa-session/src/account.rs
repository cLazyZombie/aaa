//! 계정 pane의 인증 수명과 Codex refresh 중계. 비밀은 stdin에서만 받는다.
use aaa_proto::{AccountCredential, AccountRefresh, AccountRefreshed, SecretText};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};

pub struct BrokerRequest {
    pub request: AccountRefresh,
    pub reply: oneshot::Sender<AccountRefreshed>,
}
pub struct Prepared {
    pub env: Vec<(String, String)>,
    home: Option<PathBuf>,
    task: Option<tokio::task::JoinHandle<()>>,
}
impl Drop for Prepared {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        if let Some(home) = &self.home {
            aaa_common::diagnostic::ignored(
                std::fs::remove_file(home.join("auth.json")),
                "정리 실패가 본 작업의 결과를 덮지 않게 한다",
            );
        }
    }
}
pub async fn prepare(
    home: &Path,
    credential: AccountCredential,
    exe: &Path,
    tx: mpsc::Sender<BrokerRequest>,
    argv: &[String],
    env: &[(String, String)],
) -> Result<Prepared> {
    aaa_common::redact::remember_auth(&credential.harness, &credential.secret.0);
    let is_thread =
        aaa_proto::account_run_parts(&credential.run).is_some_and(|(_, task)| aaa_proto::valid_thread(task));
    if credential.harness == "claude" && (!is_thread || (argv.iter().any(|a| a == "--resume") && !home.exists())) {
        // 도입 전 로컬 홈에 남긴 대화의 재개는 원래 기록 홈을 유지한다.
        return Ok(Prepared {
            env: vec![("CLAUDE_CODE_OAUTH_TOKEN".into(), credential.secret.0)],
            home: None,
            task: None,
        });
    }
    let new_home = match home.symlink_metadata() {
        Ok(m) if m.file_type().is_symlink() => bail!("인증 홈은 symlink일 수 없다"),
        Ok(_) => false,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => return Err(e).context("인증 홈 확인 실패"),
    };
    aaa_common::util::ensure_private_dir(home)?;
    if new_home && is_thread {
        aaa_common::util::write_json(&home.join(crate::files::ACCOUNT_CACHE_OWNER), &credential.run)?;
    }
    // cwd를 먼저 대조한다. host의 허용 경로를 부모 repo나 다른 작업까지 넓히지 않는다.
    let trusted = credential
        .trust_cwd
        .as_deref()
        .map(|cwd| {
            let path = Path::new(cwd);
            anyhow::ensure!(path.is_absolute() && path.is_dir(), "신뢰할 작업 폴더가 없다");
            std::fs::canonicalize(path).context("신뢰할 작업 폴더 확인 실패")
        })
        .transpose()?;
    crate::user_files::refresh_rules(home, &credential.harness, env);
    if is_thread {
        crate::user_files::refresh_finish(home, &credential.harness, env);
    }
    match credential.harness.as_str() {
        "claude" => {
            let mut projects = serde_json::Map::new();
            if let Some(cwd) = trusted {
                #[cfg(windows)]
                let key = claude_windows_key(Path::new(credential.trust_cwd.as_deref().unwrap_or_default()), &cwd);
                #[cfg(not(windows))]
                let key = cwd.to_string_lossy().into_owned();
                projects.insert(key, serde_json::json!({"hasTrustDialogAccepted": true}));
            }
            // 로컬 .claude.json에는 인증도 있으므로 읽거나 복사하지 않는다. 이 실행의 전용 파일만 만든다.
            let path = home.join(".claude.json");
            anyhow::ensure!(
                !path
                    .symlink_metadata()
                    .inspect_err(|error| aaa_common::diagnostic::observe(error, "성공 여부만 쓰는 분기의 하위 오류"))
                    .is_ok_and(|m| m.file_type().is_symlink()),
                "격리 Claude 설정은 symlink일 수 없다"
            );
            let mut config = match std::fs::read(&path) {
                Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes).map_err(|source_error| {
                    aaa_common::diagnostic::context(source_error, anyhow::anyhow!("격리 Claude 설정 형식 오류"))
                })?,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
                Err(source_error) => {
                    return Err(aaa_common::diagnostic::context(
                        source_error,
                        anyhow::anyhow!("격리 Claude 설정 읽기 실패"),
                    ));
                }
            };
            let config = config.as_object_mut().context("격리 Claude 설정 형식 오류")?;
            // host에서 로그인한 토큰으로 시작한다. 빈 격리 홈에서 로그인 안내를 다시 열지 않는다.
            config.entry("hasCompletedOnboarding").or_insert(true.into());
            config.insert("projects".into(), projects.into());
            private(&path, &serde_json::to_vec(config)?)?;
            prepare_claude_bypass(home, argv)?;
            Ok(Prepared {
                env: vec![
                    ("CLAUDE_CODE_OAUTH_TOKEN".into(), credential.secret.0),
                    ("CLAUDE_CONFIG_DIR".into(), home.to_string_lossy().into_owned()),
                ],
                home: None,
                task: None,
            })
        }
        "codex" => {
            let home = home.to_path_buf();
            let mut out = Prepared { env: vec![], home: Some(home.clone()), task: None };
            private(&home.join("auth.json"), credential.secret.0.as_bytes())?;
            let notify = serde_json::to_string(&vec![
                exe.to_string_lossy().to_string(),
                "hook".into(),
                "--agent".into(),
                "codex".into(),
            ])?;
            let mut config = format!("cli_auth_credentials_store = \"file\"\nnotify = {notify}\n");
            if let Some(cwd) = trusted {
                // Codex의 cwd·신뢰 조회와 같은 표기다. Windows canonicalize의 \\?\ 접두가
                // 남으면 첫 실행 TUI가 cwd 기록을 못 찾고 본 저장소 신뢰·sandbox 설치를 묻는다.
                // dunce는 DOS로 바꿔도 뜻이 같은 경로만 줄인다(긴 경로·예약 이름은 보존).
                #[cfg(windows)]
                let cwd = dunce::simplified(&cwd);
                // JSON 문자열은 TOML basic string으로도 유효하다(따옴표·역슬래시를 escape).
                let key = serde_json::to_string(&cwd.to_string_lossy())?;
                config.push_str(&format!("\n[projects.{key}]\ntrust_level = \"trusted\"\n"));
            }
            // aaa 소유 실행 홈만 구성한다. 개인 홈의 설정·hook은 읽거나 복사하지 않는다(전역 규칙·finish 사본은 user_files).
            config.push_str("\n[features]\nhooks = true\n");
            private(&home.join("hooks.json"), &serde_json::to_vec_pretty(&aaa_common::codex_hooks::settings(exe))?)
                .context("계정 Codex hook 설정 쓰기 실패")?;
            // Codex가 보는 정규 절대 경로와 내용 해시로 aaa 소유 hook만 사전 신뢰한다.
            // 사용자·프로젝트의 다른 hook을 일괄 허용하는 실행 옵션은 쓰지 않는다.
            let canonical = std::fs::canonicalize(&home).context("계정 Codex hook 홈 확인 실패")?;
            #[cfg(windows)]
            let canonical = dunce::simplified(&canonical);
            let state = aaa_common::codex_hooks::trusted_state(exe, &canonical.join("hooks.json"));
            for (key, value) in state.as_object().unwrap() {
                config.push_str(&format!(
                    "\n[hooks.state.{}]\ntrusted_hash = {}\n",
                    serde_json::to_string(key)?,
                    value["trusted_hash"]
                ));
            }
            private(&home.join("config.toml"), config.as_bytes()).context("계정 Codex 기능 설정 쓰기 실패")?;
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            let token = hex::encode(rand::random::<[u8; 32]>());
            let url = format!("http://{}/{token}", listener.local_addr()?);
            aaa_common::redact::remember(&token);
            out.env = vec![
                ("CODEX_HOME".into(), home.to_string_lossy().to_string()),
                ("CODEX_REFRESH_TOKEN_URL_OVERRIDE".into(), url),
            ];
            let run = credential.run;
            let version = std::sync::Arc::new(tokio::sync::Mutex::new(credential.version));
            out.task = Some(tokio::spawn(async move {
                while let Ok((stream, _)) = listener
                    .accept()
                    .await
                    .inspect_err(|error| aaa_common::diagnostic::observe(error, "수신 루프 종료 원인"))
                {
                    let (tx, token, run, version) = (tx.clone(), token.clone(), run.clone(), version.clone());
                    tokio::spawn(async move {
                        aaa_common::diagnostic::ignored(
                            serve(stream, &token, run, version, tx).await,
                            "보조 작업 실패 뒤 기존 처리를 계속한다",
                        );
                    });
                }
            }));
            Ok(out)
        }
        _ => bail!("지원하지 않는 인증 harness"),
    }
}

/// Windows Claude가 신뢰를 찾는 키. canonicalize는 드라이브 글자를 대문자로 바꾸지만 Claude는 띄운 cwd의 대소문자를
/// 그대로 견준다. 링크(junction)를 거친 경로만 Claude처럼 실제 위치로 적는다. 어느 쪽이든 같은 폴더 하나다.
#[cfg(windows)]
fn claude_windows_key(cwd: &Path, canonical: &Path) -> String {
    let linked = cwd.ancestors().any(|p| {
        p.symlink_metadata()
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "성공 여부만 쓰는 분기의 하위 오류"))
            .is_ok_and(|m| m.file_type().is_symlink())
    });
    claude_key(&dunce::simplified(if linked { canonical } else { cwd }).to_string_lossy())
}

/// DOS 경로를 Claude의 `projects` 키 표기로 바꾼다: 구분자는 `/` 하나, 대소문자는 그대로.
#[cfg(any(windows, test))]
fn claude_key(path: &str) -> String {
    let parts: Vec<_> = path.split(['\\', '/']).filter(|part| !part.is_empty() && *part != ".").collect();
    let root = if path.starts_with(['\\', '/']) { "//" } else { "" };
    format!("{root}{}", parts.join("/"))
}

/// safety와 profile을 합친 실제 실행 인자만 본다. 로컬 설정·인증 홈은 읽지 않는다.
fn claude_bypass_requested(argv: &[String]) -> bool {
    let mut args = argv.iter().skip(1).map(String::as_str).take_while(|a| *a != "--");
    let mut mode = None;
    let mut bypass = false;
    while let Some(arg) = args.next() {
        match arg {
            "--dangerously-skip-permissions" | "--allow-dangerously-skip-permissions" => bypass = true,
            "--permission-mode" => mode = args.next(),
            _ => {
                if let Some(value) = arg.strip_prefix("--permission-mode=") {
                    mode = Some(value);
                }
            }
        }
    }
    bypass || mode == Some("bypassPermissions")
}

fn prepare_claude_bypass(home: &Path, argv: &[String]) -> Result<()> {
    let path = home.join("settings.json");
    anyhow::ensure!(
        !path
            .symlink_metadata()
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "성공 여부만 쓰는 분기의 하위 오류"))
            .is_ok_and(|m| m.file_type().is_symlink()),
        "격리 Claude 설정은 symlink일 수 없다"
    );
    let bypass = claude_bypass_requested(argv);
    let mut settings = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes).map_err(|source_error| {
            aaa_common::diagnostic::context(source_error, anyhow::anyhow!("격리 Claude 설정 형식 오류"))
        })?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && !bypass => return Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(source_error) => {
            return Err(aaa_common::diagnostic::context(source_error, anyhow::anyhow!("격리 Claude 설정 읽기 실패")));
        }
    };
    let settings = settings.as_object_mut().context("격리 Claude 설정 형식 오류")?;
    // Claude 2.1.304의 우회 경고 수락 키. 권한 모드·다른 안내 수락은 새로 정하지 않는다.
    if bypass {
        settings.insert("skipDangerousModePermissionPrompt".into(), true.into());
    } else if settings.remove("skipDangerousModePermissionPrompt").is_none() {
        return Ok(());
    }
    private(&path, &serde_json::to_vec(settings)?)
}

pub fn private(path: &Path, bytes: &[u8]) -> Result<()> {
    // 기존 auth 파일/symlink를 따라 쓰지 않고 새 파일로 교체한다.
    let dir = path.parent().context("인증 폴더가 없다")?;
    let tmp = dir.join(format!(".{}.tmp", aaa_common::util::new_id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    use std::io::Write;
    let result = (|| {
        let mut f = o.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result
        .as_ref()
        .inspect_err(|error| aaa_common::diagnostic::observe(*error, "성공 여부만 쓰는 분기의 하위 오류"))
        .is_err()
    {
        aaa_common::diagnostic::ignored(std::fs::remove_file(&tmp), "정리 실패가 본 작업의 결과를 덮지 않게 한다");
    }
    result.map_err(Into::into)
}
async fn serve(
    mut stream: tokio::net::TcpStream,
    token: &str,
    run: String,
    version: std::sync::Arc<tokio::sync::Mutex<u64>>,
    tx: mpsc::Sender<BrokerRequest>,
) -> Result<()> {
    // 작업의 refresh만 직렬화한다. PTY 작업 실행은 잠그지 않는다.
    let mut current = version.lock().await;
    let body = tokio::time::timeout(std::time::Duration::from_secs(10), read_http(&mut stream, token)).await??;
    let id = aaa_common::util::new_id();
    let request = AccountRefresh { run, session: String::new(), id, version: *current, request: SecretText(body) };
    let (reply, rx) = oneshot::channel();
    tx.send(BrokerRequest { request, reply })
        .await
        .map_err(|source_error| aaa_common::diagnostic::context(source_error, anyhow::anyhow!("인증 중계가 닫혔다")))?;
    let response = tokio::time::timeout(std::time::Duration::from_secs(20), rx).await;
    let (status, body) = match response {
        Ok(Ok(r)) if r.response.is_some() => {
            *current = r.version;
            let b = r.response.unwrap().0;
            aaa_common::redact::remember_auth("codex", &b);
            ("200 OK".to_string(), b)
        }
        Ok(Ok(r)) => failure_reply(r.status, r.code.as_deref()),
        // host가 답하지 않았다(연결 끊김·시한). Codex 화면에 「504 Gateway Timeout」으로 보인다
        _ => ("504 Gateway Timeout".into(), "{\"error\":\"aaa_host_unreachable\"}".into()),
    };
    stream.write_all(format!("HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len()).as_bytes()).await?;
    stream.write_all(body.as_bytes()).await?;
    stream.shutdown().await?;
    Ok(())
}
/// 갱신 실패 응답(t-1688). 제공자가 준 상태와 오류 코드를 그대로 돌려 Codex가 자기 안내(「refresh token 만료, 다시 로그인」 등)를
/// 고르게 한다. host가 제공자에 닿지 못했으면 502, aaa 안의 실패는 503이다. 오류 코드는 짧은 낱말만 싣는다(본문 없음)
fn failure_reply(status: Option<u16>, code: Option<&str>) -> (String, String) {
    let Some(status) = status.filter(|s| (400..=599).contains(s)) else {
        return ("503 Service Unavailable".into(), "{\"error\":\"credential_refresh_unavailable\"}".into());
    };
    let reason = match status {
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    };
    let code = code
        .filter(|c| {
            c.len() <= 64 && !c.is_empty() && c.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        })
        .unwrap_or("provider_error");
    (format!("{status} {reason}"), serde_json::json!({ "error": code }).to_string())
}

async fn read_http(stream: &mut tokio::net::TcpStream, token: &str) -> Result<String> {
    let mut buf = Vec::new();
    let mut chunk = [0; 4096];
    let split = loop {
        if let Some(at) = buf.windows(4).position(|v| v == b"\r\n\r\n") {
            break at;
        }
        if buf.len() > 16 * 1024 {
            bail!("인증 요청 머리 상한")
        }
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            bail!("인증 요청 끝")
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = std::str::from_utf8(&buf[..split])?;
    let mut lines = head.lines();
    if lines.next() != Some(&format!("POST /{token} HTTP/1.1")) {
        bail!("허용하지 않는 인증 요청")
    }
    let sizes: Vec<_> = lines
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .map(|(_, v)| v.trim().parse::<usize>())
        .collect();
    if sizes.len() != 1 {
        bail!("인증 요청 길이 오류")
    }
    let len = *sizes[0].as_ref().map_err(|source_error| {
        aaa_common::diagnostic::context(source_error.clone(), anyhow::anyhow!("인증 요청 길이 오류"))
    })?;
    if len > 128 * 1024 {
        bail!("인증 요청 본문 상한")
    }
    let end = split + 4 + len;
    while buf.len() < end {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            bail!("인증 요청 끝")
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    String::from_utf8(buf[split + 4..end].to_vec())
        .map_err(|source_error| aaa_common::diagnostic::context(source_error, anyhow::anyhow!("인증 요청 형식 오류")))
}

pub const AUTH_ENV: &[&str] = &[
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_REFRESH_TOKEN",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "CODEX_ACCESS_TOKEN",
    "CODEX_AUTH_IDENTITY_TOKEN",
    "CODEX_REFRESH_TOKEN_URL_OVERRIDE",
    "CODEX_SQLITE_HOME",
    "CLAUDE_CONFIG_DIR",
    "CODEX_HOME",
];

#[cfg(test)]
mod tests {
    use super::*;

    struct Lab(PathBuf);
    impl Lab {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("aaa-account-trust-{}", aaa_common::util::new_id()));
            std::fs::create_dir_all(&root).unwrap();
            Self(root)
        }
    }
    impl Drop for Lab {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    fn credential(cwd: Option<&Path>) -> AccountCredential {
        AccountCredential {
            run: "demo/t-0001".into(),
            account: "fixture".into(),
            harness: "claude".into(),
            version: 1,
            secret: SecretText(aaa_test_support::token("session-credential")),
            trust_cwd: cwd.map(|p| p.to_string_lossy().into_owned()),
            auth_generation: None,
        }
    }

    async fn prepare_fixture(
        home: &Path,
        auth: AccountCredential,
        exe: &Path,
        tx: mpsc::Sender<BrokerRequest>,
        argv: &[String],
    ) -> Result<Prepared> {
        let source = home.with_file_name("absent-user-config").to_string_lossy().into_owned();
        let env = [("CLAUDE_CONFIG_DIR".into(), source.clone()), ("CODEX_HOME".into(), source)];
        prepare(home, auth, exe, tx, argv, &env).await
    }

    // 필요: pane 화면이 갱신 실패 원인을 정확히 보이는 계약(t-1688). 제공자 상태·오류 코드는 그대로, 코드 꼴이 아니면 버리고,
    // aaa 안의 실패는 503이다.
    #[test]
    fn refresh_failures_keep_only_the_provider_status_and_code() {
        let reply = |s, c| failure_reply(s, c);
        assert_eq!(
            reply(Some(401), Some("refresh_token_expired")),
            ("401 Unauthorized".into(), r#"{"error":"refresh_token_expired"}"#.into())
        );
        assert_eq!(reply(Some(502), Some("aaa_provider_unreachable")).0, "502 Bad Gateway");
        assert_eq!(reply(Some(400), Some("bad code\"}")).1, r#"{"error":"provider_error"}"#);
        let unavailable =
            ("503 Service Unavailable".to_string(), r#"{"error":"credential_refresh_unavailable"}"#.to_string());
        assert_eq!(reply(None, None), unavailable);
        assert_eq!(reply(Some(200), None), unavailable);
    }

    // Codex coordinator도 격리 홈을 쓴다. 전역 규칙은 받고 finish는 thread만 받는다.
    #[tokio::test]
    async fn codex_coordinator_gets_global_rules_but_only_threads_get_finish() {
        let lab = Lab::new();
        let source = lab.0.join("local");
        std::fs::create_dir_all(source.join("skills/finish")).unwrap();
        std::fs::write(source.join("skills/finish/SKILL.md"), "finish").unwrap();
        std::fs::write(source.join("AGENTS.md"), "global rules").unwrap();
        let env = [("CODEX_HOME".to_string(), source.to_string_lossy().into_owned())];
        for (run, name, finish) in
            [("demo/c-01ARZ3NDEKTSV4RRFFQ69G5FAV", "coord", false), ("demo/t-0001", "thread", true)]
        {
            let home = lab.0.join(name);
            let mut auth = credential(None);
            (auth.run, auth.harness) = (run.into(), "codex".into());
            auth.secret = SecretText("{}".into());
            let (tx, _) = mpsc::channel(1);
            let prepared = prepare(&home, auth, Path::new("aaa"), tx, &["codex".into()], &env).await.unwrap();
            drop(prepared);
            assert_eq!(std::fs::read_to_string(home.join("AGENTS.md")).unwrap(), "global rules", "{run}");
            assert_eq!(home.join("skills/finish/SKILL.md").exists(), finish, "{run}");
        }
    }

    #[tokio::test]
    async fn codex_trust_uses_native_cwd_without_trusting_repository_or_neighbours() {
        let lab = Lab::new();
        let home = lab.0.join("codex-home");
        let cwd = lab.0.join("worktree with spaces and 한글");
        std::fs::create_dir_all(&cwd).unwrap();
        let canonical = cwd.canonicalize().unwrap();
        #[cfg(windows)]
        let native = canonical.to_str().unwrap().strip_prefix(r"\\?\").unwrap();
        #[cfg(not(windows))]
        let native = canonical.to_str().unwrap();
        let mut auth = credential(Some(&cwd));
        auth.harness = "codex".into();
        auth.secret =
            SecretText(serde_json::json!({"OPENAI_API_KEY":aaa_test_support::token("session-codex-key")}).to_string());
        let (tx, _) = mpsc::channel(1);
        let argv = ["codex".into(), "--dangerously-bypass-approvals-and-sandbox".into()];
        let prepared = prepare_fixture(&home, auth.clone(), Path::new("aaa"), tx.clone(), &argv).await.unwrap();
        let read =
            || toml::from_str::<toml::Value>(&std::fs::read_to_string(home.join("config.toml")).unwrap()).unwrap();
        let config = read();
        assert_eq!(config["features"]["hooks"].as_bool(), Some(true));
        let hooks =
            || serde_json::from_slice::<serde_json::Value>(&std::fs::read(home.join("hooks.json")).unwrap()).unwrap();
        let installed = hooks();
        let events = installed["hooks"].as_object().unwrap();
        assert_eq!(
            events.keys().map(String::as_str).collect::<Vec<_>>(),
            ["PostToolUse", "SessionStart", "UserPromptSubmit"]
        );
        assert_eq!(events["SessionStart"][0]["matcher"], "^(startup|resume|clear|compact|fork)$");
        for event in events.values() {
            let command = event[0]["hooks"][0]["command"].as_str().unwrap();
            assert!(command.contains(if cfg!(windows) { "-EncodedCommand " } else { "hook --agent codex" }));
        }
        let state = config["hooks"]["state"].as_table().unwrap();
        assert_eq!(state.len(), 3, "생성한 세 hook만 신뢰한다");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(home.join("hooks.json")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::create_dir(home.join("sessions")).unwrap();
        std::fs::write(home.join("sessions/history.jsonl"), "history").unwrap();
        let projects = config["projects"].as_table().unwrap();
        assert_eq!(projects.len(), 1, "부모 저장소·다른 worktree로 신뢰를 넓히지 않는다");
        assert_eq!(projects.get(native).map(|v| v["trust_level"].as_str()), Some(Some("trusted")));
        assert!(config.get("windows").is_none(), "YOLO 실행에 샌드박스 설치를 요청하지 않는다");
        drop(prepared);
        // 재시작도 같은 키를 쓰며 coordinator → user 변경 때 사전 신뢰를 없앤다.
        let prepared = prepare_fixture(&home, auth.clone(), Path::new("aaa"), tx.clone(), &argv).await.unwrap();
        assert_eq!(read(), config);
        assert_eq!(hooks(), installed);
        assert_eq!(std::fs::read_to_string(home.join("sessions/history.jsonl")).unwrap(), "history");
        drop(prepared);
        auth.trust_cwd = None;
        let _prepared = prepare_fixture(&home, auth, Path::new("new aaa"), tx, &argv).await.unwrap();
        assert!(read().get("projects").is_none());
        assert_eq!(read()["features"]["hooks"].as_bool(), Some(true));
        assert_ne!(hooks(), installed, "실행 파일 이동 때 옛 명령을 남기지 않는다");
        let renewed = read();
        let new_state = renewed["hooks"]["state"].as_table().unwrap();
        assert_eq!(new_state.keys().collect::<Vec<_>>(), state.keys().collect::<Vec<_>>());
        assert!(state.iter().all(|(key, value)| new_state[key] != *value), "명령이 바뀌면 신뢰 해시도 갱신한다");
        assert_eq!(std::fs::read_to_string(home.join("sessions/history.jsonl")).unwrap(), "history");
    }

    #[tokio::test]
    async fn codex_hook_write_failure_keeps_cause_and_removes_auth_before_launch() {
        let lab = Lab::new();
        let home = lab.0.join("codex-home");
        std::fs::create_dir_all(home.join("hooks.json")).unwrap();
        let mut auth = credential(None);
        auth.harness = "codex".into();
        let (tx, _) = mpsc::channel(1);
        let result = prepare_fixture(&home, auth, Path::new("aaa"), tx, &["codex".into()]).await;
        let error = match result {
            Ok(_) => panic!("hook 설치 실패를 무시했다"),
            Err(e) => e,
        };
        let cause = format!("{error:#}");
        assert!(cause.contains("계정 Codex hook 설정 쓰기 실패") && cause.contains("os error"), "{cause}");
        assert!(!home.join("auth.json").exists());
        assert!(!home.join("config.toml").exists());
        assert!(home.join("hooks.json").is_dir());
    }

    #[tokio::test]
    async fn isolated_claude_preserves_preferences_and_replaces_only_trust() {
        let lab = Lab::new();
        let home = lab.0.join("claude-home");
        let cwd = lab.0.join("folder with spaces and 한글");
        std::fs::create_dir_all(&cwd).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let config = home.join(".claude.json");
        std::fs::write(&config, r#"{"hasCompletedOnboarding":true,"theme":"dark","projects":{"/unrelated":{"hasTrustDialogAccepted":true}}}"#).unwrap();
        let (tx, _) = mpsc::channel(1);
        let out = prepare_fixture(&home, credential(Some(&cwd)), Path::new("aaa"), tx.clone(), &["claude".into()])
            .await
            .unwrap();
        assert!(out.env.iter().any(|(k, v)| k == "CLAUDE_CONFIG_DIR" && v == &home.to_string_lossy()));
        let read = || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&config).unwrap()).unwrap();
        let v = read();
        assert_eq!(v["theme"], "dark");
        assert_eq!(v["hasCompletedOnboarding"], true);
        let projects = v["projects"].as_object().unwrap();
        assert_eq!(projects.len(), 1);
        #[cfg(windows)]
        let key = cwd.to_str().unwrap().replace('\\', "/");
        #[cfg(not(windows))]
        let key = cwd.canonicalize().unwrap().to_str().unwrap().to_owned();
        assert_eq!(projects[&key]["hasTrustDialogAccepted"], true);
        prepare_fixture(&home, credential(None), Path::new("aaa"), tx, &["claude".into(), "--resume".into()])
            .await
            .unwrap();
        assert!(read()["projects"].as_object().unwrap().is_empty());
    }

    // 필요: Windows Claude는 키를 글자 그대로 견준다(t-3421 실측). 드라이브 대소문자가 다르면 신뢰 창이 다시 뜬다.
    #[test]
    fn claude_key_keeps_launch_spelling_with_forward_slashes() {
        for (path, key) in [
            (r"c:\work\demo\t-0001", "c:/work/demo/t-0001"),
            (r"C:\Work\demo\작업 폴더", "C:/Work/demo/작업 폴더"),
            (r"c:/work\demo\\t-0001\", "c:/work/demo/t-0001"),
            (r"\\server\share\t-0001", "//server/share/t-0001"),
            // dunce가 뜻이 달라 줄이지 않은 경로를 다른 폴더의 키로 바꾸지 않는다.
            (r"\\?\C:\work\demo.", "//?/C:/work/demo."),
        ] {
            assert_eq!(claude_key(path), key);
        }
    }

    #[cfg(windows)]
    #[test]
    fn claude_windows_key_follows_the_launch_drive_case_and_resolves_only_links() {
        let lab = Lab::new();
        let cwd = lab.0.join("Work").join("t-0001");
        std::fs::create_dir_all(&cwd).unwrap();
        let canonical = cwd.canonicalize().unwrap();
        let text = cwd.to_str().unwrap();
        for drive in [text[..1].to_ascii_lowercase(), text[..1].to_ascii_uppercase()] {
            let launched = format!("{drive}{}", &text[1..]);
            let key = launched.replace('\\', "/");
            assert_eq!(claude_windows_key(Path::new(&launched), &canonical), key);
            assert_eq!(claude_windows_key(Path::new(&format!(r"\\?\{launched}")), &canonical), key);
        }
        let junction = lab.0.join("link");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&junction)
            .arg(lab.0.join("Work"))
            .status()
            .unwrap();
        assert!(made.success());
        let real = dunce::simplified(&canonical).to_str().unwrap().replace('\\', "/");
        assert_eq!(claude_windows_key(&junction.join("t-0001"), &canonical), real);
        std::fs::remove_dir(junction).unwrap();
    }

    #[tokio::test]
    async fn legacy_claude_resume_keeps_its_original_home() {
        let lab = Lab::new();
        let home = lab.0.join("absent-claude-home");
        let (tx, _) = mpsc::channel(1);
        let out = prepare_fixture(&home, credential(None), Path::new("aaa"), tx, &["claude".into(), "--resume".into()])
            .await
            .unwrap();
        assert_eq!(out.env.len(), 1);
        assert_eq!(out.env[0].0, "CLAUDE_CODE_OAUTH_TOKEN");
        assert!(!home.exists());
    }

    #[test]
    fn bypass_consent_follows_explicit_launch_flags() {
        for (args, expected) in [
            (vec!["--dangerously-skip-permissions"], true),
            (vec!["--allow-dangerously-skip-permissions"], true),
            (vec!["--permission-mode", "bypassPermissions"], true),
            (vec!["--permission-mode=bypassPermissions"], true),
            (vec![], false),
            (vec!["--permission-mode", "auto"], false),
            (vec!["--permission-mode=default"], false),
            (vec!["--permission-mode", "bypassPermissions", "--permission-mode", "plan"], false),
            (vec!["--", "--dangerously-skip-permissions"], false),
            (vec!["explain --dangerously-skip-permissions"], false),
        ] {
            let argv = std::iter::once("claude").chain(args).map(str::to_owned).collect::<Vec<_>>();
            assert_eq!(claude_bypass_requested(&argv), expected, "{argv:?}");
        }
    }

    #[tokio::test]
    async fn isolated_bypass_consent_is_minimal_and_revoked_without_bypass() {
        let lab = Lab::new();
        let home = lab.0.join("claude-home");
        let (tx, _) = mpsc::channel(1);
        let argv = ["claude".into(), "--dangerously-skip-permissions".into()];
        let out = prepare_fixture(&home, credential(None), Path::new("aaa"), tx.clone(), &argv).await.unwrap();
        let read =
            |name| serde_json::from_slice::<serde_json::Value>(&std::fs::read(home.join(name)).unwrap()).unwrap();
        assert_eq!(read(".claude.json"), serde_json::json!({"hasCompletedOnboarding":true,"projects":{}}));
        assert_eq!(read("settings.json"), serde_json::json!({"skipDangerousModePermissionPrompt":true}));
        assert_eq!(out.env.iter().filter(|(k, _)| k == "CLAUDE_CODE_OAUTH_TOKEN").count(), 1);
        for entry in std::fs::read_dir(&home).unwrap() {
            let bytes = std::fs::read(entry.unwrap().path()).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains(&aaa_test_support::token("session-credential")));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(home.join("settings.json")).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::write(home.join("settings.json"), r#"{"skipDangerousModePermissionPrompt":false,"theme":"dark"}"#)
            .unwrap();
        prepare_fixture(&home, credential(None), Path::new("aaa"), tx.clone(), &argv).await.unwrap();
        assert_eq!(read("settings.json"), serde_json::json!({"skipDangerousModePermissionPrompt":true,"theme":"dark"}));
        prepare_fixture(&home, credential(None), Path::new("aaa"), tx, &["claude".into(), "--resume".into()])
            .await
            .unwrap();
        assert_eq!(read("settings.json"), serde_json::json!({"theme":"dark"}));
    }

    #[test]
    fn normal_launch_does_not_create_settings_and_invalid_settings_are_rejected() {
        let lab = Lab::new();
        let argv = ["claude".into()];
        prepare_claude_bypass(&lab.0, &argv).unwrap();
        assert!(!lab.0.join("settings.json").exists());
        for bytes in ["fake-secret-invalid-json", "[]"] {
            std::fs::write(lab.0.join("settings.json"), bytes).unwrap();
            let error = prepare_claude_bypass(&lab.0, &argv).unwrap_err().to_string();
            assert!(!error.contains("fake-secret"));
            assert_eq!(std::fs::read_to_string(lab.0.join("settings.json")).unwrap(), bytes);
        }
    }

    #[cfg(unix)]
    #[test]
    fn bypass_settings_symlink_preserves_its_target() {
        let lab = Lab::new();
        let target = lab.0.join("other.json");
        // 대상이 유효한 설정이어야 symlink 검사가 없을 때 읽기·교체가 성공해 이 시험이 실패한다.
        std::fs::write(&target, br#"{"theme":"dark"}"#).unwrap();
        let link = lab.0.join("settings.json");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let error = prepare_claude_bypass(&lab.0, &["claude".into(), "--dangerously-skip-permissions".into()])
            .unwrap_err()
            .to_string();
        assert!(error.contains("symlink"), "{error}");
        assert_eq!(std::fs::read_link(&link).unwrap(), target);
        assert_eq!(std::fs::read(&target).unwrap(), br#"{"theme":"dark"}"#);
    }
}
