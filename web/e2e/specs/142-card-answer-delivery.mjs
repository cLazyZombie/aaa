// 실제 host·agent·PTY에서 사용량 대기 중 쓴 바이트와 재개 후 제출을 함께 본다.
import { screenModule, setScreen } from "../lib/fixture-screen.cjs";
import assert from "node:assert/strict";
import fs from "node:fs";
import { createHash } from "node:crypto";
import { aaa, browser, domIs, pairPage, root, step, until, waitOutput, webkit } from "../lib/harness.mjs";

const fixture = `${root}/limit-claude.cjs`;
const config = `${root}/c/host.toml`;
fs.writeFileSync(config, fs.readFileSync(config, "utf8")
  .replace('allow_profiles = ["fake"]', 'allow_profiles = ["fake", "limit-test"]')
  + `\n[profiles.limit-test]\nagent = "claude"\ncommand = [${JSON.stringify(process.execPath)}, "${fixture}"]\n`);
const task = `${root}/limit-task.md`;
fs.writeFileSync(task, "카드 답 시험\n");
fs.writeFileSync(fixture, String.raw`
const fs = require("node:fs");
const dir = __dirname + "/" + process.env.AAA_THREAD;
fs.mkdirSync(dir);
const { listen, draw } = require(${JSON.stringify(screenModule)});
const rule = "────────────────";
let draft = "";
let seen = false;
let limited = false;
listen(dir, {
  prompt() {
    limited = false;
    return draw(rule, "❯ ", rule, "? for shortcuts");
  },
  limit() {
    limited = true;
    return draw("You've hit your limit · resets 12:30pm", "❯ Wait here, then continue automatically at 12:30pm",
      "  Stop", "Enter to select · Esc to cancel");
  },
});
process.stdin.setRawMode(true);
process.stdin.on("data", bytes => {
  const text = bytes.toString("utf8");
  if (limited) fs.appendFileSync(dir + "/blocked", bytes);
  for (const chunk of text.split(/(\r)/)) {
    if (!chunk) continue;
    if (chunk === "\r") {
      if (seen) fs.appendFileSync(dir + "/answers", JSON.stringify(draft) + "\n");
      seen = true;
      draft = "";
      process.stdout.write(draw("✻ Working… (1s · esc to interrupt)"));
    } else {
      draft += chunk;
      process.stdout.write(draw(rule, "❯ 입력 확인 중", rule, "? for shortcuts"));
    }
  }
});
`);

