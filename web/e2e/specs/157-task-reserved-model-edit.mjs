// 예약한 할 일의 모델을 상세에서 고치면 예약을 다시 하지 않아도 그 예약이 새 모델로 자리를 기다린다(t-3208).
// 차례·생성 시각·지정 계정·앞 할 일은 그대로이고, 지정 계정과 harness가 다른 모델은 「확인 필요」로 남아 예약 갱신을 거친다.
import assert from "node:assert/strict";
import fs from "node:fs";
import { token } from "../../../scripts/fixture-secret.mjs";
import { aaa, step, browser, webkit, pairPage, domIs, root, shot, until } from "../lib/harness.mjs";

const config = `${root}/c/host.toml`;
fs.writeFileSync(config, fs.readFileSync(config, "utf8")
  .replace('allow_profiles = ["fake"]', 'allow_profiles = ["fake", "fake-claude", "fake-claude2"]')
  + `\n[profiles.fake-claude]\nagent = "claude"\ncommand = ["/bin/sh", "${root}/fake.sh"]\n`
  + `\n[profiles.fake-claude2]\nagent = "claude"\ncommand = ["/bin/sh", "${root}/fake.sh"]\n`);

const status = () => document.querySelector('[data-testid="task-queue-status"]')?.textContent ?? "";
const reserved = (want) => {
  const meta = document.querySelector(".task-queue-meta")?.textContent ?? "";
  return (document.querySelector('[data-testid="task-queue-status"]')?.textContent ?? "").includes("예약됨") && meta.startsWith(`${want} `);
};

export default async function () {
  await step("예약 모델 고치기 준비", async () => {
    const auth = `${root}/reservation-auth`;
    fs.writeFileSync(auth, token("reserved-model-edit-e2e"));
    aaa("account", "import", "sample", "--harness", "claude", "--file", auth);
    aaa("project", "create", "demo");
    aaa("project", "set", "demo", "thread_profile", "fake");
  }, { always: true });
  const wk = await webkit.launch({ headless: true });
  try {
    for (const [engine, name] of [[browser, "chromium"], [wk, "webkit"]]) {
      for (const width of [1280, 390]) {
        await step(`예약 모델 바로 반영 ${name} ${width}`, async () => {
          fs.writeFileSync(`${root}/projects/demo/TASKS.md`, "## Backlog\n- [ ] 앞 일\n  앞 범위\n- [ ] 예약 일 (fake-claude@labA) [작업 폴더]\n  예약 범위\n");
          const tasks = aaa("task", "list").tasks;
          const first = tasks.find((t) => t.title === "앞 일"), task = tasks.find((t) => t.title === "예약 일");
          aaa("task", "reserve", task.short_id, "--after", first.short_id, "--account", "sample");
          const entry = () => aaa("task", "queue").entries.find((q) => q.task_id === task.id);
          const original = entry();
          const p = (await pairPage(engine, aaa("web", "pair").code, { width, height: 844 }, { hash: "#tasks" })).page;
          try {
            await p.locator('.task-row[data-title="예약 일"] .task-pick').first().click();
            await domIs(p, "예약됨", reserved, "fake-claude");
            await p.getByTestId("task-field-profile").selectOption("fake-claude2");
            await domIs(p, "새 모델로 예약됨", reserved, "fake-claude2");
            const changed = entry();
            assert.equal(changed.profile, "fake-claude2");
            assert.equal(changed.state, "queued");
            for (const key of ["after_all", "account", "position", "created_ms", "machine", "thread"]) {
              assert.deepEqual(changed[key], original[key], key);
            }
            assert.notEqual(changed.approved_block, original.approved_block);
            aaa("ticker", "tick");
            assert.equal(entry().state, "queued");
            assert(entry().reason.includes("완료 대기"), entry().reason);
            await domIs(p, "tick 뒤 그대로 예약됨", reserved, "fake-claude2");
            assert.equal(await p.getByTestId("task-reserve-preview").isVisible(), true, "다른 설정은 예약 갱신으로 고친다");
            await shot(p, `task-reserved-model-edit-${name}-${width}`);
            // 지정 계정(claude)과 다른 harness의 모델: 계정을 바꾸지 않고 확인 필요로 남긴다
            await p.getByTestId("task-field-profile").selectOption("fake");
            await until("모델 저장", () => fs.readFileSync(`${root}/projects/demo/TASKS.md`, "utf8").includes("예약 일 (fake@labA)"));
            aaa("ticker", "tick");
            await domIs(p, "확인 필요", () => document.querySelector('[data-testid="task-queue-status"]')?.textContent?.includes("확인 필요"));
            assert.equal(entry().profile, "fake-claude2");
            assert.equal(entry().account, "sample");
            aaa("task", "unreserve", task.short_id);
          } finally { await p.context().close(); }
        });
      }
    }
  } finally { await wk.close(); }
}
