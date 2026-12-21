// 상위 할 일의 thread가 하위를 함께 맡으면(t-3206): 작업 중인 상위는 예약처럼 맨 위 묶음에 하위를 데리고 올라가고,
// 하위 줄에는 흐린 진행 중 표지와 「t-NNNN · 상위에서 작업 중」 칩이 붙는다. 하위에 따로 이은 thread·완료는 제 표시가 먼저다(유닛 시험).
import assert from "node:assert/strict";
import fs from "node:fs";
import { createHash } from "node:crypto";
import { aaa, step, browser, pairPage, domIs, drawerSettled, until, root, shot, finishFixtureFollowups } from "../lib/harness.mjs";

const tasksFile = `## Backlog
- [ ] 앞 일 (fake@labA) [작업 폴더]
- [ ] 다른 일 (fake@labA) [작업 폴더]
- [ ] 검사기 일치 묶음 (fake@labA) [작업 폴더]
  - [ ] 하위 빌림 반환 (fake@labA) [작업 폴더]
  - [ ] 하위 원소 len (fake@labA) [작업 폴더]
  - [ ] 하위 위조 바이트 (fake@labA) [작업 폴더]
- [ ] 예약한 일 (fake@labA) [작업 폴더]
  예약한 일 범위
- [ ] 뒤 일 (fake@labA) [작업 폴더]
`;

const rows = (page) => page.evaluate(() => {
  const read = (sel) => [...document.querySelectorAll(`${sel} > .task-row`)].map((li) => ({
    title: li.dataset.title, kind: li.dataset.kind, heir: li.dataset.heir ?? null, state: li.dataset.taskState,
  }));
  return { top: read('[data-testid="tasks-reserved"]'), rest: read('[data-testid="tasks-rest"]') };
});

const open = async (width) => {
  const { page, errors } = await pairPage(browser, aaa("web", "pair").code, { width, height: 844 }, { serviceWorkers: "block" });
  if (width === 390) {
    await page.locator(".view [data-testid='drawer-toggle']:visible").click();
    await drawerSettled(page, true);
  }
  await page.getByTestId("activity-tasks").click();
  return { page, errors };
};

