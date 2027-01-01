use super::*;
use std::os::unix::fs::PermissionsExt;

const LOGIN: &str = "operator@example.com";

/// 실제 CLI와 같은 순서로 신뢰 창, 상태줄 오류, 배너가 남은 입력창을 그린다.
/// PTY에서 본문이 상자에 보일 때까지 Enter를 받지 않고, 받은 줄의 hook을 실제로 실행한다.
const HARNESS: &str = r#"#!/usr/bin/env python3
import json, os, subprocess, sys, tty, uuid
from pathlib import Path

if sys.argv[1:] == ["models"]:
    print("test-high\tTest High")
    sys.exit(0)
legacy = "@DIALOG@" == "legacy"
if sys.argv[1:] == ["--help"]:
    print("  --sandbox" if legacy else "  --settings   session settings", file=sys.stderr)
    sys.exit(0)
assert "--sandbox" in sys.argv and "--dangerously-skip-permissions" in sys.argv
assert "AAA_AGY_TRUST_CWD" not in os.environ
assert sys.argv.count("--settings") == (0 if legacy else 1)
settings = {} if legacy else json.loads(sys.argv[sys.argv.index("--settings") + 1])
if not legacy:
    assert settings["agentMode"] == "" and settings["statusLine"]["stack_with_default"]
    assert "agy-status" in settings["statusLine"]["command"]
if "trustedWorkspaces" in settings:
    assert settings["trustedWorkspaces"] == [os.getcwd()]
tty.setraw(0)
conversation = str(uuid.uuid4())

def hook(name, payload):
    subprocess.run([@BIN@, "hook", "--agent", name, json.dumps(payload)], check=True, stdout=subprocess.DEVNULL)

def status(state):
    hook("agy-status", {"product": "antigravity", "email": " @LOGIN@ ", "sandbox": {"enabled": True},
                        "agent_state": state, "conversation_id": conversation})

def draw(*lines):
    sys.stdout.write("\x1b[2J\x1b[H" + "\r\n".join(lines))
    sys.stdout.flush()

workspace = os.getcwd() + {"other": "/nested", "space": " "}.get("@DIALOG@", "")
def trust(yes):
    # agy 1.5.25 draws the explanation and then its model on the row after the footer.
    draw("Accessing workspace:", "", "\x1b[1m" + workspace + "\x1b[m", "",
         "Do you trust the contents of this project?", "",
         "Antigravity CLI requires permission to read, edit, and execute files here.", "",
         ("> " if yes else "  ") + "Yes, I trust this folder",
         ("  " if yes else "> ") + "No, exit", "",
         "  ↑/↓ Navigate · enter Confirm\x1b[13;100H\x1b[1K \x1b[2mGemini 4 Neon · high\x1b[m")

if "@DIALOG@" != "session" or "trustedWorkspaces" not in settings:
    trust("@DIALOG@" != "no")
    if "@DIALOG@" == "no":
        assert os.read(0, 1024) == b"\x1b[A", "Enter reached the selected No option"
        trust(True)
    assert os.read(0, 1024) == b"\r", "brief or wrong key entered the trust dialog"
if "--conversation" in sys.argv:
    conversation = str(uuid.UUID(sys.argv[sys.argv.index("--conversation") + 1]))
    status("working")
    draw("fixture: resumed " + conversation)
    os.read(0, 1)
    sys.exit(0)
status("error")

rule = "─" * 30
banner = "Auto is now the default agent mode"
sys.stdout.write("\x1b[?2004h")
draw(banner, rule, ">", rule, "? for shortcuts    Gemini 4 Neon · high")
paste = b""
while True:
    chunk = os.read(0, 1024)
    if chunk == b"\r":
        break
    assert chunk and b"\r" not in chunk
    paste += chunk
    if paste.endswith(b"\x1b[201~"):
        assert paste.startswith(b"\x1b[200~")
        line = paste[6:-6].decode()
        draw(banner, rule, "> " + line, rule, "     Gemini 4 Neon · high")
