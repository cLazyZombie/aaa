// 파일 화면(t-3706): 저장소 main, thread 작업 폴더, project 폴더의 파일을 트리로 보기만 한다. 실제 host·agent·git으로 연다.
// 비밀 파일은 이름만 보이고 주소를 알아도 읽히지 않으며, 보기 권한 기기는 요청도 거절된다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { aaa, root, step, browser, webkit, pairPage, inList, drawerSettled, domIs, until } from "../lib/harness.mjs";

const git = (cwd, ...args) =>
  execFileSync("git", ["-c", "user.name=demo", "-c", "user.email=demo@example.com", "-c", "init.defaultBranch=main", ...args], { cwd, stdio: ["ignore", "pipe", "pipe"] }).toString().trim();

const CODE = `${Array.from({ length: 60 }, (_, i) => `pub fn step${i + 1}() -> u32 { ${i} }`).join("\n")}\n`;
const N2 = fs.readFileSync(new URL("../../test/fixtures/n2-sample.n2", import.meta.url), "utf8");
const SECRET = "SHOP_VALUE=sample-only";

export default async function () {
  let thread, cwd, wk;

  await step("저장소와 worktree thread, 비밀 파일과 무시된 폴더", async () => {
    const origin = `${root}/origins/app.git`, seed = `${root}/seed/app`, clone = `${root}/app`;
    fs.mkdirSync(`${seed}/src/pay`, { recursive: true });
    fs.mkdirSync(`${seed}/docs`, { recursive: true });
    git(root, "init", "--bare", "-q", origin);
    git(seed, "init", "-q");
    for (const [path, text] of Object.entries({ "README.md": "# 가게\n\n[흐름](docs/flow.md)\n", "docs/flow.md": "# 결제 흐름\n", "src/pay/order.rs": CODE, "src/lamp.n2": N2, "src/long.n2": Array.from({ length: 50 }, () => N2).join("\n"), ".gitignore": ".env\ntarget/\n", "server.pem": "견본\n" }))
      fs.writeFileSync(`${seed}/${path}`, text);
    fs.symlinkSync("/etc", `${seed}/system`);
    git(seed, "add", ".");
    git(seed, "commit", "-q", "-m", "처음");
    git(seed, "remote", "add", "origin", origin);
    git(seed, "push", "-q", "origin", "HEAD:main");
    git(root, "clone", "-q", origin, clone);
    aaa("project", "create", "demo");
    fs.writeFileSync(`${root}/projects/demo/aaa.toml`, `schema = 1\n\n[[workspaces]]\npath = "${clone}"\nmachine = "labA"\n`);
    fs.writeFileSync(`${root}/files-task.md`, "파일 화면 확인\n");
    thread = aaa("thread", "start", "demo", "--title", "결제 고치기", "--machine", "labA", "--profile", "fake", "--repo", clone, "--task-file", `${root}/files-task.md`);
    cwd = await until("thread 작업 폴더", () => { const d = aaa("thread", "show", thread.id).cwd; return d && fs.existsSync(`${d}/src/pay/order.rs`) && d; });
    fs.writeFileSync(`${cwd}/src/pay/order.rs`, CODE.replace("{ 9 }", "{ 90 }"));
    fs.writeFileSync(`${cwd}/새 메모.md`, "# 메모\n");
    fs.writeFileSync(`${cwd}/.env`, `${SECRET}\n`);
    fs.mkdirSync(`${cwd}/target`, { recursive: true });
    fs.writeFileSync(`${cwd}/target/out.log`, "log\n");
    wk = await webkit.launch({ headless: true });
  }, { always: true });

  const row = (p, path) => p.locator(`.files-row[data-path="${path}"]`);
  const hash = (p, want) => p.waitForFunction((want) => decodeURIComponent(location.hash) === want, want);
  const go = (p, h) => p.evaluate((h) => { location.hash = h; }, h);
  const call = (p, body) => p.evaluate(async (body) => (await fetch("/api/v1/call", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) })).json(), body);

  try {
    for (const [name, engine] of [["chromium", browser], ["webkit", wk]]) {
      await step(`main을 펼쳐 문서를 읽고 thread로 옮겨 줄을 고른다: ${name}`, async () => {
        const { page: p } = await pairPage(engine, aaa("web", "pair").code, { width: 1280, height: 860 });
        try {
          const view = p.getByTestId("files-view");
          await p.getByTestId("activity-files").click();
          await row(p, "README.md").click();
          await view.getByRole("button", { name: "흐름" }).click();
          await view.getByRole("heading", { name: "결제 흐름" }).waitFor();
          await hash(p, "#files=main/app/docs/flow.md");
          assert.equal(await row(p, "system").locator(".files-tag").innerText(), "폴더 밖 링크");
          // 고르는 메뉴에서 thread로
          await p.getByTestId("files-from").click();
          await p.getByTestId("files-places").getByText("결제 고치기").click();
          await row(p, "새 메모.md").locator(".files-git.is-U").waitFor();
          assert.equal(await row(p, ".env").count() + await row(p, "target").count(), 0);
          await p.getByTestId("files-changed").click();
          // 폴더 하나만 든 폴더는 한 줄로 이어진다
          await row(p, "src/pay/order.rs").click();
          await view.locator(".hl-keyword").first().waitFor();
          const box = await p.locator('.hl-line[data-line="10"]').boundingBox();
          await p.mouse.click(box.x - 16, box.y + 8);
          await p.waitForFunction(() => location.hash.endsWith("order.rs:10"));
          await p.reload();
          await p.locator('.hl-line.is-marked[data-line="10"]').waitFor();
          await p.getByTestId("files-diff").click();
          await p.getByTestId("diff-panel").getByText("{ 90 }").first().waitFor();
          // 이름 찾기
          await p.getByTestId("activity-files").click();
          await p.getByTestId("files-find").fill("pay ord");
          await row(p, "src/pay/order.rs").waitFor();
          await p.getByTestId("files-find").press("Enter");
          await p.waitForFunction(() => location.hash.endsWith("/src/pay/order.rs"));
        } finally { await p.context().close(); }
      });

      await step(`n2 파일은 짧으나 2,000줄이 넘으나 같은 색이다: ${name}`, async () => {
        const { page: p } = await pairPage(engine, aaa("web", "pair").code, { width: 1280, height: 860 }, { hash: "#files=main/app/src/lamp.n2" });
        try {
          const read = () => p.evaluate(() => {
            const roots = [document, ...[...document.querySelectorAll("*")].flatMap((e) => (e.shadowRoot ? [e.shadowRoot] : []))];
            const color = {};
            for (const r of roots) for (const e of r.querySelectorAll(".files-body .hl-line span, [data-line] span"))
              if (e.childElementCount === 0) color[e.textContent.trim()] ??= getComputedStyle(e).color;
            return ["fn", "f32", "@extra", '"항구"', "harbor", "0x1f_a0", "/// 불빛이 닿는 배의 수"].map((w) => color[w] ?? null);
          });
          await p.locator(".files-body .hl-keyword").first().waitFor();
          const short = await read();
          assert.equal(new Set(short).size, 7, JSON.stringify(short));
          await go(p, "#files=main/app/src/long.n2");
          await p.locator(".virtual-source").waitFor();
          // 긴 파일의 색은 worker가 나중에 넣는다
          await p.waitForFunction((want) => [...document.querySelectorAll(".virtual-source *")].some((e) => [...(e.shadowRoot?.querySelectorAll("[data-line] span") ?? [])].some((s) => s.textContent.trim() === "@extra" && getComputedStyle(s).color === want)), short[2]);
          assert.deepEqual(await read(), short);
        } finally { await p.context().close(); }
      });
    }

    await step("저장소의 아래 폴더에서 일하는 thread도 바뀐 파일을 연다", async () => {
      // 데려오는 pane은 agent여야 하고, 띄운 프로그램의 이름으로 알아본다
      fs.mkdirSync(`${root}/bin`, { recursive: true });
      fs.writeFileSync(`${root}/bin/claude`, "#!/bin/sh\nexec cat\n", { mode: 0o755 });
      aaa("tab", "create", "--label", "sub", "--machine", "labA", "--cwd", `${cwd}/src`, "--", `${root}/bin/claude`);
      const sub = aaa("thread", "adopt", "--pane", "sub", "--title", "아래 폴더");
      const { page: p } = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 860 }, { hash: `#files=thread/${sub.id}` });
      try {
        await row(p, "pay").locator(".files-dot").waitFor();
        await p.getByTestId("files-changed").click();
        await row(p, "src/pay/order.rs").click();
        await hash(p, `#files=thread/${sub.id}/pay/order.rs`);
        await p.getByTestId("files-diff").click();
        await p.getByTestId("diff-panel").getByText("{ 90 }").first().waitFor();
        // 고른 폴더 밖의 바뀐 파일은 diff로 연다
        await p.getByTestId("activity-files").click();
        await row(p, "새 메모.md").click();
        await p.getByTestId("diff-panel").getByText("# 메모").first().waitFor();
      } finally { await p.context().close(); }
    });

    await step("자리를 고르지 않은 주소도 새로 고치면 파일 화면이다", async () => {
      const { page: p } = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 860 }, { hash: "#files=" });
      try {
        await row(p, "README.md").waitFor();
        await p.getByTestId("files-view").waitFor();
      } finally { await p.context().close(); }
    });

    await step("비밀 파일은 이름만 보이고 폴더 밖은 열리지 않는다", async () => {
      const { page: p } = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 860 }, { hash: `#files=thread/${thread.short_id ?? thread.id}` });
      try {
        await p.getByTestId("files-ignored").click();
        await row(p, "target").waitFor();
        await row(p, ".env").click();
        await p.getByTestId("files-shut").waitFor();
        assert.ok(!(await p.content()).includes(SECRET));
        const place = { at: "thread", thread: thread.id };
        for (const [where, path] of [[place, ".env"], [place, "server.pem"], [{ at: "main", repo: "app" }, "server.pem"]]) {
          const res = await call(p, { op: "files_open", place: where, path });
          assert.deepEqual([res.ok.file.secret, res.ok.url], [true, null], path);
          assert.ok(!JSON.stringify(res).includes(cwd), "실제 경로를 주지 않는다");
        }
        for (const path of ["../../x", "/etc/hosts", ".git/config", "system/hosts"]) assert.ok((await call(p, { op: "files_open", place, path })).err, path);
        // 원래 있던 파일 보기와 폴더 보기의 길도 같다
        assert.match(JSON.stringify((await call(p, { op: "thread_file", project: "demo", thread: thread.id, path: ".env" })).err), /비밀값/);
      } finally { await p.context().close(); }
    });

    await step("보기 권한 기기에는 화면이 없고 요청도 거절된다", async () => {
      const { page: p } = await pairPage(browser, aaa("web", "pair", "--reader").code, { width: 1280, height: 860 });
      try {
        await p.getByTestId("activity-tasks").waitFor();
        assert.equal(await p.getByTestId("activity-files").count(), 0);
        for (const body of [{ op: "files_places" }, { op: "files_dir", place: { at: "project" }, path: "" }, { op: "files_open", place: { at: "main", repo: "app" }, path: "README.md" }])
          assert.equal((await call(p, body)).err?.code, "forbidden", body.op);
      } finally { await p.context().close(); }
    });

    await step("휴대폰: 목록에서 고르면 본문이 열린다", async () => {
      const { page: p } = await pairPage(browser, aaa("web", "pair").code, { width: 390, height: 844 });
      try {
        await inList(p, "activity-files");
        // 자리만 고르면 목록은 열린 채다
        await p.getByTestId("files-from").click();
        await p.getByTestId("files-places").getByText("결제 고치기").click();
        await row(p, "새 메모.md").waitFor();
        await drawerSettled(p);
        assert.ok(await p.locator("#workspace-drawer.is-open").count(), "목록이 닫혔다");
        await p.getByTestId("files-from").click();
        await p.getByTestId("files-places").getByRole("menuitemradio", { name: /^app/ }).click();
        await inList(p, row(p, "docs"));
        await row(p, "docs/flow.md").click();
        await p.getByTestId("files-view").getByRole("heading", { name: "결제 흐름" }).waitFor();
        await drawerSettled(p);
        await domIs(p, "옆으로 넘치지 않는다", () => document.documentElement.scrollWidth <= innerWidth);
      } finally { await p.context().close(); }
    });
  } finally { await wk?.close(); }
}
