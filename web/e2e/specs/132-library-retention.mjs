// 필요: 실제 웹 입력→host.toml 저장→재조회와 정리 미리보기가 같은 host 전체 한도를 쓰는 계약을 지킨다(t-1710).
// 새 보고서가 올라올 때 목록만 다시 읽고 용량은 묻지 않는 계약도 지킨다(t-3499: 묻기가 겹쳐 host가 멈췄다).
import assert from "node:assert/strict";
import fs from "node:fs";
import { base, browser, domIs, root, step, webkit, aaa, pairPage, openSettings, shot } from "../lib/harness.mjs";

const call = (page, request) => page.evaluate(async (request) => {
  const r = await fetch("/api/v1/call", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(request) });
  return r.json();
}, request);

async function check(page, phone) {
  const settings = await openSettings(page, "보고서");
  const days = settings.getByRole("spinbutton", { name: "보존 기간 (일)", exact: true });
  const mb = settings.getByRole("spinbutton", { name: "사본 용량 (MiB)", exact: true });
  const save = settings.getByRole("button", { name: "저장", exact: true });
  await days.waitFor();
  assert.equal(await days.inputValue(), "30");
  assert.equal(await mb.inputValue(), "20480");
  await days.fill("-1");
  await settings.getByRole("alert").waitFor();
  assert.equal(await save.isDisabled(), true);
  await days.fill("0.5");
  assert.equal(await save.isDisabled(), true);
  await days.fill("1");
  await mb.fill("1");
  await save.click();
  await settings.getByRole("status").filter({ hasText: "저장됨" }).waitFor();
  assert.match(fs.readFileSync(`${root}/c/host.toml`, "utf8"), /library_max_days = 1\n/);
  assert.match(fs.readFileSync(`${root}/c/host.toml`, "utf8"), /library_max_mb = 1\n/);
  const usage = await call(page, { op: "library_usage" });
  assert.equal(usage.ok.max_days, 1);
  assert.equal(usage.ok.max_size, 1048576);
  const plan = await call(page, { op: "library_prune_preview", project: null, older_than_days: null });
  assert.equal(plan.ok.max_days, 1);
  assert.equal(plan.ok.max_size, 1048576);
  await shot(page, `library-retention-${phone ? "phone" : "pc"}`);
  await days.fill("0");
  await mb.fill("0");
  await save.click();
  await settings.getByRole("status").filter({ hasText: "저장됨" }).waitFor();
  await settings.getByRole("button", { name: "설정 닫기", exact: true }).click();
  await settings.waitFor({ state: "detached" });
  await page.reload();
  const reopened = await openSettings(page, "보고서");
  const restored = reopened.getByRole("spinbutton", { name: "보존 기간 (일)", exact: true });
  await restored.waitFor();
  assert.equal(await restored.inputValue(), "0");
  assert.equal(await reopened.getByRole("spinbutton", { name: "사본 용량 (MiB)", exact: true }).inputValue(), "0");
  await restored.fill("30");
  await reopened.getByRole("spinbutton", { name: "사본 용량 (MiB)", exact: true }).fill("20480");
  await reopened.getByRole("button", { name: "저장", exact: true }).click();
  await reopened.getByRole("status").filter({ hasText: "저장됨" }).waitFor();
  await reopened.getByRole("button", { name: "설정 닫기", exact: true }).click();
  await reopened.waitFor({ state: "detached" });
}

/** 이 화면이 부른 API 이름을 모은다 */
function recordOps() {
  const ops = (window.__ops = []);
  const real = window.fetch;
  window.fetch = function (input, init) {
    if (String(typeof input === "string" ? input : input.url).endsWith("/api/v1/call")) ops.push(JSON.parse(init.body).op);
    return real.call(this, input, init);
  };
}

const opCount = (page, op) => page.evaluate((op) => window.__ops.filter((x) => x === op).length, op);

function publish(name) {
  const dir = `${root}/usage-${name}`;
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(`${dir}/index.html`, `<!doctype html><p>${name}</p>`);
  aaa("library", "publish", dir, "--name", name);
}

async function checkUsageRequests(viewer) {
  const { page } = viewer;
  const row = (name) => page.getByTestId(`report-demo-${name}`);
  await page.goto(`${base}#reports`);
  await domIs(page, "보고서 목록과 용량", () => document.querySelector('[data-testid="reports-panel"]')?.dataset.status === "ready"
    && window.__ops.includes("library_usage"));
  await page.getByTestId("reports-tab-work").click();
  const first = await opCount(page, "library_usage");
  const lists = await opCount(page, "library_reports");
  for (const name of ["usage-a", "usage-b"]) {
    publish(name);
    await row(name).waitFor();
  }
  assert.ok(await opCount(page, "library_reports") > lists, "목록은 다시 읽는다");
  assert.equal(await opCount(page, "library_usage"), first, "새 보고서에는 용량을 다시 묻지 않는다");
  // 다른 화면에 갔다 돌아오면 그때 값을 한 번 묻는다.
  await page.goto(`${base}#tasks`);
  await domIs(page, "보고서 화면이 숨음", () => document.querySelector('[data-testid="reports-view"]')?.dataset.shown === "false");
  await page.goto(`${base}#reports`);
  await domIs(page, "돌아와 용량을 물음", (n) => window.__ops.filter((x) => x === "library_usage").length === n, first + 1);
  assert.deepEqual(viewer.errors, []);
}

export default async function ({ ctl, page }) {
  await step("새 보고서에는 목록만 다시 읽고 용량은 화면을 볼 때 묻는다", async () => {
    aaa("project", "create", "demo");
    const viewer = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 }, { init: recordOps });
    try { await checkUsageRequests(viewer); } finally { await viewer.page.context().close(); }
  });
  await step("PC에서 보존 한도 입력·저장·새로 읽기", async () => {
    await check(page, false);
    assert.deepEqual(ctl.errors, []);
  });
  await step("휴대폰 WebKit에서 보존 한도 입력·저장·새로 읽기", async () => {
    const wk = await webkit.launch();
    try {
      const phone = await pairPage(wk, aaa("web", "pair").code, { width: 390, height: 844 });
      try {
        await check(phone.page, true);
        assert.deepEqual(phone.errors, []);
      } finally { await phone.page.context().close(); }
    } finally { await wk.close(); }
  });
}
