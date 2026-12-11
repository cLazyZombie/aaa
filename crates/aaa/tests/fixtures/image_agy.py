#!/usr/bin/env python3
"""실험실에서 공식 agy 표준 입출력과 작업별 도구 hook만 재현한다."""
import base64
import json
import os
from pathlib import Path
import subprocess
import sys
import uuid


def emit(event):
    print(json.dumps(event), flush=True)


args = sys.argv[1:]
home = Path.home()
assert os.environ.get("XDG_DATA_HOME") == str(home / "user-data")
if args == ["--version"]:
    print("fixture")
    sys.exit(0)
if args == ["login", "--status"]:
    if not (home / "signed-in").is_file():
        sys.exit(1)
    print("Signed in as image@example.com (Google OAuth).")
    sys.exit(0)
if "--input-format" not in args:
    sys.exit(1)

assert "AAA_SESSION_ID" not in os.environ
assert "--dangerously-skip-permissions" not in args
assert args[args.index("--agent") + 1] == "aaa-image"
model = args[args.index("--model") + 1]
cid = str(uuid.uuid4())
emit({"event": "init", "conversation_id": cid, "init": {
    "model": model, "agent": "aaa-image", "tools": ["generate_image"],
}})
message = json.loads(sys.stdin.readline())
assert "fixture artwork" not in str(message)
hooks = json.loads(Path(".agents/hooks.json").read_text())["aaa-image"]
artifact = home / ".gemini/antigravity-cli/brain" / cid
call = {"id": "call-1", "name": "generate_image", "args": {"Prompt": "placeholder"}}


def hook(event, proposed):
    command = hooks[event][0]["hooks"][0]["command"]
    payload = {"conversationId": cid, "toolCall": proposed, "hookEventName": event, "artifactDirectoryPath": str(artifact)}
    reply = subprocess.run(command, shell=True, input=json.dumps(payload), text=True, capture_output=True, check=True)
    return json.loads(reply.stdout)


assert hook("PreToolUse", dict(call, name="read_file"))["decision"] == "deny"
reply = hook("PreToolUse", call)
assert reply["decision"] == "allow"
assert hook("PreToolUse", call)["decision"] == "deny"
params = reply["overwrite"]
assert "fixture artwork" in params["Prompt"]
png = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aDMkAAAAASUVORK5CYII=")
if "edit" in params["Prompt"]:
    assert len(params["ImagePaths"]) == 1
    assert Path(params["ImagePaths"][0]).read_bytes() == png
    assert "alpha" in params["Prompt"]
else:
    assert not params["ImagePaths"]
artifact.mkdir(parents=True)
(artifact / (params["ImageName"] + "_100.png")).write_bytes(png)
assert hook("PostToolUse", call) == {}
emit({"event": "result", "result": {"conversation_id": cid, "status": "SUCCESS", "usage": {"total_tokens": 37}}})
