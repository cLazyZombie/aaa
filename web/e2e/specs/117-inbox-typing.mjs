// 다른 pane의 실제 inbox 알림이 현재 입력과 바뀌지 않은 Markdown 본문을 방해하지 않는다.
import assert from "node:assert/strict";
import fs from "node:fs";
import { execFile } from "node:child_process";
import { DatabaseSync } from "node:sqlite";
import { root, AA, env, aaa, until, step, browser, webkit, pairPage, waitOutput, domIs, openSettings, sentFrames } from "../lib/harness.mjs";

const config = `${root}/c/host.toml`;
fs.writeFileSync(config, fs.readFileSync(config, "utf8")
  .replace("[projects]\n", "[projects]\nnudge_idle_secs = 0\nnudge_quiet_secs = 0\n")
  .replace('allow_profiles = ["fake"]', 'allow_profiles = ["fake", "reporter"]')
  .replace('[profiles.fake]\nagent = "custom"', '[profiles.fake]\nagent = "claude"'));
fs.writeFileSync(`${root}/reporter.sh`, "#!/bin/sh\nprintf 'reporter-ready\\n'\nexec cat\n");
fs.appendFileSync(config, `\n[profiles.reporter]\nagent = "custom"\ncommand = ["/bin/sh", "${root}/reporter.sh"]\n`);
const records = `${root}/claude/projects/-inbox-typing`;
fs.mkdirSync(records, { recursive: true });
const body = "[기록](https://example.com/inbox-typing/record)과 `context.txt`를 확인한다. **같은 본문**을 유지한다.";
const line = (role, text) => JSON.stringify({ type: role, message: { content: role === "assistant" ? [{ type: "text", text }] : text } }) + "\n";
const tool = (command) => JSON.stringify({ type: "assistant", message: { content: [{ type: "tool_use", name: "Bash", input: { command } }] } }) + "\n";
const localCommand = (content) => JSON.stringify({ type: "system", subtype: "local_command", content }) + "\n";
for (const [name, count] of [["main", 20], ["typing", 8]]) {
  fs.writeFileSync(`${records}/${name}.jsonl`, line("user", "앞선 요청") + Array.from({ length: count }, (_, i) => line("assistant", `기록 ${i}: ${body}`)).join(""));
}
const control = `${root}/inbox-control`;
const receipts = `${root}/inbox-received.jsonl`;
const hold = `${root}/inbox-hold`;
const pasted = `${root}/inbox-pasted`;
const merge = `${root}/inbox-merge`;
fs.writeFileSync(receipts, "");
fs.writeFileSync(`${root}/inbox.py`, `import os,sys,json,select,subprocess,pathlib
buf=b''; hidden=b''; count=0
hold,pasted,merge=map(pathlib.Path,sys.argv[5:8])
os.mkfifo(sys.argv[4]); ctl=os.open(sys.argv[4],os.O_RDWR|os.O_NONBLOCK)
subprocess.run([sys.argv[1],'hook','--agent','claude',json.dumps({'hook_event_name':'SessionStart','session_id':'6a1f0c2e-3b4d-4e5f-8a9b-0c1d2e3f4a99','source':'startup','transcript_path':sys.argv[2]})],check=True,stdout=subprocess.DEVNULL)
print('\\x1b[?2004hinbox-ready\\r\\n❯ ',end='',flush=True)
while True:
    ready,_,_=select.select([0,ctl],[],[])
    if ctl in ready:
        if os.read(ctl,4096)==b'release\\n':
            os.write(1,hidden); hidden=b''
        else:
            print('\\x1b[2J\\x1b[HINBOX_IDLE_'+str(count)+'\\r\\n────────────────────────\\r\\n❯ \\r\\n────────────────────────\\r\\n  ? for shortcuts',end='',flush=True)
    if 0 not in ready: continue
    data=os.read(0,4096)
    if not data: break
    if hold.exists():
        hidden+=data
        if b'\\x1b[201~' in hidden: pasted.write_bytes(hidden)
    else:
        os.write(1,data)
    buf+=data
    while b'\\r' in buf:
        message,buf=buf.split(b'\\r',1); count+=1
        text=message.replace(b'\\x1b[200~',b'').replace(b'\\x1b[201~',b'').decode()
        with open(sys.argv[3],'a') as f:f.write(json.dumps(text)+'\\n')
        if merge.exists():
            text=merge.read_text()+text
            merge.unlink()
        with open(sys.argv[2],'a') as f:f.write(json.dumps({'type':'user','message':{'content':text}})+'\\n')
        print('\\x1b[2J\\x1b[HINBOX_RECEIVED_'+str(count)+'\\r\\n✻ Working… (1s · esc to interrupt)\\r\\n\\r\\n────────────────────────\\r\\n❯ \\r\\n────────────────────────\\r\\n  ? for shortcuts\\r\\n',end='',flush=True)
`);
const quote = s => `'${s.replaceAll("'", "'\\''")}'`;
fs.writeFileSync(`${root}/fake.sh`, `#!/bin/sh
if [ "$1" = "--version" ]; then printf 'Claude Code test\\n'; exit 0; fi
stty raw -echo
exec python3 ${[`${root}/inbox.py`, AA, `${records}/main.jsonl`, receipts, control, hold, pasted, merge].map(quote).join(" ")}
`);
const tick = () => new Promise((resolve, reject) => execFile(AA, ["--json", "ticker", "tick"], { env }, error => error ? reject(error) : resolve()));
let main, typing, sequence = 0;
const read = () => fs.readFileSync(receipts, "utf8").split("\n").filter(Boolean).map(s => JSON.parse(s));
function seed() {
  const id = `typing-${++sequence}`;
  const db = new DatabaseSync(`${root}/s/host/host.db`);
  try {
    const item = { id, project: "demo", item_kind: "thread-state", subject: "t-0001", event: "new report", summary: "새 보고", body: "", done: false, seen: false, created_at_ms: Date.now(), done_at_ms: null };
    db.prepare("INSERT INTO inbox(id,project,kind,subject,event,done,created_at,data) VALUES(?,'demo','thread-state','t-0001','new report',0,?,?)").run(id, item.created_at_ms, JSON.stringify(item));
  } finally { db.close(); }
  return id;
}
async function openChat(p, id, count) {
  await p.evaluate(id => { location.hash = `pane=${id}`; }, id);
  await p.getByTestId("chat-toggle").waitFor();
  if (!await p.getByTestId("chat").count()) await p.getByTestId("chat-toggle").click();
  await domIs(p, "대화 본문 준비", n => document.querySelectorAll('[data-testid="chat"] [data-role="assistant"]').length >= n, count);
}
function typingClient(engine, width) {
  return pairPage(engine, aaa("web", "pair").code, { width, height: 844 }, {
    serviceWorkers: "block",
    init: () => {
      // 고정 본문의 링크를 다시 파싱하면 실제 URL 생성이 발생한다. 시간 임계값 대신 불필요한 본문 처리 자체를 잡는다.
      window.__inboxLinkChecks = 0;
      const NativeURL = window.URL;
      window.URL = class extends NativeURL {
        constructor(input, base) {
          super(input, base);
          if (String(input).startsWith("https://example.com/inbox-typing/")) window.__inboxLinkChecks++;
        }
      };
    },
  });
}
async function scenario(engine, width) {
  const client = await typingClient(engine, width);
  const p = client.page;
  try {
    await openChat(p, main, 20);
    await openChat(p, typing, 8);
    const box = p.getByRole("textbox", { name: "메시지", exact: true });
    await box.fill("앞뒤");
    await box.evaluate(el => el.setSelectionRange(1, 1));
    await p.keyboard.insertText("가");
    await box.dispatchEvent("compositionstart", { data: "" });
    assert.ok(await p.evaluate(() => window.__inboxLinkChecks) > 0, "본문 처리 탐침이 실제로 실행됐다");
    await p.evaluate(() => { window.__inboxLinkChecks = 0; });
    const before = read().length;
    seed();
    const ticking = tick().then(tick);
    await waitOutput(main, `INBOX_RECEIVED_${before + 1}`);
    await ticking;
    // 실제 상태가 DOM에 반영된 뒤 검사한다. 알림은 초안·IME 때문에 미뤄지지 않았다.
    await p.locator('.is-coordinator .state-cell[data-tone="run"]').first().waitFor({ state: "attached" });
    assert.match(read()[before], /^\[aaa inbox\] /);
    assert.equal(read().length, before + 1);
    assert.equal(await box.inputValue(), "앞가뒤");
    assert.equal(await box.evaluate(el => document.activeElement === el && !el.readOnly && !el.disabled), true);
    await p.keyboard.insertText("나");
    assert.equal(await box.inputValue(), "앞가나뒤", "다른 pane의 알림 중에도 커서와 새 글을 지킨다");
    assert.equal(await p.evaluate(() => window.__inboxLinkChecks), 0, "다른 pane의 알림으로 바뀌지 않은 본문을 재처리하지 않는다");
    await box.dispatchEvent("compositionend", { data: "" });
    // 참조를 유지한 열기 함수는 현재 pane의 파일을 계속 연다.
    await p.getByTestId("chat").getByRole("button", { name: "context.txt", exact: true }).last().click();
    await domIs(p, "현재 pane의 파일", () => document.querySelector('[data-testid="file-viewer"]')?.textContent.includes("현재 입력 pane"));
    await p.getByRole("button", { name: "파일 닫기", exact: true }).click();
    await p.getByTestId("file-viewer").waitFor({ state: "detached" });
    assert.equal(await box.inputValue(), "앞가나뒤");
    assert.deepEqual(client.errors, []);
  } finally {
    await p.context().close();
    fs.writeFileSync(control, "idle\n");
    await until("coordinator 입력 대기", () => aaa("pane", "list").panes.find(p => p.id === main)?.agent?.activity === "idle");
  }
}

