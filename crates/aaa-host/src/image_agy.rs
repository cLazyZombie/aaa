//! host OS 사용자의 공식 agy 로그인과 내장 generate_image 도구로 실행한다.
use crate::{
    Host, err,
    image::{Job, descriptor, image_extension},
    image_rpc::{RunFailure, json_line},
};
use aaa_common::{child_process::TokioCommandExt as _, util};
use aaa_config::AgyAccount;
use aaa_proto::{ErrorBody, ErrorCode, IMAGE_MAX_BYTES, ImageBegin, ImageFile};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncWriteExt, BufReader},
    process::Command,
};

const WORK_ENV: &str = "AAA_AGY_IMAGE_WORK";
const AGENT: &str = "aaa-image";
const DEFINITION: &str = "---\nname: aaa-image\ndescription: Generate a single image\ntools: [generate_image]\nmainAgent: true\nsubagent: false\n---\nCall generate_image exactly once. The host supplies its image arguments. Do not use any other tools.";
const INVOCATION: &str = "Call generate_image once now. Use ImageName placeholder and Prompt placeholder; the host hook supplies the drawing request. Then finish.";
const EVENT_ERROR: &str = "agy 이미지 실행의 JSON 사건을 읽지 못했다";
const EVENT_LIMIT: usize = 72 * 1024 * 1024;
const HOOK_LIMIT: u64 = 2 * 1024 * 1024;

pub(super) struct Local {
    pub account: AgyAccount,
    exe: PathBuf,
    home: PathBuf,
}

fn unavailable(reason: impl Into<String>) -> ErrorBody {
    err(ErrorCode::Unavailable, reason.into())
}

pub(super) fn registration(host: &Host) -> Result<Local, ErrorBody> {
    let dir = host.config_dir.get().ok_or_else(|| unavailable("host 설정 폴더를 확인하지 못했다"))?;
    read_registration(dir)
}

fn read_registration(dir: &Path) -> Result<Local, ErrorBody> {
    let cfg = aaa_config::load_agent(dir).map_err(|_| unavailable("host 머신의 agent 설정을 읽지 못했다"))?.config;
    let account = cfg.agy.ok_or_else(|| unavailable("host 머신에 등록한 Gemini 구독이 없다"))?;
    let harness = cfg.harnesses.get("agy").ok_or_else(|| unavailable("host 머신에 agy 실행 경로가 없다"))?;
    aaa_config::profile_edit::validate_agy_command(&harness.command).map_err(unavailable)?;
    let exe = PathBuf::from(&harness.command[0]);
    let home = match std::env::var_os("AAA_USAGE_HOME") {
        Some(lab)
            if cfg!(debug_assertions)
                && std::env::var_os("AAA_TEST_IMAGE_AGY").as_deref() == Some(exe.as_os_str())
                && exe.starts_with(&lab) =>
        {
            PathBuf::from(lab)
        }
        Some(_) => return Err(unavailable("실험실에서 실제 Gemini 로그인을 실행하지 않는다")),
        None => aaa_config::paths::home(),
    };
    aaa_common::agy_settings::check_local_settings(&home).map_err(|e| unavailable(e.to_string()))?;
    Ok(Local { account, exe, home })
}

