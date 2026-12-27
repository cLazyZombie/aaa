"""실제 CI 셸의 병렬 진입·실시간 로그·실패 전파·선행 조건을 사건으로 검사한다."""

import os
import json
import queue
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch
from pathlib import Path

from scripts.ci_failure_excerpt import excerpt
from scripts.fixture_secret import token


ROOT = Path(__file__).resolve().parent.parent

TOOL = r'''
import json, os, pathlib, socket, sys
root = pathlib.Path(os.environ["FIXTURE_ROOT"])
tool = pathlib.Path(sys.argv[0]).name
args = sys.argv[1:]
def gate(stage):
    with socket.create_connection(("127.0.0.1", int(os.environ["GATE"])), timeout=10) as link:
        link.sendall(stage.encode())
        assert link.recv(1) == b"!"
if os.environ.get("PREP_GATE") and ((tool == "cargo" and args[0] == "fmt") or (tool == "npm" and args[0] == "ci")):
    stage = "fmt" if tool == "cargo" else "web"
    with socket.create_connection(("127.0.0.1", int(os.environ["GATE"])), timeout=10) as link:
        link.sendall(stage.encode())
        assert link.recv(1) == b"!"
    (root / (stage + ".finished")).touch()
    sys.exit(7 if os.environ.get("FAIL_STAGE") == stage else 0)
if tool == "python3":
    if args[:2] == ["-m", "unittest"]:
        if not os.environ.get("PYTHON_STAGE"):
            sys.exit(0)
        stage = "python"
        if os.environ.get("PYTHON_GROUPS"):
            stage = "python-runner" if "scripts.test_rust_tests" in args else "python-repo"
    elif args[0] == "scripts/ci_resources.py":
        # 병렬 시험은 두 작업이 서로의 신호를 기다린다. CPU 개수만 고정하고 예산 계산은 실제 코드를 쓴다.
        import runpy
        os.process_cpu_count = lambda: int(os.environ["FIXTURE_CPUS"])
        sys.argv = args
        runpy.run_path(args[0], run_name="__main__")
        sys.exit(0)
    elif args[0] != "scripts/rust_tests.py":
        os.execv(sys.executable, [sys.executable, *args])
    else:
        stage = "test"
        if "EXPECT_RUST_LANDING" in os.environ:
            assert os.environ.get("AAA_RUST_TEST_LANDING") == os.environ["EXPECT_RUST_LANDING"]
elif tool == "cargo":
    if "EXPECT_INCREMENTAL" in os.environ:
        assert os.environ.get("CARGO_PROFILE_VERIFY_INCREMENTAL", "") == os.environ["EXPECT_INCREMENTAL"]
        assert os.environ.get("KACHE_PRESERVE_INCREMENTAL", "") == os.environ["EXPECT_INCREMENTAL"]
    if args[:2] == ["xwin", "clippy"]:
        args = args[1:]
    stage = "build" if "--no-run" in args else args[0]
    target_dir = pathlib.Path(os.environ["CARGO_TARGET_DIR"]).resolve()
    if stage == "build" and "--target" in args and args[args.index("--target") + 1].endswith("-linux-musl"):
        target = args[args.index("--target") + 1]
        assert target_dir == (root / "target").resolve(), target_dir
        assert os.environ["CARGO_PROFILE_VERIFY_DEBUG_ASSERTIONS"] == "false"
        if os.environ.get("EXPECT_MUSL_CROSS"):
            key = target.replace("-", "_")
            assert os.environ["AR_" + key].endswith("/zig-musl-ar")
            assert os.environ["CC_" + key].endswith("/zig-musl-cc")
            assert os.environ["CARGO_TARGET_" + key.upper() + "_LINKER"] == "rust-lld"
        if os.environ.get("EXPECT_MUSL_NATIVE"):
            key = target.replace("-", "_")
            assert os.environ["CC_" + key] == "musl-gcc"
            assert os.environ["CARGO_TARGET_" + key.upper() + "_LINKER"] == "musl-gcc"
        print(json.dumps(args))
        sys.exit(7 if os.environ.get("FAIL_STAGE") == target else 0)
    if stage == "clippy" and target_dir.parent == (root / "target/lint").resolve():
        stage = "lint-" + target_dir.name
        print(json.dumps({"stage": stage, "target": args[args.index("--target") + 1] if "--target" in args else "native"}))
    elif stage in ("build", "clippy"):
        assert target_dir == (root / "target").resolve(), target_dir
    if os.environ.get("BUILD_GATE") and (stage == "build" or stage.startswith("lint-")):
        # build와 세 OS lint가 모두 들어온 뒤에야 풀린다. 실행 단계는 아직 시작하지 않았다.
        gate(stage)
        assert not any((root / f"{name}.finished").exists() for name in ("test", "e2e"))
    if stage.startswith("lint-"):
        (root / (stage + ".finished")).touch()
        sys.exit(7 if os.environ.get("FAIL_STAGE") == stage else 0)
    if stage == "build":
        profile = args[args.index("--profile") + 1]
        print(json.dumps(args), flush=True)
        binary = root / "target" / profile / "aaa"
        binary.parent.mkdir(parents=True, exist_ok=True)
        binary.write_text("fixture binary")
    if stage != "clippy":
        sys.exit(9 if os.environ.get("FAIL_STAGE") == stage else 0)
elif tool == "npm":
    if args[:2] == ["root", "-g"]:
        print(root)
    else:
        print(json.dumps(["npm", *args]))
    sys.exit(0)
elif tool == "node":
    if args[0] == "-e":
        sys.exit(0)
    assert pathlib.Path(os.environ["AAA_BIN"]).read_text() == "fixture binary"
    assert args[1:] == (["--spec", os.environ["EXPECT_SPEC"]] if os.environ.get("EXPECT_SPEC") else [])
    if "EXPECT_SSH_BROWSER_LOCK" in os.environ:
        lock = os.environ.get("AAA_CI_SSH_BROWSER_LOCK")
        assert bool(lock) == (os.environ["EXPECT_SSH_BROWSER_LOCK"] == "1")
        if lock:
            import fcntl
            with open(lock, "rb") as guard:
                try:
                    fcntl.flock(guard, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    pass
                else:
                    raise AssertionError("브라우저가 실행 중인데 SSH 실험실이 들어갈 수 있다")
    stage = "e2e"
else:
    stage = "public"
    for expected in os.environ.get("EXPECT_STAGES", "").split():
        assert (root / (expected + ".finished")).exists(), expected
    print("public after all stages", flush=True)
    sys.exit(0)
print(f"LIVE-{stage}-한글", end="", flush=True)
print(f"stderr-{stage}", file=sys.stderr, flush=True)
if stage in ("test", "e2e") and os.environ.get("EXPECT_CLIPPY_FIRST"):
    assert (root / "clippy.finished").exists(), "clippy가 끝나기 전에 시험 시작"
if stage in ("test", "e2e") and os.environ.get("BUILD_GATE"):
    assert all((root / f"lint-{name}.finished").exists() for name in ("macos", "linux", "windows")), "lint 전에 시험 시작"
if os.environ.get("PANIC_FIXTURE"):
    print("test rollout::owner ... FAILED")
    print("thread 'rollout::owner' (3140) panicked at crates/aaa-host/src/rollout/web_tests.rs:372:102:")
    print('called `Result::unwrap()` on an `Err` value: ErrorBody { code: BadRequest, message: "경로% 검사 ' + os.environ['CI_EXCERPT_TOKEN'] + '" }')
    for frame in range(30):
        print(f"   {frame}: stack frame")
if os.environ.get("GATE") and stage != "clippy" and not os.environ.get("BUILD_GATE"):
    gate(stage)
print("x" * 20000)
print(f"TAIL-{stage}", end="", flush=True)
(root / (stage + ".finished")).touch()
sys.exit(7 if os.environ.get("FAIL_STAGE") == stage else 0)
'''


