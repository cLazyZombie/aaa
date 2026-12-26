// 필요: md를 꾸민 모습과 원문으로 바꿔 본다(t-3408, plan §8.575). 앱 안 창과 앱 밖 페이지(공유 주소)를 실제 host로 연다. 공유 주소에는
// 남이 쓴 md가 올 수 있어 HTML·script·javascript: 링크가 실행되지 않고 보고서 폴더 밖을 읽지 못하는 것을 Chromium·WebKit에서 본다.
import assert from "node:assert/strict";
import fs from "node:fs";
import { createHash } from "node:crypto";
import zlib from "node:zlib";
import { root, base, aaa, until, step, browser, webkit, pairPage, domIs, shot, finishFixtureFollowups } from "../lib/harness.mjs";

const FILLER = Array.from({ length: 40 }, (_, i) => `${i + 1}번째 문단이다. 문서를 넘겼다가 돌아와도 보던 자리여야 한다.`).join("\n\n");
const DESIGN = `# 설계 문서

앞 내용이다. [둘째 절](#둘째-절)로 가거나 [다음 문서](more.md)를 연다.

![그림](pic.png)

| 항목 | 값 |
|---|---|
| **굵게** | \`code\` |

${FILLER}

## 둘째 절

끝 내용이다. [이어 읽기](more.md)
`;
// 혼자 선 그림이 없는 글: 표 속 그림은 주소를 받는 동안 글자뿐이라 자리를 미리 차지하지 않는다
const TABLE = `# 표 문서\n\n| 그림 |\n|---|\n| ![세로](tall.png) |\n\n${FILLER}\n\n[이어 읽기](more.md)\n`;
/** 가로 10, 세로 300의 흰 PNG */
const tallPng = () => {
  const chunk = (type, data) => {
    const body = Buffer.concat([Buffer.from(type), data]);
    const [size, crc] = [Buffer.alloc(4), Buffer.alloc(4)];
    size.writeUInt32BE(data.length);
    crc.writeUInt32BE(zlib.crc32(body));
    return Buffer.concat([size, body, crc]);
  };
  const head = Buffer.alloc(13);
  head.writeUInt32BE(10, 0);
  head.writeUInt32BE(300, 4);
  head[8] = 8; // 8비트 회색조
  const rows = zlib.deflateSync(Buffer.concat(Array.from({ length: 300 }, () => Buffer.from([0, ...Array(10).fill(255)]))));
  return Buffer.concat([Buffer.from("89504e470d0a1a0a", "hex"), chunk("IHDR", head), chunk("IDAT", rows), chunk("IEND", Buffer.alloc(0))]);
};
const HOSTILE = `# 남이 쓴 글

<script>window.__ran = "script"; document.title = "ran"</script>

<img src="x" onerror="window.__ran = 'onerror'">

<iframe src="javascript:parent.__ran='iframe'"></iframe>

[나쁜 링크](javascript:window.__ran='link') [자료 링크](data:text/html,<script>1</script>) [좋은 링크](https://example.com/ok)

[밖](../../../secret.md) [앱](/api/v1/me) [숨은 파일](.env)

![밖 그림](../../../secret.png) ![바깥 그림](https://example.com/track.png)

</script><script>window.__ran = "close"</script>
`;
const BROKEN = "# 깨진 글\n\n| 표 | 끝\n|---\n| **안 닫힘 | `코드\n\n[링크](\n\n```js\nconst 안닫힘 = 1;\n";
const NOTE = "\uFEFF# 메모\n\n한 파일만 읽는 주소다.\n";
const UPLOAD = `${createHash("sha256").update(NOTE).digest("hex").slice(0, 16)}.md`;
const h1 = (text) => document.querySelector(".markdown-h1")?.textContent === text;
const inViewer = (text) => document.querySelector('[data-testid="file-viewer"] .markdown-h1')?.textContent === text;
const noViewer = () => !document.querySelector('[data-testid="file-viewer"]');

