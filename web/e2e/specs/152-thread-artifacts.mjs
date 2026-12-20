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
      printf keep > "$AAA_THREAD_WORK_DIR/link-target"
      ln -s "$AAA_THREAD_WORK_DIR/link-target" "$AAA_THREAD_TMP/agent.output"
      "$CAPTURE_EXE" artifact capture link.txt -- sh -c 'ln -s "$AAA_THREAD_WORK_DIR/link-target" "$AAA_ARTIFACT_RAW/link"; printf final > "$AAA_ARTIFACT_OUTPUT"'
      "$CAPTURE_EXE" artifact capture held.txt -- sh -c 'printf frame > "$AAA_ARTIFACT_RAW/held"; printf final > "$AAA_ARTIFACT_OUTPUT"'
      # pane이 끝날 때까지 원본 하나를 열어 둔다: 회수는 미뤄지고 시도 시각이 남는다
      exec 9< "$(ls -d "$AAA_THREAD_TMP"/.aaa-artifacts/*/raw/held)"
      # 실패한 촬영은 작업 세션이 목록에서 골라 지운다(실행 중·보고 대기는 남는다)
      if "$CAPTURE_EXE" artifact capture failed.txt -- sh -c 'printf frame > "$AAA_ARTIFACT_RAW/raw.ppm"; exit 3'; then exit 41; fi
      "$CAPTURE_EXE" --json artifact list > "$AAA_THREAD_WORK_DIR/artifacts-before.json"
      "$CAPTURE_EXE" --json artifact discard "$(python3 -c 'import json,sys; print(next(e["id"] for e in json.load(open(sys.argv[1]))["entries"] if e["target"] == "failed.txt"))' "$AAA_THREAD_WORK_DIR/artifacts-before.json")" > "$AAA_THREAD_WORK_DIR/artifacts-discarded.json"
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
  await step("확인한 원본(링크는 링크만)과 검증 공간 회수, 사본 누락·실패 로그 보호, 삭제 예정·주인 없는 칸 정리", async () => {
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
      return row.copy === "partial" && row.artifacts?.some(item => item.name.includes("held.txt") && item.attempted_at_ms != null)
        && !row.artifacts.some(item => item.name.includes("saved.txt") || item.name.includes("link.txt")) && row;
    });
    const temp = fs.readFileSync(path.join(shown.work_dir, "temp-location"), "utf8").trim();
    assert.ok(fs.statSync(path.join(temp, "..", ".artifact-guard")).isFile());
    const artifacts = path.join(temp, ".aaa-artifacts");
    const records = fs.readdirSync(artifacts).map(id => {
      const dir = path.join(artifacts, id);
      return { dir, record: JSON.parse(fs.readFileSync(path.join(dir, "record.json"), "utf8")) };
    });
    const before = JSON.parse(fs.readFileSync(path.join(shown.work_dir, "artifacts-before.json"), "utf8"));
    const state = target => before.entries.find(e => e.target === target);
    assert.deepEqual([state("failed.txt").state, state("failed.txt").stale], ["결과 없음", true]);
    assert.deepEqual([state("preview.bin").state, state("preview.bin").stale], ["보고 대기", false]);
    const discarded = JSON.parse(fs.readFileSync(path.join(shown.work_dir, "artifacts-discarded.json"), "utf8"));
    assert.deepEqual(discarded.discarded.map(row => [row.target, row.error]), [["failed.txt", null]]);
    assert.deepEqual(records.filter(({ record }) => record.kind === "capture").map(({ record }) => record.output).sort(),
      ["held.txt", "preview.bin"]);
    // 칸 밖을 가리키던 링크는 링크만 지웠다
    assert.equal(fs.readFileSync(path.join(shown.work_dir, "link-target"), "utf8"), "keep");
    const held = records.find(({ record }) => record.kind === "verify");
    assert.equal(fs.readFileSync(path.join(held.dir, "source/target/verification/result.txt"), "utf8"), "failed");
    assert.equal(git("worktree", "list", "--porcelain").match(/^worktree /gm).length, 3);
    const savedLogs = path.join(shown.cwd, "target/aaa-verification");
    const logIds = fs.readdirSync(savedLogs);
    assert.equal(logIds.length, 1);
    assert.equal(fs.readFileSync(path.join(savedLogs, logIds[0], "verification/result.txt"), "utf8"), "checked");
    await page.evaluate(id => { location.hash = `#thread=demo/${id}`; }, thread.id);
    const card = page.getByTestId("thread-artifacts");
    await card.getByRole("listitem").filter({ hasText: "held.txt" }).getByText(/정리 시도/).waitFor();
    const resolved = aaa("thread", "resolve", "demo", thread.id);
    assert.equal(resolved.status, "resolved");
    assert.ok(fs.statSync(shown.cwd).isDirectory());
    const names = resolved.artifacts.map(item => item.name);
    assert.ok(names.indexOf("빌드 산출물 후보") < names.indexOf("작업 폴더"));
    // 사본을 확인하지 못한 임시 자료에만 삭제 예정 시각(끝낸 뒤 3일)이 붙는다
    const temps = resolved.artifacts.filter(item => item.expires_at_ms != null);
    assert.ok(temps.some(item => item.name.includes("preview.bin")));
    assert.ok(temps.every(item => item.expires_at_ms - Date.now() > 2.9 * 86400000 && item.expires_at_ms - Date.now() <= 3 * 86400000));
    assert.equal(resolved.artifacts.find(item => item.name === "작업 폴더").expires_at_ms, undefined);
    // 어느 thread 기록에도 없는 칸: 오래된 것만 지우고, 끝난 thread의 칸과 최근 칸은 남긴다
    const area = path.dirname(path.dirname(temp));
    const old = path.join(area, "t-2641-old");
    fs.mkdirSync(path.join(old, "frames"), { recursive: true });
    fs.writeFileSync(path.join(old, "frames", "0001.ppm"), "frame");
    fs.symlinkSync(path.join(shown.work_dir, "link-target"), path.join(old, "frames", "agent.output"));
    const hoursAgo = new Date(Date.now() - 2 * 3600000);
    for (const item of [path.join(old, "frames", "0001.ppm"), path.join(old, "frames"), old]) fs.utimesSync(item, hoursAgo, hoursAgo);
    fs.lutimesSync(path.join(old, "frames", "agent.output"), hoursAgo, hoursAgo);
    const fresh = path.join(area, "fresh");
    fs.mkdirSync(fresh);
    const listed = aaa("machine", "temp", "labA");
    const ours = listed.slots.find(slot => slot.path === path.dirname(temp));
    assert.equal(ours.state, "ended");
    assert.equal(ours.run, `demo/${thread.id}`);
    assert.ok(ours.expires_at_ms > Date.now());
    assert.deepEqual(listed.slots.filter(slot => slot.state === "orphan").map(slot => path.basename(slot.path)).sort(), ["fresh", "t-2641-old"]);
    const swept = aaa("machine", "temp", "labA", "--apply");
    assert.equal(swept.slots.find(slot => slot.path === old).removed, true);
    assert.equal(swept.slots.find(slot => slot.path === fresh).removed, false);
    assert.equal(fs.existsSync(old), false);
    assert.ok(fs.statSync(fresh).isDirectory() && fs.statSync(temp).isDirectory());
    assert.equal(fs.readFileSync(path.join(shown.work_dir, "link-target"), "utf8"), "keep");
    // pane이 끝나 열린 원본이 풀리면 resolve가 회수한다
    assert.equal(resolved.artifacts.some(item => item.name.includes("held.txt")), false);
    await card.getByText("분리 회수 후보").waitFor();
    await card.getByText("최종 전달물 사본 미확인").waitFor();
    await card.getByRole("listitem").filter({ hasText: "preview.bin" }).getByText(/삭제 예정/).waitFor();
    const preview = card.getByRole("listitem").filter({ hasText: "preview.bin" });
    assert.equal(await preview.getByText("2 MB", { exact: true }).count(), 1);
  });
}
