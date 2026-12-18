//! Codex app-server를 격리 홈에서 열고 host 금고의 access token으로 한 turn만 실행한다.
use super::{INSTRUCTIONS, PART_MAX, Runner, Timeline, command, controlled, provider_error, result, schema};
use aaa_common::{child_process::TokioCommandExt as _, util};
use aaa_proto::{ReviewAuth, ReviewResult, ReviewRun, ReviewStage};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{path::Path, process::Stdio};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout};

const PROVIDER: &str = "aaa-review";
/// app-server 출력 한 줄 상한(메모리 보호). userMessage 사건이 입력 글을 JSON으로 다시 싣는다: 한 바이트가 많아야
/// `\u00XX` 6바이트이고(한글은 그대로라 실측 1.02배), 입력은 조각 하나와 짧은 안내다.
const RPC_LINE_MAX: usize = PART_MAX * 6 + 64 * 1024;
const CONFIG: &str = r#"
model_provider = "aaa-review"
cli_auth_credentials_store = "file"
forced_login_method = "chatgpt"
web_search = "disabled"
project_doc_max_bytes = 0
[model_providers.aaa-review]
name = "OpenAI"
wire_api = "responses"
requires_openai_auth = true
supports_websockets = true
request_max_retries = 0
stream_max_retries = 0
[analytics]
enabled = false
[skills.bundled]
enabled = false
[features]
shell_tool = false
unified_exec = false
hooks = false
codex_hooks = false
plugin_hooks = false
plugins = false
apps = false
image_generation = false
multi_agent = false
multi_agent_v2 = false
multi_agent_v2_dynamic_tools = false
collab = false
enable_fanout = false
js_repl = false
code_mode = false
browser_use = false
computer_use = false
view_image = false
memories = false
tool_suggest = false
daemon_auto_start = false
remote_control = false
recommended_plugins = false
"#;

