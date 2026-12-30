// 격리한 실제 host·coordinator pane과 TLS agent를 잇는다. 음성 인증값은 시험 프로세스에서만 만든다.
import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import { DatabaseSync } from "node:sqlite";
import { fileURLToPath } from "node:url";
import { root, AA, aaa, base, browser, domIs, pairPage, startRemote, step, until } from "../lib/harness.mjs";

export const labEnv = { AAA_INSTANCE: "voice-images" };
const dir = `${root}/claude/projects/-voice`;
const project = `${root}/projects/demo`;
const config = `${root}/c/host.toml`;
const program = fileURLToPath(new URL("../lib/fake-voice-claude.py", import.meta.url));
fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(config, fs.readFileSync(config, "utf8").replace('agent_listen = ""', 'agent_listen = "127.0.0.1:0"') +
  `\n[profiles.talk]\nagent = "claude"\ncommand = ["python3", "${program}", "${AA}", "${dir}"]\n`);
const digest = b => createHash("sha256").update(b).digest("hex");
const credential = randomUUID();
function call(path, body, key = randomUUID(), extra = {}) {
  return new Promise((resolve, reject) => {
    const req = http.request(new URL(`api/v1/voice/${path}`, base), {
      method: body ? "POST" : "GET",
      headers: { authorization: `Bearer ${credential}`, "x-aaa-voice": "1", "content-type": "application/json", "idempotency-key": key, ...extra },
    }, res => {
      let data = "";
      res.on("data", chunk => { data += chunk; });
      res.on("end", () => {
        try { resolve({ status: res.statusCode, ...JSON.parse(data) }); } catch (error) { reject(error); }
      });
    });
    req.on("error", reject);
    req.end(body && JSON.stringify(body));
  });
}
const send = (fields, key, headers) => call("messages", { conversation_id: "demo", ...fields }, key, headers);
const completed = id => until("coordinator의 음성 답", async () => (await call(`requests/${id}`)).state === "done");
const denied = async (pending, status, code) => {
  const r = await pending;
  assert.deepEqual([r.status, r.error?.code], [status, code]);
};

