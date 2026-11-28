//! 10분 점검의 완료 기록과 coordinator 대화 출력 경계.
use super::*;

#[test]
fn idle_audit_records_completion_without_an_assistant_chat_line() {
    let (w, env) = world_files("", Some("0"), false, |_| Vec::new());
    std::fs::write(
        w.scripts.join("claude.sh"),
        r#"#!/bin/sh
set -eu
mkdir -p "$CLAUDE_CONFIG_DIR/projects/fixture"
transcript="$CLAUDE_CONFIG_DIR/projects/fixture/$AAA_SESSION_ID.jsonl"
: > "$transcript"
"$AA" hook --agent claude "{\"hook_event_name\":\"SessionStart\",\"session_id\":\"0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b\",\"transcript_path\":\"$transcript\",\"source\":\"startup\"}"
printf 'audit transcript ready\n'
exec cat
"#,
    )
    .unwrap();
    let clock = w.h.cfg.join("automation-clock");
    let now = lab::now_ms();
    let set_clock = |ms: u64| {
        let staged = clock.with_extension("next");
        std::fs::write(&staged, ms.to_string()).unwrap();
        std::fs::rename(staged, &clock).unwrap();
    };
    set_clock(now);
    let w = world_start(w, env);
    let opened = w.h.ok(&["project", "open", "demo", "--profile", "claude"]);
    let pane = opened["pane"]["id"].as_str().unwrap();
    w.h.wait_output(pane, "audit transcript ready", T);
    let project = w.projects.join("demo");
    let guide = std::fs::read_to_string(project.join("AGENTS.md")).unwrap();
    let marker = "[aaa idle-audit done]";
    assert!(guide.contains(marker));
    assert!(guide.len() < 16 * 1024);

    let rule = project.join("automations/idle-audit.toml");
    std::fs::create_dir_all(rule.parent().unwrap()).unwrap();
    std::fs::write(&rule, "[on.schedule]\nevery='10m'\n[do.inbox]\ntext='점검'\n").unwrap();
    let inbox = || w.h.ok(&["inbox", "list", "demo", "--all", "--peek"]);
    w.h.ok(&["ticker", "tick"]);
    set_clock(now + 599_999);
    w.h.ok(&["ticker", "tick"]);
    assert!(inbox()["items"].as_array().unwrap().iter().all(|item| item["subject"] != "idle-audit"));
    set_clock(now + 600_000);
    w.h.ok(&["ticker", "tick"]);
    wait_for("정기 점검 안내 생성", T, || {
        let runs = w.h.ok(&["routine", "runs", "demo", "idle-audit"]);
        runs["runs"].as_array().unwrap().iter().any(|run| run["status"] == "done").then_some(())
    });
    let before = inbox();
    let due = before["items"].as_array().unwrap().iter().find(|item| item["subject"] == "idle-audit").unwrap();
    assert_eq!(due["event"], "due");
    assert_eq!(due["done"], false);
    assert_eq!(w.h.ok(&["inbox", "done", "demo", due["short_id"].as_str().unwrap()])["done"], 1);
    let after = inbox();
    let done = after["items"].as_array().unwrap().iter().find(|item| item["id"] == due["id"]).unwrap();
    assert_eq!(done["done"], true);
    assert!(done["done_at_ms"].is_number());
    assert!(project.join("inbox/done").join(format!("{}.md", due["id"].as_str().unwrap())).is_file());

    let transcript = w.lab.root.join(format!("claude-home/projects/fixture/{pane}.jsonl"));
    let input = serde_json::json!({"type":"user","message":{"content":marker}});
    let answer = |text| serde_json::json!({"type":"assistant","message":{"content":[{"type":"text","text":text}]}});
    let failure = format!("점검 실패 · {marker}");
    let records = [
        answer(marker),
        answer(&failure),
        input,
        answer("새 결정이 필요합니다."),
        answer("직접 물은 점검 결과입니다."),
    ];
    let jsonl = records.iter().map(|line| format!("{line}\n")).collect::<String>();
    std::fs::write(transcript, jsonl).unwrap();
    let chat = w.h.ok(&["pane", "chat", pane]);
    let messages: Vec<_> = chat["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["role"].as_str().unwrap(), m["text"].as_str().unwrap()))
        .collect();
    assert_eq!(
        messages,
        [
            ("assistant", failure.as_str()),
            ("user", marker),
            ("assistant", "새 결정이 필요합니다."),
            ("assistant", "직접 물은 점검 결과입니다."),
        ]
    );
}
