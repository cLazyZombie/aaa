"""음성 API E2E의 가짜 Claude coordinator. 입력창·hook·대화 기록·작업 중 대기열만 흉내 낸다.

말에 든 낱말로 움직인다: 「잡아」는 release 파일이 생길 때까지 작업하고, 「표시없이」는 답만 하고 적지 않는다. 「지워」는 되읽는다.
「불러」는 이 pane 안에서, 「달아나」는 부모를 끊은 새 세션에서 음성 API를 부른다. 그 밖은 바로 답하고 적는다."""
import hashlib, json, os, re, select, subprocess, sys, termios, tty, uuid

if "--version" in sys.argv:
    print("Claude Code test")
    sys.exit(0)
AA, DIR = sys.argv[1], sys.argv[2]
sid = str(uuid.uuid4())
rec = f"{DIR}/{sid}.jsonl"  # 진짜 Claude처럼 첫 말을 받을 때 생긴다
lines, buf, queue, busy = [], "", [], False


def log(o):
    with open(rec, "a") as f:
        f.write(json.dumps(o, ensure_ascii=False) + "\n")


def hook(name, **k):
    event = {"hook_event_name": name, "session_id": sid, "transcript_path": rec, **k}
    subprocess.run([AA, "hook", "--agent", "claude", json.dumps(event)], stdout=subprocess.DEVNULL)


def draw():
    rule = "─" * 60
    state = "✻ Working… (1s · esc to interrupt)\r\n" if busy else ""
    body = "\r\n".join(l[:90] for l in lines[-10:])
    sys.stdout.write(f"\x1b[2J\x1b[H{body}\r\n{state}{rule}\r\n❯ {buf}\r\n{rule}\r\n  ? for shortcuts\r\n")
    sys.stdout.flush()


def read(wait):
    """입력을 읽어 Enter로 끝난 글을 돌려준다. ctrl-u는 입력창을 비운다"""
    global buf
    out = []
    if select.select([0], [], [], wait)[0]:
        data = os.read(0, 65536).decode("utf8", "ignore").replace("\x1b[200~", "").replace("\x1b[201~", "")
        for ch in data:
            if ch == "\r":
                out += [buf] if buf.strip() else []
                buf = ""
            elif ch == "\x15":
                buf = ""
            else:
                buf += ch
        draw()
    return out


def say(text):
    log({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}})
    lines.append("⏺ " + text)


def call_api(name, detached):
    token = open(f"{DIR}/token-path").read()
    url = open(f"{DIR}/url").read()
    out = f"{DIR}/{name}.json"
    command = f"curl -s -m 10 -H \"Authorization: Bearer $(cat '{token}')\" -H 'X-AAA-Voice: 1' {url}/health > '{out}.tmp'; mv '{out}.tmp' '{out}'"
    if not detached:
        subprocess.run(["/bin/sh", "-c", command], stdin=subprocess.DEVNULL)
    elif os.fork() == 0:
        os.setsid()
        if os.fork() == 0:
            null = os.open(os.devnull, os.O_RDWR)
            for fd in (0, 1, 2):
                os.dup2(null, fd)
            while os.getppid() != 1:
                select.select([], [], [], 0.01)
            os.execv("/bin/sh", ["/bin/sh", "-c", command])
        os._exit(0)
    else:
        os.wait()


def turn(text):
    found = re.match(r"\[음성 (v-\w+)[^]]*\] (.*)", text, re.S)
    body = found[2] if found else text
    pictures = re.findall(r"(?:^|\s)@(uploads/[0-9a-f]{16}\.(?:png|jpg|webp|gif))(?=\s|$)", body)
    if pictures:
        with open(f"{DIR}/{found[1]}.pictures", "w") as out:
            for name in pictures:
                with open(name, "rb") as image:
                    print(hashlib.sha256(image.read()).hexdigest(), file=out)
    if "잡아" in body:
        while not os.path.exists(f"{DIR}/release"):
            for m in read(0.05):
                queue.append(m)
                log({"type": "queue-operation", "operation": "enqueue", "content": m})
    if "불러" in body:
        call_api("inside", False)
    if "달아나" in body:
        call_api("detached", True)
    say(f"채팅 답: {body}")
    if found and "표시없이" not in body:
        state = "needs-user" if "지워" in body else "done"
        p = subprocess.run([AA, "voice", "reply", found[1], "--state", state, "--text-file", "-"],
                           input=f"적은 답: {body}\n둘째 줄", text=True, capture_output=True)
        lines.append((p.stdout + p.stderr).strip())


old = termios.tcgetattr(0)
tty.setraw(0)
sys.stdout.write("\x1b[?2004h")
hook("SessionStart", source="startup")
draw()
try:
    while True:
        if queue:
            text = queue.pop(0)
            log({"type": "queue-operation", "operation": "dequeue"})
        else:
            got = read(3600)
            if not got:
                continue
            text, rest = got[0], got[1:]
            queue += rest
        busy = True
        lines.append("> " + text)
        hook("UserPromptSubmit", prompt=text)
        log({"type": "user", "message": {"role": "user", "content": text}})
        draw()
        turn(text)
        busy = False
        hook("Stop")
        draw()
finally:
    termios.tcsetattr(0, termios.TCSADRAIN, old)