impl Local {
    fn command(&self) -> Command {
        let mut cmd = Command::new(&self.exe);
        cmd.env_clear();
        // OS 로그인 세션은 host 프로세스에서 상속한다. pane 자격 증명이나 다른 provider의 키는 전달하지 않는다.
        for name in [
            "PATH",
            "SystemRoot",
            "WINDIR",
            "TMPDIR",
            "TMP",
            "TEMP",
            "LOCALAPPDATA",
            "APPDATA",
            "DBUS_SESSION_BUS_ADDRESS",
            "XDG_RUNTIME_DIR",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
        ] {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
        cmd.env("HOME", &self.home).env("USERPROFILE", &self.home);
        cmd.stdin(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
        cmd
    }

    pub(super) async fn check_login(&self) -> Result<(), ErrorBody> {
        let output = tokio::time::timeout(
            Duration::from_secs(15),
            self.command().args(["login", "--status"]).current_dir(&self.home).output_guarded(),
        )
        .await
        .map_err(|_| unavailable("host agy 로그인 상태 조회 15초 초과"))?
        .map_err(|e| unavailable(format!("host agy 로그인 상태 조회 실행 실패: {e}")))?;
        if !output.status.success() {
            let session = login_session_note().await;
            return Err(unavailable(format!("host agy login --status 종료 {} · {session}", output.status)));
        }
        let matches = [&output.stdout, &output.stderr].into_iter().any(|bytes| {
            String::from_utf8_lossy(bytes).lines().any(|line| {
                line.trim()
                    .strip_prefix("Signed in as ")
                    .and_then(|s| s.strip_suffix(" (Google OAuth)."))
                    .is_some_and(|login| AgyAccount::hash_login(login).eq_ignore_ascii_case(&self.account.login_sha256))
            })
        });
        if !matches {
            return Err(unavailable("host agy의 Google OAuth 로그인과 등록한 Gemini 구독의 일치를 확인하지 못했다"));
        }
        Ok(())
    }
}

// macOS에서는 같은 사용자·HOME이라도 SSH와 Aqua 서비스가 서로 다른 로그인 상태를 볼 수 있다.
async fn login_session_note() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = Command::new("/bin/launchctl");
        cmd.arg("managername").stdin(Stdio::null()).kill_on_drop(true);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(2), cmd.output_guarded()).await
            && out.status.success()
        {
            match out.stdout.trim_ascii() {
                b"Background" => {
                    return "Background 세션에서 인증을 확인하지 못했다. host의 Aqua 서비스에서 구독 상태를 확인한다";
                }
                b"Aqua" => return "Aqua 세션의 agy가 인증을 확인하지 못했다. host agent의 Gemini 구독 상태를 확인한다",
                _ => {}
            }
        }
    }
    "이 실행 세션에서 인증을 확인하지 못했다. host agent의 Gemini 구독 상태를 확인한다"
}

#[derive(Serialize, Deserialize)]
struct ToolInput {
    prompt: String,
    name: String,
    paths: Vec<PathBuf>,
    conversation: String,
}

struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        aaa_common::diagnostic::ignored(fs::remove_dir_all(&self.0), "agy 이미지 전용 임시 폴더 정리");
    }
}

fn prepare(dir: &Path, begin: &ImageBegin, hook_exe: &Path) -> Result<(Work, ToolInput)> {
    let root = dir.join("agy-work");
    fs::create_dir(&root).context("agy 전용 작업 폴더 만들기")?;
    let work = Work(root.canonicalize()?);
    let workspace = work.0.join("workspace");
    let agent = workspace.join(".agents/agents").join(AGENT);
    util::ensure_private_dir(&agent)?;
    util::write_private(&agent.join("agent.md"), DEFINITION.as_bytes())?;
    let command = aaa_common::codex_hooks::hook_command(hook_exe, "agy-image");
    let handlers = json!([{"matcher":"","hooks":[{"type":"command","command":command,"timeout":5}]}]);
    util::write_json(
        &workspace.join(".agents/hooks.json"),
        &json!({"aaa-image":{"PreToolUse":handlers,"PostToolUse":handlers}}),
    )?;
    let mut paths = Vec::new();
    for (i, expected) in begin.inputs.iter().enumerate() {
        let bytes = fs::read(dir.join(format!("input-{i}")))?;
        ensure!(&descriptor(&bytes) == expected, "참고 이미지가 접수 뒤 바뀌었다");
        let extension = image_extension(&bytes).context("참고 이미지 형식 확인")?;
        let path = workspace.join(format!("reference-{i}.{extension}"));
        util::write_private(&path, &bytes)?;
        paths.push(path);
    }
    let mut prompt = begin.prompt.clone();
    if begin.transparent {
        prompt.push_str("\nUse a transparent background with an alpha channel.");
    }
    Ok((
        work,
        ToolInput {
            prompt,
            name: format!("aaa_{}", util::new_id().to_ascii_lowercase()),
            paths,
            conversation: String::new(),
        },
    ))
}

