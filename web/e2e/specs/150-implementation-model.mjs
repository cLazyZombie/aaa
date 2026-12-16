// 로그인한 웹 답에서만 받은 모델을 재개와 할 일 한 건에 적용한다.
import { screenModule, setScreen } from "../lib/fixture-screen.cjs";
import assert from "node:assert/strict";
import fs from "node:fs";
import { createHash } from "node:crypto";
import { AA, aaa, browser, domIs, pairPage, root, shot, step, until, waitOutput, webkit } from "../lib/harness.mjs";

const fixture = `${root}/implementation-claude.cjs`;
const config = `${root}/c/host.toml`;
const taskFile = `${root}/implementation-task.md`;
fs.writeFileSync(taskFile, "구현 결정 카드 시험\n");
fs.writeFileSync(config, fs.readFileSync(config, "utf8")
  .replace('allow_profiles = ["fake"]', 'allow_profiles = ["fake", "decision-a", "decision-b"]')
  + ["a", "b"].map(model => `\n[profiles.decision-${model}]\nagent = "claude"\nmodel = "model-${model}"\ncommand = [${JSON.stringify(process.execPath)}, "${fixture}"]\n`).join(""));
fs.writeFileSync(fixture, String.raw`
const fs = require("node:fs");
const { execFileSync } = require("node:child_process");
const dir = __dirname + "/" + process.env.AAA_THREAD;
const { listen, draw } = require(${JSON.stringify(screenModule)});
const rule = "────────────────";
const value = flag => process.argv[process.argv.indexOf(flag) + 1];
const model = value("--model");
const resume = process.argv.includes("--resume") ? value("--resume") : null;
const session = resume ?? value("--session-id");
const records = __dirname + "/claude/projects/implementation";
const transcript = records + "/" + process.env.AAA_SESSION_ID + ".jsonl";
fs.mkdirSync(dir, { recursive: true });
fs.mkdirSync(records, { recursive: true });
if (!resume) fs.writeFileSync(transcript, "");
execFileSync(${JSON.stringify(AA)}, ["hook", "--agent", "claude", JSON.stringify({
  hook_event_name: "SessionStart", source: resume ? "resume" : "startup", session_id: session, transcript_path: transcript,
})], { stdio: "ignore" });
fs.appendFileSync(dir + "/launches", JSON.stringify({ model, resume, session, transcript }) + "\n");
let draft = "";
const prompt = () => draw(rule, "❯ ", rule, "? for shortcuts");
const typed = () => draw(rule, "❯ 남은 초안", rule, "? for shortcuts");
const working = () => draw("✻ Working… (1s · esc to interrupt)");
process.stdin.setRawMode(true);
process.stdin.on("data", bytes => {
  for (const chunk of bytes.toString("utf8").split(/(\r)/)) {
    if (!chunk) continue;
    if (chunk === "\r") {
      fs.appendFileSync(dir + "/inputs", JSON.stringify({ model, draft }) + "\n");
      fs.appendFileSync(transcript, JSON.stringify({ type: "user", message: { role: "user", content: draft } }) + "\n");
      draft = "";
      process.stdout.write(working());
    } else {
      draft += chunk;
      process.stdout.write(draw(rule, "❯ 입력 확인 중", rule, "? for shortcuts"));
    }
  }
});
if (resume) process.stdout.write(prompt());
else listen(dir, { prompt, working, typed });
`);

const show = (thread) => aaa("thread", "show", "demo", thread);
const rows = (file) => fs.readFileSync(file, "utf8").trimEnd().split("\n").map(JSON.parse);
const quote = (text) => `'${text.replaceAll("'", "'\\''")}'`;