async function answerInPane(engine, width, omitBeforeResume = false) {
  const t = aaa("thread", "start", "demo", "--title", "한도 대기", "--machine", "labA",
    "--profile", "limit-test", "--kind", "dir", "--task-file", task);
  const dir = `${root}/${t.id}`;
  await until("brief 전달", () => aaa("thread", "show", t.id).brief === "delivered");
  const report = "[결정 필요] 진행\n\n## Questions\n### 1. 자리를 유지할까\n- A 유지\n- B 바꿈\n";
  fs.writeFileSync(`${t.work_dir}/report.md`, report);
  // brief가 전달된 뒤 실제 PTY 자식이 Enter까지 처리해야 다음 화면을 덮어쓰지 않는다.
  await waitOutput(t.pane, "Working");
  await setScreen(dir, "limit");
  await waitOutput(t.pane, "Wait here, then continue automatically");
  const saveReport = async (body) => {
    const hash = createHash("sha256").update(body).digest("hex");
    fs.writeFileSync(`${t.work_dir}/report.md`, body);
    return until("새 보고 회수", () => {
      const view = aaa("thread", "show", t.id);
      return view.report_hash === hash && view;
    });
  };
  const hash = createHash("sha256").update(report).digest("hex");
  const question = await until("질문 수집", () => {
    const view = aaa("thread", "show", t.id);
    return view.report_hash === hash && view.questions?.items[0];
  });
  const originalReport = aaa("thread", "show", t.id).report_id;
  const linkedTitle = `기존 질문 aaa:question/${question.id}`;
  const linkedBody = `${dir}/linked.md`;
  fs.writeFileSync(linkedBody, "기존 카드에서 답한다\n");
  const post = aaa("post", "demo", "user", "--request", "--needs-user", "--topic", "user-action", "--title", linkedTitle, "--body-file", linkedBody);
  assert.equal(post.state, "accepted");
  const linked = () => aaa("inbox", "list", "demo", "--all", "--peek").items
    .find(i => i.event === "post request for user" && i.id.endsWith(`-post-${post.id}`));
  const initialLink = linked();
  assert.ok(initialLink?.summary.includes(question.id) && initialLink.summary.includes(`aaa:question/${t.id}`));
  const answer = `보고의 질문에 대한 사용자 답(1A)\n1A. ${question.id} 자리를 유지할까 — 유지`;
  const { page, errors } = await pairPage(engine, aaa("web", "pair").code, { width, height: 844 }, { hash: `#question=${question.id}` });
  const notice = () => aaa("inbox", "list", "demo", "--all", "--peek").items
    .find(i => i.subject === t.id && ["question answer waiting", "question answered"].includes(i.event));
  try {
    const card = page.getByTestId(`thread-ask-${t.id}`);
    await card.getByTestId("thread-ask-pick-1A").click();
    await card.getByTestId("thread-ask-send").click();
    const done = page.getByTestId("ask-done-card");
    await domIs(page, "카드 전달 대기", () => {
      const card = document.querySelector('[data-testid="ask-done-card"][data-delivery="waiting"]');
      return card?.textContent.includes("전달 대기 1A");
    });
    const waiting = await until("inbox 전달 대기", () => {
      const item = notice();
      return item?.event === "question answer waiting" && item;
    });
    assert.match(waiting.summary, /카드 답 전달 대기/);
    assert.equal(waiting.body, answer);
    assert.equal(linked().done, false);
    assert.equal(fs.existsSync(`${dir}/blocked`), false);
    assert.equal(fs.existsSync(`${dir}/answers`), false);
    await page.evaluate(id => { location.hash = `question=${id}`; }, question.id);
    await page.reload();
    await domIs(page, "질문 ID로 전달 대기 카드 다시 열기", () => {
      const card = document.querySelector('[data-testid="ask-done-card"][data-delivery="waiting"]');
      return card?.textContent.includes("전달 대기 1A");
    });
    const allQuestionIds = () => aaa("question", "list", "--all").questions
      .filter(q => q.thread === t.id).map(q => q.id);
    const repeated = await saveReport(report.replace("진행", "앞서 온 지시 처리"));
    assert.equal(repeated.questions.items[0].id, question.id);
    assert.equal(repeated.questions.answer.delivery, "waiting");
    const omitted = await saveReport("[진행 중] 작업 갱신\n");
    assert.equal(omitted.questions, undefined);
    const again = await saveReport(report.replace("진행", "뒤이어 온 알림 처리"));
    assert.equal(again.questions.items[0].id, question.id);
    assert.deepEqual(again.questions.answer, repeated.questions.answer);
    assert.deepEqual(allQuestionIds(), [question.id]);
    assert.ok(!aaa("inbox", "list", "demo", "--all", "--peek").items
      .some(i => i.subject === t.id && i.event === "report drops an unanswered question"));
    assert.equal(notice().id, waiting.id);
    assert.equal(fs.existsSync(`${dir}/blocked`), false);
    if (omitBeforeResume) {
      const latest = await saveReport("[진행 중] 질문을 뺀 채 재개 대기\n");
      assert.equal(latest.questions, undefined);
    }
    await setScreen(dir, "prompt");
    await until("pane 재개 감지", () => aaa("thread", "show", t.id).agent?.activity === "idle"
      || notice()?.event === "question answered");
    if (notice()?.event === "question answer waiting") aaa("ticker", "tick");
    const accepted = await until("같은 inbox 항목이 수락으로 전환", () => {
      const item = notice();
      return item?.id === waiting.id && item.event === "question answered" && item;
    });
    assert.match(accepted.summary, /카드 답 전달됨/);
    assert.deepEqual(fs.readFileSync(`${dir}/answers`, "utf8").trimEnd().split("\n").map(JSON.parse), [answer]);
    const archived = await until("원래 보고의 답 보관", async () => {
      const { ok } = await page.evaluate(async () => (await fetch("/api/v1/call", {
        method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ op: "asks" }),
      })).json());
      return ok.done.find(r => r.subject === t.id && r.items.some(q => q.id === question.id));
    });
    assert.equal(archived.report_id, originalReport);
    await until("연결 알림 종료", () => linked()?.done === true);
    const delivered = await saveReport(report.replace("진행", "답 전달 뒤 갱신"));
    assert.equal(delivered.questions.items[0].id, question.id);
    assert.deepEqual(delivered.questions.answer.picks, [0]);
    await domIs(page, "재개 이후 카드 답함", () => {
      const card = document.querySelector('[data-testid="ask-done-card"]:not([data-delivery])');
      return card?.textContent.includes("답함 1A");
    });
    assert.equal(await done.count(), 1);
    const changed = await saveReport(report.replace("- B 바꿈", "- B 가운데로 이동"));
    assert.notEqual(changed.questions.items[0].id, question.id);
    assert.equal(changed.questions.answer, null);
    assert.deepEqual(errors, []);
  } finally {
    await page.context().close();
  }
}

export default async function () {
  await step("한도 대기 카드 답을 재개 후 한 번만 받는다 — Chromium", async () => {
    if (!aaa("project", "list").projects.some(p => p.name === "demo")) aaa("project", "create", "demo");
    await answerInPane(browser, 1280);
  });
  await step("한도 대기 카드 답을 재개 후 한 번만 받는다 — WebKit", async () => {
    const wk = await webkit.launch();
    try { await answerInPane(wk, 390, true); } finally { await wk.close(); }
  });
}