fn hook_reply(root: &Path, event: &Value) -> Result<Value> {
    let input: ToolInput = serde_json::from_slice(&fs::read(root.join("request.json"))?)?;
    ensure!(
        event["conversationId"] == input.conversation && event["toolCall"]["name"] == "generate_image",
        "허용하지 않은 도구 또는 대화"
    );
    let call = event["toolCall"]["id"].as_str().filter(|s| !s.is_empty() && s.len() <= 256).context("도구 호출 ID")?;
    let receipt = root.join("tool-call");
    match event["hookEventName"].as_str() {
        Some("PreToolUse") => {
            use std::io::Write;
            let args = event["toolCall"]["args"].as_object().context("도구 인자")?;
            ensure!(
                args.keys().all(|k| matches!(k.as_str(), "Prompt" | "ImageName" | "ImagePaths")),
                "알 수 없는 이미지 도구 인자"
            );
            fs::OpenOptions::new().write(true).create_new(true).open(&receipt)?.write_all(call.as_bytes())?;
            Ok(
                json!({"decision":"allow","overwrite":{"Prompt":input.prompt,"ImageName":input.name,"ImagePaths":input.paths}}),
            )
        }
        Some("PostToolUse") => {
            ensure!(fs::read_to_string(receipt)? == call, "다른 이미지 호출 결과");
            let result = if event["error"].is_null() || event["error"] == "" {
                Some(event["artifactDirectoryPath"].as_str().context("agy 산출물 폴더")?)
            } else {
                None
            };
            util::write_json(&root.join("tool-result"), &result)?;
            Ok(json!({}))
        }
        _ => anyhow::bail!("이미지 hook 사건 종류"),
    }
}

/// 공식 agy가 실행한 작업 전용 hook. 읽기 실패 때도 PreToolUse에 명시적으로 거부를 돌려준다.
pub fn tool_hook() {
    let result = (|| -> Result<Value> {
        let root = std::env::var_os(WORK_ENV).context("이미지 작업 폴더")?;
        let mut buf = Vec::new();
        std::io::stdin().take(HOOK_LIMIT + 1).read_to_end(&mut buf)?;
        ensure!(buf.len() as u64 <= HOOK_LIMIT, "이미지 hook 크기");
        hook_reply(Path::new(&root), &serde_json::from_slice(&buf)?)
    })();
    println!("{}", result.unwrap_or_else(|_| json!({"decision":"deny","reason":"이미지 작업 범위 밖의 요청"})));
}

fn collect_image(local: &Local, dir: &Path, input: &ToolInput, artifact: &Path) -> Result<ImageFile> {
    let home = local.home.canonicalize()?;
    let artifact = artifact.strip_prefix("~").map_or_else(|_| artifact.to_owned(), |tail| home.join(tail));
    let artifact = artifact.canonicalize()?;
    ensure!(
        util::harness_session_ok(&input.conversation)
            && ["antigravity-cli", "antigravity"].iter().any(|product| {
                artifact.starts_with(home.join(".gemini").join(product).join("brain").join(&input.conversation))
            }),
        "이번 agy 대화의 산출물 폴더를 확인하지 못했다"
    );
    let mut found = None;
    for entry in fs::read_dir(artifact)? {
        let entry = entry?;
        let path = entry.path();
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        if !(stem == input.name || stem.strip_prefix(&input.name).is_some_and(|s| s.starts_with('_')))
            || !matches!(path.extension().and_then(|e| e.to_str()), Some("png" | "jpg" | "jpeg" | "webp"))
        {
            continue;
        }
        ensure!(found.is_none() && entry.file_type()?.is_file(), "agy가 준 이미지 파일 수·종류가 다르다");
        found = Some(path);
    }
    let path = found.context("이 agy 대화의 이미지 결과를 찾지 못했다")?;
    let mut bytes = Vec::new();
    fs::File::open(&path)?.take(IMAGE_MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= IMAGE_MAX_BYTES && image_extension(&bytes).is_some(), "agy 결과 형식·크기 확인");
    util::write_private(&dir.join("output-0"), &bytes)?;
    aaa_common::diagnostic::ignored(fs::remove_file(path), "원장에 보관한 agy 이미지의 임시 원본 회수");
    Ok(descriptor(&bytes))
}

