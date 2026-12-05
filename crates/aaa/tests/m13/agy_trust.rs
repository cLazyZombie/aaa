use super::*;
use std::os::unix::fs::PermissionsExt;

const LOGIN: &str = "operator@example.com";

/// 실제 CLI와 같은 순서로 신뢰 창, 상태줄 오류, 배너가 남은 입력창을 그린다.
/// PTY에서 본문이 상자에 보일 때까지 Enter를 받지 않고, 받은 줄의 hook을 실제로 실행한다.
const HARNESS: &str = r#"#!/usr/bin/env python3
import json, os, subprocess, sys, tty

if sys.argv[1:] == ["models"]:
    print("test-high\tTest High")
    sys.exit(0)
assert "--sandbox" in sys.argv and "--dangerously-skip-permissions" in sys.argv
tty.setraw(0)
conversation = "5d1c2b3a-4e5f-4a6b-8c7d-9e0f1a2b3c4d"

def hook(name, payload):
    subprocess.run([@BIN@, "hook", "--agent", name, json.dumps(payload)], check=True, stdout=subprocess.DEVNULL)

def status(state):
    hook("agy-status", {"product": "antigravity", "email": " @LOGIN@ ", "sandbox": {"enabled": True},
                        "agent_state": state, "conversation_id": conversation})

def draw(*lines):
    sys.stdout.write("\x1b[2J\x1b[H" + "\r\n".join(lines))
    sys.stdout.flush()

draw("Do you trust the contents of this project?", "> Yes, I trust this folder", "  No, exit",
     "↑/↓ Navigate · enter Confirm")
assert os.read(0, 1024) == b"\r", "brief or wrong key entered the trust dialog"
status("error")

rule = "─" * 30
banner = "Auto is now the default agent mode"
draw(banner, rule, ">", rule, "? for shortcuts    Gemini 4 Neon · high")
draft = b""
while True:
    chunk = os.read(0, 1024)
    if chunk == b"\r":
        break
    assert chunk and b"\r" not in chunk
    draft += chunk
    draw(banner, rule, "> " + draft.decode(), rule, "     Gemini 4 Neon · high")
line = draft.decode()
assert line == ".aaa/demo-" + os.environ["AAA_THREAD"] + "/brief.md를 읽고 그대로 하라.", line
hook("agy-pre-invocation", {"conversationId": conversation, "lastUserInput": line})
status("working")
draw("fixture: brief received", "─── esc to cancel")
# 수신 관측 전에 pane이 끝나지 않게 둔다. 실험실이 이 자식만 닫는다.
os.read(0, 1)
"#;

#[test]
fn agy_yolo_delivers_brief_after_coordinator_answers_worktree_trust() {
    agy_trust_case("coordinator");
}

#[test]
fn agy_yolo_delivers_brief_after_user_answers_worktree_trust() {
    agy_trust_case("user");
}

fn agy_trust_case(trust_screens: &str) {
    let (w, env) = world_files(
        &format!(
            "\n[safety.demo]\nyolo = true\ntrust_screens = {trust_screens:?}\nthread_profiles = [\"gemini\"]\n[profiles.gemini]\nagent = \"agy\"\nmodel = \"test-high\"\neffort = \"high\"\n"
        ),
        Some(BRIEF_SETTLE_MS),
        true,
        |root| vec![("HOME".into(), path_str(&root.join("agy-home")).into())],
    );
    let home = w.lab.root.join("agy-home");
    let settings = home.join(".gemini/antigravity-cli");
    std::fs::create_dir_all(&settings).unwrap();
    std::fs::write(settings.join("settings.json"), r#"{"toolPermission":"request-review","useG1Credits":false}"#)
        .unwrap();
    aaa_agent::integration::configure_agy(&home, Path::new(lab::BIN), false).unwrap();

    let exe = w.scripts.join("agy");
    let harness = HARNESS
        .replace("@BIN@", &serde_json::to_string(lab::BIN).unwrap())
        .replace("@LOGIN@", &LOGIN.to_ascii_uppercase());
    std::fs::write(&exe, harness).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let conf = w.h.cfg.join("agent.toml");
    let base = std::fs::read_to_string(&conf).unwrap();
    let re_register = trust_screens == "coordinator";
    let initial_login = if re_register { "previous@example.com" } else { LOGIN };
    let login_hash = aaa_config::AgyAccount::hash_login(initial_login);
    std::fs::write(
        conf,
        format!("{base}\n[harnesses.agy]\ncommand = [{exe:?}]\n[agy]\nsubscription = \"test-personal\"\nlogin_sha256 = {login_hash:?}\n"),
    )
    .unwrap();

    let w = world_start(w, env);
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
    let waiting = w.wait_show("agy 신뢰 창을 관측했다", id, |v| v["agent"]["activity"] == "question");
    assert_eq!(waiting["brief"], "pending");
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
        w.h.ok(&["pane", "send-keys", pane, "enter"]);
    } else {
        w.h.ok(&["thread", "keys", "demo", id, "enter"]);
    }
    w.h.wait_output(pane, "fixture: brief received", T);
    w.wait_show("agy가 입력 접수 사건을 보냈다", id, |v| v["brief"] == "delivered");
    let already = w.h.json(&["thread", "brief", "demo", id]).expect_err("이미 전달했다");
    assert!(already.contains("이미 brief를 받았다"), "{already}");
}
