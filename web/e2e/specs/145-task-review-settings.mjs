// 할 일 편집에서 검수 설정을 저장해 다시 열고 각 칸을 기본값으로 돌린다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { token } from "../../../scripts/fixture-secret.mjs";
import { AA, aaa, step, browser, env, webkit, pairPage, root, until } from "../lib/harness.mjs";

const config = `${root}/c/host.toml`;
fs.writeFileSync(config, fs.readFileSync(config, "utf8")
  .replace('allow_profiles = ["fake"]', 'allow_profiles = ["fake", "review-claude"]')
  + '\n[profiles.review-claude]\nagent = "claude"\nmodel = "review-model"\n');

export default async function () {
  await step("검수 profile·등록 계정과 할 일 준비", async () => {
    const auth = `${root}/review-auth`;
    fs.writeFileSync(auth, token("task-review-account-e2e"));
    aaa("account", "import", "review-sample", "--harness", "claude", "--file", auth);
    aaa("project", "create", "demo");
    aaa("project", "set", "demo", "thread_profile", "fake");
    aaa("task", "add", "검수할 일", "--profile", "fake", "--note", "원래 메모");
  }, { always: true });

  const wk = await webkit.launch({ headless: true });
  try {
    for (const [engine, name, width] of [[browser, "데스크톱 Chromium", 1280], [wk, "휴대폰 WebKit", 393]]) {
      await step(`검수 설정 선택·유지·초기화 ${name}`, async () => {
        const { page } = await pairPage(engine, aaa("web", "pair").code, { width, height: 844 }, { hash: "#tasks" });
        try {
          const task = () => aaa("task", "list").tasks.find(t => t.title === "검수할 일");
          const row = page.locator('.task-row[data-title="검수할 일"] .task-pick');
          await row.click();
          const model = page.getByTestId("task-field-review-profile");
          const account = page.getByTestId("task-field-review-account");
          await model.waitFor();
          assert.equal(await model.inputValue(), "");
          assert.equal(await account.inputValue(), "");
          async function save(field, value) {
            const edited = page.waitForResponse(response => response.url().endsWith("/api/v1/call")
              && response.request().method() === "POST"
              && response.request().postDataJSON().op === "task_edit");
            await field.selectOption(value);
            const result = await (await edited).json();
            assert.equal(result.ok?.kind, "task_edited", JSON.stringify(result));
            assert.equal(result.ok.conflict, null);
          }
          await save(model, "review-claude");
          await save(account, "review-sample");
          assert.deepEqual(task().review, { profile: "review-claude", account: "review-sample" });
          await page.getByTestId("task-detail-close").click();
          await model.waitFor({ state: "hidden" });
          await row.click();
          await model.waitFor();
          assert.equal(await model.inputValue(), "review-claude");
          assert.equal(await account.inputValue(), "review-sample");
          await save(account, "");
          assert.deepEqual(task().review, { profile: "review-claude" });
          await save(model, "");
          assert.equal(task().review, undefined);
          assert.deepEqual(task().notes, ["원래 메모"]);
        } finally {
          await page.context().close();
        }
      });
    }
  } finally {
    await wk.close();
  }
  await step("열린 할 일에 현재 검수 모델을 갱신한다", async () => {
    const task = () => aaa("task", "list").tasks.find(t => t.title === "검수할 일");
    const { id, short_id } = task();
    const reservation = () => aaa("task", "queue").entries.find(q => q.task_id === id);
    aaa("machine", "workspaces", "labA", "--allow", "작업 폴더");
    aaa("task", "edit", short_id, "--machine", "labA", "--repo", "작업 폴더");
    aaa("task", "reserve", short_id);
    const worker = await until("실행 중 예약의 brief 전달", () => {
      const running = reservation();
      if (running?.state !== "running" || !running.thread) return false;
      const t = aaa("thread", "show", running.thread);
      return t.brief === "delivered" && t;
    });
    const approved = reservation().selection;
    const { page } = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 844 }, { hash: "#tasks" });
    try {
      await page.locator('.task-row[data-title="검수할 일"] .task-pick').click();
      const current = page.getByTestId("task-thread-review-profile");
      await current.filter({ hasText: /^현재 검수 모델 fake$/ }).waitFor();
      aaa("thread", "review-profile", worker.id, "review-claude");
      await current.filter({ hasText: /^현재 검수 모델 review-claude$/ }).waitFor();
      assert.equal(await page.getByTestId("task-field-review-profile").inputValue(), "");
      assert.equal(task().review, undefined);
      const running = reservation();
      assert.equal(running.state, "running");
      assert.equal(running.thread, worker.id);
      assert.deepEqual(running.selection, approved);

      await page.getByTestId("task-detail").getByTestId(`task-thread-${worker.id}`).click();
      const inThread = page.getByTestId("thread-review-profile").filter({ hasText: "검수 모델 review-claude" });
      await inThread.waitFor();
      aaa("thread", "review-profile", worker.id, "");
      await page.getByTestId("thread-review-profile").filter({ hasText: "검수 모델 fake" }).waitFor();
    } finally {
      await page.context().close();
    }
  });
  await step("큰 할 일 보드에서 CLI 추가와 웹 메모 저장을 확인한다", async () => {
    const file = `${root}/projects/demo/TASKS.md`;
    const note = '가나다 "원문" \\이어 붙임 '.repeat(28_000);
    fs.writeFileSync(`${file}.pending`, fs.readFileSync(file, "utf8") + `\n- [ ] 큰 메모\n  ${note}\n`);
    fs.renameSync(`${file}.pending`, file);
    const added = aaa("task", "add", "페이지 뒤 새 할 일", "--note", "기존 메모");
    assert.equal(added.receipt.saved, true);
    assert.equal(added.board, undefined);
    const list = () => {
      const output = execFileSync(AA, ["--json", "task", "list"], { env, maxBuffer: 8 * 1024 * 1024 });
      assert(output.length > 1024 * 1024);
      return JSON.parse(output.toString("utf8"));
    };
    const board = list();
    assert(board.text.includes(note));
    assert.equal(board.tasks.filter(t => t.title === "페이지 뒤 새 할 일").length, 1);
    const { page } = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 844 }, { hash: "#tasks" });
    try {
      await page.locator('.task-row[data-title="페이지 뒤 새 할 일"] .task-pick').click();
      await page.getByTestId("task-notes-toggle").click();
      await page.getByTestId("task-field-notes").fill("고친 메모");
      const edited = page.waitForResponse(response => response.url().endsWith("/api/v1/call")
        && response.request().method() === "POST" && response.request().postDataJSON().op === "task_edit");
      await page.getByTestId("task-save").click();
      const { ok } = await (await edited).json();
      assert.equal(ok.receipt.saved, true);
      assert.equal(ok.board, undefined);
      assert.equal(ok.warnings.length, 1);
      await page.getByText(/메모 1줄→1줄: 기존 줄이 빠지거나 바뀌었다/).waitFor();
      const task = list().tasks.find(t => t.title === "페이지 뒤 새 할 일");
      assert.deepEqual(task.notes, ["고친 메모"]);
      const removed = aaa("task", "rm", task.short_id, "--block", task.block_sha256);
      assert.equal(removed.receipt.saved, true);
      assert.equal(removed.receipt.changes[0].action, "delete");
      assert.equal(removed.receipt.changes[0].id, task.id);
      await page.locator('.task-row[data-title="페이지 뒤 새 할 일"]').waitFor({ state: "hidden" });
    } finally {
      await page.context().close();
    }
  });
}
