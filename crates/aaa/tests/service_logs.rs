//! 기존 역할 로그를 열어 둔 감독자와 같은 fd로 실제 host·agent를 실행한다.
#![cfg(unix)]
mod lab;

use aaa_common::child_process::StdCommandExt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

fn output_path(node: &lab::Node, home: &Path, role: &str) -> PathBuf {
    #[cfg(target_os = "macos")]
    let dir = {
        let _ = node;
        home.join("Library/Logs/aaa-log-lab")
    };
    #[cfg(not(target_os = "macos"))]
    let dir = {
        let _ = home;
        node.state.clone()
    };
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o775)).unwrap();
    dir.join(format!("{role}.log"))
}

fn launch(lab: &mut lab::Lab, node: &lab::Node, home: &Path, role: &str, path: &Path) {
    let fd = OpenOptions::new().append(true).open(path).unwrap();
    let child = node
        .cmd(&[role])
        .env("HOME", home)
        .env("AAA_INSTANCE", "log-lab")
        .env("AAA_LOG", "info")
        .stdout(fd.try_clone().unwrap())
        .stderr(fd)
        .spawn_guarded()
        .unwrap();
    lab.own(role, child);
}

#[test]
fn host_and_agent_keep_legacy_logs_and_write_to_the_same_active_names_after_rotation() {
    let mut lab = lab::Lab::new();
    let home = lab.root.join("home");
    fs::create_dir(&home).unwrap();
    let node = lab.node(
        "logs",
        Some("schema=1\n[host]\nagent_listen=''\n[web]\nlisten=''\n[notify]\nweb_push=false\n[logs]\nmax_file_mib=1\nkeep_files=1\n"),
    );
    fs::write(
        node.cfg.join("agent.toml"),
        format!(
            "schema=1\n[agent]\nhost='local'\nname='log-agent'\nwork_root={:?}\n[logs]\nmax_file_mib=1\nkeep_files=1\n",
            lab.root.join("work"),
        ),
    )
    .unwrap();
    let mut roles = Vec::new();
    for role in ["host", "agent"] {
        let path = output_path(&node, &home, role);
        let mut old = fs::File::create(&path).unwrap();
        old.write_all(b"legacy log\n").unwrap();
        old.set_len(1_048_577).unwrap();
        drop(old);
        launch(&mut lab, &node, &home, role, &path);
        lab::wait_for_diag(
            "새 활성 로그에 서비스 시작 기록",
            lab::START_TIMEOUT,
            || fs::read_to_string(&path).ok().filter(|text| text.contains(&format!("{role} 시작"))),
            || fs::read_to_string(&path).unwrap_or_default().chars().take(1200).collect(),
        );
        let prefix = format!("{role}.log.rotated-");
        let archives: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap())
            .filter(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
            .collect();
        assert_eq!(archives.len(), 1);
        let legacy = fs::read(archives[0].path()).unwrap();
        assert_eq!(legacy.len(), 1_048_577);
        assert!(legacy.starts_with(b"legacy log\n"));
        roles.push((path, role));
    }
    let mut watch = lab::watch::HostWatch::new(&node, lab::START_TIMEOUT);
    watch.wait_diag(
        "agent가 host와 연결됨",
        |state| state.connected("log-agent").then_some(()),
        || String::from("역할별 시작 로그는 확인했다"),
    );
    for (path, role) in roles.into_iter().rev() {
        lab.signal(role, libc::SIGTERM);
        let result = lab.wait_exit(role, lab::START_TIMEOUT);
        assert!(result.success(), "{result}");
        assert!(fs::read_to_string(path).unwrap().contains(&format!("{role} 종료")));
    }
}