async function decisionCard(title, engine, width, {
  status = "결정 필요", secondChoice = "할 일로 만들기",
} = {}) {
  const thread = aaa("thread", "start", "demo", "--title", title, "--machine", "labA",
    "--profile", "decision-a", "--kind", "dir", "--task-file", taskFile);
  const log = `${root}/${thread.id}`;
  await until("brief 전달", () => show(thread.id).brief === "delivered");
  // brief가 전달된 뒤 실제 PTY 자식이 Enter까지 처리해야 다음 화면을 덮어쓰지 않는다.
  await waitOutput(thread.pane, "Working");
  await setScreen(log, "prompt");
  const report = `[${status}] ${title}\n\n## Questions\n### 1. ${title}\n- A 지금 구현 (추천) — 시안을 적용한다\n- B ${secondChoice}\n- C 폐기\n`;
  const hash = createHash("sha256").update(report).digest("hex");
  fs.writeFileSync(`${thread.work_dir}/report.md`, report);
  const view = await until("질문 수집과 빈 입력창", () => {
    const v = show(thread.id);
    return v.report_hash === hash && v.agent?.activity === "idle" && v.questions?.items[0]?.id && v;
  });
  const question = view.questions.items[0].id;
  const { page, errors } = await pairPage(engine, aaa("web", "pair").code, { width, height: 844 }, { hash: `#question=${question}` });
  const card = page.getByTestId(`thread-ask-${thread.id}`);
  return { page, errors, card, thread, log, question, hash, picker: card.getByTestId("ask-implementation-profile") };
}

async function send(page, card) {
  const matched = page.waitForRequest(request => request.url().endsWith("/api/v1/call")
    && request.postDataJSON()?.op === "thread_answer");
  const [request] = await Promise.all([matched, card.getByTestId("thread-ask-send").click()]);
  const response = await request.response();
  assert.ok(response, request.failure()?.errorText ?? "카드 답 응답이 없다");
  return response.json();
}

async function rawAnswer(page, request) {
  return page.evaluate(body => fetch("/api/v1/call", {
    method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body),
  }).then(response => response.json()), request);
}

async function releaseTranscript(page, thread, log, sent) {
  assert.equal(sent.ok?.questions?.answer?.delivery, "waiting", JSON.stringify(sent));
  await domIs(page, "대화 기록 준비 전 전달 대기", () =>
    document.querySelector('[data-testid="ask-done-card"][data-delivery="waiting"]')?.textContent.includes("전달 대기"));
  const notice = () => aaa("inbox", "list", "demo", "--all", "--peek").items
    .find(i => i.subject === thread.id && ["question answer waiting", "question answered"].includes(i.event));
  const waiting = notice();
  assert.equal(waiting?.event, "question answer waiting");
  const record = await until("새 모델 실행 기록", () =>
    rows(`${log}/launches`).find(r => r.model === "model-b")?.transcript);
  aaa("ticker", "tick");
  assert.equal(rows(`${log}/inputs`).some(r => r.model === "model-b"), false);
  fs.writeFileSync(record, "");
  aaa("ticker", "tick");
  await until("새 기록에 수락을 확인해 알림 갱신", () => {
    const delivered = notice();
    return delivered?.id === waiting.id && delivered.event === "question answered";
  });
}