brief = ".aaa/demo-" + os.environ["AAA_THREAD"] + "/brief.md"
assert line == brief + "를 읽고 그대로 하라.", line
assert Path(brief).read_text(encoding="utf-8")
hook("agy-pre-invocation", {"conversationId": conversation, "lastUserInput": line})
status("working")
draw("fixture: brief received", "─── esc to cancel")
@AFTER_BRIEF@
"#;

const WITHDRAW_AFTER_BRIEF: &str = r#"
import socket
with socket.create_connection(("127.0.0.1", @PORT@)) as gate:
    assert gate.recv(1) == b"i"
    task = "● [15:19:26] 1h 6m timer running"
    width = os.get_terminal_size().columns
    top = "─" * width
    bottom = "─" * (width - 10) + " ctx 0% ──"
    draw(top, ">", task, bottom, "? for shortcuts · 1 task    Gemini 4 Neon · high")
    status("idle")
    expected = b"\x1b[200~KEEP-THIS\x1b[201~"
    paste = b""
    while len(paste) < len(expected):
        chunk = os.read(0, len(expected) - len(paste))
        assert chunk
        paste += chunk
        assert expected.startswith(paste), paste
    # 이미 첫 글이 PTY에 들어왔지만 입력창은 시험이 풀 때까지 그리지 않는다.
    gate.sendall(b"p")
    assert gate.recv(1) == b"c"
    draw(top, "> KEEP-THIS", task, bottom, "     Gemini 4 Neon · high")
    assert os.read(0, 1024) == b"\r"
    hook("agy-pre-invocation", {"conversationId": conversation, "lastUserInput": "KEEP-THIS"})
    status("working")
    draw("fixture: KEEP-THIS received", "─── esc to cancel")
os.read(0, 1)
"#;

#[test]
fn coordinator_withdraws_only_before_queued_pty_input_starts() {
    use std::io::{Read, Write};
    use std::net::TcpListener;

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let (w, env) = agy_world("coordinator", false, LOGIN, "own");
    let tail = WITHDRAW_AFTER_BRIEF.replace("@PORT@", &listener.local_addr().unwrap().port().to_string());
    install_harness(&w.scripts.join("agy"), "own", &tail);
    let mut w = world_start(w, env);
    let mut flow = w.lab.follow("message-withdraw", &w.h, "demo");
    let coordinator = w.h.ok(&["project", "open", "demo", "--profile", "fake"]);
    let coordinator = coordinator["pane"]["id"].as_str().unwrap();
    w.wait_screen(coordinator, "fake>");
    let worker = w.start(&[
        "--title",
        "지시 철회",
        "--profile",
        "gemini",
        "--kind",
        "dir",
        "--task-file",
        &w.task("withdraw-task.md", "메시지 전달 경계"),
    ]);
    let thread = worker["id"].as_str().unwrap();
    let pane = worker["pane"].as_str().unwrap();
    w.wait_show("agy brief 전달", thread, |v| v["brief"] == "delivered");
    let mut gate = wait_for("agy의 작업 중 상태", T, || match listener.accept() {
        Ok((stream, _)) => Some(stream),
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => None,
        Err(e) => panic!("agy 시험 연결: {e}"),
    });
    gate.set_nonblocking(false).unwrap();
    gate.set_read_timeout(Some(T)).unwrap();

    let command = |name: &str, args: &str, expected_code: u8| {
        let output = w.lab.root.join(name);
        let script = w.task(
            &format!("{name}.sh"),
            &format!(
                "'{}' --json thread {args} > '{p}.out' 2> '{p}.err'\nprintf '%s' \"$?\" > '{p}.rc'\nprintf '{name}-finished\\n'\n",
                lab::BIN, p = output.display(),
            ),
        );
        w.h.ok(&["pane", "run", coordinator, &format!("post-probe {script}")]);
        w.h.wait_output(coordinator, &format!("{name}-finished"), T);
        let read = |ext| std::fs::read_to_string(output.with_extension(ext)).unwrap();
        let (stdout, stderr) = (read("out"), read("err"));
        assert_eq!(read("rc"), expected_code.to_string(), "{name}: {stdout} {stderr}");
        let result = if expected_code == 0 { stdout.as_str() } else { stderr.lines().last().unwrap() };
        serde_json::from_str::<Value>(result).unwrap_or_else(|e| panic!("{name}: {e}: {result}"))
    };
    let send = |name: &str, text: &str| {
        let m = command(name, &format!("message {thread} --text {text}"), 0);
        assert_eq!(m["state"], "queued", "{m}");
        assert_eq!(m["input"], "not_written", "{m}");
        m["id"].as_str().unwrap().to_owned()
    };
    let withdrawn = send("queue-old", "WITHDRAW-THIS");
    let keep = send("queue-new", "KEEP-THIS");
    let outsider = w.h.json(&["thread", "message-withdraw", &withdrawn]).unwrap_err();
    assert!(outsider.contains("coordinator만"), "{outsider}");
    let result = command("withdraw-old", &format!("message-withdraw {withdrawn}"), 0);
    assert_eq!(result["kind"], "done", "{result}");
    let result = command("withdraw-again", &format!("message-withdraw {withdrawn}"), 1);
    assert_eq!(result["error"]["code"], "conflict", "{result}");
    assert!(result["error"]["message"].as_str().unwrap().contains("이미 철회됐다"), "{result}");
    let inbox = w.h.ok(&["inbox", "list", "--peek"]);
    let items = inbox["items"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|i| { i["event"] == "message withdrawn" && i["summary"].as_str().unwrap().contains(&withdrawn) }),
        "{inbox}"
    );

    gate.write_all(b"i").unwrap();
    let mut pasted = [0];
    gate.read_exact(&mut pasted).unwrap();
    assert_eq!(&pasted, b"p");
    let result = command("withdraw-started", &format!("message-withdraw {keep}"), 1);
    assert_eq!(result["error"]["code"], "conflict", "{result}");
    assert!(result["error"]["message"].as_str().unwrap().contains("전송 처리가 이미 시작됐다"), "{result}");
    gate.write_all(b"c").unwrap();
    w.h.wait_output(pane, "fixture: KEEP-THIS received", T);
    let accepted = flow.kind("message_accepted", thread, T);
    assert_eq!(accepted["detail"], keep);
}

