// 앞 할 일이 막혀 시작하지 못하는 예약(t-3407): 줄을 늘리지 않는 칩, 할 일 창의 까닭과 단추, 끝내기·지우기·예약 풀기의 알림을 실제 host에서 확인한다.
import assert from "node:assert/strict";
import fs from "node:fs";
import { aaa, step, browser, webkit, pairPage, domIs, root, shot, until, finishFixtureFollowups } from "../lib/harness.mjs";

const work = (title) => `- [ ] ${title} (fake@labA) [작업 폴더]\n  ${title} 범위\n`;
const md = `## Backlog\n${["시안", "구현", "시험", "앞 일", "뒤 일", "자리 일"].map(work).join("")}- [ ] 문구 정하기 (me)\n${work("문구 넣기")}- [ ] 묶음\n  - [ ] 묶음 하위\n${work("묶음 뒤")}`;
const entry = (id) => aaa("task", "queue").entries.find((q) => q.task_id === id);

export default async function () {
  let thread;
  await step("기다림 화면 준비", async () => {
    aaa("project", "create", "demo");
    aaa("project", "set", "demo", "thread_profile", "fake");
    aaa("machine", "workspaces", "labA", "--allow", "작업 폴더");
    aaa("machine", "max-threads", "labA", "1");
    // 한 자리를 채워 두면 앞 할 일이 풀린 예약이 「자리 대기」에서 멈춰 차례를 볼 수 있다
    fs.writeFileSync(`${root}/projects/demo/TASKS.md`, `## Backlog\n${work("자리 채우기")}`);
    const busy = aaa("task", "list").tasks[0];
    const th = aaa("thread", "start", "demo", "--from-task", busy.short_id, "--kind", "dir");
    thread = th.id;
    await until("자리 채움", () => aaa("thread", "show", th.id).status === "open" && aaa("thread", "show", th.id).report_hash);
    // 후속이 남은 thread의 할 일은 host가 완료를 거부한다
    finishFixtureFollowups(thread);
  }, { always: true });
  const wk = await webkit.launch({ headless: true });
  try {
    for (const [engine, name, width] of [[browser, "chromium", 1280], [browser, "chromium", 390], [wk, "webkit", 390]]) {
      await step(`막힌 예약 알림·풀기 ${name} ${width}`, async () => {
        for (const q of aaa("task", "queue").entries.filter((x) => ["queued", "check"].includes(x.state))) aaa("task", "unreserve", q.task_id);
        fs.writeFileSync(`${root}/projects/demo/TASKS.md`, md);
        const ids = Object.fromEntries(aaa("task", "list").tasks.map((t) => [t.title, t]));
        const reserve = (t, ...after) => aaa("task", "reserve", ids[t].short_id, ...after.flatMap((a) => ["--after", ids[a].short_id]));
        reserve("구현", "시안");
        reserve("시험", "구현");
        reserve("뒤 일", "앞 일");
        reserve("자리 일");
        reserve("문구 넣기", "문구 정하기");
        reserve("묶음 뒤", "묶음");
        aaa("ticker", "tick");
        const { page: p, errors } = await pairPage(engine, aaa("web", "pair").code, { width, height: 844 }, { hash: "#tasks" });
        const row = (t) => p.locator(`.task-row[data-title="${t}"]`);
        const chip = (t) => row(t).getByTestId("task-wait-chip");
        const close = async () => {
          await p.getByTestId("task-detail-close").click();
          await p.locator(".task-detail").waitFor({ state: "detached" });
        };
        const menu = async (t, item) => {
          await row(t).locator(".task-menu-button").click();
          // 휴대폰은 메뉴가 아래 시트다
          await p.locator(".row-menu, .row-sheet").getByRole(width < 640 ? "button" : "menuitem", { name: item }).click();
        };
        try {
          // 목록: 막은 할 일을 바로 기다리는 줄만 칩을 달고, 어느 줄도 높아지지 않는다
          await chip("구현").waitFor();
          assert.equal((await chip("구현").textContent()).trim(), ids["시안"].short_id);
          assert.equal(await chip("구현").getAttribute("aria-label"), `${ids["시안"].short_id} 시안이 예약되지 않음`);
          assert.equal(await p.getByTestId("task-wait-chip").count(), 4);
          await row("시험").getByRole("img", { name: "예약 · 앞에서 멈춤" }).waitFor();
          const height = async (t) => (await row(t).boundingBox()).height;
          for (const t of ["구현", "시험", "문구 넣기"]) assert.equal(await height(t), await height("자리 일"), `${t} 줄 높이`);
          await shot(p, `160-task-waits-list-${name}-${width}`);

          // 칩 → 막은 할 일 창 → 그 할 일 예약: 뒤가 모두 정상 대기로 바뀐다
          await chip("구현").click();
          const behind = p.getByTestId("task-behind");
          await behind.getByText("뒤에 2개가 멈춤").waitFor();
          await shot(p, `160-task-waits-blocker-${name}-${width}`);
          await p.getByTestId("task-wait-reserve-this").click();
          await p.getByTestId("task-reserve-go").click();
          await p.getByTestId("task-reserve-confirm").waitFor({ state: "hidden" });
          await close();
          await chip("구현").waitFor({ state: "detached" });
          assert.equal(await row("시험").getByRole("img", { name: "예약 · 앞에서 멈춤" }).count(), 0);

          // 예약을 풀면 뒤에 몇 개가 멈췄는지 알리고, 되돌리면 같은 차례로 다시 예약한다
          const before = aaa("task", "queue").entries.filter((q) => q.state === "queued").map((q) => q.task_id);
          await menu("시안", "예약 풀기");
          const note = p.getByTestId("task-wait-note");
          await note.getByText("「시안」 예약 풀림 · 뒤에 2개가 멈춤").waitFor();
          await chip("구현").waitFor();
          await shot(p, `160-task-waits-unreserve-${name}-${width}`);
          await p.getByTestId("task-wait-undo").click();
          await note.waitFor({ state: "detached" });
          await chip("구현").waitFor({ state: "detached" });
          assert.deepEqual(aaa("task", "queue").entries.filter((q) => q.state === "queued").map((q) => q.task_id), before);

          // 끝내지 않고 지우면 뒤 할 일은 못 시작하고, 되살리면 다시 기다린다
          await menu("앞 일", "끝남으로 지우기");
          const ask = p.getByTestId("task-finish-dialog");
          await ask.getByText("뒤에 기다리는 할 일이 1개 있음").waitFor();
          await shot(p, `160-task-waits-delete-${name}-${width}`);
          await p.getByTestId("task-wait-dialog-delete").click();
          await ask.waitFor({ state: "detached" });
          aaa("ticker", "tick");
          assert.equal(entry(ids["뒤 일"].id).state, "check");
          await domIs(p, "지워진 앞 할 일 칩", (label) => {
            const c = document.querySelector('.task-row[data-title="뒤 일"] [data-testid="task-wait-chip"]');
            return !!c && c.disabled && c.getAttribute("aria-label").startsWith(label) && c.getAttribute("aria-label").endsWith("지워짐");
          }, `${ids["앞 일"].short_id} 앞 할 일 ${ids["앞 일"].short_id}`);
          await p.getByTestId("task-undo-restore").click();
          // 되살린 할 일의 창이 열린다
          await p.locator(".task-detail").waitFor();
          await close();
          await row("앞 일").waitFor();
          aaa("ticker", "tick");
          assert.equal(entry(ids["뒤 일"].id).state, "queued");
          assert.match(entry(ids["뒤 일"].id).reason, /완료 대기/);

          // 끝낸 것을 되돌리면 그 할 일의 예약도 같은 차례로 돌아온다
          reserve("앞 일");
          aaa("task", "queue-move", ids["앞 일"].id, "1");
          await chip("뒤 일").waitFor({ state: "detached" });
          const queued = () => aaa("task", "queue").entries.filter((q) => q.state === "queued").map((q) => q.task_id);
          const kept = queued();
          await row("앞 일").locator(".task-pick").click();
          await p.locator('.task-detail[aria-label="할 일 앞 일"]').waitFor();
          await p.getByTestId("task-detail-more").click();
          await p.locator(".row-menu, .row-sheet").getByRole(width < 640 ? "button" : "menuitem", { name: "끝남으로 지우기" }).click();
          await p.getByTestId("task-wait-dialog-finish").click();
          await ask.waitFor({ state: "detached" });
          aaa("ticker", "tick");
          await row("앞 일").waitFor({ state: "detached" });
          await p.getByTestId("task-wait-undo").click();
          await note.waitFor({ state: "detached" });
          assert.deepEqual(queued(), kept);
          aaa("task", "unreserve", ids["앞 일"].id);
          await chip("뒤 일").waitFor();

          // 끝냈음: 보관하고 뒤 할 일이 차례에 든다
          await menu("앞 일", "끝남으로 지우기");
          await p.getByTestId("task-wait-dialog-finish").click();
          await ask.waitFor({ state: "detached" });
          aaa("ticker", "tick");
          await row("앞 일").waitFor({ state: "detached" });
          assert.doesNotMatch(entry(ids["뒤 일"].id).reason, /앞 할 일/);
          assert.equal(entry(ids["뒤 일"].id).state, "queued");
          await chip("뒤 일").waitFor({ state: "detached" });

          // 하위가 있으면 함께 끝낸다. 되돌리면 상위 관계와 thread 연결까지 돌아오고 예약은 다시 기다린다
          aaa("task", "edit", ids["묶음"].short_id, "--thread", thread);
          await row("묶음").getByText(thread).waitFor();
          await menu("묶음", /지우기/);
          await p.getByTestId("task-wait-dialog-finish").click();
          await ask.waitFor({ state: "detached" });
          aaa("ticker", "tick");
          await row("묶음").waitFor({ state: "detached" });
          await row("묶음 하위").waitFor({ state: "detached" });
          assert.doesNotMatch(entry(ids["묶음 뒤"].id).reason, /앞 할 일/);
          await p.getByTestId("task-wait-undo").click();
          await row("묶음").waitFor();
          await row("묶음 하위").waitFor();
          aaa("ticker", "tick");
          assert.match(entry(ids["묶음 뒤"].id).reason, /완료 대기/);
          await until("하위가 상위 밑으로", () => {
            const now = aaa("task", "list").tasks;
            return now.find((t) => t.title === "묶음 하위").parent === now.find((t) => t.title === "묶음").line;
          });
          await until("thread 연결", () => aaa("task", "list").tasks.find((t) => t.title === "묶음").thread === thread);
          await note.waitFor({ state: "detached" });

          // 내 일에 막힌 예약의 창에서 바로 끝낸다
          await row("문구 넣기").locator(".task-pick").click();
          await p.getByTestId("task-queue-why").getByText("문구 정하기").waitFor();
          assert.equal(await p.getByTestId("task-queue-why").textContent(), "내가 문구 정하기를 끝내야 함");
          await shot(p, `160-task-waits-stuck-${name}-${width}`);
          await p.getByTestId(`task-wait-finish-${ids["문구 정하기"].short_id}`).click();
          await p.getByTestId("task-queue-why").waitFor({ state: "detached" });
          aaa("ticker", "tick");
          assert.doesNotMatch(entry(ids["문구 넣기"].id).reason, /앞 할 일/);
          await close();

          // 예약 확인: 예약 안 된 앞 할 일을 고르면 알리고, 고르면 같이 예약한다
          aaa("task", "unreserve", ids["시안"].id);
          aaa("task", "unreserve", ids["구현"].id);
          // 예약이 풀린 줄은 자리를 옮긴다. 옮기는 사이에 누르면 누름이 빗나가 창이 열리지 않는다(t-3504)
          for (const t of ["시안", "구현"]) await row(t).getByRole("img", { name: /^예약/ }).waitFor({ state: "detached" });
          await row("구현").locator(".task-pick").click();
          await p.getByTestId("task-reserve-preview").click();
          await p.getByTestId("task-reserve-after").getByRole("checkbox", { name: `${ids["시안"].short_id} · 시안` }).check();
          await p.getByTestId("task-reserve-note").getByText("이대로면 시작하지 않음").waitFor();
          const also = p.getByTestId(`task-reserve-also-${ids["시안"].short_id}`);
          assert.equal(await also.isChecked(), false);
          await also.check();
          await p.getByTestId("task-reserve-note").getByText("같이 예약함").waitFor();
          await shot(p, `160-task-waits-reserve-${name}-${width}`);
          await p.getByTestId("task-reserve-go").click();
          await p.getByTestId("task-reserve-confirm").waitFor({ state: "hidden" });
          assert.equal(entry(ids["시안"].id).state, "queued");
          assert.deepEqual(entry(ids["구현"].id).after_all, [ids["시안"].id]);
          assert.equal(await p.getByTestId("task-queue-why").count(), 0);
          assert.deepEqual(errors, []);
        } finally {
          await p.context().close();
        }
      });
    }
  } finally {
    await wk.close();
  }
}
