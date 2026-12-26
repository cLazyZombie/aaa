// 필요: 빨간 점은 사용자가 나설 일이 실제로 열려 있을 때만 나온다(t-3299). 그 까닭은 agent의 말이 아니라 host가 아는 카드·요청·보고로
// 정한다(plan §8.578). 실제 host의 요청·답·보고로 목록·빠른 찾기·휴대폰의 색을 본다.
import assert from "node:assert/strict";
import fs from "node:fs";
import { createHash } from "node:crypto";
import { root, AA, aaa, until, step, browser, webkit, pairPage, inList, shot, waitOutput, coordinatorPost, drawerSettled, finishFixtureFollowups } from "../lib/harness.mjs";

let coord = null;

async function report(t, body) {
  fs.writeFileSync(`${t.work_dir}/report.md`, body);
  const hash = createHash("sha256").update(body).digest("hex");
  await until("보고 수집", () => aaa("thread", "show", t.id).report_hash === hash);
}
const tone = (row, t) => row.locator(`.state-cell[data-tone="${t}"]`).waitFor({ state: "attached" });

export default async function () {
  let desk, wk, phone;
  try {
  await step("준비: coordinator와 두 화면", async () => {
    aaa("project", "create", "demo");
    coord = aaa("project", "open", "demo", "--profile", "fake").pane.id;
    await waitOutput(coord, "fake>");
    desk = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 }, { hash: `#pane=${coord}` });
    wk = await webkit.launch();
    phone = await pairPage(wk, aaa("web", "pair").code, { width: 390, height: 844 }, { hash: `#pane=${coord}` });
    await phone.page.locator(".view [data-testid='drawer-toggle']").click();
    await drawerSettled(phone.page);
  });
  // 가짜 coordinator는 화면으로 상태를 알 수 없다: 시작 hook으로 agent가 있음을 알린다
  fs.writeFileSync(`${root}/dot-start.sh`, `"${AA}" hook --agent claude '{"hook_event_name":"SessionStart","source":"startup","session_id":"5d1c0b2a-6e4f-4a8b-9c3d-2e1f0a9b8c7d"}'\n`);
  aaa("pane", "run", coord, `post-probe ${root}/dot-start.sh`);
  const rows = () => [desk, phone].map((x) => x.page.locator(".is-coordinator"));
  const both = (t) => Promise.all(rows().map((row) => tone(row, t)));
  const header = (t) => tone(desk.page.locator(`section.term[data-pane="${coord}"] .agent-chip`), t);

  await step("열린 요청 없이 쉬면 초록", async () => {
    await both("rest");
    await header("rest");
    await shot(desk.page, "coordinator-dot-1-rest");
    await shot(phone.page, "coordinator-dot-1-rest-phone");
  });
  await step("질문을 올리면 빨강, 빠른 찾기도 같다", async () => {
    await coordinatorPost({ request: true, title: "로그인 단추 자리", body: "## Questions\n### 1. 로그인 단추 자리\n- A 오른쪽 아래 (추천) — 지금과 같음\n- B 가운데 — 누르기 쉬움\n" });
    await both("need");
    await header("need");
    await shot(desk.page, "coordinator-dot-2-need");
    await shot(phone.page, "coordinator-dot-2-need-phone");
    await desk.page.getByTestId("palette-open").click();
    await tone(desk.page.locator(`.palette-pane[data-target*="${coord}"]`).first(), "need");
    await desk.page.keyboard.press("Escape");
  });
  await step("카드에서 답하면 새로고침 없이 초록", async () => {
    const page = desk.page;
    await page.evaluate(() => { window.__sameDocument = true; });
    const id = aaa("question", "list").questions.at(-1).id;
    await page.evaluate((id) => { location.hash = `question=${id}`; }, id);
    await page.getByTestId("thread-ask-pick-1A").click();
    await page.getByTestId("thread-ask-send").click();
    await page.getByTestId("ask-done-card").waitFor();
    await both("rest");
    await inList(page, page.locator(".is-coordinator .pane-select"));
    await header("rest");
    assert.equal(await page.evaluate(() => window.__sameDocument), true, "새로고침하지 않았다");
    await shot(page, "coordinator-dot-3-answered");
    await shot(phone.page, "coordinator-dot-3-answered-phone");
  });
  await step("thread: 답할 질문은 빨강, 답하고 새 보고를 내면 초록, 카드 없는 확인 필요 보고는 다시 빨강", async () => {
    fs.writeFileSync(`${root}/dot-task.md`, "점 확인\n");
    const t = aaa("thread", "start", "demo", "--title", "점 확인", "--machine", "labA", "--profile", "fake", "--kind", "dir", "--task-file", `${root}/dot-task.md`);
    await until("첫 보고", () => aaa("thread", "show", t.id).report_hash);
    const row = desk.page.getByTestId(`thread-demo-${t.id}`);
    await report(t, "[결정 필요] 질문 1개: 색\n\n## Questions\n### 1. 색\n- A 회색 (추천) — 지금과 같음\n- B 파랑 — 눈에 띔\n");
    await tone(row, "need");
    assert.equal(aaa("thread", "show", t.id).user_wait, "question");
    await tone(rows()[0], "rest"); // thread의 카드는 그 thread의 점이 말한다
    aaa("thread", "answer", aaa("thread", "show", t.id).questions.items[0].id, "A");
    await until("답 기록", () => aaa("thread", "show", t.id).questions?.answer);
    await report(t, "[병합 준비됨] 회색으로 고쳤다\n");
    await tone(row, "rest");
    assert.equal(aaa("thread", "show", t.id).user_wait, undefined);
    await report(t, "[확인 필요] 시험 장비를 켠다\n");
    await tone(row, "need");
    assert.match(await row.locator(".state-cell").getAttribute("aria-label"), /확인할 보고/);
    finishFixtureFollowups(t.id);
  });
  for (const x of [desk, phone]) assert.deepEqual(x.errors, []);
  } finally {
    for (const x of [desk, phone]) await x?.page.context().close();
    await wk?.close();
  }
}
