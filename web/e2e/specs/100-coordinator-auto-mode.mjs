// 실제 host·agent·coordinator 자식 CLI. thread별 auto mode와 자동 결정 원장을 Chromium 데스크톱/휴대폰에서 확인한다.
import assert from "node:assert/strict";
import fs from "node:fs";
import crypto from "node:crypto";
import { DatabaseSync } from "node:sqlite";
import { root, AA, aaa, until, step, browser, webkit, pairPage, waitOutput, domIs, shot, start, stop } from "../lib/harness.mjs";

const quote = s => `'${s.replaceAll("'", "'\\''")}'`;
const config = `${root}/c/host.toml`;
fs.writeFileSync(
  config,
  fs.readFileSync(config, "utf8")
    .replace('allow_profiles = ["fake"]', 'allow_profiles = ["fake", "fake-worker"]')
    .replace('[profiles.fake]\nagent = "custom"', '[profiles.fake]\nagent = "claude"')
    + `\n[profiles.fake-worker]\nagent = "custom"\ncommand = ["/bin/sh", "${root}/worker.sh"]\n`,
);
fs.writeFileSync(`${root}/worker.sh`, `#!/bin/sh
printf 'worker-ready> '
while IFS= read -r line; do
  printf 'got: %s\\nworker-ready> ' "$line"
done
`, { mode: 0o755 });
const transcript = `${root}/claude/projects/-lab-auto/auto.jsonl`;
fs.mkdirSync(`${root}/claude/projects/-lab-auto`, { recursive: true });
const tool = command => ({ type: "assistant", message: { content: [{ type: "tool_use", name: "Bash", input: { command } }] } });
fs.writeFileSync(transcript, [
  tool("echo earlier-first"), tool("echo earlier-second"),
  ...Array.from({ length: 24 }, (_, n) => ({
    type: "user", message: { role: "user", content: `앞선 요청 ${n + 1}` },
  })),
  { type: "user", message: { role: "user", content: "이 thread는 auto mode로 끝까지 진행해." } },
  { type: "assistant", message: { content: [{ type: "text", text: "설계를 확인했다. 근거를 살펴 진행한다." }] } },
  tool("echo last-first"), tool("echo last-second"),
].map(o => `${JSON.stringify(o)}\n`).join(""));
const hook = { hook_event_name: "SessionStart", session_id: "6a1f0c2e-3b4d-4e5f-8a9b-0c1d2e3f4a99", source: "startup", transcript_path: transcript };
fs.writeFileSync(`${root}/fake.sh`, `#!/bin/sh
if [ "$1" = "--version" ]; then printf 'Claude Code test\\n'; exit 0; fi
${quote(AA)} hook --agent claude ${quote(JSON.stringify(hook))} > ${quote(`${root}/auto-hook.json`)}
printf 'auto-ready> '
while IFS= read -r line; do
  case "$line" in post-probe\\ *) /bin/sh "\${line#post-probe }";; esac
  printf 'auto-ready> '
done
`);
const call = (p, req) => p.evaluate(async req => (await fetch("/api/v1/call", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(req) })).json(), req);
let coord, threadId, workDir;
async function run(args) {
  const id = crypto.randomBytes(8).toString("hex");
  const file = `${root}/auto-${id}`;
  fs.writeFileSync(`${file}.sh`, `${quote(AA)} --json ${args.map(quote).join(" ")} > ${quote(`${file}.json`)} 2>&1\nprintf 'auto-${id}-done\\n'\n`);
  aaa("pane", "run", coord, `post-probe ${file}.sh`);
  await waitOutput(coord, `auto-${id}-done`);
  return JSON.parse(fs.readFileSync(`${file}.json`, "utf8"));
}
async function showCoordinator(p) {
  await p.evaluate(id => { location.hash = `pane=${id}`; }, coord);
  await p.getByTestId("chat-toggle").waitFor();
  if (!(await p.getByTestId("chat").count())) await p.getByTestId("chat-toggle").click();
  await p.locator(".composer-surface.is-coordinator").waitFor();
}

