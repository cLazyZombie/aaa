use super::*;

const SESSION: &str = "0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b";
const FIXTURE: &str = r#"
import json, os, subprocess, sys, tty
from pathlib import Path

args = sys.argv[1:]
resumed = 'resume' in args
model = args[args.index('-m') + 1]
assert (model == 'model-b') == resumed, args
session = '@SESSION@'
path = Path(os.environ['CODEX_HOME']) / 'sessions' / ('rollout-fixture-' + session + '.jsonl')

def hook(name):
    subprocess.run(['@BIN@', 'hook', '--agent', 'codex', json.dumps({
        'hook_event_name': name, 'source': 'startup', 'session_id': session, 'transcript_path': str(path),
    })], check=True, stdout=subprocess.DEVNULL)

def record(text):
    with path.open('a', encoding='utf-8') as out:
        out.write(json.dumps({'type': 'response_item', 'payload': {'type': 'message', 'role': 'user',
                  'content': [{'type': 'input_text', 'text': text}]}}) + '\n')

def draw(draft, note=''):
    prompt = draft.decode() if draft else '\x1b[2mAsk Codex to do anything\x1b[0m'
    sys.stdout.write('\x1b[2J\x1b[H\x1b]0;Ready | demo\x07' + note + '\r\n› ' + prompt)
    sys.stdout.flush()

tty.setraw(0)
if resumed:
    assert args[args.index('resume') + 1] == session and path.is_file(), args
else:
    path.parent.mkdir(parents=True, exist_ok=True)
    record('RESUMED-TASK')
    hook('SessionStart')
draft = bytearray()
draw(draft, 'fixture: ' + model + ' ready')
while data := os.read(0, 4096):
    for byte in data:
        if byte == 13:
            text = draft.decode()
            if not resumed:
                hook('UserPromptSubmit')
            record(text)
            draft.clear()
            if not resumed:
                print('\x1b[2J\x1b[H\x1b]0;Working | demo\x07Working (1s • esc to interrupt)', end='', flush=True)
                assert os.read(0, 1) == b'\x1b'
            draw(draft, 'fixture input: ' + text)
        else:
            draft.append(byte)
    if draft:
        draw(draft)
"#;

#[test]
fn profile_resume_delivers_once_and_can_withdraw_after_manual_input() {
    let (w, env) = world_files("", Some("0"), false, |root| {
        vec![("CODEX_HOME".into(), path_str(&root.join("codex-home")).into())]
    });
    let script = w.task("codex-fixture.py", &FIXTURE.replace("@BIN@", lab::BIN).replace("@SESSION@", SESSION));
    let conf = w.h.cfg.join("host.toml");
    let config =
        std::fs::read_to_string(&conf).unwrap().replace("\"resumable\",", "\"resumable\", \"resume-a\", \"resume-b\",");
    let profiles = ["a", "b"].map(|model| {
        format!("\n[profiles.resume-{model}]\nagent = \"codex\"\nmodel = \"model-{model}\"\ncommand = [\"python3\", {script:?}]\n")
    });
    std::fs::write(conf, config + &profiles.concat()).unwrap();
    let w = world_start(w, env);
    let worker = w.start(&[
        "--title",
        "Codex 재개",
        "--profile",
        "resume-a",
        "--kind",
        "dir",
        "--task-file",
        &w.task("resume.md", "재개 시험"),
    ]);
    let thread = worker["id"].as_str().unwrap();
    w.wait_show("첫 실행의 brief와 대화 ID", thread, |v| {
        v["brief"] == "delivered" && v["agent"]["activity"] == "working" && v["agent"]["harness_session"] == SESSION
    });
    w.h.ok(&["thread", "keys", thread, "esc"]);
    w.wait_show("첫 실행의 빈 입력창", thread, |v| v["agent"]["activity"] == "idle");
    let resumed = w.h.ok(&["thread", "restart", thread, "--profile", "resume-b", "--resume", "--stop-running"]);
    let pane = resumed["pane"].as_str().unwrap();
    assert_ne!(resumed["pane"], worker["pane"]);
    w.h.wait_output(pane, "fixture: model-b ready", T);
    w.wait_show("hook 없이 재개 입력창 준비", thread, |v| v["agent"]["activity"] == "idle");
    assert!(w.show(thread)["agent"]["harness_session"].is_null());

    let path = w.lab.root.join("codex-home/sessions").join(format!("rollout-fixture-{SESSION}.jsonl"));
    let original = path.with_extension("saved");
    let body = |path: &Path| std::fs::read_to_string(path).unwrap();
    let notice = |id: &str| {
        let prefix = format!("{thread}: {id} · ");
        w.h.ok(&["inbox", "list", "--peek"])["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["summary"].as_str().is_some_and(|s| s.starts_with(&prefix)))
            .cloned()
            .unwrap()
    };
    std::fs::rename(&path, &original).unwrap();
    let sent = w.h.ok(&["thread", "message", thread, "--text", "RESUMED-TASK"]);
    assert_eq!(sent["state"], "queued", "{sent}");
    assert_eq!(sent["input"], "not_written", "{sent}");
    let sent_id = sent["id"].as_str().unwrap();
    let before = notice(sent_id);
    assert_eq!(before["event"], "message waiting");
    assert_eq!(body(&original).matches("RESUMED-TASK").count(), 1);
    std::fs::rename(&original, &path).unwrap();
    w.h.ticks(1);
    let accepted = notice(sent_id);
    assert_eq!(accepted["event"], "message accepted", "{accepted}");
    assert_eq!(accepted["id"], before["id"]);
    assert_eq!(body(&path).matches("RESUMED-TASK").count(), 2);

    let coordinator = w.h.ok(&["project", "open", "demo", "--profile", "fake"]);
    let coordinator = coordinator["pane"]["id"].as_str().unwrap();
    w.wait_screen(coordinator, "fake>");
    let command = |name: &str, args: &str| {
        let output = w.lab.root.join(format!("{name}.json"));
        let script = w.task(
            &format!("{name}.sh"),
            &format!("'{}' --json thread {args} > '{}' && printf '{name}-done\n'\n", lab::BIN, output.display(),),
        );
        w.h.ok(&["pane", "run", coordinator, &format!("post-probe {script}")]);
        w.h.wait_output(coordinator, &format!("{name}-done"), T);
        serde_json::from_str::<Value>(&body(&output)).unwrap()
    };
    std::fs::rename(&path, &original).unwrap();
    let waiting = command("queue", &format!("message {thread} --text MANUAL-TASK"));
    assert_eq!(waiting["state"], "queued", "{waiting}");
    assert_eq!(waiting["input"], "not_written", "{waiting}");
    let id = waiting["id"].as_str().unwrap();
    let before = notice(id);
    assert_eq!(before["event"], "message waiting");
    w.h.ok(&["thread", "keys", thread, "--text", "MANUAL-TASK", "enter"]);
    w.h.wait_output(pane, "fixture input: MANUAL-TASK", T);
    w.h.ticks(1);
    let held = notice(id);
    assert_eq!(held["event"], "message held", "{held}");
    assert_eq!(held["id"], before["id"]);
    assert_eq!(command("withdraw", &format!("message-withdraw {id}"))["kind"], "done");
    let withdrawn = notice(id);
    assert_eq!(withdrawn["event"], "message withdrawn");
    assert_eq!(withdrawn["id"], before["id"]);
    w.h.ticks(1);
    assert_eq!(body(&path).matches("MANUAL-TASK").count(), 1);
}
