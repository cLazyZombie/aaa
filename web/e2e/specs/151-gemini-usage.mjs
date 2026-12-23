// 같은 Gemini 계정은 한 번 표시하고, 하단 +N은 접힌 계정을 센다.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import { aaa, browser, inList, openSettings, pairPage, root, shot, step, webkit } from "../lib/harness.mjs";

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

    // 보이는 별칭이 같아도 로그인 식별자가 다른 계정은 따로 센다.
    usage.agy_machines.push(machine("login-b", "mac-d", 65, 57));
    await dialog.getByRole("button", { name: "다시 읽기" }).click();
    const second = dialog.getByRole("region", { name: "Gemini · personal · mac-d", exact: true });
    await second.getByRole("meter", { name: "주간" }).waitFor();
    assert.deepEqual(await strip.locator(".usage-chip-value").allTextContents(), ["22%", "93%", "47%", "18%", "57%"]);
    assert.equal(await strip.locator(".usage-more").count(), 0);
    assert.equal(await dialog.getByRole("region", { name: /^Gemini/ }).count(), 2);
    assert.equal(await second.getByRole("meter", { name: "주간" }).getAttribute("aria-valuenow"), "57");
    assert.deepEqual(errors, []);
  } finally { await page.context().close(); }
}

/** 계정 4~7개: 넓으면 6개까지 두고, 좁으면 잘리지 않게 접는다. Gemini는 맨 뒤에 있어도 남는다 */
async function checkFold(engine, name, width, sizes) {
  const observed = new Date().toISOString();
  const week = used => ({ kind: "week", scope: null, used_percent: used, starts_at: null, resets_at: null, observed_at: observed });
  const used = [22, 93, 0, 41, 68, 100];
  const usage = { providers: [], agy: [], agy_machines: [] };
  const { page, errors } = await pairPage(engine, aaa("web", "pair").code, { width, height: 700 }, { deviceScaleFactor: 2,
    serviceWorkers: "block", route: [/\/api\/v1\/usage(?:\?refresh=1)?$/, route => route.fulfill({ json: { ok: usage } })],
  });
  const strip = page.getByTestId("usage-strip");
  const accounts = count => {
    usage.providers = used.slice(0, count - 1).map((value, index) => ({
      id: index % 3 === 2 ? "codex" : "claude", key: `sample-${index}`, account: `sample-${index}`, plan: null,
      windows: [week(value)], problem: null, checked_at: observed,
    }));
    usage.agy_machines = [{ key: "agy:account:personal:login-a", machine: "mac-b", subscription: "personal", windows: [week(97)], problem: null, checked_at: observed }];
  };
  try {
    accounts(4);
    await page.reload();
    const dialog = page.getByRole("dialog", { name: "구독 사용량" });
    for (const count of [4, 5, 6, 7]) {
      accounts(count);
      await inList(page, strip);
      await dialog.getByRole("button", { name: "다시 읽기" }).click();
      await dialog.getByRole("region").nth(count - 1).waitFor();
      assert.equal(await dialog.getByRole("region").count(), count);
      await strip.click();
      await dialog.waitFor({ state: "detached" });
      for (const [size, key, full, atLeast = 0, atMost = width] of sizes) {
        if (key) await page.getByTestId("sidebar-resizer").press(key);
        // 옆 칸이 그 폭이 되고 칩을 다시 맞춘 화면을 기다린다
        await page.waitForFunction(({ atLeast, atMost, chips }) => {
          const el = document.querySelector('[data-testid="usage-strip"]');
          const row = el.closest(".foot-row").getBoundingClientRect().width;
          return row >= atLeast && row <= atMost && el.lastElementChild.getBoundingClientRect().right <= el.getBoundingClientRect().right + 0.5
            && (chips === null || el.querySelectorAll(".usage-chip").length === chips);
        }, { atLeast, atMost, chips: full ? Math.min(count, 6) : null });
        const seen = await strip.evaluate(el => {
          const row = el.closest(".foot-row").getBoundingClientRect();
          const box = el.getBoundingClientRect();
          return {
            values: [...el.querySelectorAll(".usage-chip-value")].map(node => node.textContent),
            more: el.querySelector(".usage-more")?.textContent ?? "",
            providers: [...el.querySelectorAll(".usage-chip")].map(node => node.dataset.provider),
            spill: Math.max(...[...el.children].map(node => node.getBoundingClientRect().right)) - box.right,
            // 숨은 줄에서 잰 폭이 실제 칩 폭과 같아야 맞게 접는다
            drift: Math.abs(el.querySelector(".usage-chip").getBoundingClientRect().width
              - el.parentElement.querySelector(".usage-measure .usage-chip").getBoundingClientRect().width),
            row: row.width, outside: Math.max(row.left - box.left, box.right - row.right),
          };
        });
        const label = `${name}-${size}-${count}`;
        console.log(`  ${label}: 줄 ${Math.round(seen.row)}px · ${seen.values.join(" ")} ${seen.more}`);
        const shown = seen.values.length;
        assert.ok(seen.spill <= 0.5 && seen.outside <= 0.5, `${label} 잘림 ${JSON.stringify(seen)}`);
        assert.ok(seen.drift < 0.05, `${label} 잰 폭과 다름 ${seen.drift}`);
        assert.equal(seen.more, shown < count ? `+${count - shown}` : "", label);
        assert.deepEqual(seen.values, [...used.slice(0, shown - 1).map(value => `${value}%`), "97%"], label);
        assert.equal(seen.providers.at(-1), "agy", label);
        if (full) assert.equal(shown, Math.min(count, 6), label);
        else assert.ok(shown >= 3, label);
        await shot(page, `usage-${label}`);
      }
    }
    assert.deepEqual(errors, []);
  } finally { await page.context().close(); }
}

