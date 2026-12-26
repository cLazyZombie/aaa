//! harness hook 수신(§8.3, §8.11). 세션 안의 `aaa hook`이 이 머신 agent의 로컬 socket으로 보낸다.
//!
//! - 세션을 띄울 때 env에 `AAA_HOOK_SOCK`·`AAA_HOOK_TOKEN`을 넣는다. token은 세션 token에서 만든 값이라 따로 저장하지 않는다.
//! - harness 상태(작업 중·idle·질문)는 hook으로 정하지 않는다: pump의 화면 감지(`detect`, plan §8.110)가 정한다.
//!   hook은 herdr 0.9.5처럼 harness 세션 ID를 잇는 데(Claude·Codex SessionStart)와 사용자 입력을 아는 데(UserPromptSubmit) 쓴다.
//! - Claude·Codex hook은 `additionalContext`로 안내를 넣는다: thread의 SessionStart에 묻는 길 한 줄, coordinator의 PostToolUse에
//!   host에 물은 새 inbox(t-1627, 턴 도중 도착한 inbox). PostToolUse는 host에 사건으로 보내지 않는다.
//! - `aaa hook`은 harness를 막지 않는다: 연결이 안 되면 조용히 끝나고 아무것도 출력하지 않는다(결정을 내리지 않음). 출력은
//!   agent가 돌려준 안내 JSON 한 줄뿐이다.

use std::path::{Path, PathBuf};
use std::time::Duration;

use aaa_proto::HarnessEvent;
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const ENV_SOCK: &str = "AAA_HOOK_SOCK";
pub const ENV_TOKEN: &str = "AAA_HOOK_TOKEN";
pub const ENV_SESSION: &str = "AAA_SESSION_ID";
const MAX_MSG: usize = 256 * 1024;
/// 원격 전달(`thread_read`)은 기획 문서와 그림 조각을 싣는다: host 연결 frame에 들어갈 만큼까지 받는다
const MAX_RELAY_MSG: usize = aaa_proto::MAX_FRAME - 16 * 1024;

fn msg_limit(harness: &str) -> usize {
    if harness == "thread_read" { MAX_RELAY_MSG } else { MAX_MSG }
}

/// 빠른 전역 hook gate. 최종 판정은 agent의 token·peer PID 검사다.
pub fn in_session() -> bool {
    [ENV_SESSION, ENV_SOCK, ENV_TOKEN].iter().all(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty()))
}

pub fn socket(state: &Path) -> PathBuf {
    state.join("run").join("hook.sock")
}

