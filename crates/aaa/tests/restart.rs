//! macOS 실험실: 고정 launcher 아래 실제 agent 이미지만 교체한다. launchd·TCC·운영 서비스는 만지지 않는다.
#![cfg(target_os = "macos")]
mod lab;

use aaa_common::child_process::StdCommandExt;
use aaa_common::{process, util};
use lab::{Lab, Node, wait_for};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

const T: Duration = Duration::from_secs(30);

/// 새 adhoc image의 최초 OS 실행 판정은 준비 단계에서 마친다.
/// 재시작의 30초는 신호 전달·exec·같은 PID의 새 준비 기록을 검사한다.
fn prepare_worker(source: &Path, target: &Path, variant: &str) {
    lab::variant_binary(source, target, variant);
    let out = Command::new(target).arg("--version").capture_output().unwrap();
    assert!(out.status.success(), "시험 worker 최초 실행 준비: {out:?}");
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("aaa "), "{out:?}");
}
// launcher를 새 책임자로 만드는 실험 입구. 실제 launcher 소스·등록·환경은 바꾸지 않는다.
const SPAWNER: &str = r#"
#include <dlfcn.h>
#include <errno.h>
#include <signal.h>
#include <spawn.h>
#include <stdio.h>
#include <sys/wait.h>
#include <unistd.h>
extern char **environ;
static volatile sig_atomic_t child;
static void forward(int sig) { if (child > 0) kill(child, sig); }
int main(int argc, char **argv) {
    if (argc < 4) return 64;
    void (*disclaim)(posix_spawnattr_t *, int) = dlsym(RTLD_DEFAULT, "responsibility_spawnattrs_setdisclaim");
    if (!disclaim) return 65;
    struct sigaction sa = {0}; sa.sa_handler = forward; sigemptyset(&sa.sa_mask);
    sigaction(SIGTERM, &sa, NULL); sigaction(SIGINT, &sa, NULL);
    posix_spawnattr_t attr; if (posix_spawnattr_init(&attr)) return 66;
    disclaim(&attr, 1);
    pid_t pid; int rc = posix_spawn(&pid, argv[2], NULL, &attr, &argv[2], environ);
    posix_spawnattr_destroy(&attr); if (rc) return 67;
    child = pid;
    FILE *file = fopen(argv[1], "w"); if (!file) return 68;
    fprintf(file, "%d", pid); fclose(file);
    int status;
    while (waitpid(pid, &status, 0) < 0) { if (errno != EINTR) return 69; }
    return WIFEXITED(status) ? WEXITSTATUS(status) : 70;
}
"#;