@unittest.skipUnless(os.name == "posix", "macOS SSH 실험실의 셸 계약")
class SshDiagnostics(unittest.TestCase):
    def test_private_log_is_readable_and_failure_only_exports_known_events(self):
        # PATH에 실제 sshd·sudo·cargo를 넣지 않는다. 실패 시에도 원래 시험의 종료 코드를 보존한다.
        with tempfile.TemporaryDirectory(prefix="aaa-sshd-log-") as name:
            root = Path(name)
            tools = root / "tools"
            tools.mkdir()
            (root / "scripts").mkdir()
            shutil.copyfile(ROOT / "scripts/ci-sshd-log.awk", root / "scripts/ci-sshd-log.awk")
            for command in ("mkdir", "cp", "cat", "tail", "awk", "tee", "seq"):
                (tools / command).symlink_to(shutil.which(command))
            fake = {
                "uname": "echo Darwin",
                "mktemp": 'mkdir "$PWD/lab"; echo "$PWD/lab"',
                "ssh-keygen": ': > lab/userkey.pub',
                "python3": "echo 1234",
                "id": "echo example",
                "sudo": """
case "$*" in
  *" -E "*)
    test -f lab/sshd.log || exit 90
    echo 123 > lab/sshd.pid
    printf 'Accepted publickey for %s\\nunknown %s\\nerror: %s\\n' "$PRIVATE" "$PRIVATE" "$PRIVATE" >> lab/sshd.log ;;
esac""",
                "nc": "exit 0",
                "ssh": "exit 0",
                "cargo": "exit 37",
            }
            for cmd, script in fake.items():
                path = tools / cmd
                path.write_text("#!/bin/sh\nset -eu\n" + script + "\n")
                path.chmod(0o755)
            secret = token("ssh-diagnostic")
            result = subprocess.run(
                [shutil.which("bash"), ROOT / "scripts/ci-root-sshd.sh"], cwd=root,
                env={"PATH": str(tools), "GITHUB_ACTIONS": "true", "PRIVATE": secret},
                capture_output=True, text=True, timeout=10,
            )
            self.assertEqual(result.returncode, 37, result.stderr)
            self.assertEqual((root / "lab/sshd.log").stat().st_mode & 0o777, 0o600)
            self.assertIn(secret, (root / "lab/sshd.log").read_text())
            events = (root / "sshd-events.log").read_text()
            self.assertEqual(events, "sshd[1] publickey-accepted\nsshd[2] other\nsshd[3] error\nsshd lines=3\n")
            self.assertIn(events, result.stderr)
            self.assertNotIn(secret, result.stderr + result.stdout)