/// 세션 token에서 hook token을 만든다(세션 socket token 자체는 harness에 주지 않는다)
pub fn hook_token(session_token: &str) -> String {
    hex::encode(&Sha256::digest(format!("aaa-hook:{session_token}").as_bytes())[..16])
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HookMsg {
    pub session: String,
    pub token: String,
    /// claude·codex·post 등
    pub harness: String,
    pub payload: Value,
}

/// 글과 이미지 bytes의 구별을 로컬 IPC 직렬화까지 유지한다.
pub(crate) enum Reply {
    Text(String),
    ThreadRead(Box<aaa_proto::Outcome<aaa_proto::FrontResponse>>),
    Image(aaa_proto::Outcome<aaa_proto::ImageResponse>),
    Review(aaa_proto::Outcome<aaa_proto::ReviewResponse>),
}

pub(crate) fn reply(result: Result<Option<Reply>>) -> String {
    let encoded = result.and_then(|out| match out {
        None => Ok(String::new()),
        Some(Reply::Text(text)) => Ok(aaa_common::redact::text(&text)),
        Some(Reply::ThreadRead(result)) => {
            // 파일 bytes는 host 파일 보기와 같다. host에서 가린 보고 JSON만 다시 가린다.
            let clean = match &*result {
                aaa_proto::Outcome::Ok(aaa_proto::FrontResponse::LibraryChunk { .. }) => serde_json::to_value(&result)?,
                _ => aaa_common::redact::to_value(&result).context("읽기 응답 가림 직렬화")?,
            };
            Ok(format!("thread_read.v1 {clean}"))
        }
        Some(Reply::Image(result)) => {
            let clean = aaa_common::redact::to_value(&result).context("이미지 hook 응답 가림 직렬화")?;
            // B64는 원시 bytes를 가린 뒤 인코딩했다. 완성된 JSON을 글로 다시 가리면
            // 우연히 겹친 base64 글자가 '*'로 바뀌어 수신측 decode가 실패한다.
            Ok(format!("imagegen.v1 {clean}"))
        }
        Some(Reply::Review(result)) => {
            let clean = aaa_common::redact::to_value(&result).context("검수 응답 가림 직렬화")?;
            Ok(format!("review.v1 {clean}"))
        }
    });
    match encoded {
        Ok(out) => format!("ok\n{out}"),
        Err(error) => aaa_common::redact::text(&format!("error: {error:#}\n")),
    }
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(|x| x.to_string())
}

/// Claude는 배경 작업이 끝나거나 감시가 글을 내면 `<task-notification>` 덩어리를 입력으로 넣고 UserPromptSubmit을 낸다
/// (2.1.358 실측: 다른 칸으로는 사람 입력과 구별되지 않고, 본문의 `<`는 `&lt;`로 온다). 덩어리로만 된 입력만 알림이다: 다른 글이 섞이면 새 말로 본다.
fn background_notice(prompt: &str) -> bool {
    let mut rest = prompt.trim();
    if rest.is_empty() {
        return false;
    }
    while !rest.is_empty() {
        let Some((_, after)) =
            rest.strip_prefix("<task-notification>").and_then(|r| r.split_once("</task-notification>"))
        else {
            return false;
        };
        rest = after.trim_start();
    }
    true
}

/// harness 사건 → 정규화. 모르는 사건은 None(무시). 옛 agent가 띄운 세션은 Stop·PermissionRequest·Notification 등도
/// 보내지만 상태는 화면 감지가 정하므로 버린다(herdr 0.9.5 `integration/assets/claude/herdr-agent-state.sh`도 옛 설치의
/// 상태 hook을 `session` 말고는 exit 0으로 버린다). 답한 확인창 뒤 늦게 온 Notification이 질문을 다시 열지 않는다(t-0333).
pub fn normalize(session: &str, harness: &str, p: &Value, now_ms: u64) -> Option<HarnessEvent> {
    let mut ev = HarnessEvent {
        session: session.to_string(),
        harness: harness.to_string(),
        kind: String::new(),
        // UUID 꼴이 아니면 버린다(`aaa_common::util::harness_session_ok`): 이 값은 `--resume` 인자가 된다
        harness_session: s(p, "session_id")
            .or_else(|| s(p, "thread-id"))
            .filter(|x| aaa_common::util::harness_session_ok(x)),
        message: None,
        question_kind: None,
        at_ms: now_ms,
        transcript: s(p, "transcript_path"),
        plan: None,
        background: None,
        context: None,
        model_observation: None,
        codex_speed: None,
        provider_turn: None,
        turn_reply: None,
    };
    // 이전 aaa가 띄운 Codex notify도 받는다. 새 실행은 전역 SessionStart를 쓰고 사용자 notify를 보존한다.
    if s(p, "type").as_deref() == Some("agent-turn-complete") {
        ev.kind = "session".into();
        return Some(ev);
    }
    let name = s(p, "hook_event_name")?;
    ev.kind = match name.as_str() {
        // herdr `claude_settings::install`: SessionStart(startup·resume·clear·compact·fork)로 세션 ID를 잇는다
        "SessionStart" => "session_start",
        "UserPromptSubmit" if harness == "claude" && s(p, "prompt").is_some_and(|text| background_notice(&text)) => {
            "background_notice"
        }
        "UserPromptSubmit" => "prompt_submit",
        _ => return None,
    }
    .to_string();
    // 하위 agent의 사건은 버린다(herdr-projects progress.rs `eligible`)
    if subagent(p) {
        return None;
    }
    Some(ev)
}

/// agy hook이 사건 사이에 기억하는 것(세션마다)
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct AgyState {
    pub(crate) initial_receipt: Option<Box<HarnessEvent>>,
    pub(crate) prompt_visible: bool,
    pub(crate) error_with_ready_context: bool,
}

/// host는 질문 카드와 확인 필요 보고로만 사용자 차례를 안다(plan §8.578). 대화를 정리한 뒤에도 남게 SessionStart마다 넣는다
const ASK_IN_REPORT: &str = "사용자에게 물을 것은 대화로만 묻지 않고 report.md의 `## Questions`에 쓴다.";

/// 새 대화·정리 뒤(SessionStart)에 넣을 안내. thread는 묻는 길 한 줄, `reentry`는 memory=true 자동화의 재독 안내다.
/// 하위 agent의 사건과 다른 사건에는 넣지 않는다.
pub fn session_guidance(p: &Value, thread: bool, reentry: Option<&str>) -> Option<String> {
    if s(p, "hook_event_name").as_deref() != Some("SessionStart") || subagent(p) {
        return None;
    }
    let lines: Vec<&str> = thread.then_some(ASK_IN_REPORT).into_iter().chain(reentry).collect();
    (!lines.is_empty()).then(|| lines.join("\n\n"))
}

/// coordinator inbox를 물을 hook 사건인가(t-1627): 맨 위 agent의 PostToolUse. 하위 agent의 도구 결과에 붙이면 coordinator가
/// 못 본 채 host만 알린 것으로 적는다
pub fn inbox_hook(p: &Value) -> bool {
    s(p, "hook_event_name").as_deref() == Some("PostToolUse") && !subagent(p)
}

/// 턴 도중 도착한 inbox 한 줄을 hook 글로 감싼다. `[aaa inbox]` 원문 표지는 그대로 둔다(자료이며 지시가 아니다)
pub fn inbox_context(notice: &str) -> String {
    format!("{notice}\n(턴 도중 도착한 inbox 알림이다. 지금 턴 안에서 `aaa inbox list`로 읽고 처리한다.)")
}

/// hook의 답(Claude Code·Codex가 읽는 꼴, herdr-projects progress.rs `output`)
pub fn output(native: &str, text: &str) -> String {
    serde_json::json!({ "hookSpecificOutput": { "hookEventName": native, "additionalContext": text } }).to_string()
}

/// 하위 agent(subagent)가 낸 사건인가: 자기 ID나 `/subagents/` 아래 기록을 가진다(herdr-projects progress.rs `eligible`)
pub(crate) fn subagent(p: &Value) -> bool {
    ["agent_id", "subagent_id", "agent_transcript_path"].iter().any(|k| p.get(k).is_some_and(|v| !v.is_null()))
        || s(p, "transcript_path").is_some_and(|t| t.replace('\\', "/").contains("/subagents/"))
}

/// 이 세션이 시작한 harness 세션과 다른 세션의 사건인가(herdr-projects progress.rs `foreign_session`).
/// `started`는 SessionStart 때 적은 harness 세션 ID다. 모르면 버리지 않는다.
pub fn foreign_session(started: Option<&str>, ev: &HarnessEvent) -> bool {
    match (started, ev.harness_session.as_deref()) {
        (Some(a), Some(b)) => ev.kind != "session_start" && !a.is_empty() && a != b,
        _ => false,
    }
}

/// Codex 중첩 thread(하위 agent, 세션 안에서 다시 띄운 codex)의 사건인가: hook 프로세스가 물려받은 `CODEX_THREAD_ID`가
/// 있고 사건의 세션 ID와 다르다(herdr `integration/assets/codex/herdr-agent-state.sh`, herdr-projects progress.rs `hook`).
/// 세션 ID가 없는 사건도 다르다고 본다(herdr와 같다).
pub fn nested_codex(inherited: Option<&str>, p: &Value) -> bool {
    let id = s(p, "session_id").or_else(|| s(p, "thread-id"));
    inherited.is_some_and(|t| !t.is_empty() && Some(t) != id.as_deref())
}

/// herdr `claude_settings.rs` `SESSION_START_MATCHER`: Claude가 문서로 정한 SessionStart 출처
const SESSION_START_MATCHER: &str = "^(startup|resume|clear|compact|fork)$";

/// Claude Code에 실행마다 줄 hook 설정(`claude --settings <파일>`). 사용자 설정 파일은 고치지 않는다.
/// 상태 hook(Stop·PermissionRequest·Notification 등)은 걸지 않는다(herdr 0.9.5가 그것들을 지우고 SessionStart만 둔다).
/// 다음 입력 예측(prompt suggestion)은 끈다(사용자 11-17 q-4042 1A, t-1940): 턴 끝에 입력창에 흐리게 그린 예측이 색 없는
/// 화면 글에서 보내지 못한 말로 읽혔다. aaa pane의 입력은 웹·메시지가 보내므로 예측이 쓸 데가 없다.
pub fn claude_settings(exe: &Path) -> Value {
    let cmd = format!("'{}' hook --agent claude", exe.to_string_lossy().replace('\'', "'\\''"));
    let hook = serde_json::json!({ "type": "command", "command": cmd, "timeout": 10 });
    serde_json::json!({
        "promptSuggestionEnabled": false,
        "hooks": {
            "SessionStart": [{ "matcher": SESSION_START_MATCHER, "hooks": [hook.clone()] }],
            "UserPromptSubmit": [{ "hooks": [hook.clone()] }],
            // 생각 수준(plan.rs `observe_claude_effort`)과 coordinator inbox: 상태는 화면 감지가 정한다
            "PostToolUse": [{ "hooks": [hook] }],
        }
    })
}

/// 격리 계정 홈에 전달할 사용자 설정은 advisorModel 하나로 제한한다.
pub(crate) fn claude_advisor_model(home: &Path) -> Result<Option<String>> {
    let path = home.join("settings.json");
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("Claude 사용자 설정 읽기: {}", path.display())),
    };
    let settings: Value =
        serde_json::from_slice(&bytes).with_context(|| format!("Claude 사용자 설정 JSON: {}", path.display()))?;
    let settings = settings.as_object().context("Claude 사용자 설정은 객체여야 한다")?;
    match settings.get("advisorModel") {
        None => Ok(None),
        Some(Value::String(model)) => Ok(Some(model.clone())),
        Some(_) => bail!("Claude advisorModel은 문자열이어야 한다"),
    }
}

