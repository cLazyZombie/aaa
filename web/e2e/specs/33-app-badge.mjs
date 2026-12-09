// 실제 host의 보고 수·결정 수와 브라우저 배지 기록을 함께 확인한다.
import assert from "node:assert/strict";
import fs from "node:fs";
import { root, aaa, step, browser, pairPage, inList, until, domIs } from "../lib/harness.mjs";

export default async function () {
  await step("보고서는 읽음 표시만 바뀌고 데스크톱 배지에는 확인 요청이 남는다", async () => {
    aaa("project", "create", "demo");
    fs.writeFileSync(`${root}/report-fixture.md`, "[진행 중] 배지 시험 준비\n");
    fs.writeFileSync(`${root}/badge-task.md`, "배지 시험\n");
    const thread = aaa("thread", "start", "demo", "--title", "배지 시험", "--profile", "fake",
      "--machine", "labA", "--kind", "dir", "--task-file", `${root}/badge-task.md`);
    await until("처음 보고 회수", () => aaa("thread", "show", thread.id).report_hash);

    const { page } = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 }, {
      serviceWorkers: "block",
      route: ["**/api/v1/push", async (route) => {
        const response = await route.fetch();
        const json = await response.json();
        json.ok.kinds.push("thread-state");
        await route.fulfill({ response, json });
      }],
      init: () => {
        Object.defineProperty(document, "hasFocus", { configurable: true, value: () => false });
        Object.defineProperty(navigator, "setAppBadge", { configurable: true, value: async (n) => {
          document.documentElement.dataset.appBadge = String(n);
        } });
        Object.defineProperty(navigator, "clearAppBadge", { configurable: true, value: async () => {
          document.documentElement.dataset.appBadge = "0";
        } });
      },
    });
    const appBadge = (count) => domIs(page, `설치 앱 배지 ${count}`,
      (n) => document.documentElement.dataset.appBadge === String(n), count);
    const apiBadge = () => page.evaluate(async () => (await (await fetch("/api/v1/app-badge")).json()).ok);
    const tabBadge = page.locator('link[rel="icon"][data-badge]');
    const report = `${thread.work_dir}/report.md`;
    try {
      await appBadge(0);
      await page.getByTestId(`thread-demo-${thread.id}`).waitFor({ state: "attached" });
      const input = `${root}/badge-report`;
      fs.mkdirSync(input);
      fs.writeFileSync(`${input}/index.html`, "<!doctype html><h1>배지 보고서</h1>");
      aaa("library", "publish", input, "--project", "demo", "--name", "badge", "--to-user");
      await domIs(page, "활동 막대의 안 본 보고서 한 건",
        () => document.querySelector('[data-testid="activity-badge-reports"]')?.textContent === "1");
      assert.equal(await page.locator("html").getAttribute("data-app-badge"), "0");
      assert.equal(await apiBadge(), 0);

      fs.writeFileSync(report, "[완료] 갱신한 완료 보고\n");
      const doneNotice = page.locator('.droplet[data-topic="reports"]');
      await doneNotice.locator(".droplet-card").waitFor();
      assert.equal(await tabBadge.count(), 0, "완료 보고가 탭에 숫자를 더했다");
      assert.equal(await apiBadge(), 0);
      await doneNotice.getByRole("button", { name: "닫기" }).click();

      fs.writeFileSync(report, "[결정 필요] 배지 선택\n\n## Questions\n### 1. 어느 쪽을 쓸까요\n\n- A 하나\n- B 둘\n");
      await page.locator('.droplet[data-topic="asks"] .droplet-card').waitFor();
      assert.equal(await page.evaluate(() => document.querySelector('link[rel="icon"][data-badge]')?.dataset.badge), "1");
      await appBadge(1);
      assert.equal(await apiBadge(), 1);

      await inList(page, "activity-reports");
      const published = page.getByTestId("report-demo-badge");
      await published.locator('[aria-label="안 봄"]').waitFor();
      await published.getByRole("button", { name: "열기", exact: true }).click();
      await page.frameLocator('[data-testid="report-frame"]').getByRole("heading", { name: "배지 보고서" }).waitFor();
      await domIs(page, "공개 보고서 읽음 표시", () =>
        document.querySelector('[data-testid="report-demo-badge"]')?.getAttribute("data-unseen") === "false");
      assert.equal(await apiBadge(), 1, "보고서 열람 뒤에도 결정은 남는다");

      aaa("thread", "resolve", thread.id);
      await appBadge(0);
    } finally {
      await page.context().close();
    }
  });
}
