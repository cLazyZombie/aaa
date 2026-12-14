// 할 일 단추의 예약 수 배지(t-2965 1B): CLI 예약·해제가 host 사건으로 파란 수를 바꾸고, 살펴볼 할 일은 왼쪽 아래 빨간 점이다.
import assert from "node:assert/strict";
import fs from "node:fs";
import { aaa, step, browser, pairPage, domIs, drawerSettled, root, shot } from "../lib/harness.mjs";

const reserved = Array.from({ length: 10 }, (_, i) => `예약 ${i + 1}`);
const tasksFile = `## Backlog\n- [ ] 앞 일\n${reserved.map(t => `- [ ] ${t} (fake@labA) [작업 폴더]\n  ${t} 범위\n`).join("")}- [ ] 어긋난 일 (미할당)\n`;

async function badge(page, count, odd) {
  const label = ["할 일", count ? `예약 ${count}` : null, odd ? "살펴볼 것 1" : null].filter(Boolean).join(", ");
  await domIs(page, `할 일 단추 「${label}」`, ([count, label, odd]) => {
    const button = document.querySelector('[data-testid="activity-tasks"]');
    const blue = button?.querySelector('[data-testid="activity-badge-tasks"]');
    return button?.getAttribute("aria-label") === label
      && (count ? blue?.textContent === String(count) : !blue)
      && !!button.querySelector('[data-testid="activity-dot-tasks"]') === odd;
  }, [count, label, odd]);
  const shape = await page.getByTestId("activity-tasks").evaluate(button => {
    const box = e => e && e.getBoundingClientRect();
    const [b, blue, dot] = [button, button.querySelector(".activity-badge:not(.is-dot)"), button.querySelector(".is-dot")].map(box);
    const style = e => e && getComputedStyle(e);
    const blueStyle = style(button.querySelector(".activity-badge:not(.is-dot)"));
    const dotStyle = style(button.querySelector(".is-dot"));
    return { b: b && { left: b.left, right: b.right, top: b.top, bottom: b.bottom },
      blue: blue && { left: blue.left, right: blue.right, top: blue.top, bottom: blue.bottom, bg: blueStyle.backgroundColor, accent: getComputedStyle(document.documentElement).getPropertyValue("--accent") },
      dot: dot && { left: dot.left, right: dot.right, top: dot.top, bottom: dot.bottom, bg: dotStyle.backgroundColor } };
  });
  if (shape.blue) {
    assert.ok(shape.blue.left >= shape.b.left && shape.blue.right <= shape.b.right && shape.blue.bottom <= shape.b.bottom, `파란 수는 단추 안이다: ${JSON.stringify(shape)}`);
    // 보고서 배지와 같은 강조색(색 표기는 브라우저가 rgb로 바꾼다)
    const probe = await page.evaluate(accent => { const s = document.createElement("span"); s.style.color = accent; document.body.append(s); const c = getComputedStyle(s).color; s.remove(); return c; }, shape.blue.accent);
    assert.equal(shape.blue.bg, probe, "파란 수는 강조색이다");
  }
  if (shape.dot) {
    // 고른 단추의 왼쪽 선(2px)과도 겹치지 않는다
    assert.ok(shape.dot.left >= shape.b.left + 2 && shape.dot.right <= (shape.b.left + shape.b.right) / 2, `점은 단추 왼쪽 절반이다: ${JSON.stringify(shape)}`);
    if (shape.blue) assert.ok(shape.dot.right <= shape.blue.left, `점과 수가 겹치지 않는다: ${JSON.stringify(shape)}`);
    assert.notEqual(shape.dot.bg, shape.blue?.bg, "점은 수와 다른 색(빨강)이다");
  }
}

export default async function () {
  await step("예약 배지 준비", async () => {
    aaa("project", "create", "demo");
    aaa("project", "set", "demo", "thread_profile", "fake");
    aaa("machine", "workspaces", "labA", "--allow", "작업 폴더");
  }, { always: true });
  await step("할 일 예약 수 배지 실시간 갱신 chromium 1280·390", async () => {
    fs.writeFileSync(`${root}/projects/demo/TASKS.md`, tasksFile);
    const ids = Object.fromEntries(aaa("task", "list").tasks.map(t => [t.title, t.short_id]));
    const pages = [];
    try {
      for (const width of [1280, 390]) {
        const { page, errors } = await pairPage(browser, aaa("web", "pair").code, { width, height: 844 }, { serviceWorkers: "block" });
        pages.push({ page, errors, width });
        if (width === 390) {
          await page.locator(".view [data-testid='drawer-toggle']:visible").click();
          await drawerSettled(page, true);
        }
      }
      const all = async (count, odd, name) => {
        for (const { page, width } of pages) {
          await badge(page, count, odd);
          if (name) await shot(page, `155-task-reserved-${name}-${width}`);
        }
      };
      await all(0, true, "0");
      // 앞 일이 끝나지 않아 예약은 시작하지 않고 자리 대기에 남는다
      aaa("task", "reserve", ids["예약 1"], "--after", ids["앞 일"]);
      await all(1, true, "1");
      for (const t of reserved.slice(1)) aaa("task", "reserve", ids[t], "--after", ids["앞 일"]);
      assert.deepEqual(aaa("task", "queue").entries.map(q => q.state), Array(reserved.length).fill("queued"));
      await all(reserved.length, true, String(reserved.length));
      // 할 일 화면을 연 고른 단추(왼쪽 선)에서도 점·수가 같다
      const desk = pages[0].page;
      await desk.getByTestId("activity-tasks").click();
      await domIs(desk, "할 일 단추 고름", () => document.querySelector('[data-testid="activity-tasks"]')?.getAttribute("aria-pressed") === "true");
      await badge(desk, reserved.length, true);
      await shot(desk, `155-task-reserved-${reserved.length}-selected-1280`);
      // 어긋난 줄만 고친다: 파일을 통째로 다시 쓰면 host가 붙인 task ID 주석이 지워져 예약이 「확인 필요」 고아가 된다
      const file = `${root}/projects/demo/TASKS.md`;
      const text = fs.readFileSync(file, "utf8");
      assert.equal(text.split("어긋난 일 (미할당)").length, 2);
      fs.writeFileSync(file, text.replace("어긋난 일 (미할당)", "바른 일"));
      // 파일 직접 편집은 host의 정기 tick(크기·수정 시각 확인)이 알아챈다: 그 tick을 바로 돌린다
      aaa("ticker", "tick");
      await all(reserved.length, false);
      // 앞 일 조건을 풀어 다시 예약하면 바로 시작한다: 시작한 예약은 세지 않는다
      const last = reserved.at(-1);
      aaa("task", "reserve", ids[last]);
      aaa("ticker", "tick");
      await all(reserved.length - 1, false);
      const started = aaa("task", "queue").entries.find(q => q.task.title === last);
      assert.ok(["starting", "running"].includes(started.state), `시작한 예약: ${started.state}`);
      aaa("task", "unreserve", ids["예약 1"]);
      await all(reserved.length - 2, false);
      aaa("ticker", "tick");
      const waiting = aaa("task", "queue").entries.filter(q => q.state === "queued" || q.state === "check");
      assert.deepEqual(waiting.map(q => [q.task.title, q.state]), reserved.slice(1, -1).map(t => [t, "queued"]), "형식만 고쳐도 예약은 같은 할 일의 자리 대기로 남는다");
      for (const { errors } of pages) assert.deepEqual(errors, []);
    } finally {
      for (const { page } of pages) await page.context().close();
    }
  });
}
