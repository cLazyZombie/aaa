// 같은 Gemini 계정은 한 번 표시하고, 하단 +N은 접힌 계정을 센다.
import assert from "node:assert/strict";
import { aaa, browser, inList, pairPage, step, webkit } from "../lib/harness.mjs";

async function check(engine, width) {
  const base = Date.now();
  const observed = new Date(base).toISOString();
  const window = (kind, used, hours) => ({
    kind, scope: null, used_percent: used, starts_at: null,
    resets_at: new Date(base + hours * 3_600_000).toISOString(), observed_at: observed,
  });
  const provider = (id, account, used) => ({
    id, key: account, account, plan: null, windows: [window("week", used, 48)], problem: null, checked_at: observed,
  });
  const machine = (key, name, session, week) => ({
    key: `agy:account:personal:${key}`, machine: name, subscription: "personal",
    windows: [window("session", session, 3), window("week", week, 96)], problem: null, checked_at: observed,
  });
  const usage = {
    providers: [provider("claude", "sample-a", 22), provider("claude", "sample-b", 93), provider("codex", "sample-c", 47)],
    agy: [{ subscription: "personal", machine: "mac-b", plan: null, buckets: [], received_at: observed, stale: true }],
    agy_machines: [machine("login-a", "mac-b", 31, 18)],
  };
  const { page, errors } = await pairPage(engine, aaa("web", "pair").code, { width, height: 900 }, {
    serviceWorkers: "block", route: [/\/api\/v1\/usage(?:\?refresh=1)?$/, route => route.fulfill({ json: { ok: usage } })],
  });
  try {
    const strip = page.getByTestId("usage-strip");
    await inList(page, strip);
    assert.deepEqual(await strip.locator(".usage-chip-value").allTextContents(), ["22%", "93%", "47%", "18%"]);
    assert.equal(await strip.locator(".usage-more").count(), 0);
    const gemini = strip.locator('[data-provider="agy"]');
    const icon = gemini.getByRole("img", { name: "Gemini" });
    assert.deepEqual(await icon.evaluate(async el => { await el.decode(); return [el.width, el.height]; }), [14, 14]);
    assert.equal(await gemini.locator(".usage-chip-bar").evaluate(el => el.style.getPropertyValue("--fill")), "18%");
    const dialog = page.getByRole("dialog", { name: "구독 사용량" });
    const first = dialog.getByRole("region", { name: "Gemini · personal · mac-b", exact: true });
    assert.equal(await dialog.getByRole("region", { name: /^Gemini/ }).count(), 1);
    assert.equal(await first.getByRole("meter", { name: "주간" }).getAttribute("aria-valuenow"), "18");
    assert.equal(await first.getByRole("meter", { name: "세션" }).getAttribute("aria-valuenow"), "31");
    assert.equal(await first.getByText(/뒤 초기화/).count(), 2);

    // 보이는 별칭이 같아도 로그인 식별자가 다른 계정은 접힌 계정 수에 더한다.
    usage.agy_machines.push(machine("login-b", "mac-d", 65, 57));
    await dialog.getByRole("button", { name: "다시 읽기" }).click();
    const second = dialog.getByRole("region", { name: "Gemini · personal · mac-d", exact: true });
    await second.getByRole("meter", { name: "주간" }).waitFor();
    assert.equal(await strip.locator(".usage-more").textContent(), "+1");
    assert.equal(await dialog.getByRole("region", { name: /^Gemini/ }).count(), 2);
    assert.equal(await second.getByRole("meter", { name: "주간" }).getAttribute("aria-valuenow"), "57");
    assert.deepEqual(errors, []);
  } finally { await page.context().close(); }
}

export default async function () {
  await step("PC Chromium 하단 Gemini 잔량과 머신별 초기화", async () => { await check(browser, 1280); });
  await step("휴대폰 WebKit 하단 Gemini 잔량과 머신별 초기화", async () => {
    const wk = await webkit.launch();
    try { await check(wk, 390); } finally { await wk.close(); }
  });
}
