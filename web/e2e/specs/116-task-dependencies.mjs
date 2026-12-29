// 다중 선행 선택·보존·남은 이유·갱신을 실제 host와 두 브라우저에서 확인한다.
import assert from "node:assert/strict";
import fs from "node:fs";
import { token } from "../../../scripts/fixture-secret.mjs";
import { aaa, step, browser, webkit, pairPage, domIs, root, shot, until } from "../lib/harness.mjs";

// 같은 가짜 프로그램을 Claude harness로 실행해 계정 선택과 선행 조건을 함께 검사한다.
const config = `${root}/c/host.toml`;
fs.writeFileSync(config, fs.readFileSync(config, "utf8")
  .replace('allow_profiles = ["fake"]', 'allow_profiles = ["fake", "fake-claude"]')
  + `\n[profiles.fake-claude]\nagent = "claude"\ncommand = ["/bin/sh", "${root}/fake.sh"]\n`);

export default async function () {
  await step("다중 선행 예약 준비", async () => {
    const auth = `${root}/reservation-auth`;
    fs.writeFileSync(auth, token("reservation-account-e2e"));
    aaa("account", "import", "sample", "--harness", "claude", "--file", auth);
    aaa("project", "create", "demo");
    aaa("project", "set", "demo", "thread_profile", "fake");
  }, { always: true });
  const wk = await webkit.launch({ headless: true });
  try {
    for (const [engine, name] of [[browser, "chromium"], [wk, "webkit"]]) {
      for (const width of [1280, 390]) {
        await step(`여러 앞 할 일 선택·갱신 ${name} ${width}`, async () => {
          fs.writeFileSync(`${root}/projects/demo/TASKS.md`, "## Backlog\n- [ ] 첫째 (fake-claude@labA) [작업 폴더]\n  첫 범위\n- [ ] 둘째 (fake-claude@labA) [작업 폴더]\n  둘 범위\n- [ ] 합류 (fake-claude@labA) [작업 폴더]\n  합류 범위\n");
          const tasks = aaa("task", "list").tasks;
          const first = tasks.find(t => t.title === "첫째"), second = tasks.find(t => t.title === "둘째"), join = tasks.find(t => t.title === "합류");
          const p = (await pairPage(engine, aaa("web", "pair").code, { width, height: 844 }, { hash: "#tasks" })).page;
          try {
            await p.locator('.task-row[data-title="합류"] .task-pick').click();
            await p.getByTestId("task-reserve-preview").click();
            const account = p.getByRole("combobox", { name: "예약 계정" });
            assert.equal(await account.inputValue(), "");
            await account.selectOption("sample");
            const choices = p.getByTestId("task-reserve-after");
            await choices.getByRole("checkbox", { name: `${first.short_id} · 첫째` }).check();
            await choices.getByRole("checkbox", { name: `${second.short_id} · 둘째` }).check();
            await p.getByTestId("task-reserve-go").click();
            await p.getByTestId("task-reserve-confirm").waitFor({ state: "hidden" });
            aaa("ticker", "tick");
            await domIs(p, "여러 선행 대기 이유", () => document.querySelectorAll('[data-testid="task-queue-why"]').length === 2);
            assert.deepEqual(aaa("task", "queue").entries.find(q => q.task_id === join.id).after_all, [first.id, second.id]);
            assert.equal(aaa("task", "queue").entries.find(q => q.task_id === join.id).account, "sample");
            // 두 앞 할 일 모두 예약하지 않았으니 까닭도 둘이다
            assert.deepEqual(await p.getByTestId("task-queue-why").allTextContents(), ["첫째가 예약되지 않음", "둘째가 예약되지 않음"]);
            const original = aaa("task", "queue").entries.find(q => q.task_id === join.id);
            await p.getByTestId("task-notes-toggle").click();
            await p.getByTestId("task-field-notes").fill("합류 범위\n새 완료 범위");
            await p.getByTestId("task-save").click();
            await p.getByTestId("task-queue-content-refresh").waitFor({ state: "visible" });
            assert.equal(await p.getByTestId("task-queue-content-refresh").textContent(), "내용 바뀜 (자동 갱신)");
            aaa("ticker", "tick");
            const refreshed = aaa("task", "queue").entries.find(q => q.task_id === join.id);
            assert.deepEqual(refreshed.task.notes, ["합류 범위", "새 완료 범위"]);
            assert.notEqual(refreshed.approved_block, original.approved_block);
            for (const key of ["after_all", "account", "position", "created_ms", "reason"]) {
              assert.deepEqual(refreshed[key], original[key]);
            }
            assert.equal(refreshed.state, "queued");
            await shot(p, `task-dependencies-${name}-${width}`);
            await p.getByTestId("task-reserve-preview").click();
            await account.waitFor();
            assert.equal(await account.inputValue(), "sample");
            assert.equal(await choices.getByRole("checkbox", { name: `${first.short_id} · 첫째` }).isChecked(), true);
            assert.equal(await choices.getByRole("checkbox", { name: `${second.short_id} · 둘째` }).isChecked(), true);
            await choices.getByRole("checkbox", { name: `${first.short_id} · 첫째` }).uncheck();
            await p.getByTestId("task-reserve-go").click();
            await p.getByTestId("task-reserve-confirm").waitFor({ state: "hidden" });
            const updated = aaa("task", "queue").entries.find(q => q.task_id === join.id);
            assert.deepEqual(updated.after_all, [second.id]);
            assert.equal(updated.account, "sample");
            assert.equal(updated.thread, null);
            aaa("task", "unreserve", join.short_id);
          } finally { await p.context().close(); }
        });
      }
    }
  } finally { await wk.close(); }
  await step("예약한 할 일을 한도 무시로 시작하고 지정 계정과 선행을 유지한다", async () => {
    aaa("machine", "max-threads", "labA", "1");
    for (const title of ["자리 보유", "앞 일", "강제 시작"]) {
      aaa("task", "add", title, "--profile", title === "강제 시작" ? "fake-claude" : "fake", "--machine", "labA",
        "--repo", "작업 폴더", "--note", "독립 작업 범위");
    }
    aaa("thread", "start", "--from-task", "자리 보유");
    aaa("task", "reserve", "강제 시작", "--account", "sample", "--after", "앞 일");
    aaa("ticker", "tick");
    const entry = () => aaa("task", "queue").entries.find(q => q.task.title === "강제 시작");
    const before = entry();
    assert.equal(before.state, "queued");
    const { page } = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 }, { hash: "#tasks" });
    try {
      await page.locator('.task-row[data-title="강제 시작"] .task-pick').click();
      await page.getByTestId("task-handoff-start").click();
      await page.getByTestId("task-start-over").click();
      const confirm = page.getByTestId("task-start-over-confirm");
      assert.ok((await confirm.innerText()).includes(before.after_short_id));
      assert.match(await confirm.innerText(), /앞 일/);
      await confirm.getByText("돌아가기").click();
      assert.equal(entry().thread, null);
      await page.getByTestId("task-start-over").click();
      await page.getByTestId("task-start-over-go").click();
      await page.getByTestId("task-start").waitFor({ state: "hidden" });
      const started = await until("예약 기동", () => {
        const id = entry().thread;
        const thread = id && aaa("thread", "show", id);
        return thread?.status === "open" && thread;
      });
      assert.equal(started.profile, "fake-claude");
      assert.equal(started.account, "sample");
      assert.ok(started.over_limit.actor.startsWith("device:"));
      assert.deepEqual(entry().after_all, before.after_all);
    } finally { await page.context().close(); }
  });
}
