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
assert "--sandbox" in sys.argv and "--dangerously-skip-permissions" in sys.argv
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

trust("@DIALOG@" != "no")
if "@DIALOG@" == "no":
    assert os.read(0, 1024) == b"\x1b[A", "Enter reached the selected No option"
    trust(True)
assert os.read(0, 1024) == b"\r", "brief or wrong key entered the trust dialog"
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
# 수신 관측 전에 pane이 끝나지 않게 둔다. 실험실이 이 자식만 닫는다.
os.read(0, 1)
"#;

#[test]
fn agy_yolo_automatically_trusts_its_worktree_and_delivers_the_brief() {
    agy_trust_case("coordinator", "own");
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
    agy_trust_case("user", "own");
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

fn install_harness(exe: &Path, dialog: &str) {
    let harness = HARNESS
        .replace("@BIN@", &serde_json::to_string(lab::BIN).unwrap())
        .replace("@LOGIN@", &LOGIN.to_ascii_uppercase())
        .replace("@DIALOG@", dialog);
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
    install_harness(&exe, dialog);
    register_subscription(&w.h, &exe, login);
    (w, env)
}

fn agy_trust_case(trust_screens: &str, dialog: &str) {
    let auto = trust_screens == "coordinator" && dialog == "own";
    let quiet = trust_screens == "coordinator" && matches!(dialog, "own" | "no");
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
    w.h.ok(&["project", "set", "demo", "max_parallel_threads", "2"]);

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

    let third_task = w.task("third-agy.md", "프로젝트 한도 확인");
    let denied =
        w.h.json(&[
            "thread",
            "start",
            "demo",
            "--title",
            "초과 작업",
            "--profile",
            "gemini",
            "--kind",
            "dir",
            "--task-file",
            &third_task,
        ])
        .expect_err("프로젝트 한도에 도달했다");
    assert!(denied.contains("프로젝트 실행 한도 2"), "{denied}");
}