#[test]
fn agy_yolo_automatically_trusts_its_worktree_and_delivers_the_brief() {
    agy_trust_case("coordinator", "own");
}

#[test]
fn agy_without_settings_keeps_the_automatic_answer() {
    agy_trust_case("coordinator", "legacy");
}

#[test]
fn agy_trusts_only_the_current_worktree_on_start_restart_and_resume() {
    let (w, env) = agy_world("coordinator", true, LOGIN, "session");
    let w = world_start(w, env);
    let settings = w.lab.root.join("agy-home/.gemini/antigravity-cli/settings.json");
    let before = std::fs::read(&settings).unwrap();
    let worker = w.start(&[
        "--title",
        "세션 신뢰",
        "--profile",
        "gemini",
        "--kind",
        "worktree",
        "--repo",
        path_str(&w.repo),
        "--task-file",
        &w.task("trust.md", "현재 폴더만 신뢰"),
    ]);
    let id = worker["id"].as_str().unwrap();
    let mut pane = worker["pane"].as_str().unwrap().to_owned();
    let exit = |pane: &str| {
        w.h.ok(&["pane", "send-keys", pane, "enter"]);
        wait_for("agy 종료", T, || (w.h.pane(pane)["state"] == "exited").then_some(()));
    };
    for restart in [false, true] {
        if restart {
            exit(&pane);
            pane = w.h.ok(&["thread", "restart", "demo", id])["pane"].as_str().unwrap().to_owned();
        }
        w.h.wait_output(&pane, "fixture: brief received", T);
        w.wait_show("agy brief 전달", id, |v| v["brief"] == "delivered");
        assert_trust_records(&w, id, &pane, false, false);
    }
    let session = w.h.pane(&pane)["agent"]["harness_session"].as_str().unwrap().to_owned();
    exit(&pane);
    let resume = || w.h.ok(&["thread", "restart", "demo", id, "--resume"])["pane"].as_str().unwrap().to_owned();
    pane = resume();
    w.h.wait_output(&pane, &format!("fixture: resumed {session}"), T);
    assert_trust_records(&w, id, &pane, false, false);
    exit(&pane);
    let config = w.h.cfg.join("host.toml");
    let original = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, original.replace("trust_screens = \"coordinator\"", "trust_screens = \"user\"")).unwrap();
    pane = resume();
    w.h.wait_output(&pane, "Do you trust the contents of this project?", T);
    assert_eq!(std::fs::read(settings).unwrap(), before);
}

