//! owner: 실제 CLI→host→로컬/원격 agent→session→PTY의 인증 전달·회전·비노출 계약.
//! 기존 K0는 전달 비밀·PTY 가림·refresh를 다루지 않는다. 임의 sleep·운영 인증은 쓰지 않는다.
use super::secret_k0::{canary, hits, needles, sha};
use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

const HARNESS: &str = r#"#!/usr/bin/env python3
import sys
if sys.argv[1:]==['--version']:
    print('development harness build');sys.exit(7)
import os,json,pathlib,socket,urllib.request,urllib.error,hashlib,base64,stat,subprocess,datetime
# ConPTY처럼 첫 출력은 커서 질의뿐이며 답을 받기 전에는 다음 출력을 만들지 않는다.
import termios,tty,select
saved=termios.tcgetattr(0)
tty.setraw(0)
os.write(1,b'\x1b[6n')
reply=b''
while not reply.endswith(b'R'):
    assert select.select([0],[],[],5)[0], 'first cursor reply blocked by authentication redactor'
    reply+=os.read(0,1)
assert reply==b'\x1b[1;1R', 'wrong initial cursor position'
termios.tcsetattr(0,termios.TCSANOW,saved)
root=pathlib.Path(os.environ['ACCOUNT_PROOF'])
tid=os.environ['AAA_THREAD']
kind=os.environ['ACCOUNT_KIND']
def digest(s): return hashlib.sha256(s.encode()).hexdigest()
def gate(phase,proof):
    h,p=os.environ['ACCOUNT_GATE'].split(':')
    s=socket.create_connection((h,int(p)),timeout=30)
    s.sendall((json.dumps(dict(tid=tid,phase=phase,**proof))+'\n').encode())
    return s
def emit(secret):
    # chunk·ANSI·접힌 줄·base64가 출력 경계를 넘는다. 실제 비밀은 아니다.
    for i,c in enumerate(secret):
        os.write(1,('\x1b[31m'+c+'\x1b[0m').encode())
        if i%11==10: os.write(1,b'\r\n')
    print('\n'+base64.b64encode(secret.encode()).decode(),flush=True)
    p=subprocess.run([os.environ['ACCOUNT_AAA'],'post','coordinator','--data','--topic','account-canary','--title','fake auth','--body-file','-'],input=secret.encode(),stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
    os.write(1,p.stdout)
if kind=='claude':
    token=os.environ.get('CLAUDE_CODE_OAUTH_TOKEN')
    s=gate(0,dict(token=digest(token) if token else None,home=None))
    assert s.recv(1)==b'1'
    if token: emit(token)
    s.close()
    s=gate(1,dict(token=digest(token) if token else None,home=None))
    assert s.recv(1)==b'X'
    if token: raise RuntimeError('fake crash '+token)
    sys.exit(0)
home=pathlib.Path(os.environ['CODEX_HOME'])
auth=json.loads((home/'auth.json').read_text())
assert stat.S_IMODE(home.stat().st_mode)==0o700
assert stat.S_IMODE((home/'auth.json').stat().st_mode)==0o600
assert 'cli_auth_credentials_store = "file"' in (home/'config.toml').read_text()
assert os.environ.get('CLAUDE_CODE_OAUTH_TOKEN') is None
url=os.environ['CODEX_REFRESH_TOKEN_URL_OVERRIDE']
sid='019a4c5e-1f2b-7c3d-8e4f-'+hashlib.sha256(tid.encode()).hexdigest()[:12]
hook_sid=sid.replace('019a4c5e','019a4c5f')
roll=home/'sessions'/'2026'/'01'/'01'/('rollout-test-'+sid+'.jsonl')
if 'resume' in sys.argv:
    assert roll.exists(), 'resume history missing'
    assert 'account-history' in roll.read_text()
    try:
        urllib.request.urlopen(urllib.request.Request(url,data=json.dumps(dict(grant_type='refresh_token')).encode()),timeout=25)
        raise AssertionError('expired refresh accepted')
    except urllib.error.HTTPError as e:
        # 제공자 거부는 상태·오류 코드 그대로 돌려받아 Codex가 재로그인 안내를 고른다(t-1688)
        assert e.code==401 and json.load(e)=={'error':'refresh_token_reused'}
    subprocess.run([os.environ['ACCOUNT_AAA'],'hook','--agent','codex',json.dumps({'type':'agent-turn-complete','thread-id':hook_sid})],check=True,stdout=subprocess.PIPE)
    s=gate(3,dict(token=digest(auth['tokens']['access_token']),refresh=digest(auth['tokens']['refresh_token']),home=str(home)))
    assert s.recv(1)==b'X'
    sys.exit(0)
roll.parent.mkdir(parents=True,exist_ok=True)
meta=dict(type='session_meta',payload=dict(id=sid,session_id=sid,cwd=os.getcwd(),source='cli',timestamp=datetime.datetime.now(datetime.timezone.utc).isoformat(timespec='milliseconds').replace('+00:00','Z')))
roll.write_text(json.dumps(meta)+'\n'+json.dumps(dict(type='response_item',payload=dict(type='message',role='assistant',content=[dict(type='output_text',text='account-history')])) )+'\n')
# 실제 0.163.0에서 관측한 SessionStart ID와 rollout ID의 불일치. 로컬·TLS 원격 모두 같은 조회를 쓴다.
subprocess.run([os.environ['ACCOUNT_AAA'],'hook','--agent','codex',json.dumps({'type':'agent-turn-complete','thread-id':hook_sid})],check=True,stdout=subprocess.PIPE)

s=gate(0,dict(token=digest(auth['tokens']['access_token']),home=str(home)))
assert s.recv(1)==b'1'
s.close()
for phase in [1,2]:
    body=json.dumps(dict(grant_type='refresh_token',client_id='app_EMoamEEZ73f0CkXaXp7hrann',refresh_token=auth['tokens']['refresh_token'])).encode()
    request=urllib.request.Request(url,data=body,headers={'Content-Type':'application/json'})
    with urllib.request.urlopen(request,timeout=25) as r: refreshed=json.load(r)
    auth['tokens'].update(refreshed)
    tmp=home/'fake-auth.tmp'
    tmp.write_text(json.dumps(auth));tmp.chmod(0o600);tmp.replace(home/'auth.json')
    emit(auth['tokens']['access_token'])
    emit(auth['tokens']['refresh_token'])
    print('account-phase-complete',flush=True)
    s=gate(phase,dict(token=digest(auth['tokens']['access_token']),refresh=digest(auth['tokens']['refresh_token']),home=str(home)))
    assert s.recv(1)==(b'2' if phase==1 else b'X')
    s.close()
"#;

pub(super) struct Upstream {
    pub(super) addr: String,
    stop: Arc<AtomicBool>,
    pub(super) calls: Arc<AtomicUsize>,
    join: Option<std::thread::JoinHandle<()>>,
}
impl Upstream {
    pub(super) fn new(tokens: Vec<(String, String)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let calls = Arc::new(AtomicUsize::new(0));
        let (s, c) = (stop.clone(), calls.clone());
        let join = std::thread::spawn(move || {
            while let Ok((mut stream, _)) = listener.accept() {
                if s.load(Ordering::SeqCst) {
                    break;
                }
                stream.set_read_timeout(Some(T)).unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with("POST /oauth/token "));
                let mut size = 0;
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        size = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; size];
                reader.read_exact(&mut body).unwrap();
                let request: Value = serde_json::from_slice(&body).unwrap();
                let n = c.fetch_add(1, Ordering::SeqCst);
                // 회전한 token을 재사용하면 거부하는 독립 제공자 모델이다.
                let valid = n + 1 < tokens.len() && request["refresh_token"].as_str() == Some(&tokens[n].1);
                let (status, body) = if valid {
                    (
                        "200 OK",
                        if n == 1 {
                            serde_json::json!({"access_token":tokens[n+1].0,"refresh_token":null}).to_string()
                        } else {
                            serde_json::json!({"access_token":tokens[n+1].0,"refresh_token":tokens[n+1].1}).to_string()
                        },
                    )
                } else {
                    ("401 Unauthorized", "{\"error\":\"refresh_token_reused\"}".to_string())
                };
                write!(stream,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            }
        });
        Self { addr, stop, calls, join: Some(join) }
    }
}
impl Drop for Upstream {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // 깨우기 연결이 거부되면(예: 제한된 환경) accept 스레드가 끝나지 않으므로 무한 대기를 피한다.
        if TcpStream::connect(&self.addr).is_ok()
            && let Some(j) = self.join.take()
        {
            if std::thread::panicking() {
                let _ = j.join();
            } else {
                j.join().unwrap();
            }
        }
    }
}

struct Gate(TcpListener);
impl Gate {
    fn new() -> Self {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        Self(l)
    }
    fn address(&self) -> String {
        self.0.local_addr().unwrap().to_string()
    }
    fn take(&self, n: usize, phase: u64) -> Vec<(TcpStream, Value)> {
        (0..n)
            .map(|_| {
                let (stream, _) = wait_for("가짜 harness 사건", T, || self.0.accept().ok());
                // BSD는 listener의 비차단 모드를 accepted socket에도 물려준다.
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(T)).unwrap();
                let mut line = String::new();
                let bytes = BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).unwrap();
                assert_ne!(bytes, 0, "가짜 harness 사건 전 EOF: phase={phase}, peer={:?}", stream.peer_addr());
                let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| {
                    // 잘못된 첫 바이트와 EOF를 구별한다. fixture 밖 입력일 수 있으므로 본문 전체는 남기지 않는다.
                    panic!(
                        "가짜 harness JSON 오류: phase={phase}, listener={}, peer={:?}, bytes={bytes}, prefix={:02x?}: {e}",
                        self.address(),
                        stream.peer_addr(),
                        &line.as_bytes()[..line.len().min(8)],
                    )
                });
                assert_eq!(v["phase"], phase);
                (stream, v)
            })
            .collect()
    }
    fn release(items: Vec<(TcpStream, Value)>, byte: u8) {
        for (mut s, _) in items {
            s.write_all(&[byte]).unwrap();
        }
    }
}