let reportSequence = 0;
async function reportScenario(engine, width) {
  const id = `t-${String(++reportSequence).padStart(4, "0")}`;
  // 처음에는 없는 ID다. 알려진 ID만 고정해 구독을 끊으면 뒤의 실제 링크 생성이 실패해야 한다.
  const refs = `예정인 작업 ${id}.\n\n**강조 ${id}**.\n\n코드 \`${id}\`.\n\n[질문 보기](#question=${id})\n\naaa:question/${id}`;
  fs.writeFileSync(`${records}/typing.jsonl`, line("user", "앞선 요청")
    + Array.from({ length: 8 }, (_, i) => line("assistant", `기록 ${i}: ${body}`)).join("") + line("assistant", refs));
  const client = await typingClient(engine, width);
  const p = client.page;
  try {
    await openChat(p, main, 20);
    await openChat(p, typing, 9);
    const threadLinks = p.locator(`[data-testid="chat"] [data-testid="app-id"][data-target="${id}"]`);
    assert.equal(await threadLinks.count(), 0);
    assert.equal(await p.locator(`[data-testid="chat"] [data-testid="app-ref"][data-target="${id}"][data-tone="plain"]`).count(), 2);
    const box = p.getByRole("textbox", { name: "메시지", exact: true });
    await box.fill("앞뒤");
    await box.evaluate(el => el.setSelectionRange(1, 1));
    await p.keyboard.insertText("가");
    await box.dispatchEvent("compositionstart", { data: "" });
    assert.ok(await p.evaluate(() => window.__inboxLinkChecks) > 0);
    await p.evaluate(() => { window.__inboxLinkChecks = 0; });

    const task = `${root}/report-task-${reportSequence}.md`;
    fs.writeFileSync(task, "대화 작성 중 보고 갱신\n");
    const t = aaa("thread", "start", "demo", "--title", "작성 중 새 보고", "--machine", "labA", "--profile", "reporter", "--kind", "dir", "--task-file", task);
    assert.equal(t.id, id);
    await waitOutput(t.pane, "reporter-ready");
    await domIs(p, "새로 등록된 ID의 본문·강조·code 링크", id =>
      document.querySelectorAll(`[data-testid="chat"] [data-testid="app-id"][data-target="${id}"]`).length === 3, id);
    assert.equal(await threadLinks.first().getAttribute("href"), `#thread=${id}`);

    const publish = async title => {
      fs.writeFileSync(`${t.work_dir}/report.md`, `[결정 필요] 질문 1개: ${title}\n\n## Questions\n### 1. ${title}\n- A 계속 (추천)\n- B 멈춤\n`);
      await tick();
      await domIs(p, "보고의 최신 질문 칩", ({ id, title }) => {
        const chips = [...document.querySelectorAll(`[data-testid="chat"] [data-testid="app-ref"][data-target="${id}"]`)];
        const choices = [...document.querySelectorAll(`[data-testid="chat"] [data-testid="app-ref-ask"][data-target="${id}"]`)];
        return chips.length === 2 && chips.every(chip => chip.dataset.tone === "ask")
          && choices.length === 2 && choices.every(choice => choice.textContent.includes(title));
      }, { id, title });
    };
    await publish("처음 확인할 질문");
    await domIs(p, "작성 중 보고 팝업", () => !!document.querySelector('.droplet[data-topic="asks"]'));
    await publish("바뀐 확인 질문");
    fs.appendFileSync(`${records}/typing.jsonl`, line("assistant", "작성 중 도착한 새 답. [새 링크](https://example.com/new-reply)"));
    await domIs(p, "작성 중 새 답 반영", () =>
      document.querySelector('[data-testid="chat"] .chat-transcript > .chat-row:last-child')?.textContent.includes("작성 중 도착한 새 답."));
    assert.equal(await p.evaluate(() => window.__inboxLinkChecks), 0, "새 보고·질문·답이 와도 참조 없는 기존 본문은 재처리하지 않는다");
    assert.equal(await box.inputValue(), "앞가뒤");
    assert.deepEqual(await box.evaluate(el => ({ focused: document.activeElement === el, editable: !el.readOnly && !el.disabled, start: el.selectionStart, end: el.selectionEnd })),
      { focused: true, editable: true, start: 2, end: 2 });
    await p.keyboard.insertText("나");
    assert.equal(await box.inputValue(), "앞가나뒤");
    await box.dispatchEvent("compositionend", { data: "" });
    assert.deepEqual(client.errors, []);
  } finally { await p.context().close(); }
}

