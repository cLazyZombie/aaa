import assert from "node:assert/strict";
import fs from "node:fs";
import { AA, aaa, browser, pairPage, root, step, waitOutput, webkit } from "../lib/harness.mjs";

const transcript = `${root}/claude/projects/-chat-unlock/session.jsonl`;
fs.mkdirSync(`${root}/claude/projects/-chat-unlock`, { recursive: true });
fs.writeFileSync(transcript, JSON.stringify({ type: "assistant", message: { content: [{ type: "text", text: "읽을 수 있는 대화" }] } }) + "\n");
const hook = JSON.stringify({ hook_event_name: "SessionStart", source: "startup", session_id: "0e5c8e1f-aaab-4f21-a976-ad9843d45a20", transcript_path: transcript });
fs.writeFileSync(`${root}/fake.sh`, `#!/bin/sh
"${AA}" hook --agent claude '${hook}' >/dev/null
printf 'ready> '
while IFS= read -r line; do printf '받음 %s\\nready> ' "$line"; done
`);

export default async function () {
  let worker, adopted, coordinator, ordinary;
  await step("잠금 확인용 스레드와 coordinator 준비", async () => {
    aaa("project", "create", "demo");
    coordinator = aaa("project", "open", "demo", "--profile", "fake").pane.id;
    fs.writeFileSync(`${root}/task.md`, "대화 잠금 확인");
    worker = aaa("thread", "start", "demo", "--profile", "fake", "--machine", "labA", "--kind", "dir",
      "--title", "입력할 스레드", "--task-file", `${root}/task.md`).pane;
    await waitOutput(worker, "받음 .aaa/", "recent");
    aaa("tab", "create", "--label", "adopt-chat", "--machine", "labA", "--cwd", `${root}/work`, "--", "/bin/sh", `${root}/fake.sh`);
    await waitOutput("adopt-chat", "ready>");
    ordinary = aaa("tab", "create", "--label", "ordinary-chat", "--machine", "labA", "--cwd", `${root}/work`, "--",
      "/bin/sh", `${root}/fake.sh`).tabs.at(-1).root.pane;
    await waitOutput(ordinary, "ready>");
    adopted = aaa("thread", "adopt", "--pane", "adopt-chat", "--title", "데려온 스레드").pane;
  });

  const wk = await webkit.launch();
  try {
    for (const [engine, width] of [[browser, 1280], [wk, 390]]) {
      await step(`스레드 대화 잠금과 세션별 해제 ${engine.browserType().name()}`, async () => {
        const { page, errors } = await pairPage(engine, aaa("web", "pair").code, { width, height: 844 }, {
          hash: `#pane=${worker}`, line: true, serviceWorkers: "block", init: () => localStorage.setItem("aaa:default-view", "chat"),
        });
        const panel = id => page.locator(`section.term[data-pane="${id}"]:not([hidden])`);
        const navigate = id => page.evaluate(id => { location.hash = `pane=${id}`; }, id);
        const editor = panel(worker).getByRole("textbox", { name: "메시지", exact: true });
        const unlock = panel(worker).getByRole("button", { name: "입력 잠금 풀기" });
        try {
          await unlock.waitFor();
          await panel(worker).getByText("읽을 수 있는 대화", { exact: true }).waitFor();
          assert.equal(await editor.count(), 0);
          await panel(worker).getByTestId("chat-toggle").click();
          const terminalText = `터미널 확인 ${engine.browserType().name()}`;
          await panel(worker).locator(".terminal-input-text").fill(terminalText);
          await panel(worker).getByRole("button", { name: "터미널에 보내기", exact: true }).click();
          await waitOutput(worker, `받음 ${terminalText}`, "recent");
          await panel(worker).getByTestId("chat-toggle").click();
          await unlock.click();
          assert.ok(await editor.evaluate(el => el === document.activeElement));
          const chatText = `스레드 메시지 ${engine.browserType().name()}`;
          await editor.fill(chatText);
          await panel(worker).getByRole("button", { name: "메시지 보내기" }).click();
          await waitOutput(worker, `받음 ${chatText}`, "recent");

          await navigate(adopted);
          await panel(adopted).getByRole("button", { name: "입력 잠금 풀기" }).waitFor();
          // 데려온 pane은 새 문서의 열린 스레드 목록이 돌아올 때까지 역할을 모른다.
          const adoptedEditor = panel(adopted).getByRole("textbox", { name: "메시지", exact: true });
          await panel(adopted).getByRole("button", { name: "입력 잠금 풀기" }).click();
          const release = Promise.withResolvers();
          await page.route("**/api/v1/call", async route => {
            const req = route.request().postDataJSON();
            if (req.op === "threads" && req.open) await release.promise;
            await route.continue();
          });
          try {
            await page.reload();
            await panel(adopted).getByTestId("chat").waitFor();
            assert.equal(await adoptedEditor.count(), 0);
          } finally { release.resolve(); }
          await adoptedEditor.waitFor();
          if (width === 1280) {
            await page.keyboard.type("focus");
            assert.equal(await adoptedEditor.inputValue(), "focus");
          }
          await navigate(coordinator);
          await panel(coordinator).getByRole("textbox", { name: "메시지", exact: true }).waitFor();
          await navigate(worker);
          await editor.waitFor();
          await page.reload();
          await editor.fill("새로고침 뒤에도 입력");
          assert.equal(await unlock.count(), 0);
          assert.deepEqual(errors, []);
        } finally { await page.context().close(); }
      });
    }

    await step("일반 pane 재연결 중의 그림 첨부를 보존한다", async () => {
      const { page } = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 }, {
        hash: `#pane=${ordinary}`, serviceWorkers: "block", init: () => localStorage.setItem("aaa:default-view", "chat"),
      });
      const composer = page.getByTestId("chat-composer");
      const releaseImage = Promise.withResolvers();
      const releaseThreads = Promise.withResolvers();
      try {
        await composer.waitFor();
        await page.route("**/api/v1/panes/*/image", async route => {
          await releaseImage.promise;
          await route.continue();
        });
        await composer.locator('input[type="file"]').setInputFiles(`${root}/pic.png`);
        await composer.getByText("올리는 중", { exact: true }).waitFor();
        await page.route("**/api/v1/call", async route => {
          const req = route.request().postDataJSON();
          if (req.op === "threads" && req.open) await releaseThreads.promise;
          await route.continue();
        });
        await page.evaluate(() => {
          window.dispatchEvent(new Event("offline"));
          window.dispatchEvent(new Event("online"));
        });
        await composer.waitFor({ state: "detached" });
        releaseThreads.resolve();
        await composer.getByText("올리는 중", { exact: true }).waitFor();
        releaseImage.resolve();
        await composer.getByText("첨부됨", { exact: true }).waitFor();
      } finally {
        releaseImage.resolve();
        releaseThreads.resolve();
        await page.unrouteAll({ behavior: "wait" });
        await page.context().close();
      }
    });
  } finally { await wk.close(); }
}
