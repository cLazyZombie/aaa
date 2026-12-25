//! CLI→원격 agent→host 원장→원격 실행기. 인증·후보·소유권과 one-shot 종료를 본다.
use super::*;
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::PermissionsExt};

#[test]
fn remote_review_is_pinned_owned_and_cancellable() {
    remote_review(false);
}

#[test]
#[ignore = "가짜 Claude의 실제 1,800초 실행 상한을 재현한다"]
fn remote_review_records_production_timeout() {
    remote_review(true);
}

fn remote_review(wall_clock: bool) {
    let (mut w, env) = world_files("", Some("0"), true, |_| vec![]);
    let host_config = w.h.cfg.join("host.toml");
    let config = fs::read_to_string(&host_config)
        .unwrap()
        .replace("\"resumable\", \"evil\"]", "\"resumable\", \"evil\", \"review-codex\", \"review-claude\"]");
    fs::write(
        host_config,
        format!("{config}\n[profiles.review-codex]\nagent = \"codex\"\nmodel = \"review-codex-model\"\neffort = \"high\"\nargs = [\"--profile-argument\"]\nenv = {{ REVIEW_PROFILE_ENV = \"fixture\" }}\n\
            [profiles.review-claude]\nagent = \"claude\"\nmodel = \"review-claude-model\"\n"),
    ).unwrap();
    w.host_env.push(("AAA_TEST_SUBMIT_GAP_MS".into(), "0".into()));
    let mut w = world_start(w, env);

    let runner = w.scripts.join("review-runner");
    fs::write(&runner, include_str!("../fixtures/review_runner.py")).unwrap();
    fs::set_permissions(&runner, fs::Permissions::from_mode(0o755)).unwrap();
    let remote = w.enroll_remote();
    let mut watch = HostWatch::new(&w.h, T);
    w.lab.spawn_env(
        "agentB",
        &remote,
        &["agent", "--host", &w.addr, "--name", "labB"],
        &[
            ("AAA_TEST_REVIEW_CODEX", path_str(&runner)),
            ("AAA_TEST_REVIEW_CLAUDE", path_str(&runner)),
            ("OPENAI_API_KEY", "fixture-inherited"),
        ],
    );
    watch.wait_diag("검수 agent 연결", |s| s.connected("labB").then_some(()), || w.lab.log("agentB"));
    w.h.ok(&["machine", "workspaces", "labB", "--allow", "작업 폴더"]);
    fs::write(
        w.projects.join("demo/project.toml"),
        format!("schema = 1\n[[repos]]\npath = {:?}\nmachine = \"labB\"\n", w.repo),
    )
    .unwrap();

    let codex = aaa_test_support::token("review-codex");
    let claude = aaa_test_support::token("review-claude");
    let auth = w.task("review-auth.json", &serde_json::json!({"tokens":{
        "access_token":codex,"account_id":"fake-workspace","refresh_token":aaa_test_support::token("review-refresh"),
    }}).to_string());
    let token = w.task("review-auth.token", &claude);
    for (name, harness, path) in [("review-openai", "codex", auth), ("review-anthropic", "claude", token)] {
        w.h.ok(&["account", "import", name, "--harness", harness, "--file", &path]);
        w.h.ok(&["account", "default", harness, name]);
    }
    let fallback = w.task(
        "review-fallback.json",
        &serde_json::json!({"tokens":{
            "access_token":aaa_test_support::token("review-fallback"),"account_id":"other-workspace",
            "refresh_token":aaa_test_support::token("review-fallback-refresh"),
        }})
        .to_string(),
    );
    w.h.ok(&["account", "import", "review-fallback", "--harness", "codex", "--file", &fallback]);
    w.h.ok(&["account", "default", "codex", "review-fallback"]);
    w.h.ok(&[
        "task",
        "add",
        "review owner",
        "--note",
        "noreport",
        "--machine",
        "labB",
        "--repo",
        path_str(&w.repo),
        "--profile",
        "fake",
        "--review-profile",
        "review-codex",
        "--review-account",
        "review-openai",
    ]);
    let owner = w.start(&["--from-task", "review owner"]);
    let id = owner["id"].as_str().unwrap();
    let pane = owner["pane"].as_str().unwrap();
    let cwd = Path::new(owner["cwd"].as_str().unwrap());
    let show = w.wait_show("검수 thread 준비", id, |v| v["brief"] == "delivered");
    assert_eq!(show["review"], serde_json::json!({"profile":"review-codex","account":"review-openai"}));
    let brief = fs::read_to_string(Path::new(show["work_dir"].as_str().unwrap()).join("brief.md")).unwrap();
    assert!(brief.contains("aaa review start --base <sha>"));
    assert!(brief.contains("검수 계정: review-openai"));
    let base = git(cwd, &["rev-parse", "HEAD"]);
    fs::write(cwd.join("README.md"), "candidate-only\n").unwrap();
    git(cwd, &["add", "README.md"]);
    git(cwd, &["commit", "-qm", "candidate"]);
    let candidate = git(cwd, &["rev-parse", "HEAD"]);
    fs::write(w.scripts.join("review-fixture.json"), serde_json::json!({
        "original": cwd, "codex": hex::encode(Sha256::digest(&codex)), "claude": hex::encode(Sha256::digest(&claude)),
    }).to_string()).unwrap();

    run_probe(&w, pane, &base, "owner");
    let coord = w.h.ok(&["project", "open", "demo", "--profile", "fake"]);
    let cpane = coord["pane"]["id"].as_str().unwrap();
    w.wait_screen(cpane, "fake>");
    let command = format!("thread review-profile {id} review-claude");
    let reason = "사용자가 다음 검수를 review-claude와 자동 계정으로 지시";
    for (label, args, expected) in [
        ("missing-quote", "--auto-account".into(), "정해진 모델 변경"),
        ("account-conflict", format!("--user-request '{reason}'"), "harness가 다르다"),
        ("with-quote", format!("--auto-account --user-request '{reason}'"), ""),
    ] {
        let output = w.lab.root.join(format!("review-change-{label}.out"));
        let done = w.lab.root.join(format!("review-change-{label}.rc"));
        let script = w.task(
            &format!("review-change-{label}.sh"),
            &format!(
                "'{}' --json {command} {args} > {output:?} 2>&1\nprintf '%s' \"$?\" > {done:?}\necho review-{label}-done\n",
                lab::BIN
            ),
        );
        w.h.ok(&["pane", "run", cpane, &format!("post-probe {script}")]);
        w.h.wait_output(cpane, &format!("review-{label}-done"), T);
        let code = fs::read_to_string(done).unwrap();
        let message = fs::read_to_string(output).unwrap();
        if expected.is_empty() {
            assert_eq!(code, "0", "{message}");
        } else {
            assert_ne!(code, "0", "{message}");
            assert!(message.contains(expected), "{message}");
            assert_eq!(w.show(id)["review"], show["review"]);
            assert!(w.show(id)["review_changes"].is_null());
        }
    }
    let changed = w.show(id);
    assert_eq!(changed["review"], serde_json::json!({"profile": "review-claude"}));
    assert_eq!(changed["pane"], pane);
    assert_eq!(changed["profile"], "fake");
    let change = &changed["review_changes"][0];
    assert_eq!(change["before"], show["review"]);
    assert_eq!(change["after"], changed["review"]);
    assert_eq!(change["user_request"], reason);
    assert!(change["actor"].as_str().unwrap().ends_with(cpane));
    assert!(change["at_ms"].as_u64().unwrap() >= show["updated_at_ms"].as_u64().unwrap());

    run_probe(&w, pane, &base, if wall_clock { "timeout" } else { "changed" });
    assert_eq!(git(cwd, &["rev-parse", "HEAD"]), candidate);
    assert_eq!(fs::read_to_string(cwd.join("dirty.txt")).unwrap(), "live-only\n");
    assert_eq!(fs::read_dir(remote.state.join("agent/review-work")).unwrap().count(), 0);
    assert!(!w.h.state.join("agent/review-work").exists());
    let events = w.h.ok(&["events", "demo"]);
    let finished: Vec<_> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "review_finished" && e["thread"] == id)
        .collect();
    if wall_clock {
        assert_eq!(finished.len(), 2);
        let events = serde_json::to_string(&finished).unwrap();
        assert!(events.contains("자식 종료 대기"));
        assert!(!events.contains("review-private-output"));
        return;
    }
    assert_eq!(finished.len(), 4);

    let other = w.start(&[
        "--title",
        "other",
        "--task-file",
        &w.task("review-other.md", "noreport"),
        "--machine",
        "labB",
        "--kind",
        "dir",
        "--profile",
        "fake",
    ]);
    w.wait_show("다른 thread 준비", other["id"].as_str().unwrap(), |v| v["brief"] == "delivered");
    run_probe(&w, other["pane"].as_str().unwrap(), &base, "deny");
}

fn run_probe(w: &World, pane: &str, base: &str, mode: &str) {
    let python = w.task("review-probe.py", include_str!("../fixtures/review_probe.py"));
    let output = w.lab.root.join(format!("review-{mode}.out"));
    let done = w.lab.root.join(format!("review-{mode}.done"));
    let script = w.task(
        &format!("review-{mode}.sh"),
        &format!("python3 {python:?} {:?} {:?} {base} {mode} > {output:?} 2>&1\nprintf '%s' \"$?\" > {done:?}\necho review-probe-{mode}-done\n", lab::BIN, w.scripts),
    );
    w.h.ok(&["pane", "run", pane, &format!("post-probe {script}")]);
    let timeout = if mode == "timeout" { Duration::from_secs(aaa_proto::REVIEW_RUN_SECS + 50) } else { T };
    w.h.wait_output(pane, &format!("review-probe-{mode}-done"), timeout);
    assert_eq!(fs::read_to_string(done).unwrap(), "0", "{}", fs::read_to_string(output).unwrap());
    if mode == "timeout" {
        println!("{}", fs::read_to_string(output).unwrap());
    }
}