class CiFailureExcerpt(unittest.TestCase):
    def test_panic_message_stays_with_marker_across_long_backtrace_and_masks_auth(self):
        secret = token("ci-excerpt")
        lines = [f"test other::{n} ... FAILED\n" for n in range(20)]
        lines += ["thread 'rollout::owner' (3140) panicked at src/rollout.rs:372:102:\n",
                  'called `Result::unwrap()` on an `Err` value: ErrorBody { code: BadRequest, message: "경로 ' + secret + '" }\n']
        lines += [f"   {n}: backtrace\n" for n in range(40)]
        lines += ["error: test failed, to rerun pass `-p aaa-host --lib`"]
        result = excerpt(iter(lines), {"GH_TOKEN": secret})
        self.assertIn('ErrorBody { code: BadRequest, message: "경로 <redacted>" }', result)
        self.assertNotIn(secret, result)
        self.assertNotIn("other::0 ", result)
        self.assertIn("other::19 ", result)
        self.assertIn("   39: backtrace", result)
        self.assertIn("error: test failed", result)
        self.assertIn("panicked at build.rs:1:1:", excerpt(["thread 'main' panicked at build.rs:1:1:"], {}))


class CiArtifactDiagnostics(unittest.TestCase):
    def test_observes_original_dns_error_without_exposing_request_data(self):
        secret = token("ci-artifact")
        host = "results-fixture.actions.githubusercontent.com"
        diagnostics = ROOT / "scripts/ci-artifact-diagnostics.cjs"
        script = r'''
const https = require("node:https");
const { DNS_HOST, REQUEST_DATA } = process.env;
const req = https.request({
  hostname: "results-fixture.actions.githubusercontent.com",
  method: "POST",
  path: "/twirp/github.actions.results.api.v1.ArtifactService/CreateArtifact?sig=" + REQUEST_DATA,
  headers: { authorization: "Bearer " + REQUEST_DATA },
  lookup: (_hostname, _options, callback) => {
    const error = Object.assign(new Error("request data " + REQUEST_DATA), {
      code: "ENOTFOUND", syscall: "getaddrinfo", errno: -3008, hostname: DNS_HOST,
    });
    queueMicrotask(() => callback(error));
  },
});
req.once("error", (error) => { process.exitCode = error.code === "ENOTFOUND" ? 23 : 24; });
req.end();
'''
        for dns_host, shown in [(host, host), ("proxy.example.com", "비공개")]:
            with self.subTest(dns_host=dns_host), tempfile.TemporaryDirectory() as directory:
                output = Path(directory) / "output"
                env = dict(os.environ, NODE_OPTIONS=f'--require="{diagnostics}"',
                           ACTIONS_RESULTS_URL=f"https://{host}/runtime?sig={secret}",
                           ACTIONS_RUNTIME_TOKEN=secret, REQUEST_DATA=secret,
                           DNS_HOST=dns_host, GITHUB_OUTPUT=str(output))
                result = subprocess.run(["node", "-e", script], env=env, capture_output=True,
                                        text=True, encoding="utf-8", timeout=10)
                self.assertEqual(result.returncode, 23, result.stderr)
                self.assertEqual(
                    result.stdout,
                    f"[업로드 요청 오류] operation=CreateArtifact target={host} dnsHost={shown} "
                    "code=ENOTFOUND syscall=getaddrinfo errno=-3008\n",
                )
                self.assertEqual(result.stderr, "")
                self.assertEqual(output.read_text(), f"results-host={host}\n")