async function inboxVisibility() {
  const client = await typingClient(browser, 1280);
  const p = client.page;
  const chat = p.getByTestId("chat");
  const notices = chat.locator(".chat-turn.is-inbox");
  const deliver = async () => {
    const before = read().length;
    const id = seed();
    const ticking = tick().then(tick);
    await waitOutput(main, `INBOX_RECEIVED_${before + 1}`);
    await ticking;
    const item = aaa("inbox", "list", "demo", "--peek").items.find(item => item.id === id);
    assert.equal(item?.done, false, "아직 처리하지 않은 inbox 항목이 남는다");
    assert.ok(item.short_id && read()[before].includes(item.short_id), "coordinator가 새 안내를 받는다");
    return item.short_id;
  };
  const idle = async () => {
    fs.writeFileSync(control, "idle\n");
    await waitOutput(main, `INBOX_IDLE_${read().length}`);
    await until("coordinator 입력 대기", () => aaa("pane", "list").panes.find(pane => pane.id === main)?.agent?.activity === "idle");
  };
  const flip = async (wasShown) => {
    const settings = await openSettings(p, "채팅");
    const toggle = settings.getByRole("switch", { name: "inbox 안내·명령·도구 표시" });
    assert.equal(await toggle.getAttribute("aria-checked"), String(wasShown));
    await toggle.click();
    await settings.getByRole("button", { name: "설정 닫기", exact: true }).click();
    await chat.waitFor();
  };
  const command = chat.getByTestId("chat-command").filter({ hasText: "/context" });
  const output = chat.getByTestId("chat-command-output").filter({ hasText: "Context Usage" });
  const group = chat.getByRole("button", { name: "명령 2개 실행", exact: true });
  const toolRows = chat.locator(".chat-row-tool, .chat-row-tools");
  try {
    await openChat(p, main, 20);
    const transcript = `${records}/main.jsonl`;
    fs.appendFileSync(transcript, tool("echo before-notice"));
    const firstId = await deliver();
    fs.appendFileSync(transcript, tool("echo after-notice")
      + localCommand("<command-name>/context</command-name>\n<command-message>context</command-message>\n<command-args></command-args>")
      + localCommand("<local-command-stdout>Context Usage</local-command-stdout>"));
    const tools = ["before-notice", "after-notice"].map(name => chat.locator(".chat-row-tool").filter({ hasText: name }));
    await notices.filter({ hasText: firstId }).waitFor();
    await Promise.all([...tools, command, output].map(row => row.waitFor()));
    await idle();
    await flip(true);
    await Promise.all([notices, ...tools, command, output].map(row => row.waitFor({ state: "detached" })));
    await chat.getByText("앞선 요청", { exact: true }).waitFor();
    assert.equal(await p.evaluate(() => localStorage.getItem("aaa:show-inbox-notices")), "0");

    const id = await deliver();
    const question = "[aaa inbox] 이 문구가 왜 뜨나요?";
    const reply = "안내를 받고 새 보고를 읽었습니다.";
    fs.appendFileSync(transcript, line("user", question) + tool("echo group-first") + tool("echo group-second") + line("assistant", reply));
    await chat.getByText(question, { exact: true }).waitFor();
    await chat.getByText(reply, { exact: true }).waitFor();
    assert.equal(await notices.count(), 0, "새 대화 기록에서도 안내가 숨겨진다");
    assert.equal(await toolRows.count(), 0, "새 도구 실행도 숨겨진다");
    await p.getByTestId("chat-find-open").click();
    const find = p.getByTestId("chat-find");
    const query = find.getByRole("searchbox", { name: "대화에서 찾기" });
    await query.fill(reply);
    await find.and(p.locator('[data-find-count="1"]')).waitFor();
    await query.fill(id);
    await find.and(p.locator('[data-find-count="0"]')).waitFor();
    await find.getByRole("button", { name: "찾기 닫기" }).click();

    await p.reload();
    await openChat(p, main, 21);
    await chat.getByText(reply, { exact: true }).waitFor();
    assert.equal(await notices.count(), 0, "같은 브라우저에서 새로 고쳐도 숨김을 유지한다");
    assert.equal(await toolRows.count(), 0);
    const other = await typingClient(browser, 1280);
    try {
      await openChat(other.page, main, 21);
      const otherChat = other.page.getByTestId("chat");
      await otherChat.locator(".chat-turn.is-inbox").filter({ hasText: id }).waitFor();
      await otherChat.getByRole("button", { name: "명령 2개 실행", exact: true }).waitFor();
    } finally { await other.page.context().close(); }

    await flip(false);
    await notices.filter({ hasText: id }).waitFor();
    await notices.filter({ hasText: firstId }).waitFor();
    await Promise.all([...tools, command, output].map(row => row.waitFor()));
    await group.click();
    await chat.locator(".chat-msg.tool").filter({ hasText: "group-first" }).waitFor();
    await chat.getByText(reply, { exact: true }).waitFor();

    fs.appendFileSync(`${records}/typing.jsonl`, tool("echo other-pane"));
    await openChat(p, typing, 8);
    const otherTool = chat.locator(".chat-row-tool").filter({ hasText: "other-pane" });
    await otherTool.waitFor();
    await flip(true);
    await otherTool.waitFor({ state: "detached" });
    await chat.getByText("앞선 요청", { exact: true }).waitFor();
    assert.deepEqual(client.errors, []);
  } finally {
    await p.context().close();
    await idle();
  }
}

