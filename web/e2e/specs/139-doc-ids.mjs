// 옛 기획서 번호(`k-NNNN`, t-1957) 링크. 번호는 새로 만들지 않고, host 원장에 남은 번호와 옛 주소(`#design=`)는 파일 화면의 그 문서로
// 잇는다(t-3706). 원장은 옛 웹과 같은 host 요청(`design_tree`)으로 채운다. 실제 git origin·agent로 본다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { aaa, root, step, browser, pairPage } from "../lib/harness.mjs";

const git = (cwd, ...args) =>
  execFileSync("git", ["-c", "user.name=demo", "-c", "user.email=demo@example.com", "-c", "init.defaultBranch=main", ...args], { cwd, stdio: ["ignore", "pipe", "pipe"] }).toString().trim();

function write(dir, files) {
  for (const [rel, body] of Object.entries(files)) {
    fs.mkdirSync(`${dir}/${rel}`.replace(/\/[^/]+$/, ""), { recursive: true });
    fs.writeFileSync(`${dir}/${rel}`, body);
  }
}

// 개요는 다른 host가 단 표지(k-0007)를 가졌다. 게임 루프는 표지가 없고 제목 바로 아래 빈 줄 없이 계획 블록이 붙어 있다
const DOCS = {
  "README.md": "# app\n",
  "docs/README.md": "# 개요\n<!-- aaa-id: k-0007 -->\n\n작은 견본 게임. 흐름은 k-0008, 없는 문서 k-0999.\n",
  "docs/loop.md": "# 게임 루프\n> [!계획]\n> 성 안 보스를 더한다.\n\n마을에서 출발한다. 개요는 k-7.\n",
  "docs/skills.md": "# 기술 목록\n\n| 이름 | 효과 |\n| --- | --- |\n| 돌진 | 앞으로 세 칸 |\n",
  // vendor 폴더는 번호만 받고 표지는 달지 않는다(남의 원문, q-4090 1A)
  "docs/vendor/LICENSE.md": "# License\n\nMIT\n",
};

export default async function () {
  let clone;
  let origin;

  await step("표지가 있는 문서와 없는 문서", async () => {
    origin = `${root}/origins/app.git`;
    const seed = `${root}/seed/app`;
    clone = `${root}/app`;
    fs.mkdirSync(seed, { recursive: true });
    git(root, "init", "--bare", "-q", origin);
    git(seed, "init", "-q");
    write(seed, DOCS);
    git(seed, "add", ".");
    git(seed, "commit", "-q", "-m", "처음");
    git(seed, "remote", "add", "origin", origin);
    git(seed, "push", "-q", "origin", "HEAD:main");
    git(root, "clone", "-q", origin, clone);
    aaa("project", "create", "demo");
    fs.writeFileSync(`${root}/projects/demo/aaa.toml`,
      `schema = 1\n\n[[workspaces]]\npath = "${clone}"\nmachine = "labA"\ndesign = "docs"\n`);
  }, { always: true });

  await step("웹: 글 속 k-NNNN 링크, 번호 주소, 옛 문서 주소, 없어진 문서", async () => {
    const { page: p } = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 });
    try {
      const tree = await p.evaluate(async () => (await fetch("/api/v1/call", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ op: "design_tree" }) })).json());
      assert.deepEqual(tree.ok.repos[0].tree.docs.map((d) => d.id), ["k-0007", "k-0008", "k-0009", "k-0010"]);
      const go = (h) => p.evaluate((h) => { location.hash = h; }, h);
      const view = p.getByTestId("files-view");
      await p.reload();
      await go("#files=main/app/docs/README.md");
      await view.getByRole("heading", { name: "개요" }).waitFor();
      assert.doesNotMatch(await view.textContent(), /aaa-id/, "표지 줄은 그리지 않는다");
      // 원장에 있는 번호만 링크다(k-0999는 글 그대로)
      const link = view.locator('[data-testid="app-id"][data-kind="design"]');
      await link.first().waitFor();
      assert.deepEqual(await link.allTextContents(), ["k-0008"]);
      await link.first().click();
      await view.getByRole("heading", { name: "게임 루프" }).waitFor();
      assert.equal(await p.evaluate(() => location.hash), "#files=main/app/docs/loop.md");
      for (const old of ["#design=k-9", `#design=${encodeURIComponent("app/docs/skills.md")}`]) {
        await go("#files=project");
        await go(old);
        await view.getByRole("heading", { name: "기술 목록" }).waitFor();
        assert.equal(await p.evaluate(() => location.hash), "#files=main/app/docs/skills.md", old);
      }
      await p.reload();
      await view.getByRole("heading", { name: "기술 목록" }).waitFor();
      // 문서를 옮긴 뒤의 옛 번호: 원장은 더 갱신되지 않는다. 빈 화면이 아니라 파일이 없다고 말한다
      const seed = `${root}/seed/app`;
      git(seed, "rm", "-q", "docs/skills.md");
      git(seed, "commit", "-q", "-m", "지움");
      git(seed, "push", "-q", "origin", "HEAD:main");
      git(clone, "fetch", "-q"); // agent는 origin을 1분에 한 번만 받는다
      await p.getByTestId("files-reload").click();
      await p.locator('.files-row[data-path="docs/skills.md"]').waitFor({ state: "detached" });
      await go("#files=project");
      await go("#design=k-0009");
      await view.getByText("이 경로에 읽을 수 있는 파일이 없습니다.").waitFor();
    } finally { await p.context().close(); }
  });
}
