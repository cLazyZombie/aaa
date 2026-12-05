// 같은 Gemini 계정은 한 번 표시하고, 하단 +N은 접힌 계정을 센다.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import { aaa, browser, inList, openSettings, pairPage, root, step, webkit } from "../lib/harness.mjs";

export const labEnv = { HOME: `${root}/home` };

function registerGeminiFixture() {
  const settings = `${labEnv.HOME}/.gemini/antigravity-cli`;
  fs.mkdirSync(settings, { recursive: true });
  fs.writeFileSync(`${settings}/settings.json`, "{}\n");
  const reset = new Date(Date.now() + 48 * 3_600_000).toISOString();
  const command = `${root}/agy`;
  fs.writeFileSync(command, `#!/bin/sh\ntest "$1" = usage || exit 2\nprintf '%s\\n' 'Gemini Models\tWeekly Limit Remaining\t82.5%\t${reset}'\n`, { mode: 0o700 });
  const login = createHash("sha256").update("fixture@example.com").digest("hex");
  fs.appendFileSync(`${root}/c/agent.toml`, `\n[harnesses.agy]\ncommand = ["${command}"]\n[agy]\nsubscription = "sample-gemini"\nlogin_sha256 = "${login}"\n`);
  fs.appendFileSync(`${root}/c/host.toml`, '\n[profiles.neon-low]\nagent = "agy"\nmodel = "gemini-4-neon-low"\neffort = "low"\n');
}

registerGeminiFixture();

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

async function checkSettings(engine, width) {
  const { page, errors } = await pairPage(engine, aaa("web", "pair").code, { width, height: 900 });
  try {
    const accounts = await openSettings(page, "계정");
    const gemini = accounts.getByTestId("gemini-account");
    const weekly = gemini.getByRole("meter", { name: "주간 남은 양" });
    await weekly.waitFor();
    assert.equal(await weekly.getAttribute("value"), "82.5");
    assert.match(await gemini.innerText(), /sample-gemini[\s\S]*등록됨 · 로그인됨 · 일치 미확인/);
    assert.match(await gemini.innerText(), /aaa account agy-login --machine labA/);
    const list = aaa("account", "list");
    assert.equal(list.gemini[0].windows[0].used_percent, 17.5);
    assert.equal(list.gemini[0].machines[0].login_matches, null);
    await accounts.getByRole("button", { name: "설정 닫기", exact: true }).click();
    await accounts.waitFor({ state: "detached" });

    const settings = await openSettings(page, "모델");
    const model = settings.getByTestId("models-agy").locator('li[data-model="gemini-4-neon-low"]');
    await model.getByText("profile neon-low", { exact: true }).waitFor();
    await model.getByRole("switch", { name: "gemini-4-neon-low 끄기" }).click();
    await model.and(page.locator('[data-enabled="off"]')).waitFor();
    assert.match(fs.readFileSync(`${root}/c/host.toml`, "utf8"), /\[models\.agy\]\ndisabled = \["gemini-4-neon-low"\]/);
    await model.getByRole("switch", { name: "gemini-4-neon-low 켜기" }).click();
    await model.and(page.locator('[data-enabled="on"]')).waitFor();
    assert.doesNotMatch(fs.readFileSync(`${root}/c/host.toml`, "utf8"), /\[models\.agy\]/);
    assert.deepEqual(errors, []);
  } finally { await page.context().close(); }
}

export default async function () {
  await step("PC Chromium 하단 Gemini 잔량과 머신별 초기화", async () => { await check(browser, 1280); });
  await step("PC Chromium Gemini 계정과 등록 모델", async () => { await checkSettings(browser, 1280); });
  await step("휴대폰 WebKit 하단 Gemini 잔량과 머신별 초기화", async () => {
    const wk = await webkit.launch();
    try { await check(wk, 390); } finally { await wk.close(); }
  });
  await step("휴대폰 WebKit Gemini 계정과 등록 모델", async () => {
    const wk = await webkit.launch();
    try { await checkSettings(wk, 390); } finally { await wk.close(); }
  });
}
