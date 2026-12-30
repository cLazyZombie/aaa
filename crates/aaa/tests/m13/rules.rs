use super::*;

fn lookup(w: &World, work: &Path, args: &[&str]) -> String {
    let mut c = w.h.cmd(&["rules"]);
    c.args(args).env("AAA_THREAD_WORK_DIR", work);
    let o = lab::captured(&mut c).unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

#[test]
fn remote_rules_are_frozen_and_restarts_archive_distinct_revisions() {
    let mut w = report_shell_world();
    w.add_remote();
    let memory = w.projects.join("demo/memory");
    std::fs::create_dir_all(&memory).unwrap();
    let note = memory.join("steps.md");
    std::fs::write(&note, "---\nphase: land\npaths: docs/\n---\nold-rule").unwrap();
    std::fs::write(memory.join("hidden.md"), "---\naudience: coordinator\n---\nprivate-rule").unwrap();
    let v = w.start(&[
        "--title",
        "조사",
        "--profile",
        "fake",
        "--machine",
        "labB",
        "--kind",
        "dir",
        "--task-file",
        &w.task("start.md", "조사 noreport"),
    ]);
    let id = v["id"].as_str().unwrap();
    let work = PathBuf::from(v["work_dir"].as_str().unwrap());
    let archive = w.h.state.join("host/briefs/demo").join(id);
    let check = || {
        let brief = std::fs::read_to_string(work.join("brief.md")).unwrap();
        let rev = brief.split("rules/").nth(1).unwrap().split('/').next().unwrap();
        let dir = archive.join(rev);
        let manifest: Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["state"], "verified");
        assert_eq!(manifest["phase"], "research");
        assert_eq!(manifest["chars"], brief.chars().count());
        assert_eq!(std::fs::read_to_string(dir.join("brief.md")).unwrap(), brief);
        assert!(!brief.contains("old-rule") && !brief.contains("new-rule") && !brief.contains("private-rule"));
        assert!(lookup(&w, &work, &["resume"]).contains("미답 질문"));
        assert!(!lookup(&w, &work, &[]).contains("hidden.md"));
        dir
    };
    w.wait_show("원격 첫 안내", id, |r| r["brief"] == "delivered");
    let first = check();
    wait_for("첫 판 수신 기록", T, || first.join("delivered").is_file().then_some(()));
    std::fs::write(note, "---\nphase: land\n---\nnew-rule").unwrap();
    assert!(lookup(&w, &work, &["land"]).contains("old-rule"));
    assert!(lookup(&w, &work, &["--path", "docs/a.md"]).contains("old-rule"));
    let pane = v["pane"].as_str().unwrap();
    w.h.ok(&["pane", "run", pane, "exit-one"]);
    wait_for("첫 pane 종료", T, || (w.h.pane(pane)["state"] == "exited").then_some(()));
    w.h.ok(&["thread", "restart", "demo", id]);
    w.wait_show("다시 시작한 안내", id, |r| r["brief"] == "delivered");
    let second = check();
    assert_ne!(first, second);
    assert!(first.join("brief.md").is_file());
    assert!(lookup(&w, &work, &["land"]).contains("new-rule"));
}