struct Launcher {
    pid: u32,
    image: PathBuf,
}
impl Drop for Launcher {
    fn drop(&mut self) {
        if let Ok(expected) = self.image.canonicalize()
            && process::image(self.pid).and_then(|path| path.canonicalize().ok()).as_ref() == Some(&expected)
        {
            unsafe {
                libc::kill(self.pid as i32, libc::SIGTERM);
            }
        }
    }
}
fn record(n: &Node) -> Value {
    serde_json::from_slice(&std::fs::read(n.state.join("service-restart/agent.json")).unwrap()).unwrap()
}
fn pane(n: &Node, id: &str) -> Value {
    n.pane(id)
}
struct Probes {
    root: PathBuf,
    archive: PathBuf,
}
impl Probes {
    fn new(repo: &Path) -> Self {
        let id = util::new_id();
        // 새 책임자는 저장소가 있는 보호 볼륨을 읽을 권한이 없다. 등록·권한을 바꾸지 않고
        // 자료와 cwd를 비공유 캐시에 둔다. Cargo target도 OS 임시 폴더에는 만들지 않는다.
        let cache = aaa_config::paths::home().join("Library/Caches");
        std::fs::create_dir_all(&cache).unwrap();
        let root = cache.join(format!("aaa-restart-{id}"));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("probe.py"), include_str!("../../../scripts/pane-responsibility-probe.py")).unwrap();
        let archive = repo.join("target/restart-probes").join(id);
        std::fs::create_dir_all(&archive).unwrap();
        Self { root, archive }
    }
}
impl Drop for Probes {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("책임 진단 자료를 남겼다: {}", self.root.display());
        } else {
            std::fs::remove_dir_all(&self.root).unwrap();
        }
    }
}
fn probe(n: &Node, pane: &str, probes: &Probes, owner: u32, stage: &str) {
    let output = probes.root.join(stage);
    let command = format!(
        "python3 {} --output-dir {} --expected-responsible {}; code=$?; printf 'probe-%s-exit:%d\\n' {} \"$code\"",
        lab::shell_word(&probes.root.join("probe.py").to_string_lossy()),
        lab::shell_word(&output.to_string_lossy()),
        owner,
        stage
    );
    n.ok(&["pane", "run", pane, &command]);
    let done = n.wait_output(pane, &format!("probe-{stage}-exit:"), T);
    assert_eq!(done["matched_line"], format!("probe-{stage}-exit:0"), "{done}");
    let result: Value = util::read_json(&output.join("result.json")).unwrap();
    assert_eq!(result["records"].as_array().unwrap().len(), 6);
    for record in result["records"].as_array().unwrap() {
        assert_eq!(record["responsible"], owner);
    }
    // 보존 사본은 원래 시험 책임자가 읽고 쓴다. 새 launcher는 저장소를 열지 않는다.
    assert!(Command::new("cp").arg("-R").arg(&output).arg(probes.archive.join(stage)).status().unwrap().success());
}

/// 보호 파일 open이 끝나지 않는 FDA 경로를 실제 worker 안에서 재현한다.
struct FdaGate {
    root: PathBuf,
    library: PathBuf,
}

