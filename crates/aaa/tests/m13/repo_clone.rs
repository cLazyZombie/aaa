//! 실제 등록 CLI, loopback Git 원격, 별도 TLS agent를 지나 복제 완료·충돌을 확인한다.
use super::*;

fn wait_clone(events: &mut lab::Follow, subject: &str, stage: &str) {
    events.until(&format!("{subject} {stage}"), T, |e| {
        e["kind"] == "repo_clone" && e["evidence"] == subject && e["detail"] == stage
    });
}

#[test]
fn repo_clone_registers_on_the_selected_agent_and_preserves_existing_directories() {
    let (mut w, env) = world_files("", Some("0"), true, |_| Vec::new());
    let dest = w.lab.root.join("destination");
    std::fs::create_dir(&dest).unwrap();
    let dest = dest.canonicalize().unwrap();
    let config = w.h.cfg.join("host.toml");
    let text = std::fs::read_to_string(&config).unwrap();
    std::fs::write(&config, format!("{text}\n[projects.repo_clone_roots]\nlabB = {dest:?}\n")).unwrap();
    git(&w.lab.root.join("origin.git"), &["update-server-info"]);
    let mut server = Command::new("python3");
    server
        .args([
            "-u",
            "-c",
            r#"
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
server = ThreadingHTTPServer(('127.0.0.1', 0), SimpleHTTPRequestHandler)
print('git-port', server.server_port, flush=True)
server.serve_forever()
"#,
        ])
        .current_dir(&w.lab.root);
    w.lab.spawn_command("git-http", server);
    let port = wait_for("Git 시험 원격 준비", T, || {
        w.lab.log("git-http").lines().find_map(|line| line.strip_prefix("git-port ").map(str::to_owned))
    });
    let url = format!("http://127.0.0.1:{port}/origin.git");
    git(&w.repo, &["remote", "set-url", "origin", &url]);
    let mut w = world_start(w, env);
    let mut events = w.lab.follow("repo-clone-events", &w.h, "demo");
    let register = |h: &Node, path: &Path| h.ok(&["project", "set", "demo", "repos.add", path_str(path)]);
    let file = w.projects.join("demo/project.toml");
    register(&w.h, &w.repo);
    wait_clone(&mut events, "repo @labB", "복제 대기");
    assert!(!dest.join("repo").exists());
    assert!(!std::fs::read_to_string(&file).unwrap().contains("labB"));
    let removed = w.lab.root.join("removed");
    git(&w.lab.root, &["clone", "-q", &url, path_str(&removed)]);
    let removed = removed.canonicalize().unwrap();
    register(&w.h, &removed);
    wait_clone(&mut events, "removed @labB", "복제 대기");
    w.h.ok(&["project", "set", "demo", "repos.remove", path_str(&removed)]);
    wait_clone(&mut events, "removed @labB", "복제 중단");
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str("design = 'docs/design'\ndesign_media = 'images'\nworkspace = 'sample'\n");
    std::fs::write(&file, text).unwrap();
    w.add_remote();
    wait_clone(&mut events, "repo @labB", "복제 완료");
    assert!(!dest.join("removed").exists());
    assert_eq!(std::fs::read_to_string(dest.join("repo/README.md")).unwrap(), "hi\n");
    assert_eq!(git(&dest.join("repo"), &["config", "remote.origin.url"]), url);
    let table: toml_edit::DocumentMut = std::fs::read_to_string(&file).unwrap().parse().unwrap();
    let rows = table["repos"].as_array_of_tables().unwrap();
    assert_eq!(rows.len(), 2);
    let source = rows.get(0).unwrap();
    let mirror = rows.get(1).unwrap();
    assert_eq!(mirror["machine"].as_str(), Some("labB"));
    assert_eq!(mirror["path"].as_str(), Some(path_str(&dest.join("repo"))));
    for field in ["design", "design_media", "workspace"] {
        assert_eq!(mirror[field].as_str(), source[field].as_str(), "{field}");
    }
    assert!(
        !w.h.ok(&["machine", "workspaces", "labB"])["workspaces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| { row["workspace"] == "repo" && row["enabled"] == true })
    );
    w.h.ok(&["task", "add", "복제 작업", "--profile", "fake", "--repo", "repo", "--machine", "labB"]);
    let thread = w.start(&["--from-task", "복제 작업"]);
    assert_eq!(thread["machine"], "labB");
    assert_eq!(thread["repo"], path_str(&dest.join("repo")));
    assert!(Path::new(thread["cwd"].as_str().unwrap()).join("README.md").is_file());

    let conflict = w.lab.root.join("occupied");
    git(&w.lab.root, &["clone", "-q", &url, path_str(&conflict)]);
    let existing = dest.join("occupied");
    std::fs::create_dir(&existing).unwrap();
    std::fs::write(existing.join("keep.txt"), "keep\n").unwrap();
    register(&w.h, &conflict);
    wait_clone(&mut events, "occupied @labB", "복제 실패");
    assert_eq!(std::fs::read_to_string(existing.join("keep.txt")).unwrap(), "keep\n");
    assert!(!existing.join(".git").exists());
    assert!(!std::fs::read_to_string(&file).unwrap().contains(path_str(&existing)));
    let inbox = w.h.ok(&["inbox", "list", "--peek"]);
    assert!(inbox["items"].as_array().unwrap().iter().any(|item| {
        item["subject"] == "occupied @labB"
            && item["event"] == "복제 실패"
            && item["summary"].as_str().unwrap().contains("대상 경로")
    }));

    let present = w.lab.root.join("present");
    let checkout = dest.join("present");
    for path in [&present, &checkout] {
        git(&w.lab.root, &["clone", "-q", &url, path_str(path)]);
    }
    std::fs::write(checkout.join("README.md"), "작업 중\n").unwrap();
    let mut text = std::fs::read_to_string(&file).unwrap();
    text.push_str(&format!("\n[[repos]]\npath = {present:?}\n"));
    std::fs::write(&file, text).unwrap();
    w.h.ok(&["ticker", "tick"]);
    wait_clone(&mut events, "present @labB", "복제 완료");
    assert!(std::fs::read_to_string(&file).unwrap().contains(path_str(&checkout)));
    w.h.ok(&["project", "set", "demo", "repos.remove", &format!("{}@labB", checkout.display())]);
    w.h.ok(&["ticker", "tick"]);
    assert!(!std::fs::read_to_string(&file).unwrap().contains(path_str(&checkout)));
    assert_eq!(std::fs::read_to_string(checkout.join("README.md")).unwrap(), "작업 중\n");
}
