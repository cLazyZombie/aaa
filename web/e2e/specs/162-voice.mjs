// 필요: 음성으로 온 말은 사용자 말과 같은 힘을 가진다(t-3410). 설정에서 켠 뒤 이 Mac의 다른 프로그램만 부를 수 있고, 적은 답만 끝으로
// 친다. 실제 host·agent·coordinator pane과 실제 TCP 연결로 왕복, 대기열, 쓰던 글, 막을 곳(pane·달아난 프로세스·프록시·다른 사이트)을 본다.
import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import { execFileSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { root, AA, aaa, until, step, browser, webkit, pairPage, openSettings, shot, base } from "../lib/harness.mjs";

const lib = path.join(path.dirname(fileURLToPath(import.meta.url)), "../lib");
const dir = `${root}/claude/projects/-voice`;
fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(`${root}/fake.sh`, `#!/bin/sh\nexec python3 '${lib}/fake-voice-claude.py' '${AA}' '${dir}' "$@"\n`);
const config = `${root}/c/host.toml`;
fs.writeFileSync(config, fs.readFileSync(config, "utf8").replace('[profiles.fake]\nagent = "custom"', '[profiles.fake]\nagent = "claude"'));

let api, tokenFile, coord;
/** fetch는 Sec-Fetch 머리를 붙이므로 curl처럼 머리를 다 정해 보낸다 */
function ask(method, at, { body, key, headers = {} } = {}) {
  const token = tokenFile && fs.existsSync(tokenFile) ? fs.readFileSync(tokenFile, "utf8") : "none";
  return new Promise((resolve, reject) => {
    const req = http.request(new URL(`${base}api/v1/voice${at}`), {
      method,
      headers: { authorization: `Bearer ${token}`, "x-aaa-voice": "1", ...(body ? { "content-type": "application/json" } : {}), ...(key ? { "idempotency-key": key } : {}), ...headers },
    }, (res) => {
      let text = "";
      res.on("data", (d) => { text += d; });
      res.on("end", () => resolve({ status: res.statusCode, ...JSON.parse(text) }));
    });
    req.on("error", reject);
    req.end(body && JSON.stringify(body));
  });
}
const send = (text, key = randomUUID(), more = {}) => ask("POST", "/messages", { body: { conversation_id: "demo", text }, key, ...more });
const state = (id, want) => until(`${id} ${want}`, async () => { const r = await ask("GET", `/requests/${id}`); return r.state === want && r; });
const records = () => fs.readdirSync(dir).filter((f) => f.endsWith(".jsonl")).map((f) => fs.readFileSync(`${dir}/${f}`, "utf8")).join("");
const refused = async (promise, status, code) => { const r = await promise; assert.deepEqual([r.status, r.error?.code], [status, code]); };

export default async function ({ page }) {
  let dialog;
  await step("기본은 꺼짐: 까닭을 JSON으로 거절하고, 설정에서 켜면 주소와 토큰 파일이 보인다", async () => {
    aaa("project", "create", "demo");
    coord = aaa("project", "open", "demo", "--profile", "fake").pane.id;
    await until("coordinator 쉼", () => aaa("pane", "get", coord).agent?.activity === "idle");
    await refused(ask("GET", "/health"), 403, "voice_off");
    await refused(send("꺼진 때"), 403, "voice_off");
    dialog = await openSettings(page, "음성");
    const toggle = dialog.getByRole("switch", { name: "음성 API" });
    assert.equal(await toggle.getAttribute("aria-checked"), "false");
    await shot(page, "voice-settings-off");
    await toggle.click();
    api = await dialog.getByTestId("voice-url").textContent();
    tokenFile = await dialog.getByTestId("voice-token-file").textContent();
    assert.equal(api, `${base}api/v1/voice`);
    const token = fs.readFileSync(tokenFile, "utf8");
    assert.equal(fs.statSync(tokenFile).mode & 0o777, 0o600);
    assert.ok(!(await page.content()).includes(token), "토큰 값은 화면에 없다");
    fs.writeFileSync(`${dir}/token-path`, tokenFile);
    fs.writeFileSync(`${dir}/url`, api);
    await shot(page, "voice-settings-on");
  });

  await step("보내기 → 받기 → 결과 → 후속: 답 전체와 문맥, 같은 key는 한 번만", async () => {
    const health = await ask("GET", "/health");
    assert.deepEqual(health.conversations, [{ conversation_id: "demo", coordinator: "idle" }]);
    const key = randomUUID();
    const first = await send("열린 일이 뭐야", key);
    // 음성 답을 적은 적이 없는 세션은 안내부터 읽는다
    await until("첫 말", () => records().includes(`[음성 ${first.request_id} · 먼저 \`aaa guide voice\`] 열린 일이 뭐야`));
    assert.deepEqual([first.status, first.duplicate, first.confirmed], [202, false, true]);
    assert.equal((await state(first.request_id, "done")).answer, "적은 답: 열린 일이 뭐야\n둘째 줄");
    const again = await send("열린 일이 뭐야", key);
    assert.deepEqual([again.status, again.request_id, again.duplicate], [200, first.request_id, true]);
    await refused(send("다른 말", key), 409, "idempotency_conflict");
    const talk = await ask("GET", "/conversations/demo/messages");
    assert.deepEqual(talk.messages.map((m) => [m.role, m.request_id]), [["user", first.request_id], ["assistant", null]]);
    const next = await send("이어서 묻는다");
    await state(next.request_id, "done");
    const more = await ask("GET", `/conversations/demo/messages?after=${encodeURIComponent(talk.next)}`);
    assert.deepEqual(more.messages.map((m) => m.text), [`[음성 ${next.request_id}] 이어서 묻는다`, "채팅 답: 이어서 묻는다"]);
    assert.equal(records().split("열린 일이 뭐야").length - 1, 2, "말 하나와 답 하나");
  });

  await step("조회: 밖의 프로그램이 상태·보고서·첨부·소식을 직접 읽고, 읽어도 안 본 보고로 남는다", async () => {
    const input = `${root}/week`;
    fs.mkdirSync(input, { recursive: true });
    fs.writeFileSync(`${input}/index.html`, "<title>주간 정리</title><p>보낸 사람 jane@example.com</p>");
    aaa("library", "publish", input, "--project", "demo", "--name", "week", "--to-user");
    aaa("task", "add", "색인 살펴보기", "--note", "메모");
    const health = await ask("GET", "/health");
    assert.deepEqual([health.api, health.features.includes("changes")], [2, true]);
    const start = await ask("GET", "/changes");
    assert.deepEqual([start.status, start.reset, start.now.projects[0].unseen_reports], [200, true, 1]);
    const list = await ask("GET", "/projects/demo/reports?view=unseen");
    const id = list.items[0].report_id;
    assert.equal((await ask("GET", `/projects/demo/reports/${id}/files/index.html?as=text`)).text, "보낸 사람 (이메일 가림)");
    const page = await ask("GET", `/projects/demo/reports/${id}`);
    assert.deepEqual([page.say, page.text_from], ["보낸 사람 (이메일 가림)", "index.html"]);
    assert.equal((await ask("GET", "/projects/demo/reports?view=unseen")).items.length, 1, "음성으로 읽어도 안 봄이다");
    assert.deepEqual((await ask("GET", "/projects/demo/tasks")).items.map((t) => [t.title, t.start, t.state]), [["색인 살펴보기", "manual", "not_started"]]);
    const quiet = await ask("GET", `/changes?after=${start.next}`);
    assert.equal(quiet.changed, false);
    fs.writeFileSync(`${root}/ask.md`, "## Questions\n### 1. 색인을 켤까요?\n- A 켠다 (추천)\n- B 끈다\n");
    aaa("post", "user", "--request", "--needs-user", "--topic", "index", "--title", "색인을 켤까", "--body-file", `${root}/ask.md`);
    const news = await ask("GET", `/changes?after=${quiet.next}`);
    assert.deepEqual(news.items.map((n) => [n.kind, n.important]), [["question", true]]);
    const [question] = (await ask("GET", "/projects/demo/questions")).items;
    assert.deepEqual([question.kind, question.text, question.choices.map((c) => c.letter)], ["request", "색인을 켤까요?", ["A", "B"]]);
    assert.equal(news.items[0].text, "coordinator가 묻는다: 색인을 켤까");
    assert.equal((await ask("GET", news.items[0].read)).id, question.id, "소식이 가리킨 주소가 열린다");
    await refused(ask("POST", "/projects/demo/tasks", { body: {} }), 405, "bad_request");
    await refused(ask("GET", "/overview", { headers: { authorization: "Bearer wrong" } }), 401, "unauthorized");
  });

  await step("바쁠 때: 줄 서고, 두 요청의 답이 섞이지 않는다. 답 표시가 없으면 끝났다고 하지 않는다", async () => {
    const busy = (await send("잡아 둔 일")).request_id;
    await state(busy, "working");
    const waiting = await send("기다리는 말");
    assert.equal(waiting.status, 202);
    await state(waiting.request_id, "queued");
    fs.writeFileSync(`${dir}/release`, "");
    assert.equal((await state(waiting.request_id, "done")).answer, "적은 답: 기다리는 말\n둘째 줄");
    assert.equal((await state(busy, "done")).answer, "적은 답: 잡아 둔 일\n둘째 줄");
    const silent = (await send("표시없이 답해")).request_id;
    const got = await state(silent, "unclear");
    assert.deepEqual([got.answer, got.said], [null, "채팅 답: 표시없이 답해"]);
  });

  await step("되읽기: 읽어 간 뒤의 첫 말에만 확인 표시가 붙는다. 듣기 전에 보낸 「응」에는 없다", async () => {
    const asked = (await send("브랜치를 지워 줘")).request_id;
    const early = (await send("응 미리")).request_id;
    await state(early, "done");
    await state(asked, "needs_user");
    const yes = (await send("맞다")).request_id;
    await state(yes, "done");
    const later = (await send("맞다 또")).request_id;
    await state(later, "done");
    for (const line of [`[음성 ${early}] 응 미리`, `[음성 ${yes} · 들은 확인 ${asked}] 맞다`, `[음성 ${later}] 맞다 또`]) {
      assert.ok(records().includes(JSON.stringify(line).slice(1, -1)), line);
    }
  });

  await step("사람이 입력창에 쓰던 글이 있으면 치지 않고, 비운 뒤 같은 key로 간다", async () => {
    aaa("pane", "send-text", coord, "사람이 쓰던 글");
    await until("쓰던 글", () => aaa("pane", "read", coord).text?.includes("사람이 쓰던 글"));
    const key = randomUUID();
    await refused(send("섞이면 안 되는 말", key), 409, "input_busy");
    assert.ok(!records().includes("섞이면 안 되는 말"));
    aaa("pane", "send-keys", coord, "ctrl+u");
    await until("빈 입력창", () => !aaa("pane", "read", coord).text?.includes("사람이 쓰던 글"));
    const sent = await send("섞이면 안 되는 말", key);
    assert.equal(sent.status, 202);
    await state(sent.request_id, "done");
    assert.ok(!records().includes("사람이 쓰던 글"));
  });

  await step("aaa가 띄운 프로세스는 토큰이 있어도 거절: pane 안, 부모를 끊고 새 세션으로 달아난 것", async () => {
    for (const [word, name] of [["불러 봐", "inside"], ["달아나 봐", "detached"]]) {
      await state((await send(word)).request_id, "done");
      const got = await until(`${name} 답`, () => fs.existsSync(`${dir}/${name}.json`) && JSON.parse(fs.readFileSync(`${dir}/${name}.json`, "utf8")));
      assert.equal(got.error?.code, "aaa_process", JSON.stringify(got));
    }
  });

  await step("macOS: 앱에서 이어진 프로그램이 새 세션으로 띄운 명령은 받는다(Codex가 명령을 띄우는 꼴)", async () => {
    if (process.platform !== "darwin") return;
    const probe = `import os,subprocess,sys
def ps(pid): return int(subprocess.run(["ps","-o","ppid=","-p",str(pid)],capture_output=True,text=True).stdout)
top=os.getpid()
while ps(top)!=1: top=ps(top)
url,token=sys.argv[1:]
r=subprocess.run(["curl","-s","-m","10","-H","Authorization: Bearer "+open(token).read(),"-H","X-AAA-Voice: 1",url+"/health"],capture_output=True,text=True,start_new_session=True)
print(os.getsid(top)); print(r.stdout)`;
    const [session, answer] = execFileSync("python3", ["-c", probe, api, tokenFile], { encoding: "utf8" }).split("\n");
    // 시험을 launchd의 앱에서 돌리지 않으면(ssh 등) 줄기 끝이 앱이 아니므로 거절이 맞다
    assert.equal(JSON.parse(answer).ok === true, session === "1", answer);
  });

  await step("Tailnet 프록시 꼴·바꿔 친 이름·틀린 토큰·다른 사이트의 요청은 거절되고 coordinator에 닿지 않는다", async () => {
    const proxied = { "x-forwarded-for": "192.0.2.9", "x-forwarded-proto": "https" };
    await refused(send("바깥 말", undefined, { headers: { host: "mac-a.example.ts.net:8443", ...proxied } }), 403, "not_local");
    await refused(send("바깥 말", undefined, { headers: proxied }), 403, "not_local");
    await refused(send("바깥 말", undefined, { headers: { host: "evil.example" } }), 403, "not_local");
    await refused(send("바깥 말", undefined, { headers: { origin: "https://evil.example" } }), 403, "browser");
    await refused(send("바깥 말", undefined, { headers: { authorization: "Bearer wrong" } }), 401, "unauthorized");
    // 진짜 브라우저의 다른 origin: 단순 요청과 preflight가 드는 요청
    const evil = http.createServer((_, res) => { res.setHeader("content-type", "text/html"); res.end("<title>evil</title>"); });
    await new Promise((r) => evil.listen(0, "127.0.0.1", r));
    try {
      const ctx = await browser.newContext();
      const p = await ctx.newPage();
      await p.goto(`http://127.0.0.1:${evil.address().port}/`);
      const seen = [];
      p.on("response", (r) => { if (r.url().includes("/api/v1/voice/")) seen.push(r.status()); });
      const results = await p.evaluate(async ({ url, token }) => {
        const body = JSON.stringify({ conversation_id: "demo", text: "바깥 말" });
        const headers = { "content-type": "application/json", authorization: `Bearer ${token}`, "x-aaa-voice": "1", "idempotency-key": "evil" };
        const tries = [{ method: "POST", mode: "no-cors", body }, { method: "POST", headers, body }, { headers }];
        return Promise.all(tries.map((t) => fetch(`${url}/messages`, t).then((r) => r.type, () => "blocked")));
      }, { url: api, token: fs.readFileSync(tokenFile, "utf8") });
      assert.deepEqual(results, ["opaque", "blocked", "blocked"]);
      assert.ok(seen.every((s) => s >= 400), JSON.stringify(seen));
      await ctx.close();
    } finally { evil.close(); }
    assert.ok(!records().includes("바깥 말"));
  });

  await step("토큰을 다시 만들면 앞 토큰은 401, 끄면 모두 거절. 휴대폰 화면", async () => {
    const old = fs.readFileSync(tokenFile, "utf8");
    await dialog.getByRole("button", { name: "토큰 다시 만들기" }).click();
    await dialog.getByRole("status").filter({ hasText: "새 토큰을 만들었다" }).waitFor();
    await refused(ask("GET", "/health", { headers: { authorization: `Bearer ${old}` } }), 401, "unauthorized");
    assert.equal((await ask("GET", "/health")).status, 200);
    const wk = await webkit.launch();
    try {
      const phone = (await pairPage(wk, aaa("web", "pair").code, { width: 390, height: 844 })).page;
      await (await openSettings(phone, "음성")).getByTestId("voice-url").waitFor();
      await shot(phone, "voice-settings-phone");
    } finally { await wk.close(); }
    await dialog.getByRole("switch", { name: "음성 API" }).click();
    await dialog.getByTestId("voice-url").waitFor({ state: "detached" });
    assert.ok(!fs.existsSync(tokenFile));
    await refused(ask("GET", "/health"), 403, "voice_off");
  });
}