#[test]
fn malformed_memory_alerts_before_launch_without_copying_the_body() {
    let w = report_shell_world();
    let memory = w.projects.join("demo/memory");
    std::fs::create_dir_all(&memory).unwrap();
    std::fs::write(memory.join("broken.md"), "audience: coordinator\nnot-for-thread").unwrap();
    let error =
        w.h.json(&[
            "thread",
            "start",
            "demo",
            "--title",
            "안내 오류",
            "--machine",
            "labA",
            "--kind",
            "dir",
            "--profile",
            "fake",
            "--task-file",
            &w.task("task.md", "noreport"),
        ])
        .unwrap_err();
    assert!(error.contains("broken.md") && !error.contains("not-for-thread"), "{error}");
    let items = w.h.ok(&["inbox", "list", "demo", "--all", "--peek"]);
    assert!(
        items["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["event"] == "brief failed" && item["summary"].as_str().unwrap().contains("broken.md"))
    );
    assert!(!items.to_string().contains("not-for-thread"));
    assert!(!w.lab.root.join("workA/demo/t-0001").exists());
}

#[test]
fn rules_check_reads_live_files_and_existing_task_without_launching() {
    let w = report_shell_world();
    w.h.ok(&["project", "set", "demo", "repos.add", &format!("{}@labA", path_str(&w.repo))]);
    let dir = w.projects.join("demo");
    let board = dir.join("TASKS.md");
    std::fs::write(
        &board,
        "## Backlog\n- [ ] 조사 src/lib.rs (fake@labA) [repo]\n  aaa-phase: build\n- [ ] 문서 수정\n",
    )
    .unwrap();
    let tasks = w.h.ok(&["task", "list"]);
    let id = tasks["tasks"][0]["short_id"].as_str().unwrap();
    let before = std::fs::read(&board).unwrap();
    let memory = dir.join("memory");
    std::fs::create_dir_all(&memory).unwrap();
    let write = |name: &str, text: &str| std::fs::write(memory.join(name), text).unwrap();
    write("plain.md", "읽어야 할 자료");
    write("essential.md", "필수");
    write("one.md", "---\nphase: build\nrepos: repo\n---\n가나다");
    write("path.md", "---\npaths: src/**\n---\n경로");
    write("large.md", &format!("---\nphase: build\n---\n{}", "x".repeat(31999)));
    write("hidden.md", "---\naudience: coordinator\n---\nprivate-rule");
    let project = dir.join("PROJECT.md");
    std::fs::write(&project, "aaa-required: essential.md\n").unwrap();
    let result = w.h.ok(&["rules", "check", "--task", id]);
    assert!(result["errors"].as_array().unwrap().is_empty(), "{result}");
    assert_eq!(result["cap"], 32000);
    assert!(result["why"].as_str().unwrap().contains("aaa-phase"));
    let r = &result["preview"];
    assert_eq!(r["phase"], "build");
    assert_eq!(r["repo"], "repo");
    assert_eq!(r["chars"], 7);
    assert_eq!(r["selected"]["one.md"], 3);
    assert_eq!(r["overflow"]["large.md"], 31999);
    assert_eq!(r["no_phase"], serde_json::json!(["plain.md"]));
    assert!(!result.to_string().contains("hidden.md") && !result.to_string().contains("읽어야 할 자료"));
    let rows = result["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 18);
    assert!(rows.iter().any(|r| r["repo"] == "repo" && r["phase"] == "build" && r["chars"] == 5));
    assert!(rows.iter().any(|r| r["repo"].is_null() && r["phase"] == "build" && r["chars"] == 2));
    let out = w.h.run(&["rules", "check"]);
    assert!(String::from_utf8_lossy(&out.stdout).contains("단계가 없어 처음에 안 실림"));
    write("bad.md", "phase: report\nprivate-marker");
    write("other.md", "---\nwrong: true\n---\nprivate-marker");
    std::fs::write(&project, "aaa-required: absent.md\n").unwrap();
    let out = w.h.run(&["rules", "check", "--json"]);
    assert!(!out.status.success());
    let err: Value = serde_json::from_slice(&out.stdout).unwrap();
    let errors = err["errors"].to_string();
    assert!(
        errors.contains("bad.md")
            && errors.contains("other.md")
            && errors.contains("absent.md")
            && !errors.contains("private-marker"),
        "{errors}"
    );
    assert_eq!(std::fs::read(&board).unwrap(), before);
    assert!(!w.h.state.join("host/briefs/demo").exists());
    assert!(!w.lab.root.join("workA/demo/t-0001").exists());
    let items = w.h.ok(&["inbox", "list", "demo", "--all", "--peek"]);
    assert!(!items.to_string().contains("brief failed"));
}
