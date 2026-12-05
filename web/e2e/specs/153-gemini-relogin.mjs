import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import { aaa, browser, openSettings, pairPage, root, step, until, webkit } from "../lib/harness.mjs";
import { token } from "../../../scripts/fixture-secret.mjs";

export const labEnv = {
  HOME: root + "/home", AAA_TEST_USAGE_REFRESH_MS: "0",
  GEMINI_API_KEY: "", GOOGLE_API_KEY: "", GOOGLE_GENAI_USE_VERTEXAI: "", AGY_ADC_AUTH: "",
};
const email = "fixture@example.com";
const code = token("agy-web-login");
const url = "https://accounts.google.com/o/oauth2/v2/auth?redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&state=fixture";
const settings = labEnv.HOME + "/.gemini/antigravity-cli";
fs.mkdirSync(settings, { recursive: true });
fs.writeFileSync(settings + "/settings.json", "{}\n");
const command = root + "/agy";
const reset = new Date(Date.now() + 48 * 3_600_000).toISOString();
fs.writeFileSync(command, `#!/bin/sh
set -eu
case "$1" in
  usage)
    if [ -f "$HOME/lookup-failed" ]; then printf '%s\\n' 'HTTP 407 Proxy Authentication Required' >&2; exit 3; fi
    if [ ! -f "$HOME/signed-in" ]; then printf '%s\\n' 'Not logged in' >&2; exit 4; fi
    printf '%s\\n' 'Gemini Models\tWeekly Limit Remaining\t87.5%\t${reset}'
    ;;
  acp)
    test "$2" = --login
    printf 'Open this link in a browser to log in with Google: %s\\n' '${url}'
    IFS= read -r code
    test "$code" = '${code}'
    : > "$HOME/signed-in"
    printf 'Logged in as %s.\\n' '${email}'
    ;;
  *) exit 5 ;;
esac
`, { mode: 0o700 });
const hash = createHash("sha256").update(email).digest("hex");
fs.appendFileSync(root + "/c/agent.toml", `\n[harnesses.agy]\ncommand = ["${command}"]\n[agy]\nsubscription = "sample-gemini"\nlogin_sha256 = "${hash}"\n`);

fs.writeFileSync(labEnv.HOME + "/lookup-failed", "");

function machineNotices() {
  return aaa("inbox", "list", "demo", "--all", "--peek").items.filter(item => item.item_kind === "agy-login");
}

async function refresh(page) {
  return page.evaluate(async () => {
    const response = await fetch("/api/v1/usage?refresh=1");
    return (await response.json()).ok.agy_machines[0]?.problem;
  });
}

// 같은 브라우저의 다른 연결에도 진행 중인 인증 정보는 가지 않는다.
async function otherConnection(page) {
  return page.evaluate(() => new Promise(resolve => {
    const socket = new WebSocket(location.origin.replace(/^http/, "ws") + "/api/v1/agy-login");
    socket.onopen = () => socket.send(JSON.stringify({ op: "agy_login", action: { kind: "status" } }));
    socket.onmessage = event => { resolve(JSON.parse(event.data).err?.code); socket.close(); };
    socket.onerror = () => resolve("denied");
  }));
}

async function relogin(engine, width) {
  fs.writeFileSync(labEnv.HOME + "/lookup-failed", "");
  fs.rmSync(labEnv.HOME + "/signed-in", { force: true });
  const { page, errors } = await pairPage(engine, aaa("web", "pair").code, { width, height: 900 }, { touch: width < 600 });
  try {
    fs.unlinkSync(labEnv.HOME + "/lookup-failed");
    await until("머신별 로그인 필요 응답", async () => await refresh(page) === "expired");
    const toast = page.locator(".droplet-card").filter({ hasText: "로그인 필요" });
    await toast.waitFor();
    assert.match(await toast.innerText(), /Gemini · labA/);
    await toast.click();

    const accounts = page.getByRole("region", { name: "설정" });
    await accounts.getByRole("tabpanel", { name: "계정" }).waitFor();
    const row = accounts.getByTestId("gemini-account");
    await row.getByText(/등록됨 · 로그인 필요/).waitFor();
    const [notice] = machineNotices().filter(item => !item.done);
    assert.ok(notice);

    fs.writeFileSync(labEnv.HOME + "/lookup-failed", "");
    await until("프록시 인증은 조회 실패", async () => await refresh(page) === "failed");
    fs.unlinkSync(labEnv.HOME + "/lookup-failed");
    await until("같은 로그인 필요 상태", async () => await refresh(page) === "expired");
    assert.deepEqual(machineNotices().filter(item => !item.done).map(item => item.id), [notice.id]);

    const start = row.getByRole("button", { name: "labA 다시 로그인" });
    const card = accounts.getByTestId("gemini-login");
    const openGoogle = card.getByRole("button", { name: "Google 로그인 열기" });
    await start.click();
    await openGoogle.waitFor();
    assert.equal(await otherConnection(page), "not_found");
    await card.getByRole("button", { name: "취소", exact: true }).click();
    await card.getByText("로그인 취소됨").waitFor();
    await card.getByRole("button", { name: "닫기" }).click();

    await start.click();
    await openGoogle.waitFor();
    await page.context().route("https://accounts.google.com/**", route =>
      route.fulfill({ status: 200, contentType: "text/html; charset=utf-8", body: "<title>Google 로그인 모의 화면</title>" }));
    const [google] = await Promise.all([page.waitForEvent("popup"), openGoogle.click()]);
    try {
      await google.waitForURL(url);
      assert.equal(await google.evaluate(() => window.opener === null && document.referrer === ""), true);
    } finally { await google.close(); }

    await card.getByLabel("일회용 코드").fill(code);
    await card.getByRole("button", { name: "코드 보내기" }).click();
    await card.getByText("로그인 완료").waitFor();
    await row.getByText(/등록 계정과 일치/).waitFor();
    const meter = row.getByRole("meter", { name: "주간 남은 양" });
    await meter.waitFor();
    assert.equal(await meter.getAttribute("value"), "87.5");
    assert.equal(machineNotices().find(item => item.id === notice.id)?.done, true);
    for (const name of ["host", "agent"]) {
      const log = fs.readFileSync(root + "/" + name + ".log", "utf8");
      assert(!log.includes(code) && !log.includes(url), "로그인 자료가 실험실 로그에 남았다");
    }
    assert.deepEqual(errors, []);
  } finally {
    await page.context().close();
  }
}

export default async function () {
  if (!aaa("project", "list").projects.some(project => project.name === "demo")) aaa("project", "create", "demo");
  await step("PC Chromium Gemini 알림·재로그인과 복구", () => relogin(browser, 1280));
  await step("보기 기기의 Gemini 로그인 연결 거부", async () => {
    const { page } = await pairPage(browser, aaa("web", "pair", "--reader").code, { width: 1280, height: 900 });
    try {
      const accounts = await openSettings(page, "계정");
      await accounts.getByTestId("gemini-account").waitFor();
      assert.equal(await accounts.getByRole("button", { name: /다시 로그인/ }).count(), 0);
      assert.equal(await otherConnection(page), "denied");
    } finally { await page.context().close(); }
  });
  await step("휴대폰 WebKit Gemini 알림·재로그인과 복구", async () => {
    const engine = await webkit.launch();
    try { await relogin(engine, 390); } finally { await engine.close(); }
  });
}
