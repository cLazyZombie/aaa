import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { AA, aaa, root, step, until, waitOutput } from "../lib/harness.mjs";

export const labEnv = { CAPTURE_EXE: AA };

fs.writeFileSync(`${root}/fake.sh`, String.raw`#!/bin/sh
set -eu
printf 'fake> '
while IFS= read -r line; do
  case "$line" in
    *brief.md*)
      "$CAPTURE_EXE" artifact capture saved.txt -- sh -c 'printf frame > "$AAA_ARTIFACT_RAW/raw.ppm"; printf final > "$AAA_ARTIFACT_OUTPUT"'
      "$CAPTURE_EXE" artifact capture preview.bin -- sh -c 'printf frame > "$AAA_ARTIFACT_RAW/raw.ppm"; dd if=/dev/zero of="$AAA_ARTIFACT_OUTPUT" bs=1048576 count=2 2>/dev/null'
      "$CAPTURE_EXE" artifact capture link.txt -- sh -c 'ln -s missing "$AAA_ARTIFACT_RAW/link"; printf final > "$AAA_ARTIFACT_OUTPUT"'
      "$CAPTURE_EXE" artifact verify HEAD -- sh -c 'python3 -c "import fixture" && mkdir -p "$CARGO_TARGET_DIR/verification" && printf checked > "$CARGO_TARGET_DIR/verification/result.txt"'
      if "$CAPTURE_EXE" artifact verify HEAD -- sh -c 'mkdir -p "$CARGO_TARGET_DIR/verification"; printf failed > "$CARGO_TARGET_DIR/verification/result.txt"; exit 3'; then exit 40; fi
      printf 'Signature: 8a477f597d28d172789f06886806bc55\n' > target/CACHEDIR.TAG
      printf '%s\n' "$AAA_THREAD_TMP" > "$AAA_THREAD_WORK_DIR/temp-location"
      printf '[완료] 촬영과 검증\n\n## Report\n격리 작업 실행 완료\n\n## Next\n' > "$AAA_THREAD_WORK_DIR/report.md"
      echo artifacts-ready
      ;;
  esac
  printf 'fake> '
done
`);

export default async function ({ page }) {
  await step("확인한 원본과 검증 공간 회수, 사본 누락·링크·실패 로그 보호, 웹 표시", async () => {
    aaa("project", "create", "demo");
    const repo = path.join(root, "app");
    fs.mkdirSync(repo);
    const git = (...args) => execFileSync("git", args, { cwd: repo, encoding: "utf8" });
    git("init", "-b", "main");
    fs.writeFileSync(path.join(repo, ".gitignore"), "target/\n.aaa/\n__pycache__/\n");
    fs.writeFileSync(path.join(repo, "fixture.py"), "READY = True\n");
    git("add", ".");
    git("-c", "user.name=Demo", "-c", "user.email=demo@example.com", "commit", "-qm", "fixture");
    aaa("project", "set", "demo", "repos.add", `${repo}@labA`);
    const task = path.join(root, "artifact-task.md");
    fs.writeFileSync(task, "격리 촬영");
    const thread = aaa("thread", "start", "demo", "--title", "격리 촬영", "--machine", "labA", "--profile", "fake",
      "--repo", repo, "--kind", "worktree", "--task-file", task);
    await waitOutput(thread.pane, "artifacts-ready");
    const shown = await until("사본 확인과 회수", () => {
      const row = aaa("thread", "show", "demo", thread.id);
      return row.copy === "partial" && row.artifacts?.some(item => item.name.includes("link.txt") && item.attempted_at_ms != null) && row;
    });
    assert.equal(shown.artifacts.some(item => item.name.includes("saved.txt")), false);
    const temp = fs.readFileSync(path.join(shown.work_dir, "temp-location"), "utf8").trim();
    assert.ok(fs.statSync(path.join(temp, "..", ".artifact-guard")).isFile());
    const artifacts = path.join(temp, ".aaa-artifacts");
    const records = fs.readdirSync(artifacts).map(id => {
      const dir = path.join(artifacts, id);
      return { dir, record: JSON.parse(fs.readFileSync(path.join(dir, "record.json"), "utf8")) };
    });
    assert.deepEqual(records.filter(({ record }) => record.kind === "capture").map(({ record }) => record.output).sort(),
      ["link.txt", "preview.bin"]);
    const held = records.find(({ record }) => record.kind === "verify");
    assert.equal(fs.readFileSync(path.join(held.dir, "source/target/verification/result.txt"), "utf8"), "failed");
    assert.equal(git("worktree", "list", "--porcelain").match(/^worktree /gm).length, 3);
    const savedLogs = path.join(shown.cwd, "target/aaa-verification");
    const logIds = fs.readdirSync(savedLogs);
    assert.equal(logIds.length, 1);
    assert.equal(fs.readFileSync(path.join(savedLogs, logIds[0], "verification/result.txt"), "utf8"), "checked");
    const resolved = aaa("thread", "resolve", "demo", thread.id);
    assert.equal(resolved.status, "resolved");
    assert.ok(fs.statSync(shown.cwd).isDirectory());
    const names = resolved.artifacts.map(item => item.name);
    assert.ok(names.indexOf("빌드 산출물 후보") < names.indexOf("작업 폴더"));
    await page.evaluate(id => { location.hash = `#thread=demo/${id}`; }, thread.id);
    const card = page.getByTestId("thread-artifacts");
    await card.getByText("분리 회수 후보").waitFor();
    await card.getByText(/정리 시도/).waitFor();
    await card.getByText("최종 전달물 사본 미확인").waitFor();
    const preview = card.getByRole("listitem").filter({ hasText: "preview.bin" });
    assert.equal(await preview.getByText("2 MB", { exact: true }).count(), 1);
  });
}