export default async function ({ page }) {
  let pane, first, images, paths;
  await step("음성 그림 준비와 글 전송 회귀, 인증·범위·부분 실패 거절", async () => {
    aaa("--instance", "voice-images", "project", "create", "demo");
    pane = aaa("project", "open", "demo", "--profile", "talk").pane.id;
    await until("coordinator의 입력 대기", () => aaa("pane", "get", pane).agent?.activity === "idle");
    images = await page.evaluate(() => ["png", "jpeg", "webp"].map((type, i) => {
      const canvas = document.createElement("canvas");
      canvas.width = i ? 24 + i : 256;
      canvas.height = i ? 16 : 128;
      const ctx = canvas.getContext("2d");
      ctx.fillStyle = ["orange", "purple", "green"][i];
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      if (!i) {
        // 예전 64 KiB 상한에 걸리는 진짜 PNG를 만든다.
        const pixels = ctx.createImageData(256, 128);
        for (let n = 0; n < pixels.data.length; n += 65536) crypto.getRandomValues(pixels.data.subarray(n, n + 65536));
        ctx.putImageData(pixels, 0, 0);
      }
      return canvas.toDataURL(`image/${type}`).split(",")[1];
    }));
    assert.ok(images[0].length > 65536);
    const db = new DatabaseSync(`${root}/s/host/host.db`);
    try {
      db.prepare("INSERT OR REPLACE INTO meta(key,value) VALUES(?,?)").run("voice_token_hash", digest(credential));
    } finally { db.close(); }
    assert.ok((await call("health")).features.includes("message_images"));
    const plain = await send({ text: "글만 전한다" });
    assert.deepEqual([plain.status, plain.confirmed], [202, true]);
    await completed(plain.request_id);
    await denied(send({ images: [images[1]] }, undefined, { authorization: "Bearer wrong" }), 401, "unauthorized");
    await denied(send({ images: [images[1]] }, undefined, { "x-forwarded-for": "192.0.2.9" }), 403, "not_local");
    await denied(send({ images: [images[1]] }, undefined, { origin: "https://example.com" }), 403, "browser");
    await denied(send({ images, conversation_id: "other" }), 404, "not_found");
    await denied(send({ text: "부분 실패", images: [images[0], "bm90LXBuZw=="] }), 400, "invalid_image");
    await denied(send({ images: [{ id: "other/uploads/0123456789abcdef.png" }] }), 400, "bad_request");
    await denied(send({ text: "@../other/uploads/0123456789abcdef.png", images }), 400, "bad_request");
    await denied(send({ images: [{ path: "../../a.png" }] }), 400, "bad_request");
    await denied(send({ images: [images[0],images[0]] }), 400, "duplicate_image");
    await denied(send({ images: ["A".repeat(4 * 5592406)] }), 413, "images_too_large");
    assert.deepEqual(fs.existsSync(`${project}/uploads`) ? fs.readdirSync(`${project}/uploads`) : [], []);
  });

  await step("같은 키가 동시에 와도 한 번만 전하고 coordinator가 세 그림을 순서대로 연다", async () => {
    const key = randomUUID();
    const body = { text: "시안 세 장", images };
    const results = await Promise.all([send(body, key), send(body, key)]);
    const [again, sent] = results.sort((a, b) => a.status - b.status);
    assert.deepEqual([again.status, again.duplicate, sent.status, sent.duplicate], [200, true, 202, false]);
    assert.ok(sent.confirmed && again.confirmed && sent.request_id === again.request_id);
    first = sent.request_id;
    await completed(first);
    await denied(send({ ...body, images: images.toReversed() }, key), 409, "idempotency_conflict");
    await denied(send({ ...body, text: "다른 글" }, key), 409, "idempotency_conflict");
    await denied(send({ ...body, conversation_id: "other" }, key), 409, "idempotency_conflict");
    const hashes = images.map(s => digest(Buffer.from(s, "base64")));
    assert.deepEqual(fs.readFileSync(`${dir}/${first}.pictures`, "utf8").trim().split("\n"), hashes);
    paths = hashes.map((h, i) => `uploads/${h.slice(0, 16)}.${["png","jpg","webp"][i]}`);
    const { messages } = await call("conversations/demo/messages");
    assert.deepEqual(messages.filter(m => m.request_id === first).map(m => m.text),
      [`[음성 ${first}] ${paths.map(p => "@" + p).join(" ")} 시안 세 장`]);
    assert.ok(!messages.some(m => m.text.includes("부분 실패")));
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 }, { hash: `#pane=${pane}` });
    const p = client.page;
    try {
      await p.getByTestId("chat-toggle").waitFor();
      if (!await p.getByTestId("chat").count()) await p.getByTestId("chat-toggle").click();
      const turn = p.locator(".chat-turn-user").filter({ hasText: first });
      for (let i = 0; i < images.length; i++) {
        const thumb = turn.getByRole("button", { name: "첨부 그림 확대" }).nth(i);
        await thumb.scrollIntoViewIfNeeded();
        await thumb.locator("img").evaluate(img => img.decode());
        await thumb.click();
        await domIs(p, "음성 그림 원본 확대", width => document.querySelector('[data-testid="file-viewer"] img')?.naturalWidth === width, i ? 24 + i : 256);
        await p.keyboard.press("Escape");
        await p.getByTestId("file-viewer").waitFor({ state: "detached" });
      }
      assert.deepEqual(client.errors, []);
    } finally { await p.context().close(); }
    const only = await send({ images });
    assert.equal(only.status, 202);
    await completed(only.request_id);
    assert.equal(fs.readdirSync(`${project}/uploads`).length, 3);
  });

  await step("음성 대화에서 받은 그림을 할 일로 넘겨 다른 TLS 머신의 thread에서 연다", async () => {
    const disconnect = await startRemote();
    try {
      const title = "시안 원본 확인";
      const edited = await page.evaluate(async ({ title, paths }) => {
        const r = await fetch("/api/v1/call", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({
          op: "task_edit", project: "demo", base_sha256: null,
          ops: [{ op: "add", list: "Backlog", title, notes: paths.map(p => `![그림](${p})`), person: false }],
        }) });
        return r.json();
      }, { title, paths });
      assert.equal(edited.ok?.kind, "task_edited");
      const thread = aaa("thread", "start", "demo", "--from-task", title, "--machine", "labB", "--profile", "fake", "--kind", "dir");
      await until("다른 머신의 첫 보고", () => aaa("thread", "show", thread.id).report_hash);
      assert.ok(thread.work_dir.startsWith(`${root}/remote/work/`));
      for (const [i, path] of paths.entries()) {
        const name = path.replace("uploads/", "attachments/");
        assert.deepEqual(fs.readFileSync(`${thread.work_dir}/${name}`), Buffer.from(images[i], "base64"));
        assert.ok(fs.readFileSync(`${thread.work_dir}/brief.md`, "utf8").includes(name));
      }
    } finally { await disconnect(); }
  });
}