async function overlappingSubmission() {
  const client = await typingClient(browser, 1280);
  const p = client.page;
  const chat = p.getByTestId("chat");
  const box = p.getByRole("textbox", { name: "메시지", exact: true });
  const notices = chat.locator(".chat-turn.is-inbox");
  const normal = text => domIs(p, "독립된 사용자 말", t =>
    [...document.querySelectorAll('.chat-turn-user:not(.is-inbox) .chat-msg.user:not(.is-pending)')]
      .some(el => el.textContent.trim() === t), text);
  const send = async text => {
    await box.fill(text);
    await p.getByRole("button", { name: "메시지 보내기", exact: true }).click();
  };
  let ticking;
  const release = () => {
    if (!fs.existsSync(hold)) return;
    fs.unlinkSync(hold);
    fs.writeFileSync(control, "release\n");
  };
  try {
    await openChat(p, main, 20);
    const before = read().length;
    fs.writeFileSync(hold, "");
    const id = seed();
    ticking = tick().then(tick);
    await until("Enter가 보류된 inbox 붙여넣기", () => fs.existsSync(pasted));
    const first = "알림 도중 보낸 웹 메시지";
    const from = (await sentFrames(p)).length;
    await send(first);
    const submit = await until("웹 대화 제출 frame", async () => (await sentFrames(p, from)).find(f => f.t === "submit"));
    await until("같은 pane의 inbox 제출을 기다리는 웹 입력", () =>
      aaa("debug", "input", "--pane", main, "--since", "1h").events.some(event =>
        event.id.endsWith(`:${submit.trace}`) && event.event === "waiting_for_submission"));
    assert.equal(read().length, before, "알림의 Enter를 아직 쓰지 않았다");
    release();
    await waitOutput(main, `INBOX_RECEIVED_${before + 2}`);
    await ticking;
    const item = aaa("inbox", "list", "demo", "--peek").items.find(i => i.id === id);
    const received = read().slice(before);
    assert.equal(received.length, 2);
    assert.ok(item?.short_id && received[0].includes(item.short_id));
    assert.ok(received[0].startsWith("[aaa inbox] "));
    assert.equal(received[1], first, "각 붙여넣기를 자체 Enter가 제출한다");
    await normal(first);

    fs.writeFileSync(control, "idle\n");
    await until("coordinator 입력 대기", () => aaa("pane", "list").panes.find(pane => pane.id === main)?.agent?.activity === "idle");
    const legacyNotice = "[aaa inbox] t-0001 post request [i-8675] (aaa inbox list demo)";
    const second = "기존 기록에서 복원한 사용자 메시지";
    fs.writeFileSync(merge, legacyNotice);
    await send(second);
    await waitOutput(main, `INBOX_RECEIVED_${before + 3}`);
    await normal(second);
    await notices.filter({ hasText: legacyNotice }).waitFor();
    await chat.getByTestId("chat-pending").waitFor({ state: "detached" });
    assert.equal(await chat.getByText(legacyNotice + second, { exact: true }).count(), 0);

    const settings = await openSettings(p, "채팅");
    await settings.getByRole("switch", { name: "inbox 안내·명령·도구 표시" }).click();
    await settings.getByRole("button", { name: "설정 닫기", exact: true }).click();
    await domIs(p, "inbox 숨김 반영", () => !document.querySelector(".chat-turn.is-inbox"));
    await normal(second);
    assert.deepEqual(client.errors, []);
  } finally {
    release();
    await ticking;
    await p.context().close();
    fs.writeFileSync(control, "idle\n");
    await until("coordinator 입력 대기", () => aaa("pane", "list").panes.find(pane => pane.id === main)?.agent?.activity === "idle");
  }
}