function groupPosition(chat, selector) {
  return chat.evaluate((el, selector) => ({
    top: el.scrollTop,
    gap: el.scrollHeight - el.clientHeight - el.scrollTop,
    clearance: Math.min(el.getBoundingClientRect().bottom, el.closest(".term").querySelector(".composer").getBoundingClientRect().top)
      - el.querySelector(selector).getBoundingClientRect().bottom,
  }), selector);
}

async function expandGroup(toggle) {
  // 제품의 본문 크기 보정과 같은 크기 변경 통지를 기다린 뒤 위치를 읽는다.
  await toggle.evaluate(button => {
    const transcript = button.closest(".chat-transcript");
    const height = transcript.getBoundingClientRect().height;
    button.expandedLayout = new Promise(resolve => {
      const observer = new ResizeObserver(() => {
        if (button.getAttribute("aria-expanded") !== "true" || transcript.getBoundingClientRect().height <= height) return;
        observer.disconnect();
        resolve();
      });
      observer.observe(transcript);
    });
  });
  await toggle.click();
  await toggle.evaluate(button => button.expandedLayout);
}

async function checkGroupScroll(page, wheel) {
  await showCoordinator(page);
  const chat = page.getByTestId("chat");
  const toolGroups = chat.getByRole("button", { name: "명령 2개 실행", exact: true });
  const auto = chat.getByTestId("auto-lines-toggle");
  await auto.getByText("확인 안 함 2", { exact: false }).waitFor();
  await toolGroups.nth(1).waitFor();
  assert.equal(await chat.getByTestId("auto-line").count(), 0);
  await chat.press("End");

  const assertAtEnd = async (selector, label) => {
    const position = await groupPosition(chat, selector);
    assert.ok(Math.abs(position.gap) <= 1 && position.clearance > 0, `${label}: ${JSON.stringify(position)}`);
  };
  await expandGroup(toolGroups.last());
  await assertAtEnd(".chat-tool-group-list", "끝의 명령 묶음 펼침");
  await toolGroups.last().click();

  await chat.press("End");
  await expandGroup(auto);
  await assertAtEnd(".auto-lines-list", "자동 결정 펼침");

  await chat.press("Home");
  await page.getByTestId("chat-jump").waitFor();
  await domIs(page, "대화 시작으로 이동", () => document.querySelector('[data-testid="chat"]').scrollTop === 0);
  const before = await chat.evaluate(el => el.scrollTop);
  await expandGroup(toolGroups.first());
  const after = await chat.evaluate(el => el.scrollTop);
  assert.equal(after, before, "위쪽 명령 묶음을 펼쳐도 읽던 위치 유지");

  if (wheel) {
    await chat.hover({ position: { x: 4, y: 10 } });
    await page.mouse.wheel(0, await chat.evaluate(el => el.scrollHeight));
  } else {
    // 휴대폰 크기 WebKit은 Playwright 휠 입력을 받지 않는다. 브라우저의 스크롤 칸을 직접 굴린다.
    await chat.evaluate(el => { el.scrollTop = el.scrollHeight; });
  }
  await page.getByTestId("chat-jump").waitFor({ state: "hidden" });
  await assertAtEnd(".auto-lines-list", "수동으로 끝 이동");
}