/// 정리 전에 shell 종료 코드·PTY stderr·session host 로그를 CI 본문에도 남긴다.
struct PaneDiagnostics {
    node: Node,
    lab: PathBuf,
    gate: PathBuf,
}
impl Drop for PaneDiagnostics {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        eprintln!("restart panes: {:?}", self.node.json(&["pane", "list"]));
        for name in ["loaded", "entered"] {
            eprintln!("restart FDA {name}: {}", std::fs::read_to_string(self.gate.join(name)).unwrap_or_default());
        }
        for name in ["host.log", "spawn.log"] {
            eprintln!("restart {name}: {}", std::fs::read_to_string(self.lab.join(name)).unwrap_or_default());
        }
        let Ok(sessions) = std::fs::read_dir(self.node.state.join("agent/sessions")) else { return };
        for session in sessions.flatten() {
            eprintln!("restart session {:?}", session.file_name());
            // spec.json에는 session token이 있어 출력하지 않는다.
            for name in ["meta.json", "exit.json", "final.json", "session-host.log"] {
                if let Ok(text) = std::fs::read_to_string(session.path().join(name)) {
                    eprintln!("restart {name}: {text}");
                }
            }
            if let Some(id) = session.file_name().to_str() {
                eprintln!("restart screen: {:?}", self.node.json(&["pane", "read", id, "--source", "visible"]));
            }
        }
    }
}
impl FdaGate {
    fn new(root: &Path) -> Self {
        let root = root.join("fda-gate");
        std::fs::create_dir(&root).unwrap();
        let source = root.join("block.c");
        std::fs::write(&source, include_str!("fixtures/fda-block.c")).unwrap();
        let library = root.join("block.dylib");
        let out = Command::new("cc")
            .args(["-dynamiclib", "-Wall", "-Wextra", "-Werror", "-o"])
            .arg(&library)
            .arg(source)
            .output()
            .unwrap();
        assert!(out.status.success(), "FDA open fixture: {}", String::from_utf8_lossy(&out.stderr));
        let fifo = std::ffi::CString::new(root.join("open").as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        Self { root, library }
    }
    fn wait_entered(&self, worker: u32, count: usize) {
        wait_for("FDA 파일 열기 진입", T, || {
            let markers = std::fs::read_to_string(self.root.join("entered")).ok()?;
            (markers.lines().filter(|p| *p == worker.to_string()).count() == count).then_some(())
        });
        let loaded = std::fs::read_to_string(self.root.join("loaded")).unwrap();
        assert_eq!(loaded.lines().filter(|p| *p == worker.to_string()).count(), count, "{loaded}");
    }
    fn ready_pane(&self, node: &Node, id: &str) {
        wait_for("pane 실행 상태", T, || {
            let p = pane(node, id);
            assert!(!matches!(p["state"].as_str(), Some("exited" | "lost" | "interrupted")), "pane이 먼저 끝났다: {p}");
            (p["state"] == "running").then_some(())
        });
        node.wait_output(id, "aaa-restart-ready>", T);
        let pid = node.session_host_pid(id).unwrap();
        let loaded = std::fs::read_to_string(self.root.join("loaded")).unwrap();
        assert!(!loaded.lines().any(|p| p == pid.to_string()), "FDA fixture가 session host {pid}에 상속됐다: {loaded}");
        // 보호된 /bin/sh는 DYLD 변수를 스스로 버릴 수 있다. host의 실제 로드 PID와 shell 환경을 따로 확인한다.
        node.ok(&[
            "pane",
            "run",
            id,
            "printf 'fixture-%s=%s\\n' env \"${DYLD_INSERT_LIBRARIES+x}${AAA_TEST_FDA_GATE+x}\"",
        ]);
        let done = node.wait_output(id, "fixture-env=", T);
        assert_eq!(done["matched_line"], "fixture-env=", "FDA fixture 환경이 pane에 상속됐다: {done}");
    }
    fn complete(&self) {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let mut writer = wait_for("FDA FIFO reader", T, || {
            std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(self.root.join("open")).ok()
        });
        writer.write_all(b"SQLite format 3\0").unwrap();
    }
}

#[test]
fn worker_exec_preserves_launcher_existing_pane_and_new_pane_responsibility() {
    let mut lab = Lab::new();
    let node = lab.node("n", Some("schema = 1\n[host]\nagent_listen = '127.0.0.1:0'\n[web]\nlisten = '127.0.0.1:0'\n[local_agent]\nmode = 'none'\n"));
    // pane read는 줄 끝 공백을 제거한다. 공백에 기대지 않는 이 시험 전용 준비 사건을 쓴다.
    std::fs::write(node.cfg.join("shrc"), "PS1='aaa-restart-ready> '\n").unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let probes = Probes::new(&repo);
    let fda = FdaGate::new(&probes.root);
    let existing = std::env::var_os("AAA_RESTART_TEST_LAUNCHER").map(PathBuf::from);
    let image = existing.clone().unwrap_or_else(|| lab.root.join("aaa-launcher.app/Contents/MacOS/aaa-launcher"));
    if existing.is_none() {
        std::fs::create_dir_all(image.parent().unwrap()).unwrap();
        let built = Command::new("cc")
            .args(["-O2", "-Wall", "-Wextra", "-o"])
            .arg(&image)
            .arg(repo.join("p0/launcher/aaa-launcher.c"))
            .output()
            .unwrap();
        assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
        // 실행 파일만 든 가짜 .app은 번들 검사에 실패한다. 설치와 같은 정상 번들을 만들되
        // 별도 시험 신원을 쓰며 LaunchServices·TCC에는 등록하지 않는다.
        let bundle = image.parent().unwrap().parent().unwrap().parent().unwrap();
        std::fs::write(
            bundle.join("Contents/Info.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.aaa.restart-fixture</string>
<key>CFBundleExecutable</key><string>aaa-launcher</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleVersion</key><string>1</string>
</dict></plist>"#,
        )
        .unwrap();
        for args in [vec!["--force", "--sign", "-", "--timestamp=none"], vec!["--verify", "--strict"]] {
            let out = Command::new("codesign").args(args).arg(bundle).output().unwrap();
            assert!(out.status.success(), "시험 launcher 번들 서명: {}", String::from_utf8_lossy(&out.stderr));
        }
    }
    let launcher_before = std::fs::read(&image).unwrap();
    let source = lab.root.join("spawn.c");
    std::fs::write(&source, SPAWNER).unwrap();
    let spawn = lab.root.join("spawn");
    assert!(Command::new("cc").args(["-Wall", "-Wextra", "-o"]).arg(&spawn).arg(source).status().unwrap().success());
    let binary = lab.root.join("aaa");
    prepare_worker(Path::new(lab::BIN), &binary, "aaa-restart-first");
    lab.spawn("host", &node, &["host"]);
    wait_for("host 준비", T, || node.json(&["machine", "list"]).ok());
    let pidfile = lab.root.join("launcher.pid");
    let cmd = node.cmd(&[]);
    // Node가 가리는 실험실 환경을 그대로 helper로 넘긴다.
    let envs: Vec<_> = cmd.get_envs().map(|(k, v)| (k.to_owned(), v.map(ToOwned::to_owned))).collect();
    let mut command = Command::new(&spawn);
    command.current_dir(&probes.root);
    // kache도 보호 볼륨의 사용자 store를 열 수 있다. wrapper는 유지하고 이 fixture의 store만 격리한다.
    command.env("KACHE_CACHE_DIR", probes.root.join("kache"));
    // kache 2.5는 빌드 때 데몬을 스스로 띄워 지우는 중인 fixture에 계속 쓴다. 이 시험은 새 빌드의 책임자만 보므로 캐시를 끈다.
    command.env("KACHE_DISABLED", "1");
    for (k, v) in envs {
        if let Some(v) = v {
            command.env(k, v);
        } else {
            command.env_remove(k);
        }
    }
    command.env("DYLD_INSERT_LIBRARIES", &fda.library).env("AAA_TEST_FDA_GATE", &fda.root);
    command.arg(&pidfile).arg(&image).arg(&binary).args(["agent", "--name", "labA"]);
    lab.spawn_command("spawn", command);
    let launcher_pid = wait_for("launcher PID", T, || std::fs::read_to_string(&pidfile).ok()?.parse::<u32>().ok());
    let launcher = Launcher { pid: launcher_pid, image: image.clone() };
    let _diagnostics = PaneDiagnostics { node: node.clone(), lab: lab.root.clone(), gate: fda.root.clone() };
    wait_for("agent 재시작 준비", T, || {
        assert!(process::image(launcher.pid).is_some(), "준비 전에 시험 launcher가 종료됐다");
        node.state.join("service-restart/agent.json").exists().then_some(())
    });
    let first = record(&node);
    let worker = first["pid"].as_u64().unwrap() as u32;
    fda.wait_entered(worker, 1);
    assert!(!node.state.join("agent/selfcheck.json").exists(), "막힌 검사를 완료로 기록했다");
    assert_eq!(first["launcher"], launcher_pid);
    assert_eq!(process::responsible(worker), Some(launcher_pid));
    let mut watch = lab::watch::HostWatch::new(&node, T);
    watch.wait("agent 연결", |w| w.connected("labA").then_some(()));
    let old = node.new_pane(None, "labA", Some("existing"), &[], probes.root.to_str());
    fda.ready_pane(&node, &old);
    node.ok(&["pane", "run", &old, "printf 'old-%s\\n' ready"]);
    node.wait_output(&old, "old-ready", T);
    let old_host = node.session_host_pid(&old).unwrap();
    assert_eq!(pane(&node, &old)["responsibility"]["state"], "launcher");
    probe(&node, &old, &probes, launcher.pid, "before");
    let inherited = node.new_pane(None, "labA", Some("inherited"), &["/bin/sh", "-c", "exec sleep 600"], None);
    let inherited_host = node.session_host_pid(&inherited).unwrap();
    assert_eq!(process::parent(inherited_host), Some(worker));
    let replacement = lab.root.join("next");
    prepare_worker(Path::new(lab::BIN), &replacement, "aaa-restart-second");
    assert_ne!(util::sha256_file(&binary).ok(), util::sha256_file(&replacement).ok());
    assert!(Command::new("mv").arg(&replacement).arg(&binary).status().unwrap().success());
    assert_eq!(process::parent(worker), Some(launcher.pid));
    // 실제 service restart 입구를 쓰되 launchctl만 이 실험실 launcher 하나에 연결한다.
    let control = lab.root.join("control");
    std::fs::create_dir(&control).unwrap();
    let launchctl = control.join("launchctl");
    let calls = lab.root.join("restart.calls");
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in\nprint) printf 'state = running\\npid = {}\\n' ;;\nkill) [ \"$2\" = SIGUSR2 ] || exit 9; echo \"$@\" >> {}; kill -USR2 {} ;;\n*) exit 8 ;;\nesac\n",
        launcher.pid,
        lab::shell_word(&calls.to_string_lossy()),
        launcher.pid
    );
    std::fs::write(&launchctl, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&launchctl, std::fs::Permissions::from_mode(0o755)).unwrap();
    let home = lab.root.join("home");
    let plist = home.join("Library/LaunchAgents/dev.aaa.agent.plist");
    std::fs::create_dir_all(plist.parent().unwrap()).unwrap();
    std::fs::write(plist, "<plist/>").unwrap();
    let path = format!("{}:{}", control.display(), std::env::var("PATH").unwrap());
    let ready_path = node.state.join("service-restart/agent.json");
    let mut stale = first.clone();
    stale["created"] = serde_json::json!(first["created"].as_u64().unwrap() + 1);
    std::fs::write(&ready_path, serde_json::to_vec(&stale).unwrap()).unwrap();
    let refused = node.in_terminal_env(
        &["service", "restart", "--role", "agent"],
        &[("HOME", home.to_str().unwrap()), ("PATH", &path)],
        &[("yes를 입력", "yes")],
        T,
    );
    assert!(refused.contains("실제 프로세스가 다르다"), "{refused}");
    assert!(!calls.exists(), "옛 PID 신원에 신호를 보냈다");
    let mut pinned = first.clone();
    pinned["approved_executable"] = serde_json::json!([binary, "0".repeat(64)]);
    std::fs::write(&ready_path, serde_json::to_vec(&pinned).unwrap()).unwrap();
    let refused = node.in_terminal_env(
        &["service", "restart", "--role", "agent"],
        &[("HOME", home.to_str().unwrap()), ("PATH", &path)],
        &[("yes를 입력", "yes")],
        T,
    );
    assert!(refused.contains("새 install 승인"), "{refused}");
    assert!(!calls.exists(), "승인과 다른 실행 파일에 재시작 신호를 보냈다");
    std::fs::write(&ready_path, serde_json::to_vec(&first).unwrap()).unwrap();
    let out = node.in_terminal_env(
        &["service", "restart", "--role", "agent"],
        &[("HOME", home.to_str().unwrap()), ("PATH", &path)],
        &[("yes를 입력", "yes")],
        T,
    );
    assert!(out.contains("다시 띄웠다"), "{out}");
    assert_eq!(std::fs::read_to_string(calls).unwrap().lines().count(), 1);