#[test]
fn agy_reserved_worktree_trusts_the_rendered_dialog_and_delivers_the_brief() {
    let (w, env) = agy_world("coordinator", true, LOGIN, "own");
    let mut w = world_start(w, env);
    w.h.ok(&["project", "set", "demo", "repos.add", &format!("{}@labA", path_str(&w.repo))]);
    std::fs::write(
        w.projects.join("demo/TASKS.md"),
        "## Backlog\n- [ ] 선행 (gemini@labA) [repo]\n- [ ] 후속 (gemini@labA) [repo]\n  신뢰 창 뒤 안내 확인\n",
    )
    .unwrap();
    let tasks = w.h.ok(&["task", "list"])["tasks"].as_array().unwrap().clone();
    let first = tasks[0]["short_id"].as_str().unwrap();
    let second = tasks[1]["short_id"].as_str().unwrap();
    let mut flow = w.lab.follow("agy-reserved-trust", &w.h, "demo");
    w.h.ok(&["task", "reserve", second, "--after", first]);
    w.h.ticks(1);
    assert!(w.h.ok(&["task", "queue"])["entries"][0]["thread"].is_null());
    w.h.ok(&["task", "edit", first, "--done"]);
    w.h.ticks(1);
    let id = wait_for("선행 완료 뒤 agy 예약 기동", T, || {
        w.h.ok(&["task", "queue"])["entries"][0]["thread"].as_str().map(str::to_string)
    });
    let decision = flow.until("agy 예약의 신뢰 창 처리", T, |e| {
        e["thread"] == id && matches!(e["kind"].as_str(), Some("agy_workspace_trusted" | "question_shown"))
    });
    assert_eq!(decision["kind"], "agy_workspace_trusted", "{decision:?}");
    let worker = w.wait_show("예약의 brief 전달", &id, |v| v["brief"] == "delivered");
    assert_eq!(worker["thread_kind"], "worktree");
    let pane = worker["pane"].as_str().unwrap();
    w.h.wait_output(pane, "fixture: brief received", T);
    assert_trust_records(&w, &id, pane, true, false);
}

#[test]
fn agy_yolo_delivers_brief_after_user_answers_worktree_trust() {
    agy_trust_case("user", "session");
}

#[test]
fn agy_yolo_leaves_another_workspace_for_the_user() {
    agy_trust_case("coordinator", "other");
}

#[test]
fn agy_yolo_leaves_a_workspace_with_a_trailing_space_for_the_user() {
    agy_trust_case("coordinator", "space");
}

#[test]
fn agy_yolo_leaves_an_unselected_yes_in_the_coordinator_inbox() {
    agy_trust_case("coordinator", "no");
}