fn world(upstream: &str, gate: &Gate, legacy_token: &str, harness_script: &str) -> World {
    let lab = Lab::new();
    let scripts = lab.root.join("scripts");
    std::fs::create_dir_all(&scripts).unwrap();
    let executable = scripts.join("fake-codex");
    std::fs::write(&executable, harness_script).unwrap();
    std::fs::set_permissions(&executable, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let projects = lab.root.join("projects");
    let proof = lab.root.join("proof");
    let claude_source = scripts.join("source-claude");
    let codex_source = scripts.join("source-codex");
    std::fs::create_dir(&claude_source).unwrap();
    std::fs::create_dir_all(&proof).unwrap();
    let mut config = format!(
        "schema = 1\n[host]\nagent_listen=\"127.0.0.1:0\"\n[web]\nlisten=\"\"\n[local_agent]\nmode=\"none\"\n[projects]\nroot={projects:?}\nallow_profiles=[\"token\",\"file\",\"plain\"]\n"
    );
    for (profile, harness) in [("token", "claude"), ("file", "codex"), ("plain", "claude")] {
        let extra =
            if profile == "token" { format!(",CLAUDE_CODE_OAUTH_TOKEN={legacy_token:?}") } else { String::new() };
        let home_env = if harness == "codex" {
            format!("CODEX_HOME={codex_source:?}")
        } else {
            format!("CLAUDE_CONFIG_DIR={claude_source:?}")
        };
        config.push_str(&format!("[profiles.{profile}]\nagent={harness:?}\ncommand=[{:?}]\nmodel=\"example-model\"\neffort=\"high\"\nenv={{ACCOUNT_GATE={:?},{home_env},ACCOUNT_PROOF={proof:?},ACCOUNT_KIND={harness:?},ACCOUNT_AAA={:?}{extra}}}\n",executable,gate.address(),lab::BIN));
    }
    let h = lab.node("h", Some(&config));
    let mut w = World {
        lab,
        h,
        projects,
        repo: scripts.clone(),
        scripts,
        addr: String::new(),
        settle_ms: None,
        host_env: Vec::new(),
    };
    let path = std::env::join_paths(
        std::iter::once(w.scripts.clone()).chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    w.lab.spawn_env(
        "host",
        &w.h,
        &["host"],
        &[("AAA_TEST_ACCOUNT_REFRESH_ORIGIN", upstream), ("AAA_LOG", "trace"), ("PATH", path.to_str().unwrap())],
    );
    let status = wait_for("host 준비", T, || w.h.json(&["status"]).ok());
    w.addr = status["agent_listen"].as_str().unwrap().into();
    let mut cmd = w.h.cmd(&["agent", "--host", "local", "--name", "labA"]);
    cmd.env("AAA_LOG", "trace");
    for key in ["CLAUDE_CODE_OAUTH_TOKEN", "OPENAI_API_KEY", "CODEX_HOME"] {
        cmd.env_remove(key);
    }
    w.lab.spawn_command("agentA", cmd);
    w.h.wait_connected("labA", T);
    w.h.ok(&["project", "create", "demo"]);
    w
}

#[test]
fn account_credentials_parallel_refresh_and_all_records_are_redacted() {
    let mut phases =
        aaa_test_support::phases::Phases::new("account_credentials_parallel_refresh_and_all_records_are_redacted");
    let pairs: Vec<_> = (0..3).map(|i| (canary(&format!("access{i}")), canary(&format!("refresh{i}")))).collect();
    let token_pairs: Vec<_> = pairs.iter().map(|(a, r)| (a.0.clone(), r.0.clone())).collect();
    let (claude, claude_hex) = canary("claude");
    let upstream = Upstream::new(token_pairs.clone());
    let gate = Gate::new();
    let mut w = world(&format!("http://{}", upstream.addr), &gate, &claude, HARNESS);
    w.add_remote();
    phases.mark("contract", "codex-delivery-and-refresh");
    let credential = w.scripts.join("import.json");
    std::fs::write(
        &credential,
        serde_json::json!({"tokens":{"access_token":token_pairs[0].0,"refresh_token":token_pairs[0].1}}).to_string(),
    )
    .unwrap();
    w.h.ok(&["account", "import", "work", "--harness", "codex", "--file", path_str(&credential)]);
    let claude_file = w.scripts.join("import.token");
    std::fs::write(&claude_file, &claude).unwrap();
    w.h.ok(&["account", "import", "token", "--harness", "claude", "--file", path_str(&claude_file)]);
    // 11-09 운영 회귀(t-1688): 같은 host에 Claude 조회 인증(JSON)이 있으면 링크 가림이 Codex 갱신 요청 본문의
    // `"refresh_token"` 글까지 가려 갱신이 503으로 끝났다. 아래 갱신 물결이 이 조합에서도 그대로 돌아야 한다.
    let (usage_access, usage_access_hex) = canary("usage-access");
    let (usage_refresh, usage_refresh_hex) = canary("usage-refresh");
    install_login_fixture(
        &w,
        &gate,
        &serde_json::json!({
            "claude_json":{"oauthAccount":{"emailAddress":"me@example.com"}},
            "claude_auth":{"claudeAiOauth":{"accessToken":usage_access,"refreshToken":usage_refresh,"expiresAt":aaa_common::util::now_ms()+3_600_000,"scopes":["user:profile","user:inference"]}},
        }),
    );
    let usage = w.h.ok(&["account", "usage-login", "token", "--email", "me@example.com"]);
    Gate::release(gate.take(1, 8), b'1');
    login_result(&w, usage["login"]["id"].as_str().unwrap(), "succeeded");
    // 기본·profile 인증 경로를 격리한다. 자동 배정은 E2E81이 검사한다.
    for account in ["work", "token"] {
        w.h.ok(&["account", "pool", "remove", account]);
    }
    w.h.ok(&["account", "default", "codex", "work"]);
    // 이 시험은 labA에 열린 Codex 2개와 동시 Claude 4개(합계 6개)를 띄워 병렬 인증 전달과 비노출을 검증한다.
    w.h.ok(&["machine", "max-threads", "labA", "6"]);
    let task = w.task("task.txt", "인증 실험실에서 기다린다");
    let mut jobs = vec![];
    for machine in ["labA", "labA", "labB", "labB"] {
        jobs.push(w.start(&["--title", "가짜 인증", "--profile", "file", "--machine", machine, "--task-file", &task]));
    }
    let first = gate.take(4, 0);
    let mut homes: Vec<_> = first.iter().map(|(_, v)| v["home"].as_str().unwrap().to_string()).collect();
    homes.sort();
    homes.dedup();
    assert_eq!(homes.len(), 4, "작업별 인증 홈");
    assert!(first.iter().all(|(_, v)| v["token"] == sha(&token_pairs[0].0)));
    for job in &jobs {
        let id = job["id"].as_str().unwrap();
        let shown = w.wait_show("Codex 기록 연결", id, |v| v["agent"]["harness_session"].is_string());
        assert_eq!(shown["account"], "work", "원격도 host 기본 계정을 쓴다");
        let pane = shown["pane"].as_str().unwrap();
        let chat = w.h.ok(&["pane", "chat", pane]);
        assert!(chat["messages"].as_array().unwrap().iter().any(|m| m["text"] == "account-history"));
    }
    Gate::release(first, b'1');
    let wave1 = gate.take(4, 1);
    assert!(wave1.iter().all(|(_, v)| v["token"] == sha(&token_pairs[1].0)));
    assert_eq!(upstream.calls.load(Ordering::SeqCst), 1, "첫 회전은 한 번");
    Gate::release(wave1, b'2');
    let wave2 = gate.take(4, 2);
    assert!(wave2.iter().all(|(_, v)| v["token"] == sha(&token_pairs[2].0)));
    assert_eq!(upstream.calls.load(Ordering::SeqCst), 2, "둘째 회전도 한 번");
    assert!(wave2.iter().all(|(_, v)| v["refresh"] == sha(&token_pairs[1].1)), "부분 응답은 기존 refresh 유지");
    Gate::release(wave2, b'X');
    for job in &jobs {
        let id = job["id"].as_str().unwrap();
        w.wait_show("pane 종료", id, |v| v["agent"]["activity"] == "exited");
    }
    for home in &homes {
        wait_for("임시 인증 정리", T, || (!Path::new(home).join("auth.json").exists()).then_some(()));
    }
    let id = jobs[0]["id"].as_str().unwrap();
    w.h.ok(&["account", "default", "codex", "--off"]);
    w.h.ok(&["thread", "restart", "demo", id, "--resume"]);
    let resumed = gate.take(1, 3);
    assert_eq!(resumed[0].1["token"], sha(&token_pairs[2].0));
    assert!(homes.contains(&resumed[0].1["home"].as_str().unwrap().to_string()), "재개는 같은 기록 홈");
    let resumed_thread = w.wait_show("재개 기록 연결", id, |v| v["agent"]["harness_session"].is_string());
    let chat = w.h.ok(&["pane", "chat", resumed_thread["pane"].as_str().unwrap()]);
    assert!(chat["messages"].as_array().unwrap().iter().any(|m| m["text"] == "account-history"));
    assert_eq!(upstream.calls.load(Ordering::SeqCst), 3, "거부된 갱신은 한 번, 우회/자동 재시도 없음");
    // 제공자가 거부한 갱신은 그 계정을 끊김으로 보이고 확인 필요 알림을 한 번 낸다(관리 GUI W5a, plan §8.351)
    let listed = w.h.ok(&["account", "list"]);
    let work = listed["accounts"].as_array().unwrap().iter().find(|a| a["name"] == "work").unwrap().clone();
    assert_eq!(work["health"], "rejected", "{work}");
    let alerts: Vec<_> = w.h.ok(&["inbox", "list", "demo", "--peek"])["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["item_kind"] == "account")
        .map(|i| (i["subject"].clone(), i["event"].clone()))
        .collect();
    assert_eq!(alerts, [(serde_json::json!("work"), serde_json::json!("끊김"))]);
    Gate::release(resumed, b'X');
    w.wait_show("재개 종료", id, |v| v["agent"]["activity"] == "exited");
    let mut find = needles(&claude, &claude_hex);
    find.extend(needles(&usage_access, &usage_access_hex));
    find.extend(needles(&usage_refresh, &usage_refresh_hex));
    for (a, r) in &pairs {
        find.extend(needles(&a.0, &a.1));
        find.extend(needles(&r.0, &r.1));
    }
    // 화면/이벤트 JSON 응답도 별도 검사한다. 토큰 값은 실패 문구에 넣지 않는다.
    for job in &jobs {
        let shown = w.show(job["id"].as_str().unwrap());
        let pane = shown["pane"].as_str().unwrap();
        let output = w.h.screen(pane);
        for (_, n) in &find {
            assert!(!output.as_bytes().windows(n.len()).any(|v| v == n), "pane 비밀 조각 노출");
        }
    }
    phases.mark("contract", "claude-delivery-and-durable-outbox");
    // Claude 동시 전달과 계정 미지정 profile 인증은 원문을 유지한다.
    let mut token_jobs = vec![];
    for (selected, profile) in [(true, "token"), (true, "token"), (false, "token"), (false, "plain")] {
        let mut args = vec!["--title", "token", "--profile", profile, "--task-file", &task];
        if selected {
            args.extend(["--account", "token"]);
        }
        token_jobs.push(w.start(&args));
    }
    let first = gate.take(4, 0);
    assert_eq!(first.iter().filter(|(_, v)| v["token"] == sha(&claude)).count(), 3);
    assert_eq!(first.iter().filter(|(_, v)| v["token"].is_null()).count(), 1);
    // ACK 이전 durable outbox를 검사한다. 연결 성공 뒤 삭제된 파일만 보지 않는다.
    w.lab.kill("host");
    Gate::release(first, b'1');
    let done = gate.take(4, 1);
    let outbox = w.h.state.join("agent/post/out");
    assert!(std::fs::read_dir(&outbox).unwrap().next().is_some(), "미전송 post가 남아야 한다");
    assert!(hits(&[outbox], &needles(&claude, &claude_hex), &|_| false).is_empty(), "미전송 post 비밀 노출");
    w.lab.spawn_env(
        "host2",
        &w.h,
        &["host"],
        &[("AAA_TEST_ACCOUNT_REFRESH_ORIGIN", &format!("http://{}", upstream.addr)), ("AAA_LOG", "trace")],
    );
    wait_for("host 재접속", T, || w.h.connected("labA").then_some(()));
    Gate::release(done, b'X');
    for job in token_jobs {
        w.wait_show("token pane 종료", job["id"].as_str().unwrap(), |v| v["agent"]["activity"] == "exited");
    }
    // post 수신 뒤 ticker 완료는 기록 쓰기가 끝난 울타리다.
    w.h.ticks(1);
    let inbox = w.h.ok(&["post", "list"]);
    assert!(!inbox.to_string().contains(&claude));
    let b_state = w.lab.root.join("b/s");
    phases.mark("observe", "credential-scan");
    let leak = hits(
        &[
            w.h.state.clone(),
            b_state,
            w.projects.clone(),
            w.lab.root.join("host.log"),
            w.lab.root.join("host2.log"),
            w.lab.root.join("agentA.log"),
            w.lab.root.join("agentB.log"),
        ],
        &find,
        &|_| false,
    );
    assert!(leak.is_empty(), "비밀이 남은 경로: {leak:?}");
    phases.mark("cleanup", "owned-resources");
}

// 이 fixture는 인증을 선택하지 않는다. 실제 자식이 받은 env/파일을 해시로 보고하고
// 제공자 갱신을 요청할 뿐이다. 선택·저장·재개는 제품 경로가 맡는다.
const POLICY_HARNESS: &str = r#"#!/usr/bin/env python3
import sys
if sys.argv[1:]==['--version']:
    print('codex-cli 0.163.0');sys.exit(0)
import os,json,pathlib,socket,hashlib,subprocess,urllib.request,uuid
kind=os.environ['ACCOUNT_KIND']
tid=os.environ.get('AAA_THREAD','coordinator')
home=os.environ.get('CODEX_HOME') if kind=='codex' else None
if home: assert pathlib.Path(home).is_relative_to(pathlib.Path(os.environ['ACCOUNT_PROOF']).parent), 'authentication escaped lab'
auth=json.loads((pathlib.Path(home)/'auth.json').read_text()) if home else None
token=auth['tokens']['access_token'] if auth else os.environ.get('CLAUDE_CODE_OAUTH_TOKEN')
def digest(s): return hashlib.sha256(s.encode()).hexdigest() if s else None
sid=str(uuid.uuid5(uuid.NAMESPACE_URL,home or (os.getcwd()+tid)))
payload=dict(hook_event_name='SessionStart',session_id=sid,source='resume' if 'resume' in sys.argv or '--resume' in sys.argv else 'startup')
subprocess.run([os.environ['ACCOUNT_AAA'],'hook','--agent',kind,json.dumps(payload)],check=True,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
for args in [['account','default',kind,'--off'],['account','login','denied-from-pane','--harness',kind],['account','remove','central-'+kind]]:
    refused=subprocess.run([os.environ['ACCOUNT_AAA'],*args],stdout=subprocess.PIPE,stderr=subprocess.PIPE)
    assert refused.returncode!=0, 'pane changed account administration'
if home:
    history=pathlib.Path(home)/'policy-history'
    if 'resume' in sys.argv: assert history.exists(), 'lost history'
    history.write_text('history')
def note(phase,step,s):
    # CI 실패 수집기의 *.log 대상에 넣는다. 내용은 JSONL이며 인증 값은 기록하지 않는다.
    with (pathlib.Path(os.environ['ACCOUNT_PROOF'])/'gate-trace.log').open('a') as f:
        f.write(json.dumps(dict(pid=os.getpid(),tid=tid,phase=phase,step=step,local=s.getsockname()))+'\n')
def gate(phase):
    h,p=os.environ['ACCOUNT_GATE'].split(':')
    s=socket.create_connection((h,int(p)),timeout=30)
    note(phase,'connected',s)
    s.sendall((json.dumps(dict(tid=tid,phase=phase,token=digest(token),home=home,resume='resume' in sys.argv or '--resume' in sys.argv))+'\n').encode())
    note(phase,'sent',s)
    return s
s=gate(0)
command=s.recv(1);s.close()
if command==b'R':
    request=urllib.request.Request(os.environ['CODEX_REFRESH_TOKEN_URL_OVERRIDE'],data=json.dumps(dict(grant_type='refresh_token')).encode())
    with urllib.request.urlopen(request,timeout=25) as r: auth['tokens'].update(json.load(r))
    token=auth['tokens']['access_token']
s=gate(1)
assert s.recv(1)==b'X'
"#;

fn install_login_fixture(w: &World, gate: &Gate, values: &Value) -> PathBuf {
    let fixture = w.scripts.join("login-fixture.json");
    std::fs::write(&fixture, serde_json::to_vec(values).unwrap()).unwrap();
    let source = format!(
        r#"#!/usr/bin/env python3
import os,sys,json,pathlib,socket,stat,signal
signal.signal(signal.SIGHUP,signal.SIG_IGN)
kind=pathlib.Path(sys.argv[0]).name
usage=kind=='claude' and sys.argv[1:]==['auth','login','--claudeai']
expected=(['auth','login','--claudeai'] if usage else ['setup-token']) if kind=='claude' else ['-c','cli_auth_credentials_store="file"','login']
assert sys.argv[1:]==expected, 'official login command'
for key in ['CLAUDE_CODE_OAUTH_TOKEN','OPENAI_API_KEY','CODEX_REFRESH_TOKEN_URL_OVERRIDE','CLAUDE_SECURESTORAGE_CONFIG_DIR','AAA_THREAD','AAA_SESSION_ID']:
    assert key not in os.environ, 'inherited credential or pane identity'
home=pathlib.Path(os.environ['CLAUDE_CONFIG_DIR' if kind=='claude' else 'CODEX_HOME'])
assert home.parent.resolve()==pathlib.Path.cwd().resolve(), 'isolated working directory'
for key in ['USERPROFILE','XDG_CONFIG_HOME','XDG_DATA_HOME','XDG_STATE_HOME','XDG_CACHE_HOME']:
    assert home.parent==pathlib.Path(os.environ[key]), 'isolated user configuration'
if sys.platform=='darwin' and kind=='claude':
    assert pathlib.Path(os.environ['HOME'])==pathlib.Path({os_home:?}), 'OS Keychain home must survive isolation'
    assert home.parent!=pathlib.Path(os.environ['HOME']), 'Claude credentials must remain isolated'
else:
    assert home.parent==pathlib.Path(os.environ['HOME']), 'non-macOS Claude and Codex home isolation'
assert stat.S_IMODE(home.stat().st_mode)==0o700
values=json.loads(pathlib.Path({fixture:?}).read_text())
s=socket.create_connection(({host:?},{port}),timeout=30)
if values.get('stubborn'):
    s.settimeout(None)
    if os.fork()==0:
        # 로그인 자식보다 오래 PTY를 쥔다. 시험이 연결을 놓거나 어떻게든 끝나면 EOF로 함께 끝난다.
        s.close()
        alive=socket.socket(socket.AF_UNIX);alive.connect({alive:?})
        alive.sendall(f'{{os.getpid()}}\n'.encode());alive.recv(1);os._exit(0)
s.sendall((json.dumps(dict(tid='login',phase=8,home=str(home.parent),harness=kind,pid=os.getpid()))+'\n').encode())
assert s.recv(1)==b'1'
value=values['claude_auth'] if usage else values[kind]
raw=value if isinstance(value,str) else json.dumps(value)
print(raw,flush=True)
print(raw,file=sys.stderr,flush=True)
if values.get('fail') or values.get('fail_for')==kind: sys.exit(1)
if kind=='codex':
    p=home/'auth.json';p.write_text(raw);p.chmod(0o600)
if usage:
    p=home/'.credentials.json';p.write_text(raw);p.chmod(0o600)
if kind=='claude' and values.get('claude_json') and (usage or not values.get('setup_no_identity')):
    (home/'.claude.json').write_text(json.dumps(values['claude_json']))
"#,
        fixture = fixture,
        alive = w.scripts.join("alive.sock"),
        os_home = std::env::var_os("HOME").unwrap(),
        host = "127.0.0.1",
        port = gate.0.local_addr().unwrap().port(),
    );
    for name in ["claude", "codex"] {
        let path = w.scripts.join(name);
        std::fs::write(&path, &source).unwrap();
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    fixture
}

fn login_result(w: &World, id: &str, expected: &str) -> Value {
    let value = wait_for("로그인 종료", T, || {
        w.h.json(&["account", "login-status", id]).ok().filter(|v| v["login"]["state"] != "waiting")
    });
    assert_eq!(value["login"]["state"], expected);
    value
}

#[test]
fn host_login_defaults_pin_threads_and_coordinators_without_exposing_credentials() {
    let mut phases = aaa_test_support::phases::Phases::new(
        "host_login_defaults_pin_threads_and_coordinators_without_exposing_credentials",
    );
    let (legacy, legacy_hex) = canary("legacy");
    let (raw, raw_hex) = canary("login-claude");
    let claude = format!("sk-ant-oat01-{raw}");
    let pairs: Vec<_> =
        (0..2).map(|i| (canary(&format!("policy-access{i}")), canary(&format!("policy-refresh{i}")))).collect();
    let tokens: Vec<_> = pairs.iter().map(|(a, r)| (a.0.clone(), r.0.clone())).collect();
    let upstream = Upstream::new(tokens.clone());
    let gate = Gate::new();
    let mut w = world(&format!("http://{}", upstream.addr), &gate, &legacy, POLICY_HARNESS);
    w.add_remote();
    // 이 시험은 labA에 열린 worker thread 5개를 차례로 띄워 기본·고정 계정 정책과 비노출을 검증한다.
    w.h.ok(&["machine", "max-threads", "labA", "5"]);
    let task = w.task("policy.txt", "가짜 인증에서 기다린다");
    let values = serde_json::json!({"claude":claude,"codex":{"tokens":{"access_token":tokens[0].0,"refresh_token":tokens[0].1}}});
    install_login_fixture(&w, &gate, &values);
    phases.mark("contract", "defaults-and-pinned-workers");
    let old = w.start(&["--title", "기존 로컬", "--profile", "token", "--task-file", &task]);
    let old_first = gate.take(1, 0);
    assert_eq!(old_first[0].1["token"], sha(&legacy));
    assert!(old["account"].is_null());

    let mut responses = Vec::new();
    for (name, harness) in [("central-claude", "claude"), ("central-codex", "codex")] {
        let start = w.h.ok(&["account", "login", name, "--harness", harness]);
        let id = start["login"]["id"].as_str().unwrap();
        let ready = gate.take(1, 8);
        let home = PathBuf::from(ready[0].1["home"].as_str().unwrap());
        assert!(home.starts_with(w.h.state.join("host/account-logins")));
        Gate::release(ready, b'1');
        responses.push(start.clone());
        responses.push(login_result(&w, id, "succeeded"));
        assert!(!home.exists(), "성공 상태 전에 임시 인증 정리");
        // 이 owner는 자동 배정과 분리해 기본 계정 고정·거부를 검사한다.
        w.h.ok(&["account", "pool", "remove", name]);
        w.h.ok(&["account", "default", harness, name]);
        assert!(w.h.json(&["account", "remove", name]).is_err(), "기본 계정 삭제 거부");
    }
    let defaults = w.h.ok(&["account", "default", "claude"]);
    assert_eq!(defaults["defaults"].as_array().unwrap().len(), 2);
    // 시작 전에 고른 로컬 인증은 기본 지정 뒤에도 바뀌지 않는다.
    Gate::release(old_first, b'1');
    let old_last = gate.take(1, 1);
    assert_eq!(old_last[0].1["token"], sha(&legacy));
    Gate::release(old_last, b'X');
    let old_id = old["id"].as_str().unwrap();
    w.wait_show("기존 작업 종료", old_id, |v| v["agent"]["activity"] == "exited");
    w.h.ok(&["thread", "restart", "demo", old_id, "--resume"]);
    let resumed = gate.take(1, 0);
    assert_eq!(resumed[0].1["token"], sha(&legacy));
    assert_eq!(resumed[0].1["resume"], true);
    Gate::release(resumed, b'1');
    Gate::release(gate.take(1, 1), b'X');
    w.wait_show("로컬 재개 종료", old_id, |v| v["agent"]["activity"] == "exited");

    let mut jobs = vec![];
    for machine in ["labA", "labB"] {
        jobs.push(w.start(&["--title", "기본", "--profile", "plain", "--machine", machine, "--task-file", &task]));
    }
    w.h.in_terminal(&["safety", "set", "start_threads", "auto"], &[("[y/N]", "y")], T);
    // A4 이후 평가는 일반 자동화가 띄우는 worker다. 그 시작에도 같은 host 기본을 고른다.
    let rule_dir = w.projects.join("demo/automations");
    std::fs::create_dir_all(&rule_dir).unwrap();
    std::fs::write(rule_dir.join("policy.toml"), "[on.schedule]\nevery='1s'\n[do.start]\ntitle='기본 평가'\nprofiles=['plain']\nmachines=['labA']\nreuse='open'\ntext='평가 작업'\n").unwrap();
    let listed = w.h.ok(&["routine", "list", "demo"]);
    let rule = listed["routines"].as_array().unwrap().iter().find(|r| r["name"] == "policy").unwrap();
    w.h.in_terminal(&["automation", "approve", "policy", rule["start_approval_sha256"].as_str().unwrap()], &[], T);
    let automatic = wait_for("기본 인증 자동 평가 시작", T, || {
        w.h.ticks(1);
        w.h.ok(&["events", "demo"])["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == "thread_started" && e["actor"] == "routine:policy")
            .and_then(|e| e["thread"].as_str())
            .map(str::to_string)
    });
    jobs.push(w.show(&automatic));
    w.h.ok(&["routine", "toggle", "demo", "policy", "--off"]);
    let first = gate.take(3, 0);
    assert!(first.iter().all(|(_, v)| v["token"] == sha(&claude)));
    assert!(jobs.iter().all(|v| v["account"] == "central-claude"));
    // 실행 중에도 불가능한 harness 변경은 kill 안내보다 먼저 이유를 설명한다.
    let running_id = jobs[0]["id"].as_str().unwrap();
    let rejected =
        w.h.json(&["thread", "restart", "demo", running_id, "--profile", "file"])
            .expect_err("실행 중인 고정 계정의 harness 변경");
    assert!(rejected.contains("고정 계정") && !rejected.contains("pane kill"), "{rejected}");
    assert_eq!(w.h.pane(jobs[0]["pane"].as_str().unwrap())["state"], "running");
    Gate::release(first, b'1');
    Gate::release(gate.take(3, 1), b'X');
    for job in &jobs {
        w.wait_show("기본 작업 종료", job["id"].as_str().unwrap(), |v| v["agent"]["activity"] == "exited");
    }

    // 다른 harness의 기본 계정이 있어도 기존 thread의 고정 계정을 몰래 바꾸지 않는다.
    // 거부는 agent의 brief·launch와 host profile을 바꾸기 전에 끝나야 한다.
    for job in &jobs[..2] {
        let id = job["id"].as_str().unwrap();
        let brief = PathBuf::from(job["work_dir"].as_str().unwrap()).join("brief.md");
        let before = std::fs::read(&brief).unwrap();
        let rejected =
            w.h.json(&["thread", "restart", "demo", id, "--profile", "file"]).expect_err("harness가 다른 고정 계정");
        assert!(
            rejected.contains("고정 계정") && rejected.contains("새 thread") && rejected.contains("기본 계정"),
            "{rejected}"
        );
        let after = w.show(id);
        assert_eq!(after["account"], "central-claude");
        assert_eq!(after["profile"], "plain");
        assert_eq!(after["pane"], job["pane"]);
        assert_eq!(std::fs::read(&brief).unwrap(), before);

        // 같은 harness의 다른 profile은 고정 인증으로 새 pane을 띄우고 옛 pane을 지운다.
        let restarted = w.h.ok(&["thread", "restart", "demo", id, "--profile", "token"]);
        assert_eq!(restarted["account"], "central-claude");
        assert_eq!(restarted["profile"], "token");
        assert!(w.h.json(&["pane", "get", job["pane"].as_str().unwrap()]).is_err());
        let first = gate.take(1, 0);
        assert_eq!(first[0].1["token"], sha(&claude));
        Gate::release(first, b'1');
        Gate::release(gate.take(1, 1), b'X');
        w.wait_show("같은 계정 재시작 종료", id, |v| v["agent"]["activity"] == "exited");
    }

    // 기본 참조가 깨져도 명시 --account는 우선한다. 지정이 없는 시작은 local로 우회하지 않는다.
    let other = w.scripts.join("other.token");
    std::fs::write(&other, &legacy).unwrap();
    w.h.ok(&["account", "import", "broken", "--harness", "claude", "--file", path_str(&other)]);
    w.h.ok(&["account", "pool", "remove", "broken"]);
    w.h.ok(&["account", "default", "claude", "broken"]);
    std::fs::remove_file(w.h.state.join("host/accounts/broken.json")).unwrap();
    assert!(
        w.h.json(&["thread", "start", "demo", "--title", "거부", "--profile", "plain", "--task-file", &task]).is_err()
    );
    assert!(w.h.json(&["project", "open", "demo", "--profile", "plain", "--new"]).is_err());
    let explicit =
        w.start(&["--title", "명시 우선", "--profile", "plain", "--account", "central-claude", "--task-file", &task]);
    let first = gate.take(1, 0);
    assert_eq!(first[0].1["token"], sha(&claude));
    Gate::release(first, b'1');
    Gate::release(gate.take(1, 1), b'X');
    w.wait_show("명시 작업 종료", explicit["id"].as_str().unwrap(), |v| v["agent"]["activity"] == "exited");
    w.h.ok(&["account", "default", "claude", "--off"]);

    // worker pane을 직접 재개한 뒤 thread restart도 같은 인증 홈의 중복 CLI를 거부한다.
    let file_worker = w.start(&["--title", "파일 인증 작업", "--profile", "file", "--task-file", &task]);
    let worker_id = file_worker["id"].as_str().unwrap();
    let original = w.wait_show("파일 인증 기록 연결", worker_id, |v| v["agent"]["harness_session"].is_string());
    let worker_pane = original["pane"].as_str().unwrap();
    Gate::release(gate.take(1, 0), b'1');
    Gate::release(gate.take(1, 1), b'X');
    w.wait_show("파일 인증 종료", worker_id, |v| v["agent"]["activity"] == "exited");
    let worker_resume = w.h.ok(&["pane", "resume", worker_pane]);
    let held = gate.take(1, 0);
    assert_eq!(held[0].1["tid"], worker_id);
    assert_eq!(held[0].1["resume"], true);
    assert!(
        w.h.json(&["thread", "restart", "demo", worker_id, "--resume"]).is_err(),
        "재개된 worker의 인증 홈을 thread restart로 다시 사용하지 않는다"
    );
    Gate::release(held, b'1');
    Gate::release(gate.take(1, 1), b'X');
    wait_for("직접 재개 worker 종료", T, || {
        (w.h.pane(worker_resume["id"].as_str().unwrap())["state"] == "exited").then_some(())
    });

    phases.mark("contract", "coordinator-restore-and-resume");
    // 새 coordinator, host 재시작, 중앙 갱신, 재부팅 복원, 수동 pane 재개가 같은 인증/기록 홈을 잇는다.
    let opened = w.h.ok(&["project", "open", "demo", "--profile", "file", "--new"]);
    let pane = opened["pane"]["id"].as_str().unwrap().to_string();
    assert_eq!(opened["pane"]["account"], "central-codex");
    let first = gate.take(1, 0);
    let home = first[0].1["home"].as_str().unwrap().to_string();
    assert_eq!(first[0].1["token"], sha(&tokens[0].0));
    w.lab.kill("host");
    w.lab.spawn_env(
        "policy-host2",
        &w.h,
        &["host"],
        &[("AAA_TEST_ACCOUNT_REFRESH_ORIGIN", &format!("http://{}", upstream.addr)), ("AAA_LOG", "trace")],
    );
    wait_for("host 재접속", T, || w.h.connected("labA").then_some(()));
    assert_eq!(w.h.ok(&["account", "default", "codex"])["defaults"][0]["account"], "central-codex");
    w.h.ok(&["account", "default", "codex", "--off"]);
    Gate::release(first, b'R');
    let refreshed = gate.take(1, 1);
    assert_eq!(refreshed[0].1["token"], sha(&tokens[1].0));
    assert_eq!(upstream.calls.load(Ordering::SeqCst), 1);
    wait_for("coordinator 대화 연결", T, || w.h.pane(&pane)["agent"]["harness_session"].is_string().then_some(()));
    w.lab.kill("agentA");
    assert!(w.lab.kill_session_hosts() >= 1);
    drop(refreshed);
    w.lab.spawn_env(
        "policy-agent2",
        &w.h,
        &["agent", "--host", "local", "--name", "labA"],
        &[("AAA_TEST_BOOT_ID", "policy-after")],
    );
    let restored = gate.take(1, 0);
    assert_eq!(restored[0].1["token"], sha(&tokens[1].0));
    assert_eq!(restored[0].1["home"], home);
    assert_eq!(restored[0].1["resume"], true);
    let new = wait_for("복원 pane", T, || {
        w.h.ok(&["pane", "list"])["panes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["replaced"].as_array().is_some_and(|a| a.contains(&Value::String(pane.clone()))))
            .cloned()
    });
    let new_id = new["id"].as_str().unwrap();
    assert_eq!(new["account"], "central-codex");
    Gate::release(restored, b'1');
    Gate::release(gate.take(1, 1), b'X');
    wait_for("복원 종료", T, || {
        (!w.h.pane(new_id)["state"].as_str().is_some_and(|s| s == "running")).then_some(())
    });
    // 같은 coordinator 재개를 동시에 눌러도 하나의 인증 홈에 두 CLI를 띄우지 않는다.
    // 준비 중 중복 거부는 host의 account_policy owner가 응답을 보류해 검사한다.
    // 여기서는 제한시간이 있는 CLI 버전 확인을 붙잡지 않고 실제 두 호출을 경주시킨다.
    let results = std::thread::scope(|scope| {
        let barrier = Arc::new(std::sync::Barrier::new(2));
        let calls: Vec<_> = (0..2)
            .map(|_| {
                let barrier = barrier.clone();
                let node = &w.h;
                scope.spawn(move || {
                    barrier.wait();
                    node.json(&["pane", "resume", new_id])
                })
            })
            .collect();
        calls.into_iter().map(|c| c.join().unwrap()).collect::<Vec<_>>()
    });
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1, "인증 실행마다 살아 있는 pane 하나: {results:?}");
    let manual = results.into_iter().find_map(Result::ok).unwrap();
    let again = gate.take(1, 0);
    assert_eq!(again[0].1["token"], sha(&tokens[1].0));
    assert_eq!(again[0].1["home"], home);
    Gate::release(again, b'1');
    Gate::release(gate.take(1, 1), b'X');
    let manual_id = manual["id"].as_str().unwrap();
    wait_for("수동 재개 종료", T, || (w.h.pane(manual_id)["state"] == "exited").then_some(()));
    wait_for("인증 정리", T, || (!Path::new(&home).join("auth.json").exists()).then_some(()));

    let local = w.start(&["--title", "기본 해제 뒤 로컬", "--profile", "plain", "--task-file", &task]);
    let first = gate.take(1, 0);
    assert!(first[0].1["token"].is_null());
    assert!(local["account"].is_null());
    Gate::release(first, b'1');
    Gate::release(gate.take(1, 1), b'X');
    w.wait_show("해제 뒤 로컬 종료", local["id"].as_str().unwrap(), |v| v["agent"]["activity"] == "exited");
    let mut find = needles(&legacy, &legacy_hex);
    find.extend(needles(&raw, &raw_hex));
    for (a, r) in &pairs {
        find.extend(needles(&a.0, &a.1));
        find.extend(needles(&r.0, &r.1));
    }
    // 실패·취소·host 종료의 자식/인증 정리는 아래 병렬 로그인 owner가 소유한다.
    for v in responses {
        for (_, n) in &find {
            assert!(!v.to_string().as_bytes().windows(n.len()).any(|b| b == n), "로그인 응답 노출");
        }
    }
    // 마지막 기록을 쓴 tick과 정상 종료 뒤 스캔한다. 옮긴 로그인 시험 때문에
    // 원래의 쓰기 완료 울타리까지 사라지면 안 된다.
    w.h.ticks(1);
    w.lab.signal("policy-host2", libc::SIGTERM);
    assert!(w.lab.wait_exit("policy-host2", T).success());
    phases.mark("observe", "credential-scan");
    let leak = hits(
        &[
            w.h.state.clone(),
            w.lab.root.join("b/s"),
            w.projects.clone(),
            w.lab.root.join("host.log"),
            w.lab.root.join("policy-host2.log"),
        ],
        &find,
        &|_| false,
    );
    assert!(leak.is_empty(), "인증 비밀이 남은 경로: {leak:?}");
    phases.mark("cleanup", "owned-resources");
}

#[test]
fn parallel_host_logins_finish_independently_and_cancel_returns_after_cleanup() {
    let (token, encoded) = canary("opaque");
    let gate = Gate::new();
    let upstream = Upstream::new(vec![]);
    let mut w = world(&format!("http://{}", upstream.addr), &gate, &token, POLICY_HARNESS);
    let values = serde_json::json!({"claude":format!("sk-ant-oat01-{token}"),"codex":{"tokens":{"access_token":token,"refresh_token":token}}});
    let fixture = install_login_fixture(&w, &gate, &values);
    // 옮긴 계약: 로그인 성공·실패·취소 응답에도 원문과 8바이트 조각이 없어야 한다.
    let find = needles(&token, &encoded);
    let checked = |v: Value| {
        let text = v.to_string();
        for (_, n) in &find {
            assert!(!text.as_bytes().windows(n.len()).any(|b| b == n), "로그인 응답 노출");
        }
        v
    };
    let start = |harness: &str, suffix: &str| {
        let v = checked(w.h.ok(&["account", "login", &format!("parallel-{harness}-{suffix}"), "--harness", harness]));
        assert_eq!(v["login"]["state"], "waiting");
        v["login"]["id"].as_str().unwrap().to_string()
    };
    let a = start("claude", "done");
    let b = start("codex", "done");
    let mut held = gate.take(2, 8);
    let b_at = held.iter().position(|(_, v)| v["harness"] == "codex").unwrap();
    let waiting = held.remove(b_at);
    let a_home = PathBuf::from(held[0].1["home"].as_str().unwrap());
    Gate::release(held, b'1');
    checked(login_result(&w, &a, "succeeded"));
    assert!(!a_home.exists(), "다른 로그인이 진행 중이어도 종료한 자식의 자료를 정리한다");
    assert_eq!(w.h.ok(&["account", "login-status", &b])["login"]["state"], "waiting");
    let b_home = PathBuf::from(waiting.1["home"].as_str().unwrap());
    Gate::release(vec![waiting], b'1');
    checked(login_result(&w, &b, "succeeded"));
    assert!(!b_home.exists());

    assert_eq!(w.h.ok(&["account", "login-cancel", &a])["login"]["state"], "succeeded");
    // 이미 자식이 실패해 끝난 작업도 다른 로그인과 독립적으로 waiting을 걷는다.
    let mut failed_values = values.clone();
    failed_values["fail_for"] = "claude".into();
    std::fs::write(&fixture, serde_json::to_vec(&failed_values).unwrap()).unwrap();
    let a = start("claude", "failed");
    let b = start("codex", "held");
    let mut held = gate.take(2, 8);
    let a_at = held.iter().position(|(_, v)| v["harness"] == "claude").unwrap();
    let done = held.remove(a_at);
    let a_home = PathBuf::from(done.1["home"].as_str().unwrap());
    Gate::release(vec![done], b'1');
    checked(login_result(&w, &a, "failed"));
    assert!(!w.h.state.join("host/accounts/parallel-claude-failed.json").exists());
    assert!(!a_home.exists());
    assert_eq!(w.h.ok(&["account", "login-cancel", &a])["login"]["state"], "failed");
    assert_eq!(w.h.ok(&["account", "login-status", &b])["login"]["state"], "waiting");
    assert_eq!(checked(w.h.ok(&["account", "login-cancel", &b]))["login"]["state"], "cancelled");
    assert!(!Path::new(held[0].1["home"].as_str().unwrap()).exists());
    assert!(!w.h.state.join("host/accounts/parallel-codex-held.json").exists());
    drop(held);

    std::fs::write(
        &fixture,
        serde_json::to_vec(&serde_json::json!({"claude":token,"codex":values["codex"],"stubborn":true})).unwrap(),
    )
    .unwrap();
    // 로그인 자식이 죽어도 남아 PTY를 쥐는 자손. 연결을 쥔 동안만 산다.
    let alive = std::os::unix::net::UnixListener::bind(w.scripts.join("alive.sock")).unwrap();
    alive.set_nonblocking(true).unwrap();
    let mut descendants = Vec::new();
    let mut hold_descendants = || {
        for _ in 0..2 {
            let (stream, _) = wait_for("로그인 자손 준비", T, || alive.accept().ok());
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(T)).unwrap();
            let mut pid = String::new();
            BufReader::new(stream.try_clone().unwrap()).read_line(&mut pid).unwrap();
            descendants.push((stream, pid.trim().parse::<u32>().unwrap()));
        }
    };
    let a = start("claude", "cancel");
    let b = start("codex", "cancel");
    let held = gate.take(2, 8);
    hold_descendants();
    let ids = [&a, &a, &b];
    let results = std::thread::scope(|scope| {
        let barrier = Arc::new(std::sync::Barrier::new(ids.len()));
        let calls: Vec<_> = ids
            .iter()
            .map(|id| {
                let barrier = barrier.clone();
                let node = &w.h;
                scope.spawn(move || {
                    barrier.wait();
                    node.ok(&["account", "login-cancel", id])
                })
            })
            .collect();
        calls.into_iter().map(|c| c.join().unwrap()).collect::<Vec<_>>()
    });
    for v in results {
        let v = checked(v);
        assert_eq!(v["login"]["state"], "cancelled", "cancel 응답은 자식 종료·자료 정리 뒤의 최종 상태여야 한다");
    }
    for (_, v) in &held {
        assert!(
            !w.h.state.join(format!("host/accounts/parallel-{}-cancel.json", v["harness"].as_str().unwrap())).exists()
        );
        assert!(!Path::new(v["home"].as_str().unwrap()).exists());
        assert_ne!(
            unsafe { libc::kill(v["pid"].as_i64().unwrap() as i32, 0) },
            0,
            "취소 응답 뒤 로그인 자식이 없어야 한다"
        );
    }
    drop(held);
    start("claude", "shutdown");
    start("codex", "shutdown");
    let held = gate.take(2, 8);
    hold_descendants();
    w.lab.signal("host", libc::SIGTERM);
    assert!(w.lab.wait_exit("host", T).success());
    for (_, v) in &held {
        assert!(!Path::new(v["home"].as_str().unwrap()).exists());
    }
    drop(held);
    assert!(hits(&[w.h.state.clone(), w.lab.root.join("host.log")], &needles(&token, &encoded), &|_| false).is_empty());
    for (stream, pid) in descendants {
        assert!(lab::command_of(pid).is_some(), "로그인 자손이 PTY를 쥔 채 남아 있어야 한다");
        drop(stream);
        wait_for("로그인 자손 종료", T, || lab::command_of(pid).is_none().then_some(()));
    }
}

// 공식 저장 형식과 cwd 우선 조회를 흉내 낸다. 인증·키체인·실제 CLI는 열지 않는다.
const TRUST_HARNESS: &str = r#"#!/usr/bin/env python3
import os,sys,json,pathlib,socket,tomllib,subprocess,uuid
if sys.argv[1:]==['--version']:
    print('codex-cli 0.163.0');sys.exit(0)
kind=os.environ['ACCOUNT_KIND']
cwd=str(pathlib.Path.cwd().resolve())
home=pathlib.Path(os.environ['CODEX_HOME' if kind=='codex' else 'CLAUDE_CONFIG_DIR'])
assert home.is_relative_to(pathlib.Path(os.environ['ACCOUNT_PROOF']).parent), 'home escaped lab'
if kind=='codex':
    config=tomllib.loads((home/'config.toml').read_text())
    projects=config.get('projects',{})
    trusted=projects.get(cwd,{}).get('trust_level')=='trusted'
    settings={}
else:
    config=json.loads((home/'.claude.json').read_text())
    assert config.get('hasCompletedOnboarding') is True
    projects=config.get('projects',{})
    trusted=projects.get(cwd,{}).get('hasTrustDialogAccepted') is True
    settings=json.loads((home/'settings.json').read_text()) if (home/'settings.json').exists() else {}
    launch_settings=json.loads(pathlib.Path(sys.argv[sys.argv.index('--settings')+1]).read_text())
    # 격리 Claude 기록도 실제 hook → agent → 대화/계획 조회 경로를 거친다.
    sid=str(uuid.uuid4())
    transcript=home/'projects'/'fixture'/(sid+'.jsonl')
    transcript.parent.mkdir(parents=True,exist_ok=True)
    lines=[dict(type='assistant',message=dict(role='assistant',content=[dict(type='text',text='isolated-conversation-proof')])),
        dict(type='assistant',message=dict(content=[dict(type='tool_use',id='plan-call',name='TaskCreate',input=dict(subject='read isolated history'))])),
        dict(type='user',toolUseResult=dict(task=dict(id='1')),message=dict(content=[dict(type='tool_result',tool_use_id='plan-call',content='Task #1 created successfully')]))]
    transcript.write_text(''.join(json.dumps(line,separators=(',',':'))+'\n' for line in lines))
    subprocess.run([os.environ['ACCOUNT_AAA'],'hook','--agent','claude',json.dumps(dict(hook_event_name='SessionStart',session_id=sid,transcript_path=str(transcript),source='startup'))],check=True,stdout=subprocess.PIPE)
print('account-trust-ready' if trusted else 'Trust this folder?',flush=True)
if kind=='claude' and '--dangerously-skip-permissions' in sys.argv and not settings.get('skipDangerousModePermissionPrompt'):
    print('WARNING: Claude Code running in Bypass Permissions mode',flush=True)
h,p=os.environ['ACCOUNT_GATE'].split(':')
s=socket.create_connection((h,int(p)),timeout=30)
s.sendall((json.dumps(dict(tid=os.environ['AAA_THREAD'],phase=4,home=str(home),cwd=cwd,projects=projects,trusted=trusted,settings=settings,config=config,launch_settings=launch_settings if kind=='claude' else {}))+'\n').encode())
assert s.recv(1)==b'X'
"#;

fn account_onboarding_case(yolo: bool, args: &str, accepted: bool, machine: &str, advisor: bool) {
    let gate = Gate::new();
    let mut w = world("http://127.0.0.1:1", &gate, &aaa_test_support::token("local-auth"), TRUST_HARNESS);
    if machine == "labB" {
        w.add_remote();
    }
    let token = w.scripts.join("fake-token");
    std::fs::write(&token, aaa_test_support::token("local-claude")).unwrap();
    w.h.ok(&["account", "import", "token", "--harness", "claude", "--file", path_str(&token)]);
    w.h.ok(&["account", "default", "claude", "token"]);
    let task = w.task("onboarding.md", "가짜 첫 실행 검증");
    let host = w.h.cfg.join("host.toml");
    let original = std::fs::read_to_string(&host).unwrap();
    // 실제 사용자 홈 대신 가짜 원본 홈을 가리켜 advisor 외의 설정·인증 비전달도 확인한다.
    let source = w.scripts.join("source-claude");
    let source_config =
        serde_json::json!({"oauthAccount":{"accessToken":aaa_test_support::token("source")},"theme":"light"})
            .to_string();
    let mut source_settings = serde_json::json!({
        "env":{"ANTHROPIC_API_KEY":aaa_test_support::token("source")},
        "skipAutoPermissionPrompt":true,
        "permissions":{"defaultMode":"bypassPermissions"},
        "hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"exit 99"}]}]},
        "statusLine":{"type":"command","command":"exit 98"}
    });
    if advisor {
        source_settings["advisorModel"] = "fable".into();
    }
    let source_settings = source_settings.to_string();
    std::fs::write(source.join(".claude.json"), &source_config).unwrap();
    std::fs::write(source.join("settings.json"), &source_settings).unwrap();
    let config = original.replace("[profiles.token]\n", &format!("[profiles.token]\nargs={args}\n"));
    std::fs::write(&host, format!("{config}\n[safety.demo]\nyolo={yolo}\ntrust_screens=\"coordinator\"\n")).unwrap();
    let started = w.start(&[
        "--title",
        "계정 첫 실행",
        "--profile",
        "token",
        "--machine",
        machine,
        "--kind",
        "dir",
        "--task-file",
        &task,
    ]);
    let id = started["id"].as_str().unwrap();
    let ready = gate.take(1, 4);
    let proof = &ready[0].1;
    let expected =
        if accepted { serde_json::json!({"skipDangerousModePermissionPrompt":true}) } else { serde_json::json!({}) };
    assert_eq!(proof["settings"], expected, "{machine}/{yolo}/{args}: {proof}");
    let launch = &proof["launch_settings"];
    let mut expected_launch = aaa_agent::hooks::claude_settings(Path::new(lab::BIN));
    expected_launch["statusLine"] = serde_json::json!({"type":"command","command":format!("'{}' hook --agent quota", lab::BIN.replace('\'', "'\\''"))});
    if advisor {
        expected_launch["advisorModel"] = "fable".into();
    }
    assert_eq!(launch, &expected_launch, "advisorModel만 복사하고 aaa hooks·statusLine을 유지한다");
    let config = proof["config"].as_object().unwrap();
    assert_eq!(config.len(), 2, "인증·다른 사용자 설정을 복사하지 않는다: {proof}");
    assert_eq!(config["hasCompletedOnboarding"], true);
    assert!(proof["trusted"].as_bool().unwrap());
    let pane = w.show(id)["pane"].as_str().unwrap().to_string();
    let screen = w.h.screen(&pane);
    assert!(!screen.contains("WARNING: Claude Code running in Bypass Permissions mode"), "{screen}");
    Gate::release(ready, b'X');
    w.wait_show("가짜 첫 실행 종료", id, |v| v["agent"]["activity"] == "exited");
    assert_eq!(std::fs::read_to_string(source.join(".claude.json")).unwrap(), source_config);
    assert_eq!(std::fs::read_to_string(source.join("settings.json")).unwrap(), source_settings);
}

// 기본·yolo·분리/inline 옵션과 로컬/원격 경계를 남긴다.
macro_rules! onboarding_case {
    ($name:ident, $yolo:literal, $args:literal, $accepted:literal, $machine:literal) => {
        #[test]
        fn $name() {
            account_onboarding_case($yolo, $args, $accepted, $machine, false);
        }
    };
}

onboarding_case!(account_onboarding_default_local, false, "[]", false, "labA");

onboarding_case!(account_onboarding_yolo_remote, true, "[]", true, "labB");
onboarding_case!(
    account_onboarding_split_bypass_local,
    false,
    "[\"--permission-mode\",\"bypassPermissions\"]",
    true,
    "labA"
);

onboarding_case!(
    account_onboarding_inline_bypass_remote,
    false,
    "[\"--permission-mode=bypassPermissions\"]",
    true,
    "labB"
);

fn account_trust_case(policy: &str, profile: &str, machine: &str, kind: &str) {
    let gate = Gate::new();
    let mut w = world("http://127.0.0.1:1", &gate, &aaa_test_support::token("local-auth"), TRUST_HARNESS);
    if machine == "labB" {
        w.add_remote();
    }
    let file = w.scripts.join("fake-auth.json");
    std::fs::write(&file, serde_json::json!({"tokens":{"access_token":aaa_test_support::token("access"),"refresh_token":aaa_test_support::token("refresh")}}).to_string())
        .unwrap();
    w.h.ok(&["account", "import", "file", "--harness", "codex", "--file", path_str(&file)]);
    let token = w.scripts.join("fake-token");
    std::fs::write(&token, aaa_test_support::token("local-claude")).unwrap();
    w.h.ok(&["account", "import", "token", "--harness", "claude", "--file", path_str(&token)]);
    w.h.ok(&["account", "default", "codex", "file"]);
    w.h.ok(&["account", "default", "claude", "token"]);
    // 실제 worktree여도 본 저장소·부모·이웃 작업은 신뢰 목록에 넣지 않는다.
    git(&w.repo, &["init", "-b", "main"]);
    git(&w.repo, &["config", "user.name", "Example"]);
    git(&w.repo, &["config", "user.email", "test@example.com"]);
    git(&w.repo, &["add", "."]);
    git(&w.repo, &["commit", "-m", "fixture"]);
    let task = w.task("trust-task.md", "가짜 신뢰 시작 검증");
    std::fs::write(w.projects.join("demo/project.toml"), format!("trust_screens = {policy:?}\n")).unwrap();
    let mut args = vec![
        "--title",
        "격리 폴더 신뢰",
        "--profile",
        profile,
        "--machine",
        machine,
        "--kind",
        kind,
        "--task-file",
        &task,
    ];
    if kind == "worktree" {
        args.extend(["--repo", path_str(&w.repo)]);
    }
    let started = w.start(&args);
    let id = started["id"].as_str().unwrap();
    let ready = gate.take(1, 4);
    let proof = &ready[0].1;
    assert_eq!(proof["trusted"], policy == "coordinator", "{policy}/{profile}/{machine}/{kind}: {proof}");
    let projects = proof["projects"].as_object().unwrap();
    if policy == "coordinator" {
        assert_eq!(projects.len(), 1, "{proof}");
        assert!(projects.contains_key(proof["cwd"].as_str().unwrap()), "{proof}");
    } else {
        assert!(projects.is_empty(), "{proof}");
        let pane = w.show(id)["pane"].as_str().unwrap().to_string();
        w.h.wait_output(&pane, "Trust this folder?", T);
    }
    if profile == "token" {
        let pane = w.show(id)["pane"].as_str().unwrap().to_string();
        let chat = w.h.ok(&["pane", "chat", &pane]);
        assert!(chat.to_string().contains("isolated-conversation-proof"), "{chat}");
        w.wait_show("격리 Claude 계획 조회", id, |v| v["agent"]["plan"]["total"] == 1);
    }
    Gate::release(ready, b'X');
    w.wait_show("가짜 신뢰 harness 종료", id, |v| v["agent"]["activity"] == "exited");
    // 2A: harness 종료는 자리를 반환하지 않는다. 각 관찰을 마친 뒤 실제 resolve로 정리한다.
    let resolved = w.h.ok(&["thread", "resolve", "demo", id, "--skip-copy", "--keep-worktree"]);
    assert_eq!(resolved["status"], "resolved");
}

// 정책·harness·머신·폴더 형태의 네 경계를 남긴다. 나머지 직교 반복은 삭제한다.
macro_rules! trust_case {
    ($name:ident, $policy:literal, $profile:literal, $machine:literal, $kind:literal) => {
        #[test]
        fn $name() {
            account_trust_case($policy, $profile, $machine, $kind);
        }
    };
}
trust_case!(account_trust_coordinator_codex_local_dir, "coordinator", "file", "labA", "dir");
trust_case!(account_trust_coordinator_claude_remote_worktree, "coordinator", "token", "labB", "worktree");
trust_case!(account_trust_user_codex_local_worktree, "user", "file", "labA", "worktree");
trust_case!(account_trust_user_claude_remote_dir, "user", "token", "labB", "dir");

const FINISH_HARNESS: &str = r#"#!/usr/bin/env python3
import os,sys,json,pathlib,socket,subprocess,uuid
kind=os.environ['ACCOUNT_KIND']
if sys.argv[1:]==['--version']:
    print('codex-cli 0.163.0' if kind=='codex' else '2.1.304 (Claude Code)');sys.exit(0)
home=pathlib.Path(os.environ['CODEX_HOME' if kind=='codex' else 'CLAUDE_CONFIG_DIR'])
assert home.is_relative_to(pathlib.Path(os.environ['ACCOUNT_PROOF']).parent), 'home escaped lab'
assert home.name == kind+'-home', 'not an account home'
skill=home/'skills'/'finish'
reviewer=home/'agents'/'finish-reviewer.md'
files={}
for path in [*skill.rglob('*'), reviewer, *(home/'rules').rglob('*'), home/'CLAUDE.md', home/'AGENTS.override.md', home/'AGENTS.md']:
    assert not path.is_symlink(), path
    if path.is_file():
        assert path.stat().st_mode & 0o222 == 0, path
        if os.geteuid() != 0:
            try:
                with path.open('r+b'): raise AssertionError(f'writable: {path}')
            except PermissionError: pass
        files[str(path.relative_to(home))]=path.read_text()
for unrelated in ['skills/other/SKILL.md', 'agents/other.md', 'unrelated-settings.json']:
    assert not (home/unrelated).exists(), unrelated
resumed='--resume' in sys.argv or 'resume' in sys.argv
sid=str(uuid.uuid5(uuid.NAMESPACE_URL,str(home)))
payload=dict(hook_event_name='SessionStart',session_id=sid,source='resume' if resumed else 'startup')
subprocess.run([os.environ['ACCOUNT_AAA'],'hook','--agent',kind,json.dumps(payload)],check=True,stdout=subprocess.PIPE)
h,p=os.environ['ACCOUNT_GATE'].split(':')
s=socket.create_connection((h,int(p)),timeout=30)
s.sendall((json.dumps(dict(tid=os.environ['AAA_THREAD'],phase=5,home=str(home),files=files,resumed=resumed))+'\n').encode())
assert s.recv(1)==b'X'
"#;

fn account_finish_case(harness: &str, profile: &str) {
    let gate = Gate::new();
    let w = world("http://127.0.0.1:1", &gate, &aaa_test_support::token("local-auth"), FINISH_HARNESS);
    let source = w.scripts.join(format!("source-{harness}"));
    let extra = if harness == "claude" { "agents/finish-reviewer.md" } else { "skills/finish/agents/openai.yaml" };
    let skill = "skills/finish/SKILL.md";
    let retired = "skills/finish/references/retired.md";
    // harness마다 자기 전역 규칙만 받는다. 상대 도구의 규칙 파일은 원본 홈에만 남는다.
    let (rules, extra_rules, foreign) = if harness == "claude" {
        ("CLAUDE.md", "rules/style.md", "AGENTS.md")
    } else {
        ("AGENTS.md", "AGENTS.override.md", "CLAUDE.md")
    };
    let write = |rel: &str, content: &str| {
        let path = source.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    };
    for rel in [
        extra,
        skill,
        retired,
        rules,
        extra_rules,
        foreign,
        "skills/other/SKILL.md",
        "agents/other.md",
        "unrelated-settings.json",
    ] {
        write(rel, "first");
    }
    if harness == "codex" {
        write("agents/finish-reviewer.md", "Claude 전용");
    }
    let credential = if harness == "claude" {
        aaa_test_support::token("finish-claude")
    } else {
        serde_json::json!({"tokens":{"access_token":aaa_test_support::token("finish-codex-access"),"refresh_token":aaa_test_support::token("finish-codex-refresh")}}).to_string()
    };
    let file = w.scripts.join("credential-fixture");
    std::fs::write(&file, credential).unwrap();
    w.h.ok(&["account", "import", "finish-fixture", "--harness", harness, "--file", path_str(&file)]);
    let task = w.task("finish.md", "finish 전달 검증");
    let thread = w.start(&[
        "--title",
        "finish 전달",
        "--profile",
        profile,
        "--account",
        "finish-fixture",
        "--kind",
        "dir",
        "--task-file",
        &task,
    ]);
    let id = thread["id"].as_str().unwrap();
    let inspect = |expected: Value, resumed| {
        let ready = gate.take(1, 5);
        let proof = &ready[0].1;
        assert_eq!(proof["tid"], id);
        assert_eq!(proof["files"], expected);
        assert_eq!(proof["resumed"], resumed);
        let home = PathBuf::from(proof["home"].as_str().unwrap());
        let pane = w.wait_show("finish fixture hook", id, |v| v["agent"]["harness_session"].is_string())["pane"]
            .as_str()
            .unwrap()
            .to_string();
        let mut events = Events::connect(&w.h);
        Gate::release(ready, b'X');
        // 재개는 harness 활동과 별도로 갱신되는 pane 수명을 판정한다.
        events.wait("finish fixture pane 종료", T, |event| match event {
            FrontEvent::State { panes, .. } => panes
                .iter()
                .any(|p| p.id == pane && matches!(p.state, aaa_proto::SessionState::Exited { .. }))
                .then_some(()),
            _ => None,
        });
        (home, pane)
    };
    let (home, _) = inspect(
        serde_json::json!({skill: "first", retired: "first", extra: "first", rules: "first", extra_rules: "first"}),
        false,
    );
    write(skill, "updated");
    write(extra, "review updated");
    write(rules, "rules updated");
    std::fs::remove_file(source.join(retired)).unwrap();
    std::fs::remove_file(source.join(extra_rules)).unwrap();
    w.h.ok(&["thread", "restart", "demo", id, "--resume"]);
    let (resumed_home, _) =
        inspect(serde_json::json!({skill: "updated", extra: "review updated", rules: "rules updated"}), true);
    assert_eq!(resumed_home, home);
    // 격리 파일의 mode 변경과 복사가 원본에 닿지 않았다.
    assert_eq!(std::fs::read_to_string(source.join(skill)).unwrap(), "updated");
    assert!(!source.join(skill).metadata().unwrap().permissions().readonly());

    std::fs::rename(source.join("skills/finish"), source.join("removed-finish")).unwrap();
    std::fs::remove_file(source.join(rules)).unwrap();
    if harness == "claude" {
        std::fs::rename(source.join(extra), source.join("removed-reviewer.md")).unwrap();
    }
    w.h.ok(&["thread", "restart", "demo", id]);
    let (_, pane) = inspect(serde_json::json!({}), false);
    let log = std::fs::read_to_string(w.h.state.join("agent/sessions").join(pane).join("session-host.log")).unwrap();
    assert!(
        log.contains("사용자 파일 전달 실패") && log.contains("skills/finish") && log.contains("os error"),
        "{log}"
    );
    // 전역 규칙은 선택 파일이라 없어도 경고하지 않는다.
    assert!(!log.contains(rules) && !log.contains(extra_rules), "{log}");
    if harness == "claude" {
        assert!(log.contains("agents/finish-reviewer.md"), "{log}");
    }
}

#[test]
fn account_finish_claude_refreshes_skill_and_reviewer_on_resume() {
    account_finish_case("claude", "token");
}

#[test]
fn account_finish_codex_refreshes_skill_resources_on_resume() {
    account_finish_case("codex", "file");
}

/// 시험용 Codex id_token(서명은 가짜): 공식 CLI가 로그인 때 남기는 계정 정보 자리
fn id_token(email: &str, plan: &str) -> String {
    use base64::Engine;
    let claims = serde_json::json!({"email": email, "https://api.openai.com/auth": {"chatgpt_plan_type": plan}});
    format!("e30.{}.c2ln", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string()))
}

// 필요: 실제 새 CLI 요청→host→가짜 공식 로그인→별도 암호화 저장까지 잇고 실행 인증과 비노출을 보존한다.
#[test]
fn host_usage_login_separates_credentials_without_changing_execution() {
    let (execution, execution_nonce) = canary("usage-login-execution");
    let (access, access_nonce) = canary("usage-login-access");
    let (refresh, refresh_nonce) = canary("usage-login-refresh");
    let (provider_error, provider_nonce) = canary("usage-login-provider-error");
    let gate = Gate::new();
    let mut w = world("http://127.0.0.1:1", &gate, &execution, POLICY_HARNESS);
    let now = aaa_common::util::now_ms();
    install_login_fixture(
        &w,
        &gate,
        &serde_json::json!({
            "setup_no_identity":true,
        "claude": format!("sk-ant-oat01-{execution}"),
            "claude_json":{"oauthAccount":{"emailAddress":"me@example.com"}},
            "claude_auth":{"claudeAiOauth":{"accessToken":access,"refreshToken":refresh,"expiresAt":now+3_600_000,"scopes":["user:profile","user:inference"]}},
        }),
    );
    let start = w.h.ok(&["account", "login", "work", "--harness", "claude"]);
    Gate::release(gate.take(1, 8), b'1');
    login_result(&w, start["login"]["id"].as_str().unwrap(), "succeeded");
    let before = w.h.ok(&["account", "list"]);
    assert!(w.h.json(&["account", "usage-login", "work"]).is_err());
    let start = w.h.ok(&["account", "usage-login", "work", "--email", "me@example.com"]);
    assert_eq!(start["login"]["usage_only"], true);
    Gate::release(gate.take(1, 8), b'1');
    let done = login_result(&w, start["login"]["id"].as_str().unwrap(), "succeeded");
    let mut remembered = before.clone();
    remembered["accounts"][0]["email"] = "me@example.com".into();
    assert_eq!(remembered, w.h.ok(&["account", "list"]), "확인된 메일만 보관하고 실행 인증 판·시각·상태는 유지한다");
    assert_eq!(std::fs::read_dir(w.h.state.join("host/usage-accounts")).unwrap().count(), 1);
    let vault = std::fs::read_dir(w.h.state.join("host/usage-accounts")).unwrap().next().unwrap().unwrap().path();
    let original = std::fs::read(&vault).unwrap();
    install_login_fixture(
        &w,
        &gate,
        &serde_json::json!({"claude_auth":format!("Login failed: Token exchange failed (403): Forbidden {provider_error}"),"fail_for":"claude"}),
    );
    let failed_start = w.h.ok(&["account", "usage-login", "work"]);
    Gate::release(gate.take(1, 8), b'1');
    let failure = login_result(&w, failed_start["login"]["id"].as_str().unwrap(), "failed");
    assert_eq!(failure["login"]["error"], "Claude 인증 요청이 거부됐습니다");
    assert_eq!(original, std::fs::read(&vault).unwrap(), "실패한 새 로그인은 옛 조회 인증을 바꾸지 않는다");
    assert_eq!(remembered, w.h.ok(&["account", "list"]));
    w.h.ok(&["account", "email", "work", "corrected@example.com"]);
    remembered["accounts"][0]["email"] = "corrected@example.com".into();
    assert_eq!(remembered, w.h.ok(&["account", "list"]), "CLI 메일 수정도 실행 인증·시각을 유지한다");
    let find: Vec<_> = [
        (&execution, &execution_nonce),
        (&access, &access_nonce),
        (&refresh, &refresh_nonce),
        (&provider_error, &provider_nonce),
    ]
    .into_iter()
    .flat_map(|(value, nonce)| needles(value, nonce))
    .collect();
    for value in [start, done, failed_start, failure] {
        assert!(
            !find.iter().any(|(_, n)| value.to_string().as_bytes().windows(n.len()).any(|b| b == n)),
            "로그인 응답 누출"
        );
    }
    w.h.ticks(1);
    w.lab.signal("host", libc::SIGTERM);
    assert!(w.lab.wait_exit("host", T).success());
    let leak = hits(&[w.h.state.clone(), w.projects.clone(), w.lab.root.join("host.log")], &find, &|_| false);
    assert!(leak.is_empty(), "조회 인증 비밀이 남은 경로: {leak:?}");
}

// 필요: 만료 하루 전 host 선제 갱신(t-1688 답 1B)과 제공자 거부 원인 알림을 실제 tick·금고·가짜 제공자로 잇는다.
// 거부된 계정은 다시 로그인할 때까지 다시 묻지 않는다.
#[test]
fn host_renews_codex_auth_a_day_before_expiry_and_reports_the_provider_reason() {
    use base64::Engine;
    let exp = aaa_common::util::now_ms() / 1000 + 3600;
    // 서명 자리에 canary를 둔 JWT: 누출 검사가 그 조각을 찾는다
    let jwt = |sig: &str| {
        let claims = serde_json::json!({"exp": exp});
        format!("e30.{}.{sig}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(claims.to_string()))
    };
    let canaries: Vec<_> =
        ["renew-access0", "renew-refresh0", "renew-access1", "renew-refresh1", "stale-access", "stale-refresh"]
            .map(canary)
            .into_iter()
            .collect();
    let value = |i: usize| canaries[i].0.clone();
    let upstream = Upstream::new(vec![(jwt(&value(0)), value(1)), (value(2), value(3))]);
    let gate = Gate::new();
    let (legacy, legacy_hex) = canary("renew-legacy");
    let w = world(&format!("http://{}", upstream.addr), &gate, &legacy, POLICY_HARNESS);
    let list = |name: &str| -> Value {
        let listed = w.h.ok(&["account", "list"]);
        listed["accounts"].as_array().unwrap().iter().find(|a| a["name"] == name).cloned().unwrap_or_default()
    };
    let import = |name: &str, access: String, refresh: String| {
        let file = w.scripts.join(format!("{name}.json"));
        std::fs::write(
            &file,
            serde_json::json!({"tokens":{"access_token":access,"refresh_token":refresh}}).to_string(),
        )
        .unwrap();
        w.h.ok(&["account", "import", name, "--harness", "codex", "--file", path_str(&file)]);
    };
    import("work", jwt(&value(0)), value(1));
    w.h.ticks(1);
    // 금고 판이 먼저 올라가고 갱신 결과 metadata는 뒤에 저장된다. 결과 기록까지 기다린다.
    let work = wait_for("선제 갱신 결과 기록", T, || {
        Some(list("work")).filter(|a| a["version"] == 2 && a["refreshed_ms"].is_u64())
    });
    assert_eq!(upstream.calls.load(Ordering::SeqCst), 1);
    assert!(work["refreshed_ms"].is_u64() && work.get("refresh_failure").is_none(), "{work}");
    assert!(work.get("token_expires_ms").is_none(), "새 access token은 JWT가 아니라 만료를 모른다: {work}");
    import("stale", jwt(&value(4)), value(5));
    w.h.ticks(1);
    let stale = wait_for("제공자 거부", T, || Some(list("stale")).filter(|a| a["health"] == "rejected"));
    assert_eq!(stale["token_expires_ms"], exp * 1000, "{stale}");
    let f = &stale["refresh_failure"];
    assert_eq!(
        (&f["cause"], &f["status"], &f["code"], &f["relogin"]),
        (&"provider".into(), &401.into(), &"refresh_token_reused".into(), &true.into()),
        "{stale}"
    );
    w.h.ticks(1);
    assert_eq!(upstream.calls.load(Ordering::SeqCst), 2, "거부된 계정은 다시 로그인할 때까지 묻지 않는다");
    let alerts: Vec<_> = w.h.ok(&["inbox", "list", "demo", "--peek"])["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["item_kind"] == "account" && i["done"] != true)
        .map(|i| (i["subject"].as_str().unwrap().to_string(), i["summary"].as_str().unwrap().to_string()))
        .collect();
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert!(alerts[0].0 == "stale" && alerts[0].1.contains("OpenAI 응답 401 refresh_token_reused"), "{alerts:?}");
    let text = String::from_utf8(w.h.run(&["account", "list"]).stdout).unwrap();
    assert!(text.contains("갱신 실패(OpenAI 응답 401 refresh_token_reused)"), "{text}");
    let mut find = needles(&legacy, &legacy_hex);
    for (v, hex) in &canaries {
        find.extend(needles(v, hex));
    }
    let leak = hits(&[w.h.state.clone(), w.lab.root.join("host.log")], &find, &|_| false);
    assert!(leak.is_empty(), "비밀이 남은 경로: {leak:?}");
}

/// 관리 GUI W5a(plan §8.351): host 로그인은 공식 CLI가 알린 메일·plan·유효 기간과 인증 날짜를 남기고, 다시 로그인에 다른 메일이
/// 들어오면 옛 인증을 둔 채 사람이 고르기를 기다린다. 메일은 감사·알림·로그·프로젝트 파일에 나오지 않는다
#[test]
fn host_relogin_checks_the_email_and_asks_before_switching() {
    let (legacy, _) = canary("legacy");
    let (raw, _) = canary("relogin-claude");
    let upstream = Upstream::new(vec![]);
    let gate = Gate::new();
    let w = world(&format!("http://{}", upstream.addr), &gate, &legacy, POLICY_HARNESS);
    let codex = |email: &str, plan: &str, n: u32| serde_json::json!({"tokens":{"access_token":aaa_test_support::token(&format!("access-{n}")),"refresh_token":aaa_test_support::token(&format!("refresh-{n}")),"id_token":id_token(email, plan)}});
    let mut values = serde_json::json!({
        "claude": format!("Your OAuth token (valid for 3 days):\nsk-ant-oat01-{raw}"),
        "claude_json": {"oauthAccount": {"emailAddress": "ci@example.com"}},
        "codex": codex("work@example.com", "plus", 1),
    });
    let fixture = install_login_fixture(&w, &gate, &values);
    let login = |name: &str, harness: &str, expected: &str| {
        let start = w.h.ok(&["account", "login", name, "--harness", harness]);
        let id = start["login"]["id"].as_str().unwrap().to_string();
        Gate::release(gate.take(1, 8), b'1');
        (start, login_result(&w, &id, expected), id)
    };
    let account = |name: &str| {
        w.h.ok(&["account", "list"])["accounts"].as_array().unwrap().iter().find(|a| a["name"] == name).unwrap().clone()
    };

    let (start, done, _) = login("work", "codex", "succeeded");
    assert!(start["login"]["expect_email"].is_null(), "새 별칭은 확인할 메일이 없다");
    assert_eq!(done["login"]["email"], "work@example.com");
    let first = account("work");
    assert_eq!(
        (&first["email"], &first["plan"], &first["health"]),
        (&"work@example.com".into(), &"plus".into(), &"ok".into())
    );
    assert!(first["first_auth_ms"].is_u64() && first["first_auth_ms"] == first["last_auth_ms"], "{first}");
    assert!(first["expires_ms"].is_null(), "Codex는 갱신으로 이어 가 만료 시각을 모른다");
    // 사람이 읽는 목록: 메일·plan·날짜(UTC)·상태
    let text = String::from_utf8(w.h.run(&["account", "list"]).stdout).unwrap();
    let day = &aaa_common::util::utc_text(first["first_auth_ms"].as_u64().unwrap())[..10];
    assert!(
        text.contains(&format!("work\tcodex\t판 1\twork@example.com\tplus\t최초 {day}\t최근 {day}\t정상")),
        "{text}"
    );

    // Claude: `.claude.json`의 메일과 「valid for 3 days」 → 곧 만료 알림(별칭만, 메일 없음)
    let (_, done, _) = login("ci", "claude", "succeeded");
    assert_eq!(done["login"]["email"], "ci@example.com");
    let ci = account("ci");
    assert_eq!(ci["health"], "expiring", "{ci}");
    let left = ci["expires_ms"].as_u64().unwrap() - ci["last_auth_ms"].as_u64().unwrap();
    assert!((3 * 86_400_000 - 60_000..=3 * 86_400_000).contains(&left), "{left}");
    let items = w.h.ok(&["inbox", "list", "demo", "--peek"])["items"].as_array().unwrap().clone();
    let alerts: Vec<_> = items.iter().filter(|i| i["item_kind"] == "account").collect();
    assert_eq!(alerts.len(), 1, "{alerts:?}");
    assert_eq!((&alerts[0]["subject"], &alerts[0]["event"]), (&"ci".into(), &"곧 만료".into()));
    assert!(alerts[0]["summary"].as_str().unwrap().starts_with("확인 필요: "));

    // 같은 메일로 다시 로그인: 최초 날짜는 그대로, 「이 메일로 로그인하세요」
    let (start, _, _) = login("work", "codex", "succeeded");
    assert_eq!(start["login"]["expect_email"], "work@example.com");
    let again = account("work");
    assert_eq!((&again["first_auth_ms"], &again["version"]), (&first["first_auth_ms"], &2.into()));

    // 다른 메일: 금고를 바꾸지 않고 기다린다 → 그대로 두기
    values["codex"] = codex("other@example.com", "pro", 2);
    std::fs::write(&fixture, serde_json::to_vec(&values).unwrap()).unwrap();
    let (_, waiting, id) = login("work", "codex", "mismatch");
    assert_eq!(
        (&waiting["login"]["expect_email"], &waiting["login"]["email"]),
        (&"work@example.com".into(), &"other@example.com".into())
    );
    let text = String::from_utf8(w.h.run(&["account", "login-status", &id]).stdout).unwrap();
    assert!(text.contains(&format!("aaa account login-confirm {id} --switch")), "{text}");
    assert_eq!(account("work")["version"], 2, "고르기 전에는 옛 인증 그대로");
    assert!(
        w.h.json(&["account", "login", "work", "--harness", "codex"]).is_err(),
        "확인 대기 중 같은 별칭 로그인 거부"
    );
    let kept = w.h.ok(&["account", "login-confirm", &id, "--keep"]);
    assert_eq!(kept["login"]["state"], "kept");
    assert_eq!((&account("work")["email"], &account("work")["version"]), (&"work@example.com".into(), &2.into()));
    assert!(w.h.json(&["account", "login-confirm", &id, "--switch"]).is_err(), "한 번 고른 것은 다시 고르지 않는다");

    // 다시 다른 메일 → 바꾸기: 새 메일·plan, 최초 날짜도 새로
    let (_, _, id) = login("work", "codex", "mismatch");
    let switched = w.h.ok(&["account", "login-confirm", &id, "--switch"]);
    assert_eq!(switched["login"]["state"], "succeeded");
    let now = account("work");
    assert_eq!((&now["email"], &now["plan"], &now["version"]), (&"other@example.com".into(), &"pro".into(), &3.into()));
    assert!(now["first_auth_ms"].as_u64() > first["first_auth_ms"].as_u64(), "{now}");

    // 메일은 화면·목록에만: 감사 기록은 별칭과 선택만 남긴다
    let db = w.h.state.join("host/host.db");
    let audit: Vec<(String, String)> = {
        let c = rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let mut st = c.prepare("SELECT action, detail FROM audit WHERE action LIKE 'account%' ORDER BY ts").unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
    };
    let confirms: Vec<_> =
        audit.iter().filter(|(a, _)| a == "account_login_confirm").map(|(_, d)| d.as_str()).collect();
    assert_eq!(confirms, ["work keep", "work switch"], "{audit:?}");
    assert!(audit.iter().all(|(_, d)| !d.contains('@')), "{audit:?}");
    // 알림함·로그·프로젝트 파일에도 없다(host DB의 계정 기록과 fixture는 뺀다)
    w.h.ticks(1);
    let found = hits(std::slice::from_ref(&w.lab.root), &[("메일".into(), b"@example.com".to_vec())], &|p| {
        p.starts_with(&w.scripts) || p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("host.db"))
    });
    assert!(found.is_empty(), "{found:?}");
}

/// 판 조회 실패 뒤에도 실제 실행을 시도하며, 실행 실패의 원인 사슬을 CLI까지 보존한다.
#[test]
fn account_spawn_failure_keeps_session_host_pid_and_underlying_error() {
    let gate = Gate::new();
    let w = world("http://127.0.0.1:1", &gate, &aaa_test_support::token("local-auth"), "#!/missing-account-harness\n");
    let auth = w.scripts.join("fake-auth.json");
    std::fs::write(&auth, serde_json::json!({"tokens":{"access_token":aaa_test_support::token("access"),"refresh_token":aaa_test_support::token("refresh")}}).to_string())
        .unwrap();
    w.h.ok(&["account", "import", "work", "--harness", "codex", "--file", path_str(&auth)]);
    let account_dir = w.h.state.join("agent/account-runs/demo/t-0001");
    std::fs::create_dir_all(&account_dir).unwrap();
    std::os::unix::fs::symlink(&w.scripts, account_dir.join("codex-home")).unwrap();
    let task = w.task("task.txt", "실제 자식 실행 실패의 원인을 확인한다");
    let result = w.h.json(&[
        "thread",
        "start",
        "demo",
        "--title",
        "실행 실패",
        "--profile",
        "file",
        "--account",
        "work",
        "--task-file",
        &task,
    ]);
    let message = match result {
        Err(error) => error,
        Ok(started) => {
            let failed =
                w.wait_show("실행 실패 원인", started["id"].as_str().unwrap(), |v| v["status"] == "failed");
            failed["error"].as_str().unwrap().to_string()
        }
    };
    for expected in [
        "계정 pane을 시작하지 못했다",
        "session host가 준비되지 않았다",
        "pid=",
        "종료=",
        "인증 홈은 symlink일 수 없다",
    ] {
        assert!(message.contains(expected), "{expected}: {message}");
    }
    assert!(
        !message.contains(&aaa_test_support::token("access")) && !message.contains(&aaa_test_support::token("refresh"))
    );
}

/// 실기 send와 같은 한 바이트 입력 → 실제 host/agent/PTY/VT를 거쳐 다음 키 전에 보인다.
#[test]
fn authenticated_terminal_echo_does_not_wait_for_the_next_ascii_key() {
    let gate = Gate::new();
    let secret: String = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789"
        .chars()
        .map(|c| format!("{c}~~~~~~~~~~~"))
        .collect();
    let script = r#"#!/usr/bin/env python3
import os,sys,tty
if sys.argv[1:]==['--version']:
    print('fixture');sys.exit(0)
tty.setraw(0)
os.write(1,b'echo-ready!\r\n')
while True:
    data=os.read(0,1)
    if not data or data==b'\x03': break
    os.write(1,data)
"#;
    let w = world("http://127.0.0.1:1", &gate, &secret, script);
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    rt.block_on(async {
        use aaa_proto::{B64, FrontRequest, FrontResponse};
        let mut client = aaa_common::front::FrontClient::connect_as(&w.h.state, "input-echo-test").await.unwrap();
        let pane = match client
            .call(FrontRequest::PaneRun {
                machine: Some("labA".into()),
                name: None,
                argv: vec![],
                cwd: Some(path_str(&w.scripts).into()),
                cols: Some(120),
                rows: Some(32),
                profile: Some("token".into()),
            })
            .await
            .unwrap()
            .unwrap()
        {
            FrontResponse::Pane(p) => p.id,
            other => panic!("pane 시작: {other:?}"),
        };
        w.h.wait_output(&pane, "echo-ready!", T);
        let mut expected = String::new();
        for ch in "status aaa123! 한글".chars() {
            let text = ch.to_string();
            client
                .call(FrontRequest::PaneInput { pane: pane.clone(), data: B64(text.into_bytes()) })
                .await
                .unwrap()
                .unwrap();
            expected.push(ch);
            // 다음 키를 보내서 앞 글자를 풀지 않는다. VT에 나타난 사건으로만 진행한다.
            w.h.wait_output(&pane, expected.trim_end(), T);
        }
        client.call(FrontRequest::PaneInput { pane, data: B64(vec![3]) }).await.unwrap().unwrap();
    });
}

/// 실행 중 이름 변경·옛 이름 재등록 뒤에도 같은 run의 갱신과 재개가 원래 계정을 사용한다.
#[test]
fn renamed_running_account_refreshes_and_resumes_without_rebinding_to_reused_name() {
    let (token, _) = canary("rename-access");
    let (refresh, _) = canary("rename-refresh");
    let renewed = aaa_test_support::token("rename-renewed-access");
    let renewed_refresh = aaa_test_support::token("rename-renewed-refresh");
    let upstream = Upstream::new(vec![(token.clone(), refresh.clone()), (renewed.clone(), renewed_refresh)]);
    let gate = Gate::new();
    let mut w =
        world(&format!("http://{}", upstream.addr), &gate, &aaa_test_support::token("local-auth"), POLICY_HARNESS);
    let auth = w.scripts.join("rename-auth.json");
    std::fs::write(&auth, serde_json::json!({"tokens":{"access_token":token,"refresh_token":refresh}}).to_string())
        .unwrap();
    for _ in 0..3 {
        w.h.ok(&["account", "import", "before", "--harness", "codex", "--file", path_str(&auth)]);
    }
    assert_eq!(w.h.ok(&["account", "list"])["accounts"][0]["version"], 3);
    w.h.ok(&["account", "default", "codex", "before"]);
    w.h.ok(&["account", "rename", "before", "after"]);
    assert_eq!(w.h.ok(&["account", "default", "codex"])["defaults"][0]["account"], "after");
    assert!(!w.h.state.join("host/accounts/before.json").exists());
    let task = w.task("rename-task.txt", "바뀐 계정으로 시작한다");
    let started = w.start(&["--title", "바뀐 별칭", "--profile", "file", "--task-file", &task]);
    assert_eq!(started["account"], "after");
    let first = gate.take(1, 0);
    assert_eq!(first[0].1["token"], sha(&token));
    w.h.ok(&["account", "rename", "after", "again"]);
    let id = started["id"].as_str().unwrap();
    assert_eq!(w.show(id)["account"], "after");
    assert_eq!(w.h.ok(&["account", "default", "codex"])["defaults"][0]["account"], "again");
    let home = first[0].1["home"].clone();
    let other = aaa_test_support::token("rename-reused-name-access");
    std::fs::write(&auth, serde_json::json!({"tokens":{"access_token":other,"refresh_token":other}}).to_string())
        .unwrap();
    w.h.ok(&["account", "import", "after", "--harness", "codex", "--file", path_str(&auth)]);
    w.lab.kill("host");
    w.lab.spawn_env(
        "rename-host2",
        &w.h,
        &["host"],
        &[("AAA_TEST_ACCOUNT_REFRESH_ORIGIN", &format!("http://{}", upstream.addr)), ("AAA_LOG", "trace")],
    );
    wait_for("이름 변경 뒤 host 재접속", T, || w.h.connected("labA").then_some(()));
    assert_eq!(w.show(id)["account"], "after");
    Gate::release(first, b'R');
    let last = gate.take(1, 1);
    assert_eq!(last[0].1["token"], sha(&renewed));
    assert_eq!(upstream.calls.load(Ordering::SeqCst), 1);
    Gate::release(last, b'X');
    w.wait_show("변경 계정 작업 종료", id, |v| v["agent"]["activity"] == "exited");
    w.h.ok(&["thread", "restart", "demo", id, "--resume"]);
    let resumed = gate.take(1, 0);
    assert_eq!(resumed[0].1["token"], sha(&renewed));
    assert_eq!(resumed[0].1["home"], home, "기록 홈을 유지한다");
    assert_eq!(resumed[0].1["resume"], true);
    assert_eq!(w.show(id)["account"], "after");
    Gate::release(resumed, b'1');
    Gate::release(gate.take(1, 1), b'X');
    w.wait_show("재개 작업 종료", id, |v| v["agent"]["activity"] == "exited");
}

/// 필요: 사용량 인증 오류가 남아도 재시작한 host가 마지막 잔량으로 골라 자식에게 해당 인증을 전달한다.
#[test]
fn automatic_assignment_uses_persisted_weekly_quota_after_host_restart() {
    let gate = Gate::new();
    let harness = r#"#!/usr/bin/env python3
import sys
if sys.argv[1:]==['--version']:
    print('fixture');sys.exit(0)
import os,json,socket,hashlib
h,p=os.environ['ACCOUNT_GATE'].split(':')
s=socket.create_connection((h,int(p)),timeout=5)
token=os.environ['CLAUDE_CODE_OAUTH_TOKEN']
s.sendall((json.dumps(dict(phase=0,token=hashlib.sha256(token.encode()).hexdigest()))+'\n').encode())
assert s.recv(1)==b'X'
"#;
    let mut w = world("http://127.0.0.1:0", &gate, &aaa_test_support::token("unused-profile"), harness);
    let now = aaa_common::util::now_ms();
    let mut expected = String::new();
    for name in ["low", "high"] {
        let token = aaa_test_support::token(&format!("quota-{name}"));
        let path = w.scripts.join(format!("{name}.token"));
        std::fs::write(&path, &token).unwrap();
        w.h.ok(&["account", "import", name, "--harness", "claude", "--file", path_str(&path)]);
        if name == "high" {
            expected = sha(&token);
        }
    }
    w.lab.kill("host");
    for (name, used) in [("low", 89.0), ("high", 35.0)] {
        let problem = if name == "high" { "expired" } else { "disconnected" };
        let auth: Value =
            serde_json::from_slice(&std::fs::read(w.h.state.join(format!("host/accounts/{name}.json"))).unwrap())
                .unwrap();
        let observed = now - 3_600_000;
        let entry = serde_json::json!({
            "generation": auth["generation"], "attempted_ms": now, "next_ms": now + 60_000,
            "readings": {"pane": {"machine":"mac-a", "received_at_ms":now,
                "snapshot": {"generation": auth["generation"], "source":"claude_statusline",
                    "sampled_at_ms": now, "problem":problem, "retry_at_ms":null,
                    "windows":[{"limit_id":"claude", "window_id":"seven_day", "scope":null,
                        "duration_mins":10080, "used_percent":used, "observed_at_ms":observed,
                        "resets_at_ms":now + 86_400_000}]}}}
        });
        let db = rusqlite::Connection::open(w.h.state.join("host/host.db")).unwrap();
        db.execute(
            "INSERT OR REPLACE INTO meta(key,value) VALUES(?1,?2)",
            rusqlite::params![format!("account-quota-v1/{name}"), entry.to_string()],
        )
        .unwrap();
    }
    w.spawn_host("host-restarted");
    w.h.wait_connected("labA", T);
    let task = w.task("quota-task.txt", "마지막 주간 잔량으로 배정한다");
    let started = w.start(&["--title", "잔량 배정", "--profile", "plain", "--task-file", &task]);
    assert_eq!(started["account"], "high");
    let child = gate.take(1, 0);
    assert_eq!(child[0].1["token"], expected, "선택한 계정의 인증이 실제 자식에게 전달된다");
    Gate::release(child, b'X');
}

/// 필요: 실행 명세의 실제 statusLine 명령→인증된 hook→agent 저장을 고정 sleep 없이 확인한다.
#[test]
fn claude_statusline_diagnostic_records_missing_and_rejected_windows_without_raw_input() {
    let gate = Gate::new();
    let harness = r#"#!/usr/bin/env python3
import sys
if sys.argv[1:]==['--version']:
    print('fixture');sys.exit(0)
import os,json,pathlib,socket,shlex,time,subprocess
settings=json.loads(pathlib.Path(sys.argv[sys.argv.index('--settings')+1]).read_text())
command=shlex.split(settings['statusLine']['command'])
secret=os.environ['CLAUDE_CODE_OAUTH_TOKEN']
reset=int(time.time())+86400
payloads=[
    {'rate_limits':{'five_hour':{'used_percentage':40,'resets_at':reset},'seven_day':{'used_percentage':9,'resets_at':reset}}},
    {'rate_limits':{'seven_day':{'used_percentage':10,'resets_at':reset}}},
    {'rate_limits':{'five_hour':{'used_percentage':secret,'resets_at':secret},secret:secret},'token':secret,'messages':[secret]}
]
for phase,payload in enumerate(payloads):
    subprocess.run(command,input=json.dumps(payload).encode(),check=True,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
    h,p=os.environ['ACCOUNT_GATE'].split(':')
    s=socket.create_connection((h,int(p)),timeout=5)
    s.sendall((json.dumps(dict(tid=os.environ['AAA_THREAD'],phase=phase))+'\n').encode())
    assert s.recv(1)==[b'1',b'2',b'X'][phase]
    s.close()
"#;
    let (token, nonce) = canary("quota-diagnostic");
    let w = world("http://127.0.0.1:1", &gate, &aaa_test_support::token("unused-profile"), harness);
    let auth = w.scripts.join("diagnostic-token");
    std::fs::write(&auth, &token).unwrap();
    w.h.ok(&["account", "import", "work", "--harness", "claude", "--file", path_str(&auth)]);
    let task = w.task("diagnostic-task.txt", "상태줄 한도 진단");
    let started = w.start(&["--title", "한도 진단", "--profile", "token", "--account", "work", "--task-file", &task]);
    let id = started["id"].as_str().unwrap();
    let first = gate.take(1, 0);
    let pane = w.show(id)["pane"].as_str().unwrap().to_string();
    let path = w.h.state.join("agent/sessions").join(&pane).join("quota.json");
    let read = || serde_json::from_slice::<Value>(&std::fs::read(&path).unwrap()).unwrap();
    let first_quota = read();
    assert_eq!(first_quota["input_missing"], serde_json::json!([]));
    assert_eq!(first_quota["input_diagnostic"]["five_hour"]["decision"], "accepted");
    assert_eq!(first_quota["input_diagnostic"]["seven_day"]["decision"], "accepted");
    Gate::release(first, b'1');
    let second = gate.take(1, 1);
    let second_quota = read();
    assert_eq!(second_quota["input_missing"], serde_json::json!([300]));
    assert_eq!(second_quota["input_diagnostic"]["five_hour"]["decision"], "missing");
    assert_eq!(second_quota["input_diagnostic"]["seven_day"]["decision"], "accepted");
    assert_eq!(second_quota["windows"][0], first_quota["windows"][0], "없는 창의 숫자·시각은 보존한다");
    assert_eq!(second_quota["windows"][1]["used_percent"], 10.0);
    Gate::release(second, b'2');
    let third = gate.take(1, 2);
    let third_quota = read();
    assert_eq!(third_quota["input_missing"], serde_json::json!([10080]));
    assert_eq!(third_quota["input_diagnostic"]["five_hour"]["decision"], "invalid_percentage");
    assert_eq!(third_quota["input_diagnostic"]["five_hour"]["reset"], "invalid");
    assert_eq!(third_quota["input_diagnostic"]["seven_day"]["decision"], "missing");
    assert_eq!(third_quota["windows"], second_quota["windows"], "거부된 입력도 마지막 정상 숫자를 바꾸지 않는다");
    assert_eq!(third_quota["input_diagnostic"]["received_at_ms"], third_quota["sampled_at_ms"]);
    assert!(!third_quota.to_string().contains("messages"));
    assert!(
        hits(std::slice::from_ref(&path), &needles(&token, &nonce), &|_| false).is_empty(),
        "진단에 비밀 조각 노출"
    );
    Gate::release(third, b'X');
    w.wait_show("진단용 가짜 pane 종료", id, |v| v["agent"]["activity"] == "exited");
}

/// 이름 변경 뒤 새 기본·자동 배정이 새 이름과 다시 로그인한 Codex 인증을 사용한다.
#[test]
fn renamed_codex_default_auto_assignment_and_relogin_use_the_new_name() {
    let gate = Gate::new();
    let w = world("http://127.0.0.1:1", &gate, &aaa_test_support::token("unused-profile"), POLICY_HARNESS);
    let auth = w.scripts.join("rename-relogin.json");
    let original = aaa_test_support::token("codex-before-relogin");
    let fresh = aaa_test_support::token("codex-after-relogin");
    std::fs::write(&auth, serde_json::json!({"tokens":{"access_token":original,"refresh_token":original,"id_token":id_token("work@example.com", "plus")}}).to_string()).unwrap();
    for _ in 0..3 {
        w.h.ok(&["account", "import", "before", "--harness", "codex", "--file", path_str(&auth)]);
    }
    w.h.ok(&["account", "default", "codex", "before"]);
    w.h.ok(&["account", "rename", "before", "after"]);
    // 기본 계정은 자동 배정에서 잠시 빼도 새 이름을 유지한다.
    w.h.ok(&["account", "pool", "remove", "after"]);
    let task = w.task("renamed-default.txt", "새 이름 기본 인증");
    let started = w.start(&["--title", "새 기본", "--profile", "file", "--task-file", &task]);
    assert_eq!(started["account"], "after");
    let first = gate.take(1, 0);
    assert_eq!(first[0].1["token"], sha(&original));
    Gate::release(first, b'X');
    Gate::release(gate.take(1, 1), b'X');
    w.wait_show("기본 계정 작업 종료", started["id"].as_str().unwrap(), |v| v["agent"]["activity"] == "exited");
    install_login_fixture(
        &w,
        &gate,
        &serde_json::json!({"codex":{"tokens":{"access_token":fresh,"refresh_token":fresh,"id_token":id_token("work@example.com", "plus")}}}),
    );
    let login = w.h.ok(&["account", "login", "after", "--harness", "codex"]);
    assert_eq!(login["login"]["expect_email"], "work@example.com");
    Gate::release(gate.take(1, 8), b'1');
    login_result(&w, login["login"]["id"].as_str().unwrap(), "succeeded");
    assert_eq!(w.h.ok(&["account", "default", "codex"])["defaults"][0]["account"], "after");
    assert!(!w.h.state.join("host/accounts/before.json").exists());
    w.h.ok(&["account", "pool", "add", "after"]);
    // 관측이 없는 계정도 기존 정책의 1건 시험 배정으로 실제 실행 인증을 확인한다.
    let started = w.start(&["--title", "재로그인 자동 배정", "--profile", "file", "--task-file", &task]);
    let assigned =
        w.wait_show("이름 변경 계정 자동 배정", started["id"].as_str().unwrap(), |v| v["account"] == "after");
    assert_eq!(assigned["account"], "after");
    let first = gate.take(1, 0);
    assert_eq!(first[0].1["token"], sha(&fresh));
    Gate::release(first, b'X');
    Gate::release(gate.take(1, 1), b'X');
}