export default async function () {
  await step("다른 pane inbox 입력 실험실 준비", async () => {
    aaa("project", "create", "demo");
    // 이 시험은 새 보고·질문·답 타이핑 4개 단계에서 각 1개(합계 4개) thread를 labA에 띄운다.
    aaa("machine", "max-threads", "labA", "4");
    main = aaa("project", "open", "demo", "--profile", "fake").pane.id;
    await waitOutput(main, "inbox-ready");
    const cwd = `${root}/projects/demo/typing`;
    fs.mkdirSync(cwd, { recursive: true }); fs.writeFileSync(`${cwd}/context.txt`, "현재 입력 pane\n");
    const hook = { hook_event_name: "SessionStart", session_id: "0f5b2c1e-7a3d-4c8e-9b21-5d6e7f809a1b", source: "startup", transcript_path: `${records}/typing.jsonl` };
    aaa("tab", "create", "--machine", "labA", "--label", "inbox-typing", "--cwd", cwd, "--", "/bin/sh", "-c", `${quote(AA)} hook --agent claude ${quote(JSON.stringify(hook))}; printf 'typing-ready\\n❯ '; exec cat`);
    typing = aaa("pane", "list").panes.find(p => p.name === "inbox-typing").id;
    await waitOutput(typing, "typing-ready");
  }, { always: true });
  await step("coordinator 안내 숨김, 알림 전달 및 브라우저별 표시 복원", inboxVisibility);
  await step("같은 pane의 알림과 웹 제출 분리 및 합쳐진 기록 복원", overlappingSubmission);
  await step("다른 pane inbox 타이핑: Chromium 데스크톱", () => scenario(browser, 1280));
  await step("다른 pane inbox 타이핑: Chromium 휴대폰", () => scenario(browser, 390));
  const safari = await webkit.launch({ headless: true });
  try {
    await step("다른 pane inbox 타이핑: WebKit 데스크톱", () => scenario(safari, 1280));
    await step("다른 pane inbox 타이핑: WebKit 휴대폰", () => scenario(safari, 390));
    await step("새 보고·질문·답 타이핑: Chromium 데스크톱", () => reportScenario(browser, 1280));
    await step("새 보고·질문·답 타이핑: Chromium 휴대폰", () => reportScenario(browser, 390));
    await step("새 보고·질문·답 타이핑: WebKit 데스크톱", () => reportScenario(safari, 1280));
    await step("새 보고·질문·답 타이핑: WebKit 휴대폰", () => reportScenario(safari, 390));
  } finally { await safari.close(); }
}
