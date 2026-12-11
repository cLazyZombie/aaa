//! 원격 worker의 생성·편집이 host의 등록 도구와 동일한 원장·fetch를 거친다.
use super::*;
use std::{fs, os::unix::fs::PermissionsExt};

#[test]
fn host_agy_image_generate_edit_status_and_fetch() {
    let (mut w, env) = world_files("", Some("0"), false, |_| Vec::new());
    let config = w.h.cfg.join("host.toml");
    let profiles = fs::read_to_string(&config).unwrap().replace("\"evil\"]", "\"evil\", \"drawing\"]");
    fs::write(config, format!("{profiles}\n[profiles.drawing]\nagent='agy'\nmodel='model-high'\neffort='high'\n"))
        .unwrap();
    let home = w.h.cfg.join("usage-home");
    let settings = home.join(".gemini/antigravity-cli");
    fs::create_dir_all(&settings).unwrap();
    fs::write(settings.join("settings.json"), "{}").unwrap();
    let exe = home.join("agy");
    fs::write(&exe, include_str!("../fixtures/image_agy.py")).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    let config = w.h.cfg.join("agent.toml");
    let login = aaa_config::AgyAccount::hash_login("image@example.com");
    let original = fs::read_to_string(&config).unwrap();
    fs::write(
        config,
        format!(
            "{original}\n[harnesses.agy]\ncommand=[{exe:?}]\n[agy]\nsubscription='drawing'\nlogin_sha256='{login}'\n"
        ),
    )
    .unwrap();
    w.host_env.push(("AAA_TEST_IMAGE_AGY".into(), path_str(&exe).into()));
    w.host_env.push(("XDG_DATA_HOME".into(), path_str(&home.join("user-data")).into()));
    let mut w = world_start(w, env);
    let remote = w.enroll_remote();
    let mut watch = HostWatch::new(&w.h, T);
    w.lab.spawn("agentB", &remote, &["agent", "--host", &w.addr, "--name", "labB"]);
    watch.wait_diag("원격 이미지 요청 머신 연결", |s| s.connected("labB").then_some(()), || w.lab.log("agentB"));
    w.h.ok(&["machine", "workspaces", "labB", "--allow", "작업 폴더"]);
    let task = w.task("image-task.txt", "noreport");
    let started =
        w.start(&["--machine", "labB", "--title", "그림", "--kind", "dir", "--profile", "fake", "--task-file", &task]);
    let pane = started["pane"].as_str().unwrap();
    w.h.wait_output(pane, "brief 받음:", T);
    let bin = lab::BIN;
    let first = "00000000000000000000000001";
    let second = "00000000000000000000000002";
    let output = w.lab.root.join("images");
    fs::create_dir(&output).unwrap();
    let waiting = w.task(
        "image-wait.sh",
        &format!(
            r#"set -e
cd {output:?}
printf 'fixture artwork' > draw.txt
if '{bin}' --json image generate --id {first} --profile drawing --prompt-file draw.txt --output-dir .; then exit 1; fi
'{bin}' --json image status {first} > waiting.json
echo image-login-wait
"#
        ),
    );
    w.h.ok(&["pane", "run", pane, &format!("post-probe {waiting}")]);
    w.h.wait_output(pane, "image-login-wait", T);
    let status: Value = serde_json::from_slice(&fs::read(output.join("waiting.json")).unwrap()).unwrap();
    assert_eq!(status["job"]["state"], "waiting");
    assert!(status["job"]["reason"].as_str().unwrap().contains("login --status"));
    fs::write(home.join("signed-in"), "").unwrap();
    let probe = w.task(
        "image-probe.sh",
        &format!(r#"set -e
cd {output:?}
'{bin}' --json image start {first} --output-dir . > first.json
printf 'edit fixture artwork' > edit.txt
'{bin}' --json image generate --id {second} --profile drawing --prompt-file edit.txt --image {first}-1.png --transparent --output-dir . > edit.json
'{bin}' --json image fetch {first} --output-dir copy > fetch.json
'{bin}' --json image status {second} > status.json
'{bin}' --json image list > list.json
echo image-fetch-complete
"#),
    );
    w.h.ok(&["pane", "run", pane, &format!("post-probe {probe}")]);
    w.h.wait_output(pane, "image-fetch-complete", T);
    let read = |name: &str| -> Value {
        let bytes = fs::read(output.join(name)).unwrap_or_else(|e| panic!("{name}: {e}; {}", w.h.screen(pane)));
        serde_json::from_slice(&bytes).unwrap()
    };
    for name in ["first.json", "edit.json", "fetch.json", "status.json"] {
        let job = &read(name)["job"];
        assert_eq!(job["state"], "succeeded");
        assert_eq!(job["engine"], "agy");
        assert_eq!(job["account"], "drawing");
        assert_eq!(job["total_tokens"], 37);
    }
    assert_eq!(read("list.json")["jobs"].as_array().unwrap().len(), 2);
    let file = format!("{first}-1.png");
    assert_eq!(fs::read(output.join(&file)).unwrap(), fs::read(output.join("copy").join(file)).unwrap());
}