pub(super) async fn run(
    runner: &mut Runner,
    tree: &Path,
    home: &Path,
    exe: &Path,
    request: &ReviewRun,
    input: &str,
) -> Result<ReviewResult> {
    let ReviewAuth::Codex { access_token, account_id, plan } = &request.auth else {
        bail!("Codex 검수 인증 형식 오류");
    };
    util::write_private(&home.join("config.toml"), CONFIG.as_bytes()).context("Codex 검수 설정 쓰기")?;
    let mut child = command(exe, home, home)?
        .env("CODEX_HOME", home)
        .args(["app-server", "--stdio", "--strict-config"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn_guarded()
        .context("Codex 검수 실행기 시작 실패")?;
    runner.timeline.advance(ReviewStage::SetupSession);
    let mut rpc = Rpc {
        input: child.stdin.take().context("Codex 검수 입력 pipe 없음")?,
        output: BufReader::new(child.stdout.take().context("Codex 검수 출력 pipe 없음")?),
    };
    let mut cancel = runner.cancel.clone();
    let remaining = runner.remaining();
    let Runner { timeline, used, output_received, .. } = runner;
    let exchange = async {
        rpc.request(
            1,
            "initialize",
            json!({
                "clientInfo":{"name":"aaa-review","version":env!("CARGO_PKG_VERSION")},
                "capabilities":{"experimentalApi":true},
            }),
        )
        .await?;
        rpc.send(json!({"method":"initialized","params":{}})).await?;
        let login = rpc.request(2, "account/login/start", json!({
            "type":"chatgptAuthTokens","accessToken":access_token.0,"chatgptAccountId":account_id.0,"chatgptPlanType":plan,
        })).await?;
        ensure!(login["type"] == "chatgptAuthTokens", "Codex 검수에서 host 계정 인증을 확인하지 못했다");
        let thread = rpc
            .request(
                3,
                "thread/start",
                json!({
                    "model": request.model, "cwd": tree, "ephemeral": true,
                    "approvalPolicy": "never", "sandbox": "read-only", "baseInstructions": INSTRUCTIONS,
                }),
            )
            .await?;
        ensure!(
            thread["model"] == request.model && thread["modelProvider"] == PROVIDER,
            "Codex가 지정한 검수 모델·제공자를 유지하지 않았다"
        );
        let model = thread["model"].as_str().context("Codex 검수 모델 응답 없음")?.to_string();
        let thread = thread.pointer("/thread/id").and_then(Value::as_str).context("Codex 검수 thread 응답 없음")?;
        timeline.advance(ReviewStage::SendInput);
        *used = true;
        rpc.send(json!({"id":4,"method":"turn/start","params":{
            "threadId": thread, "model": model,
            "effort": (!request.effort.is_empty()).then_some(&request.effort),
            "outputSchema": schema(), "input": [{"type":"text","text":input}],
        }}))
        .await?;
        timeline.advance(ReviewStage::WaitOutput);
        let turn = rpc.response(4, "turn/start").await?;
        let turn = turn.pointer("/turn/id").and_then(Value::as_str).context("Codex 검수 turn 응답 없음")?;
        rpc.finish(thread, turn, model, timeline, output_received).await
    };
    let answer = controlled(&mut cancel, remaining, exchange).await;
    drop(rpc);
    runner.reap(&mut child, &answer).await?;
    answer
}

struct Rpc {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
}

impl Rpc {
    async fn send(&mut self, msg: Value) -> Result<()> {
        let mut bytes = serde_json::to_vec(&msg)?;
        bytes.push(b'\n');
        self.input.write_all(&bytes).await.context("Codex 검수 RPC 전송 실패")
    }

    async fn next(&mut self) -> Result<Value> {
        let mut line = Vec::new();
        loop {
            let bytes = self.output.fill_buf().await.context("Codex 검수 RPC 수신 실패")?;
            ensure!(!bytes.is_empty(), "Codex 검수 실행기와 연결이 끝났다");
            let count = bytes.iter().position(|b| *b == b'\n').map_or(bytes.len(), |i| i + 1);
            ensure!(line.len() + count <= RPC_LINE_MAX, "Codex 검수 RPC 출력 한 줄이 {RPC_LINE_MAX}바이트를 넘었다");
            line.extend_from_slice(&bytes[..count]);
            self.output.consume(count);
            if line.ends_with(b"\n") {
                return serde_json::from_slice(&line).context("Codex 검수 RPC JSON 해독");
            }
        }
    }

    fn check(v: &Value) -> Result<()> {
        match v["method"].as_str() {
            Some("account/chatgptAuthTokens/refresh") => bail!("Codex 검수의 지정 계정 인증 만료·거부"),
            Some("model/rerouted") => bail!("Codex가 지정한 검수 모델을 변경했다"),
            Some("error") if v["params"]["willRetry"] != true => {
                bail!("Codex 검수 실패 · {}", provider_error(&v["params"]["error"]["message"].to_string()));
            }
            Some(_) if v["id"].is_number() || v["id"].is_string() => bail!("Codex 검수에 도구 실행·승인 요청이 왔다"),
            _ => Ok(()),
        }
    }

    async fn request(&mut self, id: u64, method: &str, params: Value) -> Result<Value> {
        self.send(json!({"id":id,"method":method,"params":params})).await?;
        self.response(id, method).await
    }

    async fn response(&mut self, id: u64, method: &str) -> Result<Value> {
        loop {
            let mut msg = self.next().await?;
            Self::check(&msg)?;
            if msg["id"] == id {
                ensure!(
                    msg["error"].is_null(),
                    "Codex 검수 {method} 실패 · {}",
                    provider_error(&msg["error"]["message"].to_string())
                );
                return Ok(msg["result"].take());
            }
        }
    }

    async fn finish(
        &mut self,
        thread: &str,
        turn: &str,
        model: String,
        timeline: &mut Timeline,
        output_received: &mut bool,
    ) -> Result<ReviewResult> {
        let mut output = None;
        loop {
            let msg = self.next().await?;
            Self::check(&msg)?;
            let params = &msg["params"];
            if params["threadId"].as_str() != Some(thread) {
                continue;
            }
            match msg["method"].as_str() {
                Some("item/agentMessage/delta") if params["turnId"].as_str() == Some(turn) => {
                    *output_received |= params["delta"].as_str().is_some_and(|delta| !delta.is_empty());
                }
                Some("item/completed") if params["turnId"].as_str() == Some(turn) => {
                    let item = &params["item"];
                    if item["type"] == "agentMessage" {
                        let text = item["text"].as_str();
                        *output_received |= text.is_some_and(|text| !text.is_empty());
                        if item["phase"] != "commentary" {
                            if text.is_some() {
                                timeline.advance(ReviewStage::FinishTurn);
                            }
                            output = text.map(str::to_owned);
                        }
                    }
                }
                Some("turn/completed") if params["turn"]["id"].as_str() == Some(turn) => {
                    ensure!(
                        params["turn"]["status"] == "completed",
                        "Codex 검수 완료 실패 · {}",
                        provider_error(&params["turn"]["error"]["message"].to_string())
                    );
                    let payload = output.context("Codex 검수 결과가 없다")?;
                    return result(model, serde_json::from_str(&payload).context("Codex finding JSON 해독")?);
                }
                _ => {}
            }
        }
    }
}