fn configure_home(home: &Path) {
    let settings = home.join(".gemini/antigravity-cli");
    std::fs::create_dir_all(&settings).unwrap();
    std::fs::write(settings.join("settings.json"), r#"{"toolPermission":"request-review","useG1Credits":false}"#)
        .unwrap();
    aaa_agent::integration::configure_agy(home, Path::new(lab::BIN), false).unwrap();
}

fn install_harness(exe: &Path, dialog: &str, after_brief: &str) {
    let harness = HARNESS
        .replace("@BIN@", &serde_json::to_string(lab::BIN).unwrap())
        .replace("@LOGIN@", &LOGIN.to_ascii_uppercase())
        .replace("@DIALOG@", dialog)
        .replace("@AFTER_BRIEF@", after_brief);
    std::fs::write(exe, harness).unwrap();
    std::fs::set_permissions(exe, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn register_subscription(node: &Node, exe: &Path, login: &str) {
    let conf = node.cfg.join("agent.toml");
    let base = std::fs::read_to_string(&conf).unwrap();
    let login_hash = aaa_config::AgyAccount::hash_login(login);
    std::fs::write(
        conf,
        format!("{base}\n[harnesses.agy]\ncommand = [{exe:?}]\n[agy]\nsubscription = \"test-personal\"\nlogin_sha256 = {login_hash:?}\n"),
    )
    .unwrap();
}

fn agy_world(trust_screens: &str, with_repo: bool, login: &str, dialog: &str) -> (World, Vec<(String, String)>) {
    let (w, env) = world_files(
        &format!(
            "\n[safety.demo]\nyolo = true\ntrust_screens = {trust_screens:?}\nthread_profiles = [\"gemini\"]\n[profiles.gemini]\nagent = \"agy\"\nmodel = \"test-high\"\neffort = \"high\"\n"
        ),
        Some(BRIEF_SETTLE_MS),
        with_repo,
        |root| vec![("HOME".into(), path_str(&root.join("agy-home")).into())],
    );
    configure_home(&w.lab.root.join("agy-home"));
    let exe = w.scripts.join("agy");
    // 수신 관측 전에 pane이 끝나지 않게 둔다. 실험실이 이 자식만 닫는다.
    install_harness(&exe, dialog, "os.read(0, 1)");
    register_subscription(&w.h, &exe, login);
    (w, env)
}

fn agy_trust_case(trust_screens: &str, dialog: &str) {
    let auto = trust_screens == "coordinator" && matches!(dialog, "own" | "legacy");
    let quiet = auto || (trust_screens == "coordinator" && dialog == "no");
    let re_register = dialog == "other";
    let initial_login = if re_register { "previous@example.com" } else { LOGIN };
    let (w, env) = agy_world(trust_screens, true, initial_login, dialog);
    let mut w = world_start(w, env);
    let mut flow = w.lab.follow("agy-trust", &w.h, "demo");
    let task = w.task("agy-trust.txt", "agy 신뢰 승인 뒤 전달 확인");
    let worker = w.start(&[
        "--title",
        "agy 신뢰 창",
        "--profile",
        "gemini",
        "--kind",
        "worktree",
        "--repo",
        path_str(&w.repo),
        "--task-file",
        &task,
    ]);
    let id = worker["id"].as_str().unwrap();
    let pane = worker["pane"].as_str().unwrap();
    if !auto {
        let waiting = w.wait_show("agy 신뢰 창을 관측했다", id, |v| v["agent"]["activity"] == "question");
        assert_eq!(waiting["brief"], "pending");
    }
    if re_register {
        let login_hash = aaa_config::AgyAccount::hash_login(LOGIN);
        std::fs::write(
            w.h.cfg.join("agent.local.toml"),
            format!("schema = 1\n[agy]\nsubscription = \"test-personal\"\nlogin_sha256 = {login_hash:?}\n"),
        )
        .unwrap();
    }
    if trust_screens == "user" {
        let refused = w.h.json(&["thread", "keys", "demo", id, "enter"]).expect_err("사용자에게 맡긴 신뢰 창");
        assert!(refused.contains("trust_screens = user"), "{refused}");
    }
    if !auto {
        if dialog == "no" {
            w.h.ok(&["thread", "keys", "demo", id, "up"]);
            w.h.wait_output(pane, "> Yes, I trust this folder", T);
        } else {
            flow.kind("question_shown", id, T);
        }
        w.h.ok(&["pane", "send-keys", pane, "enter"]);
    }
    w.h.wait_output(pane, "fixture: brief received", T);
    w.wait_show("agy가 입력 접수 사건을 보냈다", id, |v| v["brief"] == "delivered");
    let already = w.h.json(&["thread", "brief", "demo", id]).expect_err("이미 전달했다");
    assert!(already.contains("이미 brief를 받았다"), "{already}");
    assert_trust_records(&w, id, pane, auto, !quiet);
}

fn assert_trust_records(w: &World, id: &str, pane: &str, auto: bool, asked: bool) {
    let events = w.h.ok(&["events", "demo"]);
    let events = events["events"].as_array().unwrap();
    let count = |kind| events.iter().filter(|e| e["thread"] == id && e["kind"] == kind).count();
    assert_eq!(count("agy_workspace_trusted"), usize::from(auto), "{events:?}");
    assert_eq!(count("question_shown"), usize::from(asked), "{events:?}");
    let db = rusqlite::Connection::open_with_flags(
        w.h.state.join("host/host.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let audit: u32 = db
        .query_row(
            "SELECT COUNT(*) FROM audit WHERE actor='host' AND action='agy_workspace_trusted' AND detail=?1",
            [format!("demo/{id} pane={pane}")],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit, u32::from(auto));
}

#[test]
fn agy_shared_subscription_delivers_briefs_on_same_machine_and_after_remote_unpark() {
    let (w, env) = agy_world("coordinator", false, LOGIN, "own");
    let mut w = world_start(w, env);
    let remote = w.enroll_remote();
    let remote_home = w.lab.root.join("agy-home-b");
    configure_home(&remote_home);
    register_subscription(&remote, &w.scripts.join("agy"), LOGIN);
    let mut watch = HostWatch::new(&w.h, T);
    w.lab.spawn_env(
        "agentB",
        &remote,
        &["agent", "--host", &w.addr, "--name", "labB"],
        &[("HOME", path_str(&remote_home))],
    );
    watch.wait("labB 연결", |s| s.connected("labB").then_some(()));
    w.h.ok(&["machine", "workspaces", "labB", "--allow", "작업 폴더"]);
    w.h.ok(&["machine", "max-threads", "labA", "2"]);
    w.h.ok(&["machine", "max-threads", "labB", "1"]);

    let start = |title: &str, task: &str| {
        w.start(&["--title", title, "--machine", "labA", "--profile", "gemini", "--kind", "dir", "--task-file", task])
    };
    let accept = |worker: &Value| {
        let id = worker["id"].as_str().unwrap();
        let pane = worker["pane"].as_str().unwrap();
        w.h.wait_output(pane, "fixture: brief received", T);
        w.wait_show("agy brief 전달", id, |v| v["brief"] == "delivered");
    };
    let keeper = start("첫 작업", &w.task("first-agy.md", "동시 실행 중인 첫 작업"));
    accept(&keeper);
    let worker = start("이어 갈 작업", &w.task("second-agy.md", "다른 머신에서 이어 갈 두 번째 작업"));
    accept(&worker);
    let keeper_pane = keeper["pane"].as_str().unwrap();
    assert_eq!(w.h.pane(keeper_pane)["state"], "running");
    assert_eq!(keeper["machine"], "labA");
    assert_eq!(worker["machine"], "labA");

    let id = worker["id"].as_str().unwrap();
    let parked = w.h.ok(&["thread", "park", "demo", id, "--now"]);
    assert_eq!(parked["status"], "parked");
    let resumed = w.h.ok(&["thread", "unpark", "demo", id, "--machine", "labB"]);
    assert_eq!(resumed["machine"], "labB");
    assert_ne!(resumed["pane"], worker["pane"]);
    accept(&resumed);
    assert_eq!(w.h.pane(keeper_pane)["state"], "running");

    let third_task = w.task("third-agy.md", "머신 한도 확인");
    let denied_b =
        w.h.json(&[
            "thread",
            "start",
            "demo",
            "--title",
            "labB 초과 작업",
            "--machine",
            "labB",
            "--profile",
            "gemini",
            "--kind",
            "dir",
            "--task-file",
            &third_task,
        ])
        .expect_err("labB 한도에 도달했다");
    assert!(denied_b.contains("labB 실행 한도 1"), "{denied_b}");
    let second_a = start("labA 둘째 작업", &w.task("second-a-agy.md", "labA 두 번째 작업"));
    accept(&second_a);
    let denied_a =
        w.h.json(&[
            "thread",
            "start",
            "demo",
            "--title",
            "labA 초과 작업",
            "--machine",
            "labA",
            "--profile",
            "gemini",
            "--kind",
            "dir",
            "--task-file",
            &third_task,
        ])
        .expect_err("labA 한도에 도달했다");
    assert!(denied_a.contains("labA 실행 한도 2"), "{denied_a}");
}
