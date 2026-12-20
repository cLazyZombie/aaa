//! 끊긴 턴을 이은 재시작(`thread restart --profile … --resume --stop-running`): 일하던 pane을 멈추고 같은 대화를 이으면
//! host가 「이어서 진행」 한 줄을 brief 경로로 한 번 보내고 새 세션이 다시 일한다. 쉬던 pane을 이으면 보내지 않는다.
//! 보낸 줄을 받았다는 확인이 끝내 없으면 thread가 확인 필요가 되어 coordinator inbox에 남는다. Claude·Codex 둘 다 본다.
use super::*;

const SESSION: &str = "5d1c0b2a-6e4f-4a8b-9c3d-2e1f0a9b8c7d";
/// harness 흉내: 첫 실행은 받은 줄마다 진행 보고를 내고 Esc까지 일한다. 이은 실행(`--resume`·`resume`)은 받은 줄을
/// 기록하고 Esc까지 일한다. `FIX_DROP`이면 이은 실행이 받은 줄을 버린다(화면에도 남기지 않는다).
/// Codex는 이은 실행에서 hook을 보내지 않는다(실제 재개와 같다): 화면 제목으로 상태를 읽는다.
const FIXTURE: &str = r#"
import json, os, subprocess, sys, tty
from pathlib import Path

args = sys.argv[1:]
harness = os.environ['FIX_HARNESS']
log = Path(os.environ['FIX_LOG'])
drop = os.environ.get('FIX_DROP') == '1'
if harness == 'codex':
    resumed = 'resume' in args
    session = args[args.index('resume') + 1] if resumed else '@SESSION@'
else:
    resumed = '--resume' in args
    session = args[args.index('--resume' if resumed else '--session-id') + 1]
hooks = harness == 'claude' or not resumed

def hook(name):
    if hooks:
        subprocess.run(['@BIN@', 'hook', '--agent', harness, json.dumps({
            'hook_event_name': name, 'source': 'resume' if resumed else 'startup', 'session_id': session,
        })], check=True, stdout=subprocess.DEVNULL)

def draw(draft, note, working):
    if harness == 'codex':
        title = 'Working' if working else 'Ready'
        prompt = draft.decode() if draft else '\x1b[2mAsk Codex to do anything\x1b[0m'
        work = 'Working (1s \u2022 esc to interrupt)\r\n' if working else ''
        sys.stdout.write('\x1b[2J\x1b[H\x1b]0;' + title + ' | demo\x07' + note + '\r\n' + work + '\u203a ' + prompt)
    else:
        rule = '\u2500' * 30
        work = '\u273b Working\u2026 (1s \u00b7 esc to interrupt)' if working else ''
        sys.stdout.write('\x1b[2J\x1b[H' + note + '\r\n' + rule + '\r\n\u276f ' + draft.decode() + '\r\n' + rule + '\r\n' + work)
    sys.stdout.flush()

tty.setraw(0)
hook('SessionStart')
note = 'fixture ready ' + ('resumed' if resumed else 'fresh')
draft = bytearray()
working = False
draw(draft, note, working)
while data := os.read(0, 4096):
    for byte in data:
        if working:
            if byte == 27:
                working = False
                hook('Stop')
                note = 'fixture stopped'
            continue
        if byte != 13:
            draft.append(byte)
            continue
        text = draft.decode()
        draft.clear()
        if drop and resumed:
            continue
        with log.open('a', encoding='utf-8') as out:
            out.write(json.dumps({'resumed': resumed, 'text': text}, ensure_ascii=False) + '\n')
        hook('UserPromptSubmit')
        if not resumed:
            subprocess.run(['@BIN@', 'report', '--percent', '40', '--activity', '구현 중'], check=True,
                           stdout=subprocess.DEVNULL)
        working = True
        note = 'fixture input: ' + text
    draw(draft, note, working)
"#;

/// fixture profile 셋(`fx-a`·`fx-b`·`fx-drop`)을 더한 world
fn world(harness: &str, extra: &str) -> (World, PathBuf) {
    let (w, env) = world_files(extra, Some("0"), false, |root| {
        vec![("CODEX_HOME".into(), path_str(&root.join("codex-home")).into())]
    });
    let script = w.task("restart-fixture.py", &FIXTURE.replace("@BIN@", lab::BIN).replace("@SESSION@", SESSION));
    let log = w.lab.root.join("restart-fixture.log");
    let conf = w.h.cfg.join("host.toml");
    let config = std::fs::read_to_string(&conf)
        .unwrap()
        .replace("\"resumable\",", "\"resumable\", \"fx-a\", \"fx-b\", \"fx-drop\",");
    let profiles = [("a", "0"), ("b", "0"), ("drop", "1")].map(|(name, drop)| {
        format!(
            "\n[profiles.fx-{name}]\nagent = \"{harness}\"\nmodel = \"model-{name}\"\ncommand = [\"python3\", {script:?}]\n\
             env = {{ FIX_HARNESS = \"{harness}\", FIX_LOG = {:?}, FIX_DROP = \"{drop}\" }}\n",
            path_str(&log)
        )
    });
    std::fs::write(conf, config + &profiles.concat()).unwrap();
    (world_start(w, env), log)
}