    let ready = std::panic::catch_unwind(|| {
        wait_for("새 worker 준비 기록", T, || {
            let next = record(&node);
            (next["nonce"] != first["nonce"]).then_some(next)
        });
    });
    if let Err(panic) = ready {
        // 시한·판정은 그대로 실패시킨다. 정리 전에 아직 멈춘 자기 worker의 스택을 보존한다.
        let paths = [("worker", worker, &binary), ("launcher", launcher.pid, &image)];
        for (label, pid, expected) in paths {
            let observed = process::image(pid);
            eprintln!("restart {label} pid={pid} image={observed:?} parent={:?}", process::parent(pid));
            if observed.and_then(|p| p.canonicalize().ok()) == expected.canonicalize().ok() {
                let out = Command::new("sample")
                    .arg(pid.to_string())
                    .args(["1", "1", "-file"])
                    .arg(probes.archive.join(format!("{label}.sample.txt")))
                    .output();
                eprintln!("restart {label} sample: {out:?}");
            }
        }
        std::panic::resume_unwind(panic);
    }
    let next = record(&node);
    assert_eq!(next["pid"], worker);
    assert_eq!(next["launcher"], launcher.pid);
    fda.wait_entered(worker, 2);
    fda.complete();
    wait_for("재시작 뒤 자가 검사 결과 저장", T, || {
        let report: Value = util::read_json(&node.state.join("agent/selfcheck.json")).ok()?;
        (report["fda"] == "ok").then_some(())
    });
    wait_for("기존 pane 재연결", T, || {
        let p = node.json(&["pane", "list"]).ok()?;
        p["panes"].as_array()?.iter().any(|p| p["id"] == old && p["connection"] == "connected").then_some(())
    });
    assert_eq!(node.session_host_pid(&old), Some(old_host));
    assert_eq!(process::responsible(old_host), Some(launcher.pid));
    node.ok(&["pane", "run", &old, "printf 'old-pane-alive\\n'"]);
    node.wait_output(&old, "old-pane-alive", T);
    // 앞 판이 띄운 session host가 끝나면 새 판이 거둔다.
    assert_eq!(process::parent(inherited_host), Some(worker));
    node.ok(&["pane", "kill", &inherited]);
    wait_for("앞 판이 띄운 session host 회수", T, || lab::command_of(inherited_host).is_none().then_some(()));
    let new = node.new_pane(None, "labA", Some("new"), &[], probes.root.to_str());
    fda.ready_pane(&node, &new);
    node.ok(&["pane", "run", &new, "printf 'new-%s\\n' ready"]);
    node.wait_output(&new, "new-ready", T);
    assert_eq!(pane(&node, &old)["responsibility"]["state"], "launcher");
    assert_eq!(pane(&node, &new)["responsibility"]["state"], "launcher");
    assert_eq!(process::responsible(node.session_host_pid(&new).unwrap()), Some(launcher.pid));
    assert_eq!(std::fs::read(&image).unwrap(), launcher_before);
    probe(&node, &old, &probes, launcher.pid, "after-existing");
    probe(&node, &new, &probes, launcher.pid, "after-new");
    // watcher를 먼저 놓고 실험실이 아는 launcher 하나만 종료한다.
    drop(watch);
    drop(launcher);
    assert!(lab.wait_exit("spawn", T).success());
    // 옛 kickstart처럼 launcher가 사라진 상황: pane은 보존하고 새 agent가 실제 경로를 다시 관찰한다.
    lab.spawn("plain-agent", &node, &["agent", "--name", "labA"]);
    wait_for("끊긴 기존 pane 경고", T, || {
        let p = node.json(&["pane", "list"]).ok()?;
        let entries = p["panes"].as_array()?;
        [old.as_str(), new.as_str()]
            .iter()
            .all(|id| {
                entries.iter().any(|p| {
                    p["id"] == *id && p["connection"] == "connected" && p["responsibility"]["state"] == "detached"
                })
            })
            .then_some(())
    });
    assert_eq!(node.session_host_pid(&old), Some(old_host));
    let listed = node.run(&["pane", "list"]);
    assert!(listed.status.success(), "{listed:?}");
    // pane 명령은 --json 생략 때도 JSON 한 줄이다. 기존 계약을 지키며 책임 관측값을 싣는다.
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert!(
        listed["panes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == old && p["responsibility"]["state"] == "detached")
    );
    node.ok(&["pane", "run", &old, "printf 'detached-pane-alive\\n'"]);
    node.wait_output(&old, "detached-pane-alive", T);
}

/// 자식을 거두지 않던 판에서 exec로 바뀐 상태를 만든다: 끝난 자식 `argv[2]`개와 도는 자식 하나를 둔 채
/// 같은 PID로 `argv[3..]`를 실행한다. `argv[1]`에 자식 PID를 한 줄씩 적고 마지막 줄이 도는 자식이다.
const PREDECESSOR: &str = r#"
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/wait.h>
#include <unistd.h>
int main(int argc, char **argv) {
    if (argc < 4) return 64;
    FILE *file = fopen(argv[1], "w"); if (!file) return 65;
    int count = atoi(argv[2]);
    for (int i = 0; i <= count; i++) {
        pid_t pid = fork(); if (pid < 0) return 66;
        if (pid == 0) { if (i == count) pause(); _exit(0); }
        siginfo_t info;
        if (i < count && waitid(P_PID, pid, &info, WEXITED | WNOWAIT)) return 67;
        fprintf(file, "%d\n", pid);
    }
    fclose(file);
    execv(argv[3], &argv[3]);
    return 68;
}
"#;

#[test]
fn new_image_reaps_children_left_by_the_previous_image() {
    // 자식 목록을 한 번에 받는 크기(256)를 넘겨 잘린 목록도 본다.
    const ENDED: usize = 300;
    let mut lab = Lab::new();
    let node = lab.node("n", Some("schema = 1\n[host]\nagent_listen = '127.0.0.1:0'\n[web]\nlisten = '127.0.0.1:0'\n"));
    let source = lab.root.join("predecessor.c");
    std::fs::write(&source, PREDECESSOR).unwrap();
    let predecessor = lab.root.join("predecessor");
    let mut compiler = Command::new("cc");
    let built = compiler.args(["-Wall", "-Wextra", "-Werror", "-o"]).arg(&predecessor).arg(source);
    let built = built.capture_output().unwrap();
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let children_of = |pid: u32| {
        let out = Command::new("ps").args(["-axo", "ppid=,pid=,stat="]).capture_output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        text.lines()
            .filter_map(|line| {
                let mut parts = line.split_whitespace();
                (parts.next()?.parse() == Ok(pid)).then_some(())?;
                Some((parts.next()?.parse::<u32>().ok()?, parts.next()?.starts_with('Z')))
            })
            .collect::<Vec<_>>()
    };
    for (role, args) in [("host", &["host"][..]), ("agent", &["agent", "--name", "labA"])] {
        let list = lab.root.join(format!("{role}.children"));
        let mut command = Command::new(&predecessor);
        for (key, value) in node.cmd(&[]).get_envs() {
            match value {
                Some(value) => command.env(key, value),
                None => command.env_remove(key),
            };
        }
        command.arg(&list).arg(ENDED.to_string()).arg(lab::BIN).args(args);
        let pid = lab.spawn_command(role, command);
        if role == "host" {
            lab.wait_host_ready(role, &node);
        } else {
            node.wait_connected("labA", T);
        }
        let left: Vec<u32> = std::fs::read_to_string(list).unwrap().lines().map(|pid| pid.parse().unwrap()).collect();
        assert_eq!(left.len(), ENDED + 1);
        let (running, ended) = left.split_last().unwrap();
        let children = children_of(pid);
        let unreaped = children.iter().filter(|(pid, _)| ended.contains(pid)).count();
        assert_eq!(unreaped, 0, "{role}: 앞 판이 남긴 끝난 자식\n{}", lab.log(role));
        assert!(children.contains(&(*running, false)), "{role}: 도는 자식은 그대로 둔다: {children:?}");
        assert_eq!(unsafe { libc::kill(*running as i32, libc::SIGTERM) }, 0);
        wait_for("물려받은 자식 회수", T, || {
            children_of(pid).iter().all(|(pid, _)| pid != running).then_some(())
        });
    }
    // 이 판이 스스로 띄운 session host는 원래 기다리던 곳이 거둔다.
    let pane = node.new_pane(None, "labA", None, &["/bin/sh", "-c", "exec sleep 600"], None);
    let own = node.session_host_pid(&pane).unwrap();
    node.ok(&["pane", "kill", &pane]);
    wait_for("새 session host 회수", T, || lab::command_of(own).is_none().then_some(()));
}
