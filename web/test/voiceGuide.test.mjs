// 붙여 넣는 안내의 명령은 셸에서 그대로 돌아야 한다: 빈칸·따옴표가 든 토큰 경로를 실제 셸이 한 인자로 읽는지 본다
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { voiceGuide } from "../src/voiceGuide.ts";

test("안내의 토큰 읽기는 경로를 바꾸지 않고 토큰 값을 싣지 않는다", { skip: process.platform === "win32" }, () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "voice it's "));
  try {
    const file = path.join(dir, "voice token");
    fs.writeFileSync(file, "secret-value");
    const text = voiceGuide("http://127.0.0.1:7000/api/v1/voice", file);
    assert.ok(!text.includes("secret-value"));
    for (const end of ["/health", "/overview", "/changes?after=앞의next"]) {
      const command = text.split("\n").find((l) => l.startsWith("curl") && l.replace(/'$/, "").endsWith(end));
      const args = execFileSync("/bin/sh", ["-c", `curl() { printf '%s\\n' "$@"; }; ${command}`], { encoding: "utf8" }).trim().split("\n");
      assert.deepEqual(args, ["-sS", "-H", "Authorization: Bearer secret-value", "-H", "X-AAA-Voice: 1", `http://127.0.0.1:7000/api/v1/voice${end}`]);
    }
  } finally { fs.rmSync(dir, { recursive: true }); }
});

test("붙여 넣는 음성 그림 예시는 이름 대신 두 파일의 바이트를 순서대로 한 번 보낸다", { skip: process.platform === "win32" }, () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "voice images "));
  try {
    const text = voiceGuide("http://127.0.0.1:7000/api/v1/voice", "fixture");
    assert.match(text, /message_images/);
    const command = text.split("\n").find(line => line.startsWith("python3 -c "));
    const files = ["a.png", "b.jpg"];
    files.forEach((name, i) => fs.writeFileSync(path.join(dir, name), Buffer.from([0, 255, i])));
    const json = execFileSync("/bin/sh", ["-c", `key=sample; cat() { :; }; curl() { /bin/cat; }; ${command}`], { cwd: dir, encoding: "utf8" });
    assert.deepEqual(JSON.parse(json), { conversation_id: "이름", text: "내 말", images: ["AP8A", "AP8B"] });
    assert.match(command, /Idempotency-Key: \$key/);
    assert.match(command, /--data-binary @- .*\/messages$/);
  } finally { fs.rmSync(dir, { recursive: true }); }
});