function writeReport(body) {
  fs.writeFileSync(`${workDir}/report.md`, body);
}
export default async function () {
  let desktop, mirror, ids;
  const pages = [];
  try {
  await step("thread auto mode: 옛 프로젝트 auto mode 제거·할 일/thread 켜기·재시작 유지·턴 도중 inbox", async () => {
      aaa("project", "create", "demo");
      aaa("task", "add", "자동 진행 작업", "--note", "메모", "--repo", "작업 폴더");
      coord = aaa("project", "open", "demo", "--profile", "fake").pane.id;
      await waitOutput(coord, "auto-ready>");
      desktop = (await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 844 }, { serviceWorkers: "block" })).page;
      mirror = (await pairPage(browser, aaa("web", "pair").code, { width: 390, height: 844 }, { serviceWorkers: "block" })).page;
      pages.push(desktop, mirror);
      await showCoordinator(desktop);
      await showCoordinator(mirror);

      // 옛 프로젝트 coordinator auto mode UI·API는 없어졌다
      await desktop.locator('.term-head [data-testid="more"]').click();
      assert.equal(await desktop.getByTestId("auto-mode-menu").count(), 0);
      await desktop.keyboard.press("Escape");
      assert.ok((await call(desktop, { op: "auto_mode_set", project: "demo", on: true })).err);
      assert.ok((await call(desktop, { op: "auto_merge_set", project: "demo", target: "자동 진행 작업", on: true })).err);

      // 할 일에서 auto mode를 켜고 thread를 시작한다
      await desktop.getByTestId("activity-tasks").click();
      await desktop.locator(".task-row", { hasText: "자동 진행 작업" }).click();
      const sw = desktop.getByTestId("task-field-auto-mode").getByRole("switch", { name: "auto mode" });
      await sw.click();
      await until("할 일 auto mode on", () => aaa("task", "list").tasks.some(t => t.title === "자동 진행 작업" && t.auto_mode === true));
      await desktop.getByTestId("auto-mode-badge").first().waitFor();

      const started = aaa("thread", "start", "--from-task", "자동 진행 작업", "--link-task", "--machine", "labA", "--profile", "fake-worker");
      threadId = started.id;
      await until("thread brief 전달", () => aaa("thread", "show", "demo", threadId).brief === "delivered");
      const shown = aaa("thread", "show", "demo", threadId);
      workDir = shown.work_dir;
      assert.equal(shown.auto_mode, true);
      assert.match(fs.readFileSync(`${workDir}/brief.md`, "utf8"), /- auto mode: on\(/);

      // 사이드바 아이콘과 thread pane 머리줄 스위치 확인
      await desktop.locator("#sidebar-column").getByTestId("auto-mode-mark").first().waitFor();
      await shot(desktop, "100-sidebar-auto-mode-1280");

      // host 재시작 뒤에도 유지된다
      await stop("host"); start("host", "host");
      await until("host와 agent 재연결", () => aaa("machine", "list").machines.some(m => m.name === "labA" && m.connection === "connected"));
      assert.equal(aaa("thread", "show", "demo", threadId).auto_mode, true);
      const context = await run(["context"]);
      assert.equal(context.auto_mode, undefined);
      assert.equal(context.threads.find(t => t.id === threadId).auto_mode, true);
      assert.match(context.auto_mode_exceptions, /비밀값.*force push.*release/);

      // 턴 도중 도착한 inbox(t-1627): coordinator 도구 결과의 PostToolUse hook이 한 줄로 붙이고 같은 항목은 한 번만
      const db = new DatabaseSync(`${root}/s/host/host.db`);
      try {
        const item = { id: "hook-e2e", project: "demo", item_kind: "thread-state", subject: threadId, event: "new report", summary: "새 보고", body: "", done: false, seen: false, created_at_ms: Date.now(), done_at_ms: null };
        db.prepare("INSERT INTO inbox(id,project,kind,subject,event,done,created_at,data) VALUES(?,'demo','thread-state',?,'new report',0,?,?)").run(item.id, threadId, item.created_at_ms, JSON.stringify(item));
      } finally { db.close(); }
      const tool = { hook_event_name: "PostToolUse", session_id: hook.session_id, tool_name: "Bash", tool_input: { command: "ls" }, transcript_path: transcript };
      for (const n of [1, 2]) {
        fs.writeFileSync(`${root}/tool-${n}.sh`, `${quote(AA)} hook --agent claude ${quote(JSON.stringify(tool))} > ${quote(`${root}/tool-${n}.json`)}\nprintf 'auto-tool-${n}-done\\n'\n`);
        aaa("pane", "run", coord, `post-probe ${root}/tool-${n}.sh`); await waitOutput(coord, `auto-tool-${n}-done`);
      }
      assert.match(fs.readFileSync(`${root}/tool-1.json`, "utf8"), new RegExp(`\\[aaa inbox\\] ${threadId} new report`));
      assert.doesNotMatch(fs.readFileSync(`${root}/tool-2.json`, "utf8"), /aaa inbox\]/, "같은 항목은 다음 도구 결과에 다시 붙이지 않는다");
    });

  await step("thread auto mode: thread 질문 자동 답·예외 거부·post 기록·재결정·지우기", async () => {
      writeReport("[결정 필요] 질문 2개: 렌더 방식과 사용자 승인\n\n## Questions\n### 1. 글자 렌더 방식\n실측 결과를 비교해 고른다.\n- A Canvas (추천) — 기본안\n- B WebGL 유지 — 스크롤 보존\n### 2. [사람] 서비스 설치 승인\n사용자가 기기 변경을 정한다.\n- A 승인\n- B 보류\n");
      await until("thread 질문 수집", () => aaa("thread", "show", "demo", threadId).questions?.items?.length === 2);
      ids = aaa("thread", "show", "demo", threadId).questions.items.map(q => q.id);

      fs.writeFileSync(`${root}/auto-reason.txt`, "실측에서 WebGL 보정으로 거칠기가 사라졌고 스크롤 성능도 유지됐다.");
      const result = await run(["question", "answer", ids[0], "B", "--auto", "--reason-file", `${root}/auto-reason.txt`]);
      assert.deepEqual(result, { kind: "question_answered", id: ids[0], complete: false });
      const decisions = (await call(desktop, { op: "auto_decisions", project: "demo" })).ok.decisions;
      assert.equal(decisions[0].subject, threadId);
      assert.equal(decisions[0].choice, "B");
      assert.equal(decisions[0].decided_by, "coordinator(auto)");
      const denied = await run(["question", "answer", ids[1], "B", "--auto", "--reason-file", `${root}/auto-reason.txt`]);
      assert.match(JSON.stringify(denied), /사용자 전용/);

      fs.writeFileSync(`${root}/auto-note.json`, JSON.stringify({ thread: threadId, question: "다음 구현 순서", answer: "입력창부터", reason: "사용자 상태를 먼저 표시", action: "구현 순서를 정함", reversible: true }));
      assert.equal((await run(["post", "user", "--data", "--topic", "auto-decision", "--title", "구현 순서", "--body-file", `${root}/auto-note.json`])).state, "accepted");

      await checkGroupScroll(desktop, true);
      await shot(desktop, "100-chat-lines-1280");
      const safari = await webkit.launch({ headless: true });
      try {
        const phone = (await pairPage(safari, aaa("web", "pair").code, { width: 390, height: 844 }, { serviceWorkers: "block" })).page;
        await checkGroupScroll(phone, false);
      } finally { await safari.close(); }

      await desktop.evaluate(id => { location.hash = `question=${id}`; }, ids[0]);
      await desktop.getByTestId("auto-decision-card").waitFor();
      assert.match(await desktop.getByTestId("auto-decision-card").textContent(), /coordinator가 고름/);
      // 묶음 일부만 자동 답해 답 기록이 없어도 그때 보고 판과 보고 머리가 보인다(t-3114)
      const firstReport = aaa("thread", "show", "demo", threadId).report_id;
      assert.match(firstReport, /^r-\d{4}$/);
      await desktop.getByTestId("auto-decision-card").getByTestId("question-report-open").getByText(firstReport).waitFor();
      await desktop.getByTestId("auto-decision-report-head").getByText("[결정 필요] 질문 2개: 렌더 방식과 사용자 승인").waitFor();
      await desktop.getByRole("button", { name: "다른 답으로 다시 정하기" }).click();
      // 다시 정하는 동안에도 근거가 그대로 있다
      assert.ok(await desktop.getByTestId("auto-decision-report-head").isVisible());
      await desktop.getByLabel("새 답", { exact: true }).fill("A를 다시 검토해라");
      await desktop.getByRole("button", { name: "새 답 보내기" }).click();
      await desktop.getByText("다시 정한 답: A를 다시 검토해라 · coordinator에 전달함").waitFor();
      const record = (await call(desktop, { op: "asks" })).ok.auto_decisions.find(d => d.question.id === ids[0]);
      assert.equal(record.choice, "B");
      assert.equal(record.reviewed, true);
      assert.equal(record.reconsideration, "A를 다시 검토해라");

      // 기본 검수 카드 자동 답(t-3114): 카드에 그때 보고 첫 줄·첫 단락, 웹 보고서 열기, 기본 검수 표지, 본문 그림이 보인다
      fs.writeFileSync(`${root}/review-task.md`, "글자 렌더 시안\n");
      const review = aaa("thread", "start", "demo", "--title", "글자 렌더 시안", "--machine", "labA", "--profile", "fake-worker", "--kind", "dir", "--task-file", `${root}/review-task.md`);
      await until("검수 thread brief 전달", () => aaa("thread", "show", "demo", review.id).brief === "delivered");
      aaa("thread", "auto-mode", review.id, "on");
      const reviewDir = aaa("thread", "show", "demo", review.id).work_dir;
      fs.mkdirSync(`${reviewDir}/library`, { recursive: true });
      fs.writeFileSync(`${reviewDir}/library/index.html`, "<!doctype html><meta charset=utf-8><title>시안</title><h1>글자 렌더 시안</h1><p>Canvas와 WebGL 보정 비교</p>");
      fs.copyFileSync(`${root}/pic.png`, `${reviewDir}/library/compare.png`);
      fs.writeFileSync(`${reviewDir}/report.md`, "[검수 대기] 글자 렌더 시안을 WebGL 보정으로 만들었다\n\nWebGL 보정으로 거친 가장자리가 사라졌고 스크롤 60fps를 유지한다. [웹 보고서](library/index.html)에서 비교 그림을 본다.\n\n![비교 그림](library/compare.png)\n\n## Report\n- 남은 것 없음\n\n## 진행\n- [x] 시안\n\n## Next\n");
      await until("기본 검수 카드", () => aaa("thread", "show", "demo", review.id).questions?.review === true);
      const reviewShown = aaa("thread", "show", "demo", review.id);
      const reviewId = reviewShown.questions.items[0].id;
      fs.writeFileSync(`${root}/auto-review.txt`, "비교 그림에서 가장자리 개선을 확인했다.");
      assert.equal((await run(["question", "answer", reviewId, "A", "--auto", "--reason-file", `${root}/auto-review.txt`])).complete, true);
      const reviewDecision = (await call(desktop, { op: "asks" })).ok.auto_decisions.find(d => d.question.id === reviewId);
      assert.equal(reviewDecision.report_id, reviewShown.report_id);
      assert.equal(reviewDecision.title, "글자 렌더 시안");
      assert.equal(reviewDecision.review, true);
      assert.equal(await desktop.evaluate(async url => (await fetch(url)).status, `${reviewDecision.files_base}report.md`), 200);
      const head = "글자 렌더 시안을 WebGL 보정으로 만들었다";
      const checkCard = async (p, name) => {
        await p.evaluate(id => { location.hash = `question=${id}`; }, reviewId);
        const card = p.getByTestId("auto-decision-card");
        await card.getByTestId("auto-decision-report-head").getByText(head, { exact: false }).waitFor();
        await card.getByTestId("auto-decision-default-review").waitFor();
        await card.getByTestId("auto-decision-thread").getByText(`${review.id} · 글자 렌더 시안`).waitFor();
        // 기본 검수 카드 본문에 붙은 대표 그림이 사본에서 실제로 읽힌다
        await domIs(p, "검수 본문 그림 로드", () => [...document.querySelectorAll('[data-testid="auto-decision-card"] > .ask-markdown img')].some(i => i.complete && i.naturalWidth > 0));
        if (name) await shot(p, `100-auto-decision-review-${name}`);
        await card.getByTestId("question-report-open").getByText(reviewShown.report_id).click();
        await card.getByTestId("question-report-frame").waitFor();
        assert.equal(await card.getByTestId("question-report-frame").contentFrame().locator("h1").textContent(), "글자 렌더 시안");
        if (name) await shot(p, `100-auto-decision-report-open-${name}`);
        await card.getByTestId("auto-decision-report-toggle").click();
        await card.getByTestId("auto-decision-report-full").getByText("남은 것 없음").waitFor();
        // 다음 확인이 같은 카드를 닫힌 상태에서 시작하게 되돌린다
        await card.getByRole("button", { name: "미리보기 닫기" }).click();
        await card.getByTestId("auto-decision-report-toggle").click();
        await card.getByTestId("auto-decision-report-full").waitFor({ state: "detached" });
      };
      await checkCard(desktop, "1280");
      await checkCard(mirror, "390");
      // 새 보고가 와도 카드는 결정할 때의 보고를 보인다
      const nextReport = "[진행 중] 다음 단계로 스크롤 측정을 시작했다\n\n## 진행\n- [~] 측정\n\n## Next\n";
      fs.writeFileSync(`${reviewDir}/report.md`, nextReport);
      const nextHash = crypto.createHash("sha256").update(nextReport).digest("hex");
      await until("검수 thread 새 보고 수집", () => aaa("thread", "show", "demo", review.id).report_hash === nextHash);
      await checkCard(desktop, null);

      // 착지 창 같은 coordinator 자체 결정(t-3168): 질문·자세히·고른 답·까닭이 카드 위에, 그때 thread 보고 사본이 그 아래에 보인다.
      // 그 thread의 옛 웹 보고서(index.html)가 아니라 결정할 때의 report.md 첫 줄이다. 새 보고가 와도 그대로다.
      const landingReport = "[병합 준비됨] 글자 렌더 WebGL 보정 후보 1a2b3c4d\n\n후보 1a2b3c4d는 main 5e6f7a8b 위 3커밋이다. 웹 유닛·E2E와 세 OS lint를 통과했다.\n\n## 진행\n- [x] 구현\n\n## Next\n착지 창을 받는다\n";
      fs.writeFileSync(`${reviewDir}/report.md`, landingReport);
      const landingHash = crypto.createHash("sha256").update(landingReport).digest("hex");
      await until("착지 후보 보고 수집", () => aaa("thread", "show", "demo", review.id).report_hash === landingHash);
      const landingVersion = aaa("thread", "show", "demo", review.id).report_id;
      const note = (question, extra = {}) => {
        fs.writeFileSync(`${root}/auto-landing.json`, JSON.stringify({ thread: review.id, question, answer: "착지 창 발급(main만)", reason: "사용자 q-0001 1A 범위. 시험 건너뛰기·사라진 함수 없음을 확인했다.", action: "착지 창 메시지 전송", reversible: true, ...extra }));
        return run(["post", "user", "--data", "--topic", "auto-decision", "--title", question, "--body-file", `${root}/auto-landing.json`]);
      };
      const landingQuestion = "글자 렌더 후보 1a2b3c4d를 main에 착지할까";
      assert.equal((await note(landingQuestion, { detail: "- 후보 `1a2b3c4d`, 기준 main `5e6f7a8b`, 3커밋\n- 고를 수 있던 안: 착지 창 발급 · 보류" })).state, "accepted");
      assert.equal((await note("옛 꼴 착지 결정")).state, "accepted");
      const landing = (await call(desktop, { op: "asks" })).ok.auto_decisions.find(d => d.question.text === landingQuestion);
      assert.equal(landing.report_id, landingVersion);
      assert.match(landing.question.body, /기준 main `5e6f7a8b`/);
      assert.equal(await desktop.evaluate(async url => (await fetch(url)).text(), `${landing.files_base}report.md`), landingReport);
      // 사본 없이 저장한 옛 결정(t-3168 이전): 원장의 files_base를 비우고 사본을 지워도 읽을 때 그 판의 보고를 다시 떠 둔다
      const old = (await call(desktop, { op: "asks" })).ok.auto_decisions.find(d => d.question.text === "옛 꼴 착지 결정");
      const ledger = new DatabaseSync(`${root}/s/host/host.db`);
      try {
        const doc = JSON.parse(ledger.prepare("SELECT value FROM meta WHERE key='auto-mode:demo'").get().value);
        for (const d of doc.decisions) if (d.id === old.id) d.files_base = null;
        ledger.prepare("UPDATE meta SET value=? WHERE key='auto-mode:demo'").run(JSON.stringify(doc));
      } finally { ledger.close(); }
      fs.rmSync(`${root}/projects/demo/asks/${old.id}`, { recursive: true });
      const refilled = (await call(desktop, { op: "asks" })).ok.auto_decisions.find(d => d.id === old.id);
      assert.equal(refilled.files_base, landing.files_base.replace(landing.id, old.id));
      assert.equal(fs.readFileSync(`${root}/projects/demo/asks/${old.id}/report.md`, "utf8"), landingReport);
      fs.writeFileSync(`${reviewDir}/report.md`, nextReport.replace("스크롤", "착지 뒤"));
      await until("착지 뒤 새 보고 수집", () => aaa("thread", "show", "demo", review.id).report_hash !== landingHash);
      const checkLanding = async (p, name) => {
        await p.evaluate(id => { location.hash = `ask=a:${id}`; }, landing.id);
        const card = p.getByTestId("auto-decision-card");
        await card.getByRole("heading", { name: landingQuestion }).waitFor();
        await card.getByText("고를 수 있던 안: 착지 창 발급 · 보류").waitFor();
        await card.getByTestId("auto-decision-answer").getByText("착지 창 발급(main만)").waitFor();
        await card.getByTestId("auto-decision-report-head").getByText("[병합 준비됨] 글자 렌더 WebGL 보정 후보 1a2b3c4d").waitFor();
        // 질문·답이 근거 보고보다 위에 있다
        assert.ok(await card.evaluate(c => c.querySelector("h3").getBoundingClientRect().top < c.querySelector('[data-testid="auto-decision-report"]').getBoundingClientRect().top));
        if (name) await shot(p, `100-auto-decision-landing-${name}`);
      };
      await checkLanding(desktop, "1280");
      await checkLanding(mirror, "390");
      const iphone = await webkit.launch({ headless: true });
      try {
        await checkLanding((await pairPage(iphone, aaa("web", "pair").code, { width: 390, height: 844 }, { serviceWorkers: "block" })).page, "390-webkit");
      } finally { await iphone.close(); }

      // 끄면 자동 답 거부, 이전 기록은 보존
      aaa("thread", "auto-mode", threadId, "off");
      assert.equal(aaa("thread", "show", "demo", threadId).auto_mode ?? false, false);
      assert.equal((await call(desktop, { op: "asks" })).ok.auto_decisions.length, 5);

      // 모두 지우기가 두 기기에서 함께 빠진다
      await desktop.getByTestId("asks-auto-forget-all").click();
      await desktop.getByRole("alertdialog").getByRole("button", { name: "모두 지우기", exact: true }).click();
      await domIs(desktop, "자동으로 정한 것 0개", () => document.querySelector('[data-testid="asks-auto-count"]')?.textContent === "0");
      await mirror.getByTestId("auto-lines").waitFor({ state: "detached" });

      // Reader 거부
      const reader = (await pairPage(browser, aaa("web", "pair", "--reader").code, { width: 390, height: 844 }, { serviceWorkers: "block" })).page;
      pages.push(reader);
      assert.ok((await call(reader, { op: "thread_auto_mode_set", project: "demo", target: threadId, on: true })).err);
      assert.ok((await call(reader, { op: "auto_decision_forget", project: "demo", ids: [], all: true })).err);
      for (const p of pages) await p.context().close();
    });
  } catch (e) {
    for (const p of pages) await p.context().close().catch(() => {});
    throw e;
  }
}