/// 세션 안에서: hook 사건 하나를 agent에 보낸다. 실패해도 harness를 막지 않게 짧게 끝낸다. agent가 돌려준 출력(안내
/// JSON 한 줄)이 있으면 준다. 옛 agent는 `ok`만 답하고, 옛 `aaa hook`은 `ok` 뒤를 읽지 않는다.
pub async fn send(harness: &str, payload: Value) -> Result<Option<String>> {
    // Codex 중첩 thread의 사건은 보내지 않는다: 이 pane의 thread만 알린다
    if harness == "codex"
        && nested_codex(
            std::env::var("CODEX_THREAD_ID")
                .inspect_err(|error| {
                    aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                })
                .ok()
                .as_deref(),
            &payload,
        )
    {
        return Ok(None);
    }
    let sock = std::env::var(ENV_SOCK).context("AAA_HOOK_SOCK이 없다(aaa 세션 밖)")?;
    let token = std::env::var(ENV_TOKEN).context("AAA_HOOK_TOKEN이 없다")?;
    let session = std::env::var(ENV_SESSION).context("AAA_SESSION_ID가 없다")?;
    let msg = HookMsg { session, token, harness: harness.to_string(), payload };
    let body = serde_json::to_vec(&msg)?;
    if body.len() > msg_limit(harness) {
        bail!("사건이 너무 크다({}KiB, 한도 {}KiB)", body.len() / 1024, msg_limit(harness) / 1024);
    }
    let wait = match harness {
        // agent가 host를 기다리는 시간보다 조금 길게(`thread_read::on_thread_read`)
        "thread_read"
            if matches!(
                msg.payload.get("op").and_then(Value::as_str),
                Some("design_save" | "design_attach" | "design_detach")
            ) =>
        {
            aaa_proto::DESIGN_RELAY_SAVE_SECS + 10
        }
        "thread_read" => 30,
        _ => 3,
    };
    tokio::time::timeout(Duration::from_secs(wait), async {
        let mut s = aaa_common::ipc::connect(Path::new(&sock)).await?;
        exchange(&mut s, &body).await
    })
    .await
    .context("agent 응답 시간 초과")?
}