export default async function () {
  let t = null;
  let ids = {};
  await step("상위 thread 하위 표시 준비", async () => {
    aaa("project", "create", "demo");
    aaa("project", "set", "demo", "thread_profile", "fake");
    aaa("machine", "workspaces", "labA", "--allow", "작업 폴더");
  }, { always: true });
  await step("작업 중 상위는 하위와 맨 위에, 하위 줄에 상위 thread chromium 1280·390", async () => {
    fs.writeFileSync(`${root}/projects/demo/TASKS.md`, tasksFile);
    ids = Object.fromEntries(aaa("task", "list").tasks.map((t) => [t.title, t.short_id]));
    t = aaa("thread", "start", "demo", "--from-task", "검사기 일치 묶음", "--link-task", "--kind", "dir");
    await until("상위 thread 연결", () => aaa("task", "list").tasks.find((x) => x.title === "검사기 일치 묶음")?.thread === t.id);
    // 앞 일이 끝나지 않아 예약은 자리 대기에 남는다
    aaa("task", "reserve", ids["예약한 일"], "--after", ids["앞 일"]);
    for (const width of [1280, 390]) {
      const { page, errors } = await open(width);
      try {
        await domIs(page, "상위 thread 칩과 하위 상속 칩", (id) =>
          !!document.querySelector(`[data-testid="task-thread-${id}"]`) && document.querySelectorAll(`[data-testid="task-heir-${id}"]`).length === 3, t.id);
        const got = await rows(page);
        assert.deepEqual(got.top.map((r) => [r.kind, r.title, r.heir]), [
          ["active", "검사기 일치 묶음", null],
          ["under", "하위 빌림 반환", t.id],
          ["under", "하위 원소 len", t.id],
          ["under", "하위 위조 바이트", t.id],
          ["reserved", "예약한 일", null],
        ], JSON.stringify(got));
        assert.deepEqual(got.rest.map((r) => r.title), ["앞 일", "다른 일", "뒤 일"]);
        await shot(page, `156-task-parent-heir-${width}`);
        if (width === 1280) {
          // 작업 중 행은 차례가 없다: 끌기 손잡이·파일 차례 옮기기 메뉴가 없다
          const line = aaa("task", "list").tasks.find((x) => x.title === "검사기 일치 묶음").line;
          assert.equal(await page.getByTestId(`task-grip-${line}`).count(), 0);
          await page.getByTestId(`task-menu-${line}`).click();
          const menu = page.locator('[role="menu"].row-menu');
          await menu.getByRole("menuitem", { name: "하위 task 더하기" }).waitFor();
          assert.deepEqual((await menu.getByRole("menuitem").allTextContents()).filter((x) => /위로|아래로/.test(x)), []);
          await page.keyboard.press("Escape");
        }
        assert.deepEqual(errors, []);
      } finally {
        await page.context().close();
      }
    }
  });
  await step("하위 완료와 상위 thread 종료 뒤 표시 chromium 1280·390", async () => {
    // 완료한 하위는 다음 tick에 보관되어 목록에서 빠지고, 남은 하위는 상위 thread 칩을 유지한다
    aaa("task", "edit", ids["하위 위조 바이트"], "--done");
    aaa("ticker", "tick");
    {
      const { page, errors } = await open(1280);
      try {
        await domIs(page, "완료 하위 보관 뒤 맨 위 묶음", (id) => {
          const top = [...document.querySelectorAll('[data-testid="tasks-reserved"] > .task-row')].map((li) => `${li.dataset.kind}:${li.dataset.title}:${li.dataset.heir ?? ""}`);
          return JSON.stringify(top) === JSON.stringify(["active:검사기 일치 묶음:", `under:하위 빌림 반환:${id}`, `under:하위 원소 len:${id}`, "reserved:예약한 일:"]);
        }, t.id);
        await shot(page, "156-task-child-done-1280");
        assert.deepEqual(errors, []);
      } finally { await page.context().close(); }
    }
    // 하위가 남은 채 상위 thread가 끝나면 상위는 확인 필요로 제자리, 하위는 칩 없이 대기로 그 밑이다(host 하위 보존 규칙)
    const report = "[완료] 묶음 처리\n\n## Next\n";
    fs.writeFileSync(`${t.work_dir}/report.md`, report);
    const hash = createHash("sha256").update(report).digest("hex");
    await until("완료 보고 수집", () => aaa("thread", "show", t.id).report_hash === hash);
    finishFixtureFollowups(t.id);
    aaa("thread", "resolve", t.id);
    aaa("ticker", "tick");
    assert.match(aaa("task", "list").tasks.find((x) => x.title === "검사기 일치 묶음").attention ?? "", /하위 task가 남아 있다/);
    for (const width of [1280, 390]) {
      const { page, errors } = await open(width);
      try {
        await domIs(page, "상위 종료 뒤 원래 자리", () => document.querySelectorAll('[data-testid="tasks-reserved"] > .task-row').length === 1
          && document.querySelector('[data-testid="tasks-rest"] [data-title="검사기 일치 묶음"]')?.dataset.taskState === "check");
        const got = await rows(page);
        assert.deepEqual(got.top.map((r) => r.title), ["예약한 일"]);
        assert.deepEqual(got.rest.map((r) => [r.title, r.state, r.heir]), [
          ["앞 일", "wait", null], ["다른 일", "wait", null], ["검사기 일치 묶음", "check", null],
          ["하위 빌림 반환", "wait", null], ["하위 원소 len", "wait", null], ["뒤 일", "wait", null],
        ]);
        assert.equal(await page.locator('[data-testid^="task-heir-"]').count(), 0);
        await shot(page, `156-task-parent-resolved-${width}`);
        assert.deepEqual(errors, []);
      } finally { await page.context().close(); }
    }
  });
}
