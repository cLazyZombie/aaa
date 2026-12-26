// 필요: 보고의 `## 진행`이 60줄 안이면 그대로 목록 줄·머리·카드의 끝난 개수가 되고, 상태는 점 하나의 세 색이며, hover 카드로 옮겨 가
// 펼치고 굴릴 수 있다(t-3294). 화면을 넘는 긴 목록과 휴대폰 시트도 같은 목록을 보인다.
import assert from "node:assert/strict";
import fs from "node:fs";
import { createHash } from "node:crypto";
import { root, aaa, until, step, browser, webkit, pairPage, inList, shot, domIs, finishFixtureFollowups } from "../lib/harness.mjs";

const config = `${root}/c/host.toml`;
fs.writeFileSync(config, fs.readFileSync(config, "utf8")
  .replace('allow_profiles = ["fake"]', 'allow_profiles = ["fake", "fake-claude"]')
  + `\n[profiles.fake-claude]\nagent = "claude"\ncommand = ["/bin/sh", "${root}/fake.sh"]\n`);

const FIRST = ["조사", "시안", "구현", "문서", "시험"];
const LATER = Array.from({ length: 28 }, (_, i) => `더 찾은 작업 ${i + 1}`);
let work = null;
let ask = null;

async function report(t, body) {
  fs.writeFileSync(`${t.work_dir}/report.md`, body);
  const hash = createHash("sha256").update(body).digest("hex");
  await until("보고 수집", () => aaa("thread", "show", t.id).report_hash === hash);
}
const list = (lines) => `[진행 중] 확인\n\n## 진행\n${lines.join("\n")}\n`;

export default async function () {
  await step("보고의 진행 목록을 세고 더한 것·뺀 것을 남긴다", async () => {
    aaa("project", "create", "demo");
    fs.writeFileSync(`${root}/progress-task.md`, "진행 카드 확인\n");
    const make = async (title, profile = "fake") => {
      const t = aaa("thread", "start", "demo", "--title", title, "--machine", "labA", "--profile", profile, "--kind", "dir", "--task-file", `${root}/progress-task.md`);
      // Claude로 띄운 가짜는 입력 상자를 그리지 않아 brief를 받지 않는다: 보고는 시험이 쓴다
      return until("시작", () => { const v = aaa("thread", "show", t.id); return v.pane && v.work_dir && (profile !== "fake" || v.report_hash) && v; });
    };
    [work, ask] = await Promise.all([make("진행 카드", "fake-claude"), make("답 기다림")]);
    await report(work, list(FIRST.map((x) => `- [ ] ${x}`)));
    await report(work, list([...FIRST.slice(0, 4).map((x, i) => `- [${i < 2 ? "x" : i === 2 ? "~" : " "}] ${x}`), ...LATER.map((x) => `- [ ] ${x}`)]));
    await report(ask, "[결정 필요] 질문 1개: 색\n\n## Questions\n### 1. 색\n- A 회색 (추천) — 지금과 같음\n- B 파랑 — 눈에 띔\n");
    assert.deepEqual(aaa("thread", "show", work.id).summary.steps, { done: 2, working: 1, total: 32 });
    const v = aaa("thread", "summary", work.id);
    assert.deepEqual([v.progress_start, v.dropped, v.progress.filter((s) => s.added).length], [5, ["시험"], 28]);
    // 화면으로 일하는 중을 안다: Claude의 입력 상자 위 spinner 줄을 그린 채 둔다
    fs.writeFileSync(`${root}/progress-run.sh`, `printf '\\033[2J\\033[H\\342\\234\\273 Working\\342\\200\\246 (1s \\302\\267 esc to interrupt)\\n────────────────\\n\\342\\235\\257 \\n────────────────\\n  ? for shortcuts'\n`);
    aaa("pane", "run", work.pane, `post-probe ${root}/progress-run.sh`);
    await until("화면으로 작업 중", () => aaa("thread", "show", work.id).agent?.activity === "working");
  });
  await step("PC 줄·카드: 점, 개수, 옮겨 가 펼치기와 굴리기", async () => {
    const { page, errors } = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 720 }, { hash: `#pane=${work.pane}` });
    try {
      const row = page.getByTestId(`thread-demo-${work.id}`);
      const other = page.getByTestId(`thread-demo-${ask.id}`);
      await inList(page, row);
      await row.locator('.state-cell[data-tone="run"]').waitFor();
      await other.locator('.state-cell[data-tone="need"]').waitFor();
      assert.match(await other.locator(".state-cell").getAttribute("aria-label"), /답할 질문/);
      assert.match(await row.innerText(), /2\/32/);
      assert.doesNotMatch(await row.innerText(), /작업 중|조용|%/);
      assert.match(await page.locator(`section.term[data-pane="${work.pane}"] .agent-chip`).innerText(), /^\s*2\/32\s*$/);
      const card = page.getByTestId("summary-hover");
      const named = (id) => domIs(page, `${id} 카드`, (x) => document.querySelector('[data-testid="summary-hover"]')?.getAttribute("aria-label")?.startsWith(x), id);
      // 줄을 누른 뒤라 마우스가 이미 위에 있을 수 있다: 밖으로 뺐다가 올린다
      await page.mouse.move(1000, 600);
      await row.hover();
      await named(work.id);
      assert.match(await card.innerText(), /처음 5개 → 지금 32개 · 더함 28 · 뺌 1/);
      assert.equal(await card.locator(".summary-step").count(), 4, "진행 중 하나와 다음 셋");
      const more = page.getByTestId("summary-more");
      const box = await more.boundingBox();
      await page.mouse.move(box.x + 40, box.y + 8, { steps: 8 });
      await more.click();
      await named(work.id);
      assert.equal(await card.locator(".summary-step").count(), 33);
      await domIs(page, "펼친 카드가 화면 안", () => {
        const r = document.querySelector('[data-testid="summary-hover"]').getBoundingClientRect();
        return r.top >= 0 && r.bottom <= innerHeight;
      });
      const steps = card.locator(".summary-steps");
      await steps.hover();
      await page.mouse.wheel(0, 300);
      await domIs(page, "카드 안에서 굴림", () => document.querySelector(".summary-hover .summary-steps").scrollTop > 0);
      await shot(page, "progress-card-open");
      await other.hover();
      await named(ask.id);
      assert.equal(await card.count(), 1, "카드는 하나만 열린다");
      await page.mouse.move(1000, 600);
      await card.waitFor({ state: "detached" });
      assert.deepEqual(errors, []);
    } finally { await page.context().close(); }
  });
  await step("휴대폰 WebKit 시트도 같은 목록을 펼친다", async () => {
    const wk = await webkit.launch();
    try {
      const { page, errors } = await pairPage(wk, aaa("web", "pair").code, { width: 390, height: 844 }, { hash: `#pane=${work.pane}` });
      await page.locator(`section.term[data-pane="${work.pane}"]`).getByTestId("more").click();
      await page.getByTestId("summary-item").click();
      await page.getByTestId("summary-more").click();
      assert.equal(await page.locator(".summary-detail .summary-step").count(), 33);
      await shot(page, "progress-card-phone");
      assert.deepEqual(errors, []);
      await page.context().close();
    } finally { await wk.close(); }
    for (const t of [work, ask]) finishFixtureFollowups(t.id);
  });
}
