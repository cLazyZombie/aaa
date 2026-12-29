"""실험실 하나가 띄운 프로세스를 끝내는 정리 프로세스(`lab/mod.rs`).

시험 프로세스는 신호로 끊기면 `Drop`을 돌리지 못한다. 그래서 정리를 밖에 두고 끝나는 길 셋을 모두 여기로 모은다:
성공·실패는 `end` 한 줄, 끊김(SIGKILL 포함)은 표준 입력 EOF나 부모가 사라진 것으로 안다.

이름·무늬로 고르지 않는다. 시험이 알린 직접 자식, 실험실 상태 폴더에 적힌 session host·배포 감시(명령줄이 그 폴더를
가리킬 때만), 그 자손만 끝낸다. 부모부터 멈춰 새 자손이 생기지 않게 한 뒤 한꺼번에 끝낸다.

사용: cleanup.py <실험실 폴더> <시험 프로세스 PID>
"""
import json
import os
from pathlib import Path
import select
import signal
import subprocess
import sys
import time

LIMIT = 20


def ps(*args):
    # 없는 PID를 물으면 1로 끝난다. 출력이 비는 것으로 가린다.
    return subprocess.run(["ps", *args], stdout=subprocess.PIPE, universal_newlines=True).stdout


def table():
    rows = {}
    for line in ps("-axo", "pid=,ppid=,stat=,lstart=").splitlines():
        pid, parent, state, started = line.split(None, 3)
        rows[int(pid)] = (int(parent), state, started.strip())
    return rows


def live(row):
    return row is not None and not row[1].startswith("Z")


def send(pid, signum):
    # 보낼 수 없는 것이 있어도 나머지를 끝낸다. 남은 것은 뒤의 확인이 실패로 알린다.
    try:
        os.kill(pid, signum)
    except (ProcessLookupError, PermissionError):
        pass


def wait_end(parent):
    """시험이 끝나기를 기다리며 직접 자식의 {PID: 뜬 시각}을 모은다."""
    owned = {}
    data = b""
    while True:
        if select.select([0], [], [], 1)[0]:
            chunk = os.read(0, 4096)
            if not chunk:
                return owned
            *lines, data = (data + chunk).split(b"\n")
            for line in lines:
                if line == b"end":
                    return owned
                row = table().get(int(line))
                # 시험이 먼저 죽었으면 자식의 부모도 이 프로세스의 새 부모와 같다.
                if row and row[0] in (parent, os.getppid()):
                    owned[int(line)] = row[2]
        elif os.getppid() != parent:
            # 다른 자식이 pipe 쓰기 끝을 물려받아 EOF가 오지 않는 경우
            return owned


def recorded(root, rows):
    """상태 폴더에 적힌 PID 가운데 명령줄이 이 실험실을 가리키는 것. agent의 자식이 아닐 수도 있다."""
    found = [(path, "host_pid", [str(path.parent)]) for path in root.glob("*/s/agent/sessions/*/meta.json")]
    found += [(path, "worker_pid", ["deployment-guard", str(path.parents[2])])
              for path in root.glob("*/s/agent/deployments/*.guard.json")]
    pids = set()
    for path, key, needles in found:
        try:
            pid = json.loads(path.read_text()).get(key)
        except (OSError, ValueError):
            continue
        if live(rows.get(pid)):
            command = ps("-ww", "-o", "command=", "-p", str(pid))
            if all(needle in command for needle in needles):
                pids.add(pid)
    return pids


def clean(root, owned):
    deadline = time.monotonic() + LIMIT
    rows = table()
    pending = {pid for pid, started in owned.items() if live(rows.get(pid)) and rows[pid][2] == started}
    frozen = {}

    def ours(pid):
        return live(rows.get(pid)) and rows[pid][2] == frozen[pid]

    try:
        while True:
            for pid in pending:
                frozen[pid] = rows[pid][2]
                send(pid, signal.SIGSTOP)
            rows = table()
            for pid in [pid for pid in frozen if not ours(pid)]:
                # 멈추기 직전에 스스로 끝났다. 그 PID를 다른 프로세스가 받았으면 멈춘 것을 되돌린다.
                del frozen[pid]
                if pid in pending and live(rows.get(pid)):
                    send(pid, signal.SIGCONT)
            stopped = {pid for pid in frozen if live(rows.get(pid)) and rows[pid][1].startswith("T")}
            # 멈춘 부모는 자식을 거두지 못하므로 여기서 읽은 자식 PID는 다른 프로세스로 바뀌지 않는다.
            pending = {pid for pid, row in rows.items() if row[0] in stopped and live(row)} - frozen.keys()
            if not pending and len(stopped) == len(frozen):
                # agent가 멈춘 뒤에 읽어야 그사이 생긴 session host를 놓치지 않는다.
                pending = recorded(root, rows) - frozen.keys()
                if not pending:
                    break
            if time.monotonic() > deadline:
                raise TimeoutError(f"멈추지 않은 프로세스: {sorted(frozen.keys() - stopped)}")
    finally:
        # 멈추다 시한을 넘겨도 기록된 session host·배포 감시까지 끝낸다.
        rows = table()
        frozen.update({pid: rows[pid][2] for pid in recorded(root, rows)})
        for pid in frozen:
            if ours(pid):
                send(pid, signal.SIGKILL)
    while True:
        rows = table()
        left = sorted(filter(ours, frozen))
        if not left:
            return
        if time.monotonic() > deadline:
            raise TimeoutError(f"끝나지 않은 프로세스: {left}")
        time.sleep(0.01)


if __name__ == "__main__":
    for signum in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
        signal.signal(signum, signal.SIG_IGN)
    clean(Path(sys.argv[1]), wait_end(int(sys.argv[2])))