export default async function () {
  let wk, shared, thread, task;
  const made = [];
  const screens = [];
  try {
  await step("준비: 공유 보고서와 md를 링크한 질문", async () => {
    aaa("project", "create", "demo");
    const input = `${root}/shared`;
    fs.mkdirSync(`${input}/docs`, { recursive: true });
    fs.copyFileSync(`${root}/pic.png`, `${input}/docs/pic.png`);
    fs.writeFileSync(`${input}/index.html`, '<!doctype html><meta charset="utf-8"><h1>웹 보고서</h1><a id="md" href="docs/design.md">설계 문서</a>');
    fs.writeFileSync(`${input}/docs/design.md`, DESIGN);
    fs.writeFileSync(`${input}/docs/more.md`, "# 다음 문서\n\n[처음으로](design.md)\n");
    fs.writeFileSync(`${input}/docs/hostile.md`, HOSTILE);
    fs.writeFileSync(`${input}/docs/broken.md`, BROKEN);
    fs.writeFileSync(`${input}/docs/big.md`, `# 큰 글\n\n${"한 줄이 이어진다.\n".repeat(24_000)}끝줄\n`);
    fs.writeFileSync(`${root}/projects/secret.md`, "비밀");
    shared = new URL(aaa("library", "publish", input, "--project", "demo", "--name", "mdshare").base, base).href;

    fs.writeFileSync(`${root}/md-task.md`, "문서 보기 확인\n");
    thread = aaa("thread", "start", "demo", "--title", "문서 보기", "--machine", "labA", "--profile", "fake", "--kind", "dir", "--task-file", `${root}/md-task.md`);
    await until("첫 보고", () => aaa("thread", "show", thread.id).report_hash);
    const lib = `${thread.work_dir}/library`;
    fs.mkdirSync(lib, { recursive: true });
    fs.copyFileSync(`${root}/pic.png`, `${lib}/pic.png`);
    fs.writeFileSync(`${lib}/design.md`, DESIGN);
    fs.writeFileSync(`${lib}/table.md`, TABLE);
    fs.writeFileSync(`${lib}/tall.png`, tallPng());
    fs.writeFileSync(`${lib}/more.md`, "# 다음 문서\n\n짧은 글이다.\n");
    fs.writeFileSync(`${lib}/links.md`, "# 링크 모음\n\n[웹 페이지](page.html) [빈칸 이름](my%20doc.md) [앱 주소](/../../api/v1/me)\n");
    fs.writeFileSync(`${lib}/my doc.md`, "# 빈칸 이름 문서\n");
    fs.writeFileSync(`${lib}/page.html`, '<!doctype html><meta charset="utf-8"><h1 id="t">웹 페이지</h1><a id="md" href="more.md">다음 문서</a>');
    const cwd = aaa("thread", "show", thread.id).cwd;
    fs.mkdirSync(`${cwd}/notes`, { recursive: true });
    fs.writeFileSync(`${cwd}/notes/one.md`, NOTE);
    fs.writeFileSync(`${cwd}/notes/big.md`, `# 큰 메모\n\n${"메모가 이어진다.\n".repeat(24_000)}끝줄\n`);
    fs.mkdirSync(`${root}/projects/demo/uploads`, { recursive: true });
    fs.writeFileSync(`${root}/projects/demo/uploads/${UPLOAD}`, NOTE);
    aaa("task", "add", "첨부 확인", "--note", `[첨부 메모.md](uploads/${UPLOAD})`);
    task = aaa("task", "list").tasks.find((t) => t.title === "첨부 확인");
    const body = "[결정 필요] 질문 1개: 설계\n\n[설계 문서](library/design.md)와 [링크 모음](library/links.md), [메모](notes/one.md), [큰 메모](notes/big.md)를 본다.\n\n## Questions\n### 1. 이 설계로 할까요\n[설계 문서](library/design.md) [표 문서](library/table.md)\n\n- A 한다 (추천) — 바로 시작\n- B 보류 — 다시 쓴다\n";
    fs.writeFileSync(`${thread.work_dir}/report.md`, body);
    const hash = createHash("sha256").update(body).digest("hex");
    await until("질문 보고 수집", () => aaa("thread", "show", thread.id).report_hash === hash);
    wk = await webkit.launch();
    for (const [name, engine] of [["chromium", browser], ["webkit", wk]])
      for (const [size, viewport] of [["wide", { width: 1280, height: 860 }], ["phone", { width: 390, height: 844 }]]) screens.push({ tag: `${name}-${size}`, engine, viewport, phone: size === "phone" });
  });

  const outside = async ({ engine, viewport }) => {
    const ctx = await engine.newContext({ viewport, hasTouch: viewport.width < 700, isMobile: viewport.width < 700 });
    made.push(ctx);
    const page = await ctx.newPage();
    const errors = [];
    const asked = [];
    page.on("pageerror", (e) => errors.push(e.message));
    page.on("request", (r) => asked.push(r.url()));
    return { page, errors, asked };
  };

  await step("공유 주소: 꾸밈·원문, 절 링크, 다음 문서와 뒤로, 휴대폰 폭", async () => {
    await Promise.all(screens.map(async (s) => {
      const { page, errors } = await outside(s);
      await page.goto(`${shared}docs/design.md`);
      await domIs(page, `${s.tag} 꾸민 문서`, h1, "설계 문서");
      await domIs(page, `${s.tag} 그림`, () => document.querySelector("img.markdown-image")?.naturalWidth > 0);
      assert.equal(await page.locator("table strong").textContent(), "굵게");
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth), 0, `${s.tag} 옆으로 밀리지 않는다`);
      await shot(page, `md-page-${s.tag}`);
      await page.getByRole("button", { name: "원문" }).click();
      await domIs(page, `${s.tag} 원문`, () => document.querySelector(".file-viewer-text")?.textContent.includes("# 설계 문서") && !document.querySelector(".markdown-h1"));
      await page.getByRole("button", { name: "꾸밈" }).click();
      await page.getByRole("button", { name: "둘째 절" }).click();
      await domIs(page, `${s.tag} 둘째 절로`, () => { const r = document.querySelector(".markdown-h2").getBoundingClientRect(); return r.top >= 0 && r.bottom <= innerHeight; });
      await page.getByRole("link", { name: "이어 읽기" }).click();
      await domIs(page, `${s.tag} 다음 문서`, h1, "다음 문서");
      await page.goBack();
      await domIs(page, `${s.tag} 뒤로`, h1, "설계 문서");
      const download = await page.locator('a[aria-label="내려받기"]').getAttribute("href");
      const res = await page.context().request.get(new URL(download, `${shared}docs/design.md`).href);
      assert.equal(await res.text(), DESIGN);
      assert.match(res.headers()["content-disposition"], /^attachment/);
      // 웹 보고서 안 md 링크도 같은 페이지다
      await page.goto(shared);
      await page.locator("#md").click();
      await domIs(page, `${s.tag} 웹 보고서에서`, h1, "설계 문서");
      assert.deepEqual(errors, [], s.tag);
    }));
  });

  await step("공유 주소의 남이 쓴 md: 아무것도 실행되지 않고 폴더 밖을 묻지 않는다", async () => {
    await Promise.all(screens.map(async (s) => {
      const { page, asked } = await outside(s);
      await page.goto(`${shared}docs/hostile.md`);
      await domIs(page, `${s.tag} 남이 쓴 글`, h1, "남이 쓴 글");
      // 그림 자리는 주소를 푼 뒤에 링크나 글자로 바뀐다
      await domIs(page, `${s.tag} 바깥 그림은 링크로`, () => document.querySelector('.markdown a[href="https://example.com/track.png"]') !== null);
      const seen = await page.evaluate(() => ({
        ran: window.__ran ?? null, title: document.title, origin: window.origin,
        text: document.querySelector(".markdown").textContent,
        links: [...document.querySelectorAll(".markdown a")].map((a) => a.getAttribute("href")),
        injected: document.querySelectorAll(".markdown script, .markdown iframe, .markdown img").length,
      }));
      assert.equal(seen.ran, null, s.tag);
      assert.equal(seen.title, "hostile.md", s.tag);
      assert.equal(seen.origin, "null", `${s.tag} opaque origin`);
      assert.ok(seen.text.includes('window.__ran = "script"') && seen.text.includes("onerror="), `${s.tag} HTML은 글자로 보인다`);
      assert.deepEqual(seen.links, ["https://example.com/ok", "https://example.com/track.png"], `${s.tag} http 주소만 링크로 남고 바깥 그림은 읽지 않고 링크로 보인다`);
      assert.equal(seen.injected, 0, s.tag);
      for (const url of asked) assert.ok(url.startsWith(shared), `${s.tag} 폴더 밖 요청 ${url}`);
      // 파서를 지나 script가 돌았다고 해도 CSP가 막는다. 읽기 실패만 보면 CORS가 막은 것과 구별되지 않으므로 CSP 위반 사건을 본다
      const blocked = await page.evaluate(async (outside) => {
        const seen = [];
        let changed = () => {};
        document.addEventListener("securitypolicyviolation", (e) => { seen.push(`${e.effectiveDirective} ${e.blockedURI}`); changed(); });
        const el = document.createElement("script");
        el.textContent = "window.__ran = 'inline'";
        document.body.append(el);
        for (const path of ["/api/v1/me", "/"]) await fetch(outside + path).catch(() => {});
        // 사건은 뒤따라온다. 시한은 오지 않을 때의 실패 한도다
        await new Promise((done) => { changed = () => { if (seen.length >= 3) done(); }; changed(); setTimeout(done, 5000); });
        let cookie = "막힘";
        try { cookie = document.cookie; } catch { /* opaque origin */ }
        return { ran: window.__ran ?? null, seen: seen.sort(), cookie };
      }, new URL(shared).origin);
      const { origin } = new URL(shared);
      assert.deepEqual(blocked, { ran: null, seen: [`connect-src ${origin}/`, `connect-src ${origin}/api/v1/me`, "script-src-elem inline"], cookie: "막힘" }, s.tag);
    }));
  });

  await step("큰 md·깨진 md·폐기한 주소", async () => {
    await Promise.all(screens.map(async (s) => {
      const { page, errors } = await outside(s);
      await page.goto(`${shared}docs/big.md`);
      await domIs(page, `${s.tag} 큰 글`, () => /전체 .+ 중 처음 .+만 보입니다/.test(document.querySelector(".doc-page-cut")?.textContent ?? ""));
      if (s.phone) await shot(page, `md-big-${s.tag}`);
      await page.getByRole("link", { name: "원문 전체 보기" }).click();
      await domIs(page, `${s.tag} 원문 전체`, () => document.body.textContent.trimEnd().endsWith("끝줄"));
      await page.goto(`${shared}docs/broken.md`);
      await domIs(page, `${s.tag} 깨진 글`, h1, "깨진 글");
      assert.ok((await page.locator(".markdown-code").textContent()).includes("const 안닫힘 = 1;"), s.tag);
      assert.deepEqual(errors, [], s.tag);
    }));
  });

  await step("앱 안: 질문의 md 링크는 파일 보기로 열리고, 문서를 넘겼다 돌아오면 보던 자리다", async () => {
    // 새 짝짓기 번호는 앞 번호를 무효로 한다: 짝짓기만 차례로 한다
    const paired = [];
    for (const s of screens) {
      const x = await pairPage(s.engine, aaa("web", "pair").code, s.viewport);
      made.push(x.page.context());
      paired.push({ s, ...x });
    }
    await Promise.all(paired.map(async ({ s, page, errors }) => {
      await page.evaluate((id) => { location.hash = `question=${id}`; }, thread.id);
      const link = page.getByTestId(`thread-ask-${thread.id}`).getByRole("link", { name: "설계 문서" }).first();
      const viewer = page.getByTestId("file-viewer");
      await link.click();
      await domIs(page, `${s.tag} 파일 보기`, inViewer, "설계 문서");
      await domIs(page, `${s.tag} 그림`, () => document.querySelector('[data-testid="file-viewer"] img.markdown-image')?.naturalWidth > 0);
      assert.equal(page.context().pages().length, 1, `${s.tag} 새 탭을 열지 않는다`);
      await viewer.evaluate((el) => Promise.all(el.getAnimations().map((a) => a.finished)));
      assert.match(await viewer.locator(".file-viewer-size").textContent(), /^\d+(\.\d+)? KB$/, `${s.tag} 압축해 온 글의 크기`);
      await shot(page, `md-app-${s.tag}`);
      if (s.phone) {
        await viewer.getByRole("button", { name: "더 보기" }).click();
        assert.deepEqual(await viewer.getByRole("menuitem").allTextContents(), ["새 탭에서 열기", "내려받기", "파일 복사"]);
        const icons = await viewer.locator(".menu-item svg").evaluateAll((els) => els.map((e) => Math.round(e.getBoundingClientRect().left)));
        assert.equal(new Set(icons).size, 1, `${s.tag} 메뉴 그림이 한 줄이다: ${icons}`);
        for (const box of await viewer.getByRole("menuitem").evaluateAll((els) => els.map((e) => e.getBoundingClientRect().height))) assert.ok(box >= 44, `${s.tag} 메뉴 ${box}px`);
        await shot(page, `md-app-more-${s.tag}`);
        await page.keyboard.press("Escape");
        assert.equal(await viewer.getByRole("menu").count(), 0);
        assert.equal(await viewer.count(), 1, "Esc 한 번은 메뉴만 닫는다");
        assert.equal(await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth), 0);
      }
      // 절 링크로 내려간 뒤 원문으로 바꾸지 않고 다음 문서를 열었다가 돌아온다
      await viewer.getByRole("button", { name: "둘째 절" }).click();
      const top = () => page.evaluate(() => Math.round(document.querySelector(".file-viewer-body").scrollTop));
      const left = await until(`${s.tag} 둘째 절로`, async () => (await top()) || null);
      const tall = () => page.evaluate(() => document.querySelector(".file-viewer-body").scrollHeight);
      const height = await tall();
      // 문서를 넘기는 동안 창을 닫았다 다시 열지 않고 단추 자리도 그대로다: 그 사이 모든 DOM 변경에서 본다
      await viewer.evaluate((el) => {
        const at = () => { const r = el.querySelector(".mode-switch")?.getBoundingClientRect(); return r ? `${Math.round(r.left)},${Math.round(r.top)}` : "없음"; };
        const seen = (window.__switchAt = new Set([at()]));
        new MutationObserver(() => seen.add(document.querySelectorAll(".file-viewer-scrim").length === 1 && el.isConnected ? at() : "다시 열림"))
          .observe(document.body, { childList: true, subtree: true, attributes: true });
      });
      await viewer.locator(".markdown-file", { hasText: "이어 읽기" }).click();
      await domIs(page, `${s.tag} 다음 문서`, inViewer, "다음 문서");
      assert.equal(await page.evaluate(() => document.querySelector(".file-viewer-body").scrollTop), 0, `${s.tag} 다음 문서는 맨 위부터`);
      await shot(page, `md-app-next-${s.tag}`);
      await viewer.getByRole("button", { name: "design.md로 돌아가기" }).click();
      await domIs(page, `${s.tag} 돌아옴`, inViewer, "설계 문서");
      // 그림의 임시 자리가 제 높이로 바뀐 뒤에도 그 자리여야 한다. 휴대폰 WebKit은 먼 그림(loading=lazy)을 읽지 않아 임시 자리 그대로다
      if (s.tag !== "webkit-phone") await until(`${s.tag} 돌아온 글의 높이 ${height}`, async () => (await tall()) === height);
      await until(`${s.tag} 보던 자리 ${left}`, async () => Math.abs((await top()) - left) <= 1);
      assert.equal(await page.evaluate(() => window.__switchAt.size), 1, `${s.tag} 창과 단추가 움직였다: ${await page.evaluate(() => [...window.__switchAt].join(" → "))}`);
      assert.equal(await viewer.getByTestId("file-viewer-back").count(), 0, "첫 문서에는 돌아가기가 없다");
      // 되맞추기가 끝난 뒤에는 휴대폰을 돌려도 브라우저가 읽던 문단을 지킨다
      if (s.tag === "chromium-phone") {
        const reading = () => page.evaluate(() => {
          const from = document.querySelector(".file-viewer-body").getBoundingClientRect().top;
          return [...document.querySelectorAll(".file-viewer-body p")].find((e) => e.getBoundingClientRect().bottom > from + 1).textContent;
        });
        const before = await reading();
        await page.setViewportSize({ width: s.viewport.height, height: s.viewport.width });
        await until(`${s.tag} 다시 흐른 글`, async () => (await tall()) !== height);
        await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
        assert.equal(await reading(), before, `${s.tag} 돌린 뒤 맨 위 문단`);
        await page.setViewportSize(s.viewport);
        await until(`${s.tag} 되돌린 글`, async () => (await tall()) === height);
      }
      // 원문은 문서를 넘겨도 이어지고, 닫기는 쌓인 칸을 한 번에 닫으며, 다시 열면 꾸밈이다
      await viewer.locator(".markdown-file", { hasText: "이어 읽기" }).click();
      await domIs(page, `${s.tag} 다시 다음 문서`, inViewer, "다음 문서");
      await viewer.getByRole("button", { name: "원문" }).click();
      await page.goBack();
      await domIs(page, `${s.tag} 원문으로 앞 문서`, () => document.querySelector('[data-testid="file-viewer-code"]')?.textContent.includes("# 설계 문서"));
      await shot(page, `md-app-raw-${s.tag}`);
      await page.goForward();
      await domIs(page, `${s.tag} 앞으로`, () => document.querySelector('[data-testid="file-viewer-code"]')?.textContent.includes("# 다음 문서"));
      await viewer.getByRole("button", { name: "파일 닫기" }).click();
      await domIs(page, `${s.tag} 한 번에 닫힘`, noViewer);
      await link.click();
      await domIs(page, `${s.tag} 다시 열면 꾸밈`, inViewer, "설계 문서");
      const href = await (s.phone ? (await viewer.getByRole("button", { name: "더 보기" }).click(), viewer.getByRole("menuitem", { name: "새 탭에서 열기" })) : viewer.locator('a[aria-label="새 탭에서 열기"]')).getAttribute("href");
      const tab = await page.context().newPage();
      await tab.goto(new URL(href, base).href);
      await domIs(tab, `${s.tag} 새 탭도 꾸밈`, h1, "설계 문서");
      assert.deepEqual(errors, [], s.tag);
    }));
  });

  const paired = async (s) => {
    const x = await pairPage(s.engine, aaa("web", "pair").code, s.viewport);
    made.push(x.page.context());
    return x;
  };
  const report = async (page) => {
    await page.evaluate((id) => { location.hash = `thread=${id}`; }, thread.id);
    return page.getByTestId("thread-view");
  };
  const wide = () => screens.filter((s) => !s.phone);

  await step("앱 안: 표 속 그림이 뒤에 들어와도 보던 자리다", async () => {
    for (const s of screens.filter((x) => !x.phone)) {
      const { page } = await pairPage(s.engine, aaa("web", "pair").code, s.viewport);
      made.push(page.context());
      await page.evaluate((id) => { location.hash = `question=${id}`; }, thread.id);
      await page.getByTestId(`thread-ask-${thread.id}`).getByRole("link", { name: "표 문서" }).first().click();
      const drawn = () => document.querySelector('[data-testid="file-viewer"] .markdown-h1')?.textContent === "표 문서"
        && document.querySelector('[data-testid="file-viewer"] img.markdown-image')?.getBoundingClientRect().height === 300;
      await domIs(page, `${s.tag} 표 문서와 그림`, drawn);
      const left = await page.evaluate(() => {
        const el = document.querySelector(".file-viewer-body");
        el.scrollTop = 700;
        [...el.querySelectorAll(".markdown-file")].find((e) => e.textContent.includes("이어 읽기")).click();
        return el.scrollTop;
      });
      assert.equal(left, 700);
      await domIs(page, `${s.tag} 다음 문서`, inViewer, "다음 문서");
      await page.getByTestId("file-viewer").getByRole("button", { name: "table.md로 돌아가기" }).click();
      await domIs(page, `${s.tag} 돌아온 표 문서와 그림`, drawn);
      await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
      assert.deepEqual(await page.evaluate(() => { const el = document.querySelector(".file-viewer-body"); return [Math.round(el.scrollTop), el.style.overflowAnchor]; }), [700, ""], `${s.tag} 보던 자리와 끝난 되맞추기`);
    }
  });

  await step("앱 안: 웹 페이지 안에서 옮겨 다닌 뒤에도 한 번에 닫히고, 화살표는 앞 문서로 간다", async () => {
    for (const s of wide()) {
      const { page } = await paired(s);
      const view = await report(page);
      const viewer = page.getByTestId("file-viewer");
      const inside = async () => {
        await view.getByRole("link", { name: "링크 모음" }).click();
        await domIs(page, `${s.tag} 링크 모음`, inViewer, "링크 모음");
        await viewer.locator(".markdown-file", { hasText: "웹 페이지" }).click();
        const frame = page.frameLocator("iframe.file-viewer-page");
        await frame.locator("#md").click();
        await frame.locator(".markdown-h1", { hasText: "다음 문서" }).waitFor();
      };
      await inside();
      await viewer.getByRole("button", { name: "파일 닫기" }).click();
      await domIs(page, `${s.tag} 한 번에 닫힘`, noViewer);
      await inside();
      await viewer.getByTestId("file-viewer-back").click();
      await domIs(page, `${s.tag} 화살표로 앞 문서`, inViewer, "링크 모음");
      await viewer.locator(".markdown-file", { hasText: "빈칸 이름" }).click();
      await domIs(page, `${s.tag} 빈칸 이름`, inViewer, "빈칸 이름 문서");
      await viewer.getByTestId("file-viewer-back").click();
      await domIs(page, `${s.tag} 다시 링크 모음`, inViewer, "링크 모음");
      const asked = [];
      page.on("request", (r) => asked.push(new URL(r.url()).pathname));
      await viewer.locator(".markdown-file", { hasText: "앱 주소" }).click();
      await domIs(page, `${s.tag} 폴더 밖은 없는 파일`, () => document.querySelector('[data-testid="file-viewer"] [role="alert"]') !== null);
      assert.ok(!asked.includes("/api/v1/me"), `${s.tag} 폴더 밖을 읽었다`);
    }
  });

  await step("기기로 읽는 md의 새 탭: 내려받기가 되고, 큰 글은 원문 전체다", async () => {
    for (const s of wide()) {
      const { page } = await paired(s);
      const view = await report(page);
      const viewer = page.getByTestId("file-viewer");
      const tabOf = async (target) => {
        await target.click();
        const link = viewer.locator('a[aria-label="새 탭에서 열기"]');
        await link.waitFor();
        const [tab] = await Promise.all([page.context().waitForEvent("page"), link.click()]);
        await tab.waitForLoadState();
        await viewer.getByRole("button", { name: "파일 닫기" }).click();
        await domIs(page, `${s.tag} 닫힘`, noViewer);
        return tab;
      };
      const saved = async (tab) => {
        const [file] = await Promise.all([tab.waitForEvent("download"), tab.locator('[aria-label="내려받기"]').click()]);
        return { name: file.suggestedFilename(), text: fs.readFileSync(await file.path(), "utf8") };
      };
      const one = await tabOf(view.getByRole("button", { name: "메모", exact: true }));
      await domIs(one, `${s.tag} 메모`, h1, "메모");
      assert.deepEqual(await saved(one), { name: "one.md", text: NOTE }, s.tag);
      const big = await tabOf(view.getByRole("button", { name: "큰 메모", exact: true }));
      await domIs(big, `${s.tag} 큰 메모 전체`, () => document.body.textContent.trimEnd().endsWith("끝줄"));
      // 앱이 먼저 읽어 브라우저가 오래 두는 첨부도 꾸민 페이지로 열린다
      await page.evaluate((id) => { location.hash = `task=${id}`; }, task.short_id);
      const upload = await tabOf(page.getByTestId("task-doc-open"));
      await domIs(upload, `${s.tag} 첨부`, h1, "메모");
      assert.equal((await saved(upload)).text, NOTE, s.tag);
    }
  });

  await step("폐기한 주소는 문서로 열어도 원래 오류다", async () => {
    aaa("library", "revoke", aaa("library", "list", "--project", "demo").reports.find((r) => r.name === "mdshare").link.id);
    const { page } = await outside(screens[1]);
    const res = await page.goto(`${shared}docs/design.md`);
    assert.equal(res.status(), 401);
    assert.match(res.headers()["content-type"], /^text\/plain/);
    finishFixtureFollowups(thread.id);
  });
  } finally {
    for (const ctx of made) await ctx.close();
    await wk?.close();
  }
}