export default async function () {
  aaa("project", "create", "demo");
  // 이 시험은 4개 단계에서 각 1개(합계 4개) thread를 labA에 띄워 구현 모델 선택·전달을 검증한다.
  aaa("machine", "max-threads", "labA", "4");
  await step("지금 구현 · 같은 대화 재개 뒤 선택한 모델에서 답을 한 번 받는다", async () => {
    const { page, errors, card, thread, log, question, hash, picker } =
      await decisionCard("지금 구현할까요?", browser, 1120);
    try {
      await card.getByTestId("thread-ask-pick-1A").click();
      assert.equal(await picker.inputValue(), "decision-a");
      await picker.locator('option[value="decision-b"]').waitFor({ state: "attached" });
      assert.equal(await picker.locator('option[value="fake"]').count(), 0);
      await picker.selectOption("decision-b");
      await shot(page, "150-desktop-model");
      const request = { op: "thread_answer", project: "demo", thread: thread.id, report_hash: hash,
        picks: [0], text: null, implementation_model: { question, profile: "decision-b" } };
      const stale = await rawAnswer(page, { ...request, report_hash: "old-report" });
      assert.equal(stale.err?.code, "bad_request");
      const reader = await pairPage(browser, aaa("web", "pair", "--reader").code, { width: 1120, height: 844 });
      try {
        const denied = await rawAnswer(reader.page, request);
        assert.equal(denied.err?.code, "forbidden");
      } finally { await reader.page.context().close(); }
      await setScreen(log, "working");
      await waitOutput(thread.pane, "Working");
      await until("작업 중 상태", () => show(thread.id).agent?.activity === "working");
      const sent = await send(page, card);
      assert.equal(sent.ok?.questions?.answer?.delivery, "waiting", JSON.stringify(sent));
      assert.equal(sent.ok.questions.answer.implementation_model.profile, "decision-b");
      await domIs(page, "작업 중 고른 모델과 전달 대기", () => {
        const answer = document.querySelector('[data-testid="ask-done-card"][data-delivery="waiting"]');
        return answer?.textContent.includes("전달 대기") && answer.querySelector('[data-testid="ask-done-model"]')?.textContent.includes("decision-b");
      });
      const duplicate = await rawAnswer(page, request);
      assert.match(duplicate.err?.message, /이미 답함/);
      aaa("ticker", "tick");
      assert.equal(show(thread.id).pane, thread.pane);
      assert.equal(rows(`${log}/launches`).length, 1);
      const reportPath = `${thread.work_dir}/report.md`;
      const updated = fs.readFileSync(reportPath, "utf8") + "\n## 진행\n- [~] 다른 지시 처리\n";
      fs.writeFileSync(reportPath, updated);
      const updatedHash = createHash("sha256").update(updated).digest("hex");
      await until("진행만 바뀐 보고에 같은 답 유지", () => {
        const view = show(thread.id);
        return view.report_hash === updatedHash && view.questions?.answer?.delivery === "waiting";
      });
      await setScreen(log, "typed");
      await waitOutput(thread.pane, "남은 초안");
      aaa("ticker", "tick");
      assert.equal(show(thread.id).profile, "decision-a");
      assert.equal(rows(`${log}/inputs`).some(r => r.draft.includes(question)), false);
      await setScreen(log, "prompt");
      aaa("ticker", "tick");
      await releaseTranscript(page, thread, log, sent);
      await until("새 모델에 입력", () => rows(`${log}/inputs`).some(r => r.model === "model-b" && r.draft.includes(question)));
      const changed = show(thread.id);
      assert.notEqual(changed.pane, thread.pane);
      assert.equal(changed.profile, "decision-b");
      assert.equal(changed.cwd, thread.cwd);
      assert.equal(changed.profile_changes.length, 1);
      assert.match(changed.profile_changes[0].user_request, new RegExp(question));
      assert.ok(changed.profile_changes[0].user_request.includes(hash));
      const [first, second] = rows(`${log}/launches`);
      assert.equal(second.resume, first.session);
      const answers = rows(`${log}/inputs`).filter(r => r.draft.includes(question));
      assert.equal(answers.length, 1);
      assert.equal(answers[0].model, "model-b");
      await domIs(page, "답 기록의 모델", () => document.querySelector('[data-testid="ask-done-model"]')?.textContent.includes("decision-b"));
      assert.deepEqual(errors, []);
    } finally { await page.context().close(); }
  });

  await step("대기 중 다른 질문이 오면 이전 답과 모델 전환을 보류한다", async () => {
    const { page, errors, card, thread, log, question, picker } =
      await decisionCard("기존 시안 구현", browser, 1120);
    try {
      await card.getByTestId("thread-ask-pick-1A").click();
      await picker.selectOption("decision-b");
      await setScreen(log, "working");
      await until("기존 모델 작업 중", () => show(thread.id).agent?.activity === "working");
      const sent = await send(page, card);
      assert.equal(sent.ok?.questions?.answer?.delivery, "waiting", JSON.stringify(sent));
      const replacement = "[결정 필요] 새 질문\n\n## Questions\n### 1. 바뀐 시안 구현\n- A 지금 구현\n- B 보류\n";
      fs.writeFileSync(`${thread.work_dir}/report.md`, replacement);
      const hash = createHash("sha256").update(replacement).digest("hex");
      await until("질문 교체", () => show(thread.id).report_hash === hash);
      await setScreen(log, "prompt");
      await until("원래 세션 응답 완료", () => show(thread.id).agent?.activity === "idle");
      aaa("ticker", "tick");
      const latest = show(thread.id);
      assert.notEqual(latest.questions.items[0].id, question);
      assert.equal(latest.questions.answer, null);
      assert.equal(latest.pane, thread.pane);
      assert.equal(rows(`${log}/launches`).length, 1);
      assert.equal(rows(`${log}/inputs`).some(r => r.draft.includes(question)), false);
      assert.ok(aaa("inbox", "list", "demo", "--all", "--peek").items
        .some(i => i.subject === thread.id && i.event === "question answer held"));
      assert.deepEqual(errors, []);
    } finally { await page.context().close(); }
  });

  await step("시안 검수 · B가 다듬기여도 데스크톱 WebKit에서 구현 모델을 고른다", async () => {
    const wk = await webkit.launch();
    try {
      const { page, errors, card, thread, log, question, hash, picker } =
        await decisionCard("등불 시안 확정", wk, 1120, { status: "검수 대기", secondChoice: "형태·비율 다듬기" });
      try {
        await card.getByTestId("thread-ask-pick-1A").click();
        assert.equal(await picker.count(), 1, "지금 구현 선택에 모델 선택기가 있어야 한다");
        assert.equal(await picker.inputValue(), "decision-a");
        await picker.selectOption("decision-b");
        await shot(page, "150-review-implementation-model");
        await card.getByTestId("thread-ask-pick-1B").click();
        assert.equal(await picker.count(), 0);
        const refused = await rawAnswer(page, { op: "thread_answer", project: "demo", thread: thread.id,
          report_hash: hash, picks: [1], text: null, implementation_model: { question, profile: "decision-b" } });
        assert.equal(refused.err?.code, "bad_request");
        assert.match(refused.err.message, /모델을 적용할 선택지/);
        await card.getByTestId("thread-ask-pick-1C").click();
        assert.equal(await picker.count(), 0);
        await card.getByTestId("thread-ask-pick-1A").click();
        assert.equal(await picker.inputValue(), "decision-b");
        const sent = await send(page, card);
        await releaseTranscript(page, thread, log, sent);
        await until("새 모델에 구현 답 전달", () => rows(`${log}/inputs`).some(r => r.model === "model-b" && r.draft.includes(question)));
        await domIs(page, "답 기록의 모델", () => document.querySelector('[data-testid="ask-done-model"]')?.textContent.includes("decision-b"));
        assert.deepEqual(errors, []);
      } finally { await page.context().close(); }
    } finally { await wk.close(); }
  });

  await step("할 일로 만들기 · 휴대폰에서 고른 모델을 새 할 일 한 건에 쓴다", async () => {
    const wk = await webkit.launch();
    try {
      const { page, errors, card, thread, log, question, picker } =
        await decisionCard("할 일을 만들까요?", wk, 390);
      await card.getByTestId("thread-ask-pick-1B").click();
      await picker.locator('option[value="decision-b"]').waitFor({ state: "attached" });
      assert.equal(await picker.inputValue(), "decision-a");
      await picker.selectOption("decision-b");
      await card.getByTestId("thread-ask-pick-1C").click();
      assert.equal(await picker.count(), 0);
      assert.throws(() => aaa("task", "add", "글로 모델을 고른 척", "--from-question", question), /웹에서/);
      await card.getByTestId("thread-ask-pick-1B").click();
      assert.equal(await picker.inputValue(), "decision-b");
      await shot(page, "150-phone-model");
      const sent = await send(page, card);
      assert.equal(sent.ok?.kind, "thread", JSON.stringify(sent));
      assert.equal(rows(`${log}/launches`).length, 1);
      assert.equal(show(thread.id).profile, "decision-a");
      const coordinator = aaa("project", "open", "demo", "--profile", "fake").pane.id;
      await waitOutput(coordinator, "fake>");
      const script = `${root}/add-from-question.sh`;
      const add = [AA, "task", "add", "선택한 후속 작업", "--from-question", question, "--repo", "작업 폴더"].map(quote).join(" ");
      fs.writeFileSync(script, `${add}\nprintf 'card-task-exit=%s\\n' "$?"\n`);
      aaa("pane", "run", coordinator, `post-probe ${script}`);
      await waitOutput(coordinator, "card-task-exit=0", "recent");
      assert.equal(aaa("task", "list").tasks.find(t => t.title === "선택한 후속 작업").profile, "decision-b");
      assert.throws(() => aaa("task", "add", "중복 후속", "--from-question", question), /등록 기록/);
      assert.equal(aaa("task", "list").tasks.some(t => t.title === "중복 후속"), false);
      await domIs(page, "답 기록의 모델", () => document.querySelector('[data-testid="ask-done-model"]')?.textContent.includes("decision-b"));
      assert.deepEqual(errors, []);
      await page.context().close();
    } finally { await wk.close(); }
  });
}
