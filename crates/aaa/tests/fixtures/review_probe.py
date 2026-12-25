"""요청 thread의 실제 자식으로 CLI를 불러 소유권과 결과를 검사한다."""
import json
import pathlib
import socket
import subprocess
import sys

aaa, root, base = sys.argv[1:4]
fixture = pathlib.Path(root)


def call(*args, fail=False, timeout=12):
    p = subprocess.run([aaa, "--json", "review", *args], capture_output=True, timeout=timeout)
    assert (p.returncode != 0) == fail, (args, p.returncode, p.stdout, p.stderr)
    return p.stderr.decode() if fail else json.loads(p.stdout)


if sys.argv[-1] == "deny":
    owner_id = (fixture / "review-owner-id").read_text()
    assert "자기 thread" in call("fetch", owner_id, fail=True)
    assert "자기 thread" in call("cancel", owner_id, fail=True)
else:
    def start(*profile):
        return call("start", *profile, "--base", base)["job"]["id"]

    def wait(job):
        return call("status", job, "--wait")["job"]

    if sys.argv[-1] == "owner":
        codex = start()
        assert wait(codex)["state"] == "done"
        result = call("fetch", codex)
        assert result["job"]["profile"] == "review-codex"
        assert result["job"]["account"] == "review-openai"
        assert result["job"]["target"]["base"] == base
        assert result["result"]["model"] == "review-codex-model"
        assert result["result"]["findings"][0]["path"] == "README.md"
        assert result["result"]["findings"][0]["line"] == 1
        assert result["earlier"] is False
        (fixture / "review-owner-id").write_text(codex)
        pathlib.Path("dirty.txt").write_text("live-only\n")
        assert call("fetch", codex)["earlier"] is True
        sys.exit()

    if sys.argv[-1] == "timeout":
        with socket.socket() as server:
            server.bind(("127.0.0.1", 0))
            server.listen()
            server.settimeout(8)
            (fixture / "review-timeout-port").write_text(str(server.getsockname()[1]))
            job = start()
            peer, _ = server.accept()
            with peer:
                peer.settimeout(1825)
                assert peer.recv(5, socket.MSG_WAITALL) == b"ready"
                failed = call("status", job, "--wait", timeout=1830)["job"]
                assert peer.recv(1) == b"", "시간 초과 뒤 실행기가 종료한다"
        assert failed["state"] == "failed", failed
        trace = failed["timeout"]
        assert trace["last_completed"] == "wait_output", trace
        assert [stage["stage"] for stage in trace["stages"]] == [
            "prepare_candidate", "start_harness", "send_input", "wait_output", "wait_child_exit",
        ], trace
        assert 1800000 <= trace["elapsed_ms"] < 1820000, trace
        assert trace["output_received"] and trace["child_exited_at_timeout"] is False, trace
        assert trace["child_exit_confirmed"], trace
        assert call("status", job)["job"] == failed
        assert "review-private-output" not in json.dumps(failed)
        print(json.dumps(trace))
        sys.exit()

    codex = (fixture / "review-owner-id").read_text()
    same = call("start", "--base", base, "--id", codex)["job"]
    assert (same["state"], same["profile"], same["account"]) == ("done", "review-codex", "review-openai")
    claude = start()
    new = wait(claude)
    assert (new["state"], new["profile"], new["account"]) == ("done", "review-claude", "review-anthropic"), new
    result = call("fetch", claude)["result"]
    assert result == {"model": "claude-review-actual", "findings": []}

    rejected = start("--profile", "review-claude")
    failed = wait(rejected)
    assert failed["state"] == "failed" and "인증" in failed["reason"], failed
    assert call("start", "--profile", "review-claude", "--base", base, "--id", rejected)["job"]["state"] == "failed"

    with socket.socket() as server:
        server.bind(("127.0.0.1", 0))
        server.listen()
        server.settimeout(8)
        (fixture / "review-cancel-port").write_text(str(server.getsockname()[1]))
        cancelled = start("--profile", "review-claude")
        peer, _ = server.accept()
        with peer:
            peer.settimeout(8)
            assert peer.recv(5, socket.MSG_WAITALL) == b"ready"
            call("cancel", cancelled)
            assert peer.recv(1) == b"", "실행기가 취소 뒤 종료한다"
        assert wait(cancelled)["state"] == "cancelled"

    runs = [json.loads(line) for line in (fixture / "review-runs.jsonl").read_text().splitlines()]
    assert [row["harness"] for row in runs] == ["codex", "claude", "claude", "claude"]
    assert all(not pathlib.Path(row["workspace"]).exists() for row in runs)