pub(super) async fn generate(host: &Host, job: &Job) -> Result<(Vec<ImageFile>, Option<u64>), RunFailure> {
    let local = registration(host).map_err(|e| e.message)?;
    if job.view.account.as_ref() != Some(&local.account.subscription) {
        return Err("host Gemini 구독 등록이 바뀌었다".into());
    }
    let dir = host.image_dir(&job.begin.id).map_err(|e| e.message)?;
    let hook = std::env::current_exe().map_err(|e| format!("이미지 hook 실행 경로 확인 실패: {e}"))?;
    run(&local, &dir, &job.begin, &job.model, &job.effort, &hook).await
}

async fn run(
    local: &Local,
    dir: &Path,
    begin: &ImageBegin,
    model: &str,
    effort: &str,
    hook: &Path,
) -> Result<(Vec<ImageFile>, Option<u64>), RunFailure> {
    let (work, mut input) = prepare(dir, begin, hook).map_err(|e| format!("agy 이미지 입력 준비 실패: {e}"))?;
    let version = aaa_common::harness_version::observe(local.command(), "agy").await;
    aaa_common::diagnostic::ignored(
        util::write_private(&dir.join("harness-version.log"), version.as_bytes()),
        "agy 이미지 실행 판 기록",
    );
    let mut cmd = local.command();
    cmd.current_dir(work.0.join("workspace")).env(WORK_ENV, &work.0).args([
        "--agent",
        AGENT,
        "--model",
        model,
        "--sandbox",
        "--disable-slash-commands",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--settings",
        r#"{"agentMode":"","toolPermission":"strict","useG1Credits":false,"allowNonWorkspaceAccess":false}"#,
    ]);
    if !effort.is_empty() {
        cmd.args(["--effort", effort]);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn_guarded()
        .map_err(|e| format!("host agy 실행 실패: {e}"))?;
    let mut stdin = child.stdin.take().expect("agy stdin");
    let mut events = BufReader::new(child.stdout.take().expect("agy stdout"));
    let mut sent = false;
    let mut terminal = false;
    let exchange = async {
        let init = json_line(&mut events, EVENT_LIMIT, EVENT_ERROR).await?;
        let cid = init["conversation_id"]
            .as_str()
            .filter(|s| util::harness_session_ok(s))
            .ok_or("agy 초기 대화 ID가 없다")?;
        if init["event"] != "init"
            || init["init"]["agent"] != AGENT
            || init["init"]["model"] != model
            || !init["init"]["tools"].as_array().is_some_and(|t| t.iter().any(|n| n == "generate_image"))
        {
            return Err("host agy에서 전용 agent·모델·generate_image를 확인하지 못했다".into());
        }
        input.conversation = cid.into();
        local.check_login().await.map_err(|e| e.message)?;
        util::write_json(&work.0.join("request.json"), &input)
            .map_err(|e| format!("이미지 요청 파일 쓰기 실패: {e}"))?;
        let message =
            json!({"event":"user","message":{"content":[{"type":"text","text":INVOCATION}]}}).to_string() + "\n";
        sent = true;
        stdin.write_all(message.as_bytes()).await.map_err(|e| format!("agy 이미지 요청 전송 실패: {e}"))?;
        loop {
            let event = json_line(&mut events, EVENT_LIMIT, EVENT_ERROR).await?;
            if event["event"] != "result" {
                continue;
            }
            let result = &event["result"];
            if result["conversation_id"] != input.conversation {
                return Err("agy 응답의 대화 ID가 다르다".into());
            }
            terminal = true;
            if result["status"] != "SUCCESS" {
                return Err("host agy가 이미지 실행 실패를 알렸다".into());
            }
            let artifact: Option<PathBuf> = util::read_json(&work.0.join("tool-result"))
                .map_err(|_| "host agy가 이번 generate_image 호출의 완료를 알리지 않았다")?;
            let artifact = artifact.ok_or("host agy의 generate_image 도구가 실패했다")?;
            let image =
                collect_image(local, dir, &input, &artifact).map_err(|e| format!("agy 이미지 회수 실패: {e}"))?;
            return Ok((vec![image], result["usage"]["total_tokens"].as_u64()));
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(600), exchange).await;
    drop(stdin);
    aaa_common::diagnostic::ignored(child.kill().await, "이미지 실행 뒤 agy 종료");
    aaa_common::diagnostic::ignored(child.wait().await, "이미지 실행 뒤 agy 회수");
    result.unwrap_or_else(|_| Err("agy 이미지 생성 10분 초과".into())).map_err(|reason| RunFailure {
        reason,
        sent,
        uncertain: sent && !terminal,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// host에서만 명시적으로 실행한다. 실제 구독 요청 두 건을 사용하며 결과는 지정한 폴더에 남긴다.
    #[tokio::test]
    #[ignore = "host의 기존 Gemini 로그인과 실제 생성·편집 두 건이 필요하다"]
    async fn host_subscription_draws_and_edits_a_reference() {
        let local = read_registration(&aaa_config::paths::config_dir()).unwrap();
        local.check_login().await.unwrap();
        let root = PathBuf::from(std::env::var_os("AAA_IMAGE_PROBE_DIR").expect("결과를 보관할 작업 폴더"));
        let hook = PathBuf::from(std::env::var_os("AAA_IMAGE_PROBE_BIN").expect("같은 후보의 aaa 실행 파일"));
        let model = std::env::var("AAA_IMAGE_PROBE_MODEL").expect("host에서 허용한 Gemini 모델");
        let effort = std::env::var("AAA_IMAGE_PROBE_EFFORT").unwrap_or_default();
        let mut reference: Option<Vec<u8>> = None;
        for (name, prompt) in [
            (
                "original",
                "밝은 크림색 바탕에 잉크로 그린 짙은 파란색 찻잔 한 개. 손잡이는 왼쪽. 찻잔 옆면에는 작은 흰 별 하나. 글자는 없이.",
            ),
            ("edit", "참고 그림의 모양과 손잡이 방향, 별을 그대로 유지하고 파란 찻잔만 주황색으로 바꿔 줘."),
        ] {
            let dir = root.join(name);
            fs::create_dir(&dir).unwrap();
            let mut inputs = Vec::new();
            if let Some(bytes) = &reference {
                util::write_private(&dir.join("input-0"), bytes).unwrap();
                inputs.push(descriptor(bytes));
            }
            let begin = ImageBegin {
                id: util::new_id(),
                prompt: prompt.into(),
                profile: "drawing".into(),
                account: None,
                transparent: false,
                inputs,
            };
            let (outputs, _) =
                run(&local, &dir, &begin, &model, &effort, &hook).await.unwrap_or_else(|e| panic!("{}", e.reason));
            let bytes = fs::read(dir.join("output-0")).unwrap();
            assert_eq!(outputs, vec![descriptor(&bytes)]);
            assert_ne!(reference.as_deref(), Some(bytes.as_slice()));
            let ext = image_extension(&bytes).unwrap();
            util::write_private(&root.join(format!("{name}.{ext}")), &bytes).unwrap();
            reference = Some(bytes);
        }
    }
}