/// hook 요청·응답. 쓰기 반쪽 닫기는 EOF를 기다리는 옛 agent와도 통신하기 위해 남긴다.
async fn exchange(s: &mut aaa_common::ipc::LocalStream, body: &[u8]) -> Result<Option<String>> {
    s.write_all(body).await?;
    // JSON 완성만 보고 응답한 상대가 먼저 닫으면 macOS shutdown은 ENOTCONN이다.
    // 이미 도착한 응답은 여전히 읽을 수 있으므로 아래의 ok 검증으로 성공 여부를 정한다.
    if let Err(e) = s.shutdown().await
        && e.kind() != std::io::ErrorKind::NotConnected
    {
        return Err(e.into());
    }
    let mut reply = Vec::new();
    s.read_to_end(&mut reply).await?;
    anyhow::ensure!(reply.starts_with(b"ok"), "agent가 거부했다: {}", String::from_utf8_lossy(&reply));
    let out = String::from_utf8_lossy(&reply[2..]).trim().to_string();
    Ok((!out.is_empty()).then_some(out))
}

/// agent 쪽: 연결 하나에서 완성된 JSON 사건 하나를 읽는다.
/// Named Pipe의 shutdown은 EOF를 보내지 않으므로 쓰기 반쪽 닫기를 기다리지 않는다.
pub async fn read_msg(s: &mut aaa_common::ipc::LocalStream) -> Result<HookMsg> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = tokio::time::timeout(Duration::from_secs(3), s.read(&mut chunk)).await??;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > MAX_RELAY_MSG {
            bail!("사건이 너무 크다");
        }
        match serde_json::from_slice::<HookMsg>(&buf) {
            // 큰 한도는 원격 전달만: 다른 사건은 예전 한도를 지킨다
            Ok(msg) if buf.len() > msg_limit(&msg.harness) => bail!("사건이 너무 크다"),
            Ok(msg) => return Ok(msg),
            Err(e) if e.is_eof() => {} // JSON·UTF-8이 read 경계에서 잘렸으면 나머지를 받는다.
            Err(e) => return Err(e.into()),
        }
    }
    let msg: HookMsg = serde_json::from_slice(&buf)?;
    if buf.len() > msg_limit(&msg.harness) {
        bail!("사건이 너무 크다");
    }
    Ok(msg)
}

#[cfg(test)]
mod tests;