@unittest.skipUnless(os.name == "posix", "Unix shebang 도구와 Unix CI 단계 분기를 검사한다")
class CiLocal(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="aaa-ci-contract-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        (self.root / "scripts").mkdir()
        (self.root / "tools").mkdir()
        (self.root / "web/dist").mkdir(parents=True)
        # e2e의 기존 번들 최신성 검사도 그대로 실행한다.
        (self.root / "web/dist/index.html").touch()
        for name in ("ci-local.sh", "ci_resources.py", "ci_stream.py", "ci_failure_excerpt.py", "workspace_metrics.py", "check_fixture_secrets.py", "ci_machine_lock.py", "ci-linux-clippy.sh"):
            shutil.copyfile(ROOT / "scripts" / name, self.root / "scripts" / name)
        for name in ("cargo", "npm", "node", "python3", "public"):
            self.write_tool(self.root / "tools" / name)
        (self.root / "scripts/fixtures").mkdir()
        (self.root / "scripts/fixtures/secret-exceptions.json").write_text("[]")
        (self.root / "scripts/check-public.sh").write_text('exec "$FIXTURE_ROOT/tools/public"\n')
        # 실제 gate의 test 단계 안에서도 돈다: 그 gate가 쥔 머신 잠금을 기다리지 않게 실험실 잠금을 쓴다
        self.env = dict(os.environ, FIXTURE_ROOT=str(self.root), FIXTURE_CPUS="2",
                        AAA_CI_MACHINE_LOCK=str(self.root / "machine.lock"),
                        PATH=str(self.root / "tools") + os.pathsep + os.environ["PATH"])
        self.env.pop("GITHUB_ACTIONS", None)
        self.env.pop("AAA_E2E_SHARD", None)
        self.env.pop("AAA_E2E_RETRIES", None)
        self.env.pop("AAA_CI_WINDOWS_INSTALL_RECHECK", None)
        # musl 도구가 설치되지 않은 머신에서도 같은 분기를 검사한다.
        self.env["AAA_MUSL_SYSROOT"] = str(self.root / "sysroot")
        self.env["AAA_ZIG"] = str(self.root / "tools/zig")
        self.write_tool(self.root / "tools/zig")
        for arch in ("x86_64", "aarch64"):
            key = arch + "_unknown_linux_musl"
            for name in ("AR_" + key, "CC_" + key, "CARGO_TARGET_" + key.upper() + "_LINKER"):
                self.env.pop(name, None)
            lib = self.root / f"sysroot/lib/rustlib/{arch}-unknown-linux-musl/lib"
            lib.mkdir(parents=True)
            (lib / "libstd-fixture.rlib").touch()

    def write_tool(self, path):
        path.write_text(f"#!{sys.executable}\n" + TOOL)
        path.chmod(0o755)

    def fake_os(self, name):
        # lint는 macOS 전용이다. Linux CI에서도 같은 분기를 보도록 이 실험실의 OS 이름만 고정한다.
        tool = self.root / "tools/uname"
        tool.write_text(f"#!/bin/sh\necho {name}\n")
        tool.chmod(0o755)

    def test_local_gate_rejects_ci_sharding_and_retry_but_keeps_zero_retry(self):
        for key, value in (("AAA_E2E_SHARD", "1/3"), ("AAA_E2E_RETRIES", "1")):
            with self.subTest(key=key):
                self.env[key] = value
                result = self.run_ci("--only", "e2e")
                self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
                self.assertIn("GitHub CI에서만", result.stderr)
                self.env.pop(key)
        self.env["AAA_E2E_RETRIES"] = "0"
        self.assertEqual(self.run_ci("--only", "e2e").returncode, 0)

    def test_windows_recheck_is_rejected_outside_ci_and_unknown_modes_fail(self):
        for ci, value in ((None, "1"), ("true", "2"), ("true", "invalid")):
            with self.subTest(ci=ci, value=value):
                self.env["AAA_CI_WINDOWS_INSTALL_RECHECK"] = value
                if ci:
                    self.env["GITHUB_ACTIONS"] = ci
                result = self.run_ci("--only", "e2e")
                self.assertEqual(result.returncode, 2)
                self.assertIn("Windows 설치 재확인", result.stderr)
        self.env.pop("GITHUB_ACTIONS", None)
        self.env["AAA_CI_WINDOWS_INSTALL_RECHECK"] = "0"
        self.assertEqual(self.run_ci("--only", "e2e").returncode, 0)

    def run_ci(self, *args, gate=False, stages=("test", "e2e"), live_output=True):
        command = ["bash", "scripts/ci-local.sh", "--logs", "logs", *args]
        if not gate:
            return subprocess.run(command, cwd=self.root, env=self.env,
                                  capture_output=True, text=True, timeout=20)
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            listener.listen()
            listener.settimeout(10)
            self.env["GATE"] = str(listener.getsockname()[1])
            process = subprocess.Popen(command, cwd=self.root, env=self.env,
                                       stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            lines = []
            events = queue.Queue()

            def read():
                for line in process.stdout:
                    lines.append(line)
                    events.put(line)

            reader = threading.Thread(target=read)
            reader.start()
            peers = []
            try:
                names = []
                for _ in stages:
                    peer, _ = listener.accept()
                    peers.append(peer)
                    peer.settimeout(10)
                    names.append(peer.recv(100).decode())
                self.assertCountEqual(names, stages)
                # 자식이 종료를 허락받기 전에 화면에 출력이 도착해야 한다.
                live = set()
                while live_output and len(live) < len(stages):
                    line = events.get(timeout=10)
                    for stage in names:
                        if f"[{stage}] LIVE-{stage}-한글" in line:
                            live.add(stage)
                for peer in peers:
                    peer.sendall(b"!")
            finally:
                for peer in peers:
                    peer.close()
                listener.close()
                process.wait(timeout=20)
                reader.join(timeout=10)
                process.stdout.close()
            return subprocess.CompletedProcess(command, process.returncode, "".join(lines), "")

    def assert_python_and_rust(self, failure=None):
        self.env.update(PYTHON_STAGE="1", EXPECT_STAGES="python test")
        if failure:
            self.env["FAIL_STAGE"] = failure
        result = self.run_ci("--only", "test,public", "--tee", gate=True,
                             stages=("python", "test"), live_output=False)
        self.assertEqual(result.returncode, 1 if failure else 0, result.stdout)
        summary = (self.root / "logs/workspace-summary.tsv").read_text()
        self.assertIn("test|FAIL|" if failure else "test|ok|", summary)
        self.assertIn("public|ok|", summary)
        log = (self.root / "logs/test.log").read_text()
        for stage in ("python", "test"):
            self.assertEqual(log.count(f"LIVE-{stage}-한글"), 1)
            self.assertEqual(log.count(f"TAIL-{stage}"), 1)
        self.assertIn("TAIL-python", (self.root / "logs/python.log").read_text())
        python_code = 7 if failure == "python" else 0
        for line in (self.root / "logs/python.log").read_text().splitlines():
            self.assertIn(f"[python exit={python_code}] {line}\n", log)
        self.assertNotIn("[python exit=", (self.root / "logs/python.log").read_text())
        if failure:
            self.assertIn(f"FAIL {failure}", log)

    def test_auth_fixture_guard_fails_before_python_and_rust_execution(self):
        source = "let {} = {};".format("secret", json.dumps("automation"))
        (self.root / "scripts/unsafe.rs").write_text(source, encoding="utf-8")
        result = self.run_ci("--only", "test")
        self.assertEqual(result.returncode, 1, result.stdout)
        log = (self.root / "logs/test.log").read_text()
        self.assertIn("scripts/unsafe.rs:1:", log)
        self.assertNotIn("automation", log)
        for stage in ("python", "test"):
            self.assertFalse((self.root / f"{stage}.finished").exists())

    def test_python_and_rust_start_together(self):
        self.assert_python_and_rust()

    def test_web_and_fmt_overlap_and_keep_fmt_failure(self):
        self.env.update(PREP_GATE="1", FAIL_STAGE="fmt", EXPECT_STAGES="web fmt")
        result = self.run_ci("--tee", gate=True, stages=("web", "fmt"), live_output=False)
        self.assertEqual(result.returncode, 1, result.stdout)
        summary = (self.root / "logs/workspace-summary.tsv").read_text()
        for stage, status in (("web", "ok"), ("fmt", "FAIL"), ("public", "ok")):
            self.assertIn(f"{stage}|{status}|", summary)
        for stage in ("build", "test", "e2e"):
            self.assertIn(f"{stage}|건너뜀:", summary)
            self.assertFalse((self.root / f"logs/{stage}.log").exists())

    def test_rust_job_links_standalone_cli_before_precompiling_workspace(self):
        for flags, profile in (([], "e2e"), (["--verify-cli"], "verify")):
            result = self.run_ci("--only", "build", *flags)
            self.assertEqual(result.returncode, 0, result.stdout)
            calls = (self.root / "logs/build.log").read_text().splitlines()
            self.assertEqual([json.loads(line) for line in calls], [
                ["build", "--profile", profile, "--locked", "-p", "aaa", "--bin", "aaa"],
                ["test", "--profile", "verify", "--workspace", "--locked", "--no-fail-fast", "--no-run", "--timings"],
            ])
        self.assertEqual(self.run_ci("--only", "build,e2e", "--verify-cli").returncode, 2)

    def test_musl_links_both_binaries_and_reports_a_single_arch_failure(self):
        self.fake_os("Darwin")
        self.env["EXPECT_MUSL_CROSS"] = "1"
        self.env["FAIL_STAGE"] = "x86_64-unknown-linux-musl"
        result = self.run_ci("--only", "musl-x86_64,musl-aarch64")
        self.assertEqual(result.returncode, 1, result.stdout)
        summary = (self.root / "logs/workspace-summary.tsv").read_text()
        for arch, status in (("x86_64", "FAIL"), ("aarch64", "ok")):
            self.assertIn(f"musl-{arch}|{status}|", summary)
            args = json.loads((self.root / f"logs/musl-{arch}.log").read_text())
            self.assertEqual(args, ["build", "--profile", "verify", "--locked", "-p", "aaa", "--bin", "aaa",
                                    "--target", arch + "-unknown-linux-musl"])

    def test_landing_skips_only_the_missing_musl_target(self):
        self.fake_os("Darwin")
        self.env.update(AAA_CI_LANDING_SPECS="23-case.mjs", EXPECT_SPEC="23-case.mjs")
        (self.root / "sysroot/lib/rustlib/aarch64-unknown-linux-musl/lib/libstd-fixture.rlib").unlink()
        result = self.run_ci()
        self.assertEqual(result.returncode, 0, result.stdout)
        summary = (self.root / "logs/workspace-summary.tsv").read_text()
        self.assertIn("musl-x86_64|ok|", summary)
        self.assertIn("musl-aarch64|건너뜀: aarch64-unknown-linux-musl Rust 표준 라이브러리 없음", summary)
        self.assertIn("일반 CI에서 링크 검사", result.stdout)
        self.assertFalse((self.root / "logs/musl-aarch64.log").exists())
        for stage in ("test", "e2e", "public", "lint"):
            self.assertIn(f"{stage}|ok|", summary)

    def test_native_musl_uses_installed_target_without_zig(self):
        tools = self.root / "tools"
        self.env.pop("AAA_MUSL_SYSROOT")
        self.env["EXPECT_MUSL_NATIVE"] = "1"
        (tools / "zig").unlink()
        self.write_tool(tools / "musl-gcc")
        for name, script in (
            ("uname", 'case "$1" in -m) echo x86_64 ;; *) echo Linux ;; esac'),
            ("rustc", 'echo "$FIXTURE_ROOT/sysroot/lib/rustlib/$2/lib"'),
        ):
            (tools / name).write_text(f"#!/bin/sh\n{script}\n")
            (tools / name).chmod(0o755)
        result = self.run_ci("--only", "musl-x86_64,musl-aarch64")
        self.assertEqual(result.returncode, 0, result.stdout)
        summary = (self.root / "logs/workspace-summary.tsv").read_text()
        self.assertIn("musl-x86_64|ok|", summary)
        self.assertIn("musl-aarch64|건너뜀: aarch64-unknown-linux-musl 교차 컴파일용 Zig 없음", summary)

    def test_local_missing_zig_skips_but_github_still_requires_the_link(self):
        self.fake_os("Darwin")
        (self.root / "tools/zig").unlink()
        self.env["FAIL_STAGE"] = "x86_64-unknown-linux-musl"
        local = self.run_ci("--only", "musl-x86_64,musl-aarch64")
        self.assertEqual(local.returncode, 0, local.stdout)
        for arch in ("x86_64", "aarch64"):
            self.assertIn(f"musl-{arch}: 건너뜀({arch}-unknown-linux-musl 교차 컴파일용 Zig 없음", local.stdout)
        (self.root / "sysroot/lib/rustlib/x86_64-unknown-linux-musl/lib/libstd-fixture.rlib").unlink()
        self.env["GITHUB_ACTIONS"] = "true"
        ci = self.run_ci("--only", "musl-x86_64")
        self.assertEqual(ci.returncode, 1, ci.stdout)
        self.assertIn("musl-x86_64|FAIL|", (self.root / "logs/workspace-summary.tsv").read_text())

    def test_python_failure_waits_for_rust_and_fails_the_stage(self):
        self.assert_python_and_rust("python")

    def test_rust_failure_waits_for_python_and_fails_the_stage(self):
        self.assert_python_and_rust("test")

    def test_tee_finishes_clippy_before_parallel_tests_and_keeps_failure_and_final_bytes(self):
        self.env.update(FAIL_STAGE="clippy", EXPECT_STAGES="test e2e clippy", EXPECT_CLIPPY_FIRST="1")
        # 같은 --logs 폴더를 다시 써도 옛 완료 표지로 일찍 끝나면 안 된다.
        (self.root / "logs").mkdir()
        (self.root / "logs/.stream-done").touch()
        for stage in ("test", "e2e", "clippy"):
            (self.root / f"logs/{stage}.log").write_text("STALE\n")
        result = self.run_ci("--only", "test,e2e,clippy,public", "--tee", gate=True)
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertNotIn("STALE", result.stdout)
        self.assertIn("public after all stages", result.stdout)
        for stage in ("test", "e2e", "clippy"):
            log = (self.root / f"logs/{stage}.log").read_text()
            self.assertEqual(log, f"LIVE-{stage}-한글stderr-{stage}\n" + "x" * 20000 + f"\nTAIL-{stage}")
            self.assertIn(f"[{stage}] TAIL-{stage}" if stage != "clippy" else "TAIL-clippy", result.stdout)
        summary = (self.root / "logs/workspace-summary.tsv").read_text()
        self.assertIn("clippy|FAIL|", summary)
        for stage in ("test", "e2e", "public"):
            self.assertIn(f"{stage}|ok|", summary)

    def test_single_tee_stage_keeps_its_status(self):
        self.env["FAIL_STAGE"] = "clippy"
        result = self.run_ci("--only", "clippy", "--tee")
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("TAIL-clippy", result.stdout)
        self.assertNotIn("── 함께:", result.stdout)

    def test_related_specs_require_explicit_partial_gate_and_keep_binary_preparation(self):
        self.env["EXPECT_SPEC"] = "23,109"
        result = self.run_ci("--only", "web,e2e,public", "--spec", "23,109")
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertTrue((self.root / "e2e.finished").exists())
        self.assertEqual((self.root / "logs/e2e-selection.txt").read_text(), "23,109\n")
        summary = (self.root / "logs/workspace-summary.tsv").read_text()
        self.assertIn("e2e|ok|", summary)
        self.assertNotIn("build|", summary, "관련 웹 검사에 workspace unit 사전 컴파일을 붙이지 않는다")
        rejected = self.run_ci("--spec", "23")
        self.assertEqual(rejected.returncode, 2, rejected.stdout)

    def test_local_mac_reuses_verify_builds_and_respects_explicit_setting(self):
        self.fake_os("Darwin")
        self.env.pop("CARGO_PROFILE_VERIFY_INCREMENTAL", None)
        self.env.pop("KACHE_PRESERVE_INCREMENTAL", None)
        for settings, expected in (({}, "true"), ({"GITHUB_ACTIONS": "true"}, ""),
                                   ({"CARGO_PROFILE_VERIFY_INCREMENTAL": "false", "KACHE_PRESERVE_INCREMENTAL": "false"}, "false")):
            with self.subTest(settings=settings), patch.dict(self.env, settings, EXPECT_INCREMENTAL=expected):
                result = self.run_ci("--only", "build,musl-x86_64,musl-aarch64")
                self.assertEqual(result.returncode, 0, result.stdout)

    def test_landing_scope_reaches_both_runners_and_full_ci_keeps_its_scope(self):
        self.fake_os("Darwin")
        self.env.update(AAA_CI_LANDING_SPECS="23-case.mjs,109-case.mjs", EXPECT_SPEC="23-case.mjs,109-case.mjs",
                        EXPECT_RUST_LANDING="1")
        result = self.run_ci()
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual((self.root / "logs/e2e-selection.txt").read_text(), "23-case.mjs,109-case.mjs\n")
        self.assertIn("lint|ok|", (self.root / "logs/workspace-summary.tsv").read_text())
        for arch in ("x86_64", "aarch64"):
            self.assertIn(f"musl-{arch}|ok|", (self.root / "logs/workspace-summary.tsv").read_text())
        # 웹 전용 착지는 Rust 교차 검사를 다시 돌지 않는다.
        web = self.run_ci("--only", "web,e2e,public")
        self.assertEqual(web.returncode, 0, web.stdout)
        self.assertNotIn("lint|", (self.root / "logs/workspace-summary.tsv").read_text())
        self.assertNotIn("musl-", (self.root / "logs/workspace-summary.tsv").read_text())
        rejected = self.run_ci("--only", "e2e", "--spec", "23")
        self.assertEqual(rejected.returncode, 2, rejected.stdout)
        self.env.pop("AAA_CI_LANDING_SPECS")
        self.env.update(EXPECT_SPEC="", EXPECT_RUST_LANDING="")
        full = self.run_ci()
        self.assertEqual(full.returncode, 0, full.stdout)
        self.assertEqual((self.root / "logs/e2e-selection.txt").read_text(), "\n")
        self.assertNotIn("lint|", (self.root / "logs/workspace-summary.tsv").read_text())
        for arch in ("x86_64", "aarch64"):
            self.assertIn(f"musl-{arch}|ok|", (self.root / "logs/workspace-summary.tsv").read_text())

    def test_landing_lints_three_os_beside_build_and_tests_wait_for_both(self):
        self.fake_os("Darwin")
        self.env.update(AAA_CI_LANDING_SPECS="23-case.mjs", EXPECT_SPEC="23-case.mjs", EXPECT_RUST_LANDING="1",
                        BUILD_GATE="1", FAIL_STAGE="lint-linux")
        result = self.run_ci("--tee", gate=True, stages=("build", "lint-macos", "lint-linux", "lint-windows"),
                             live_output=False)
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("── 함께: build lint web-test", result.stdout)
        summary = (self.root / "logs/workspace-summary.tsv").read_text()
        for stage, status in (("web", "ok"), ("fmt", "ok"), ("build", "ok"), ("lint", "FAIL"), ("web-test", "ok"),
                              ("test", "ok"), ("e2e", "ok"), ("public", "ok")):
            self.assertIn(f"{stage}|{status}|", summary)
        log = (self.root / "logs/lint.log").read_text()
        for name, target in (("macos", "native"), ("linux", "x86_64-unknown-linux-gnu"),
                             ("windows", "x86_64-pc-windows-msvc")):
            self.assertIn(json.dumps({"stage": f"lint-{name}", "target": target}), log)
            self.assertIn(f"[lint] ── lint {name}", result.stdout)
        self.assertIn("세 OS Clippy 종료 코드: macos=0 linux=7 windows=0", log)
        # Rust 빌드는 웹 자산만 기다리고 웹 유닛 시험은 함께 돈다.
        self.assertIn('["npm", "run", "build"]', (self.root / "logs/web.log").read_text())
        self.assertNotIn('["npm", "test"]', (self.root / "logs/web.log").read_text())
        self.assertIn('["npm", "test"]', (self.root / "logs/web-test.log").read_text())

    def test_partial_web_keeps_unit_tests_inside_web(self):
        for args in (["--only", "web"], ["--only", "web,e2e,public"]):
            with self.subTest(args=args):
                result = self.run_ci(*args)
                self.assertEqual(result.returncode, 0, result.stdout)
                self.assertIn('["npm", "test"]', (self.root / "logs/web.log").read_text())
                self.assertNotIn("web-test|", (self.root / "logs/workspace-summary.tsv").read_text())

    def test_dev_lint_runs_alone_and_other_os_skips_it(self):
        self.fake_os("Darwin")
        result = self.run_ci("--only", "lint")
        self.assertEqual(result.returncode, 0, result.stdout)
        summary = (self.root / "logs/workspace-summary.tsv").read_text()
        self.assertNotIn("build|", summary)
        self.assertIn("lint|ok|", summary)
        self.assertIn("세 OS Clippy 종료 코드: macos=0 linux=0 windows=0", (self.root / "logs/lint.log").read_text())
        # Linux 착지 gate는 lint를 건너뛴 사유를 남기고 나머지 단계를 그대로 돈다.
        shutil.rmtree(self.root / "logs")
        self.fake_os("Linux")
        self.env.update(AAA_CI_LANDING_SPECS="23-case.mjs", EXPECT_SPEC="23-case.mjs", EXPECT_RUST_LANDING="1")
        linux = self.run_ci()
        self.assertEqual(linux.returncode, 0, linux.stdout)
        summary = (self.root / "logs/workspace-summary.tsv").read_text()
        self.assertIn("lint|건너뜀: macOS만", summary)
        for stage in ("build", "test", "e2e", "public"):
            self.assertIn(f"{stage}|ok|", summary)
        self.assertFalse((self.root / "logs/lint.log").exists())

    def test_landing_python_groups_overlap_and_keep_one_groups_failure(self):
        self.env.update(AAA_CI_LANDING_SPECS="23-case.mjs", PYTHON_STAGE="1", PYTHON_GROUPS="1",
                        FAIL_STAGE="python-runner", EXPECT_STAGES="python-runner python-repo test")
        result = self.run_ci("--only", "test,public", "--tee", gate=True,
                             stages=("python-runner", "python-repo", "test"), live_output=False)
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("실행기 7 · 저장소 0", result.stdout)
        self.assertIn("public after all stages", result.stdout)

    def test_annotation_keeps_masked_error_body_after_panic_and_escapes_percent(self):
        secret = token("ci-annotation")
        self.env.update(FAIL_STAGE="clippy", GITHUB_ACTIONS="true", PANIC_FIXTURE="1", CI_EXCERPT_TOKEN=secret)
        result = self.run_ci("--only", "clippy", "--tee")
        self.assertEqual(result.returncode, 1, result.stdout)
        annotation = next(line for line in result.stdout.splitlines() if line.startswith("::error "))
        self.assertIn('ErrorBody { code: BadRequest, message: "경로%25 검사 <redacted>" }', annotation)
        self.assertIn("panicked at crates/aaa-host/src/rollout/web_tests.rs:372:102:%0Acalled", annotation)
        self.assertNotIn(secret, annotation)
        self.assertIn(secret, (self.root / "logs/clippy.log").read_text(), "원본 로그를 바꾸지 않는다")

    def test_unchanged_dist_uses_successful_web_build_time(self):
        source = self.root / "web/src/main.ts"
        source.parent.mkdir()
        source.write_text("same emitted bytes")
        stamp = self.root / "web/node_modules/.cache/aaa-web-build.stamp"
        stamp.parent.mkdir(parents=True)
        stamp.touch()
        os.utime(self.root / "web/dist/index.html", (1, 1))
        os.utime(source.parent, (1, 1))
        os.utime(source, (2, 2))
        os.utime(stamp, (3, 3))
        result = self.run_ci("--only", "e2e")
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertTrue((self.root / "e2e.finished").exists())

    def test_newer_build_script_still_rejects_stale_web(self):
        source = self.root / "web/scripts/build.mjs"
        source.parent.mkdir()
        source.write_text("changed build script")
        stamp = self.root / "web/node_modules/.cache/aaa-web-build.stamp"
        stamp.parent.mkdir(parents=True)
        stamp.touch()
        os.utime(source.parent, (1, 1))
        os.utime(source, (3, 3))
        os.utime(stamp, (2, 2))
        result = self.run_ci("--only", "e2e")
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("web/scripts/build.mjs", (self.root / "logs/e2e.log").read_text())
        self.assertFalse((self.root / "e2e.finished").exists())

    def test_build_failure_skips_dependents_but_runs_public(self):
        self.env["FAIL_STAGE"] = "build"
        result = self.run_ci("--tee")
        self.assertEqual(result.returncode, 1, result.stdout)
        summary = (self.root / "logs/workspace-summary.tsv").read_text()
        for stage in ("test", "e2e"):
            self.assertIn(f"{stage}|건너뜀:", summary)
            self.assertFalse((self.root / f"{stage}.finished").exists())
        self.assertNotIn("clippy|", summary, "기본 gate의 Clippy 중복은 owner/명시 CI에 맡긴다")
        self.assertIn("public|ok|", summary)

    def test_one_cpu_runs_rust_then_browser_without_parallel_lock(self):
        self.fake_os("Darwin")
        self.env.update(FIXTURE_CPUS="1", EXPECT_SSH_BROWSER_LOCK="0", EXPECT_STAGES="test e2e")
        result = self.run_ci("--only", "test,e2e,public", "--tee")
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertNotIn("── 함께:", result.stdout)
        self.assertLess(result.stdout.index("── test ok"), result.stdout.index("── e2e 시작"))

    def test_without_tee_keeps_logs_and_summary(self):
        self.env["EXPECT_STAGES"] = "test e2e clippy"
        self.env["EXPECT_SSH_BROWSER_LOCK"] = "1" if sys.platform == "darwin" else "0"
        result = self.run_ci("--only", "test,e2e,clippy,public")
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertNotIn("LIVE-", result.stdout)
        for stage in ("test", "e2e", "clippy"):
            self.assertIn(f"TAIL-{stage}", (self.root / f"logs/{stage}.log").read_text())
        self.assertIn("public after all stages", (self.root / "logs/public.log").read_text())

    def test_reader_failure_does_not_stop_checks_and_is_reported(self):
        (self.root / "scripts/ci_stream.py").write_text("raise SystemExit(8)\n")
        self.env["EXPECT_STAGES"] = "test e2e clippy"
        result = self.run_ci("--only", "test,e2e,clippy,public", "--tee")
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("실패: 출력", result.stdout)
        summary = (self.root / "logs/workspace-summary.tsv").read_text()
        for stage in ("test", "e2e", "clippy", "public"):
            self.assertIn(f"{stage}|ok|", summary)


class CiStream(unittest.TestCase):
    def test_reader_preserves_unicode_across_chunks_and_drains_after_done(self):
        temporary = tempfile.TemporaryDirectory(prefix="aaa-ci-stream-")
        self.addCleanup(temporary.cleanup)
        logs = Path(temporary.name) / "logs"
        logs.mkdir()
        (logs / "test.log").write_text("x" * 8191 + "한글\n" + "y" * 20000 + "끝")
        done = logs / "done"
        done.touch()
        result = subprocess.run([sys.executable, str(ROOT / "scripts/ci_stream.py"),
                                 str(logs), str(done), "test"],
                                env=dict(os.environ, PYTHONIOENCODING="ascii"),
                                capture_output=True, text=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("[test] 한글\n", result.stdout)
        self.assertIn("끝", result.stdout)
        self.assertEqual(result.stdout.count("x"), 8191)
        self.assertEqual(result.stdout.count("y"), 20000)
        self.assertNotIn("\ufffd", result.stdout)


if __name__ == "__main__":
    unittest.main()