/// fixture가 받은 줄(이은 실행인가, 글)
fn received(log: &Path) -> Vec<(bool, String)> {
    std::fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            (v["resumed"].as_bool().unwrap(), v["text"].as_str().unwrap().to_string())
        })
        .collect()
}

/// fx-a로 띄워 brief를 받고 진행 보고·`[진행 중]` 보고를 낸 채 일하는 thread
fn working_thread(w: &World) -> (String, String) {
    let v =
        w.start(&["--title", "재개 작업", "--profile", "fx-a", "--kind", "dir", "--task-file", &w.task("t.md", "x")]);
    let id = v["id"].as_str().unwrap().to_string();
    let view = w.wait_show("brief 받고 일함", &id, |v| {
        v["brief"] == "delivered" && v["agent"]["activity"] == "working" && v["agent"]["progress"] == "구현 중"
    });
    let report = "[진행 중] 구현 중\n\n## 진행\n- [~] 구현\n\n## Next\n";
    std::fs::write(Path::new(view["work_dir"].as_str().unwrap()).join("report.md"), report).unwrap();
    let hash = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(report));
    w.wait_show("진행 중 보고 수집", &id, |v| v["report_hash"] == hash);
    (id, v["pane"].as_str().unwrap().to_string())
}

fn thread_items(w: &World, id: &str) -> Vec<Value> {
    let items = w.h.ok(&["inbox", "list", "demo", "--all", "--peek"])["items"].as_array().unwrap().clone();
    items.into_iter().filter(|i| i["summary"].as_str().is_some_and(|s| s.starts_with(id))).collect()
}

fn cut_turn_restart(harness: &str) {
    let (w, log) = world(harness, "");
    let (id, pane) = working_thread(&w);
    let line = format!("aaa: {id}를 다시 띄워 대화를 이었다(모델 fx-a → fx-b). 앞 턴이 「구현 중 40%」에서 끊겼다.");

    // 일하던 pane을 멈추고 같은 대화를 잇는다: 이어서 진행 한 줄이 brief 대기로 걸리고 한 번 간다
    let resumed = w.h.ok(&["thread", "restart", &id, "--profile", "fx-b", "--resume", "--stop-running"]);
    assert_eq!(resumed["brief"], "pending", "{resumed}");
    let new = resumed["pane"].as_str().unwrap().to_string();
    assert_ne!(new, pane);
    w.h.wait_output(&new, &format!("fixture input: {line}"), T);
    let view = w.wait_show("이은 세션이 받고 일함", &id, |v| {
        v["brief"] == "delivered" && v["pane"] == new.as_str() && v["agent"]["activity"] == "working"
    });
    assert_eq!(view["group"], "working", "{view}");
    let got = received(&log);
    let sent: Vec<_> = got.iter().filter(|(resumed, _)| *resumed).collect();
    assert_eq!(sent.len(), 1, "{got:?}");
    assert!(sent[0].1.starts_with(&line) && sent[0].1.contains("할 일 「재개 작업」"), "{got:?}");
    assert!(w.kinds(0).iter().any(|k| k == "thread_resume_prompt"));

    // 쉬던 pane을 이으면 보내지 않는다(끊긴 턴이 없다)
    w.h.ok(&["thread", "keys", &id, "esc"]);
    w.wait_show("이은 세션이 쉼", &id, |v| v["agent"]["activity"] == "idle");
    let again = w.h.ok(&["thread", "restart", &id, "--profile", "fx-a", "--resume", "--stop-running"]);
    assert_eq!(again["brief"], "delivered", "{again}");
    let third = again["pane"].as_str().unwrap().to_string();
    w.h.wait_output(&third, "fixture ready resumed", T);
    w.h.ticks(2);
    assert_eq!(received(&log).len(), got.len(), "쉬던 대화에는 입력하지 않는다");
    let items = thread_items(&w, &id);
    assert!(
        !items.iter().any(|i| matches!(i["event"].as_str(), Some("waiting on you" | "thread stalled"))),
        "{items:?}"
    );
}

#[test]
fn restart_resume_continues_a_cut_claude_turn_once() {
    cut_turn_restart("claude");
}

#[test]
fn restart_resume_continues_a_cut_codex_turn_once() {
    cut_turn_restart("codex");
}

/// 이은 세션이 이어서 진행 줄을 받지 않는다: 시도가 다 되면 확인 필요가 되고 coordinator inbox에 남는다
#[test]
fn restart_resume_reports_an_undelivered_continue_line() {
    let (w, log) = world("claude", "accept_wait_ms = 300\n");
    let (id, _) = working_thread(&w);
    let resumed = w.h.ok(&["thread", "restart", &id, "--profile", "fx-drop", "--resume", "--stop-running"]);
    assert_eq!(resumed["brief"], "pending", "{resumed}");
    w.wait_show("이어서 진행 전달 실패", &id, |v| v["brief"] == "unknown");
    w.h.ticks(1);
    let view = w.wait_show("확인 필요", &id, |v| v["group"] == "waiting_on_you");
    assert!(received(&log).iter().all(|(resumed, _)| !resumed), "버린 줄은 기록되지 않는다");
    let items = thread_items(&w, &id);
    assert!(items.iter().any(|i| i["event"] == "waiting on you"), "{view}\n{items:?}");
}
