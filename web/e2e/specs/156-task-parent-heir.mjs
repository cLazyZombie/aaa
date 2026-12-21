// 상위 할 일의 thread가 하위를 함께 맡으면(t-3206): 작업 중인 상위는 예약처럼 맨 위 묶음에 하위를 데리고 올라가고,
// 하위 줄에는 흐린 진행 중 표지와 「t-NNNN · 상위에서 작업 중」 칩이 붙는다. 하위에 따로 이은 thread·완료는 제 표시가 먼저다(유닛 시험).
import assert from "node:assert/strict";
import fs from "node:fs";
import { aaa, step, browser, pairPage, domIs, drawerSettled, until, root, shot } from "../lib/harness.mjs";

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

export default async function () {
  await step("상위 thread 하위 표시 준비", async () => {
    aaa("project", "create", "demo");
    aaa("project", "set", "demo", "thread_profile", "fake");
    aaa("machine", "workspaces", "labA", "--allow", "작업 폴더");
  }, { always: true });
  await step("작업 중 상위는 하위와 맨 위에, 하위 줄에 상위 thread chromium 1280·390", async () => {
    fs.writeFileSync(`${root}/projects/demo/TASKS.md`, tasksFile);
    const ids = Object.fromEntries(aaa("task", "list").tasks.map((t) => [t.title, t.short_id]));
    const t = aaa("thread", "start", "demo", "--from-task", "검사기 일치 묶음", "--link-task", "--kind", "dir");
    await until("상위 thread 연결", () => aaa("task", "list").tasks.find((x) => x.title === "검사기 일치 묶음")?.thread === t.id);
    // 앞 일이 끝나지 않아 예약은 자리 대기에 남는다
    aaa("task", "reserve", ids["예약한 일"], "--after", ids["앞 일"]);
    for (const width of [1280, 390]) {
      const { page, errors } = await pairPage(browser, aaa("web", "pair").code, { width, height: 844 }, { serviceWorkers: "block" });
      try {
        if (width === 390) {
          await page.locator(".view [data-testid='drawer-toggle']:visible").click();
          await drawerSettled(page, true);
        }
        await page.getByTestId("activity-tasks").click();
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
        assert.deepEqual(errors, []);
      } finally {
        await page.context().close();
      }
    }
  });
}