/** 옛 agent가 보낸 긴 구독 별칭은 말줄임하고, 다른 계정과 +N을 밀어내지 않는다 */
async function checkLegacy(engine, width) {
  const observed = new Date().toISOString();
  const week = { kind: "week", scope: null, used_percent: 22, starts_at: null, resets_at: null, observed_at: observed };
  const usage = {
    providers: [0, 1, 2, 3, 4].map(index => ({ id: "claude", key: `old-${index}`, account: `old-${index}`, plan: null, windows: [week], problem: null, checked_at: observed })),
    agy: [{ subscription: "sample-long-gemini-subscription-alias", machine: "mac-b", plan: null, buckets: [], received_at: observed, stale: false }], agy_machines: [],
  };
  const { page, errors } = await pairPage(engine, aaa("web", "pair").code, { width, height: 700 }, {
    serviceWorkers: "block", route: [/\/api\/v1\/usage(?:\?refresh=1)?$/, route => route.fulfill({ json: { ok: usage } })],
  });
  try {
    const strip = page.getByTestId("usage-strip");
    await inList(page, strip);
    const seen = await strip.evaluate(el => ({
      providers: [...el.querySelectorAll(".usage-chip")].map(node => node.dataset.provider),
      more: el.querySelector(".usage-more")?.textContent,
      spill: el.lastElementChild.getBoundingClientRect().right - el.getBoundingClientRect().right,
    }));
    assert.ok(seen.spill <= 0.5, JSON.stringify(seen));
    assert.ok(seen.providers.length >= 3, JSON.stringify(seen));
    assert.equal(seen.providers.at(-1), "agy");
    assert.equal(seen.more, `+${6 - seen.providers.length}`);
    assert.deepEqual(errors, []);
  } finally { await page.context().close(); }
}

/** 순서를 바꾸고 숨긴 뒤에도 보이는 계정만 센다: 숨긴 계정은 칸에도 +N에도 들지 않는다 */
async function checkOrder(engine) {
  const observed = new Date().toISOString();
  const week = used => ({ kind: "week", scope: null, used_percent: used, starts_at: null, resets_at: null, observed_at: observed });
  const base = { plan: null, problem: null, checked_at: observed };
  const usage = {
    providers: [11, 12, 13, 14, 15, 16, 17].map((value, index) => ({ ...base, id: "claude", key: `order-${index}`, account: `order-${index}`, windows: [week(value)] })),
    agy: [], agy_machines: [{ ...base, key: "agy:account:order:login", machine: "mac-b", subscription: "order", windows: [week(97)] }],
  };
  const { page, errors } = await pairPage(engine, aaa("web", "pair").code, { width: 1280, height: 900 }, {
    serviceWorkers: "block", route: [/\/api\/v1\/usage(?:\?refresh=1)?$/, route => route.fulfill({ json: { ok: usage } })],
  });
  try {
    const strip = page.getByTestId("usage-strip");
    await inList(page, strip);
    await page.getByTestId("sidebar-resizer").press("End");
    const shows = async (values, more) => {
      await page.waitForFunction(text => document.querySelector('[data-testid="usage-strip"]')?.textContent === text, `${values.map(value => `${value}%`).join("")}${more}`);
    };
    await shows([11, 12, 13, 14, 15, 97], "+2");
    const settings = await openSettings(page, "사용량");
    const press = (name, role = "button") => settings.getByRole(role, { name, exact: true }).click();
    // 맨 뒤 Claude를 두 칸 올리면 보이는 칸에 들어온다
    await press("Claude · order-6 위로");
    await press("Claude · order-6 위로");
    await shows([11, 12, 13, 14, 17, 97], "+2");
    await press("Claude · order-1 보이기", "switch");
    await shows([11, 13, 14, 17, 15, 97], "+1");
    await press("Claude · order-0 보이기", "switch");
    await shows([13, 14, 17, 15, 16, 97], "");
    await press("Gemini · order · mac-b 보이기", "switch");
    await shows([13, 14, 17, 15, 16], "");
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
    await gemini.getByRole("button", { name: "labA 다시 로그인" }).waitFor();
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
  await step("PC Chromium 옆 칸 폭에 맞춘 사용량 칩 수", async () => {
    await checkFold(browser, "pc", 1280, [["wide", "End", true, 400], ["narrow", "Home", false, 0, 240]]);
  });
  await step("PC Chromium 순서·숨김을 정한 사용량 칩 수", async () => { await checkOrder(browser); });
  await step("휴대폰 WebKit 폭에 맞춘 사용량 칩 수", async () => {
    const wk = await webkit.launch();
    try {
      await checkFold(wk, "phone390", 390, [["drawer", null, false]]);
      await checkFold(wk, "phone320", 320, [["drawer", null, false]]);
      await checkLegacy(wk, 320);
    } finally { await wk.close(); }
  });
  await step("휴대폰 WebKit 하단 Gemini 잔량과 머신별 초기화", async () => {
    const wk = await webkit.launch();
    try { await check(wk, 390); } finally { await wk.close(); }
  });
  await step("휴대폰 WebKit Gemini 계정과 등록 모델", async () => {
    const wk = await webkit.launch();
    try { await checkSettings(wk, 390); } finally { await wk.close(); }
  });
}
