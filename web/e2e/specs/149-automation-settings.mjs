// 자동화 편집→실제 schema 2 저장→사람의 승인 검토→기록. 새 규칙은 두 기기에서 따로 만든다.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { AA, aaa, browser, env, pairPage, root, shot, step, webkit } from "../lib/harness.mjs";
import { seedHost } from "../lib/bulk-fixture.mjs";

const config = root + "/c/host.toml";
fs.writeFileSync(config, fs.readFileSync(config, "utf8")
  .replace('allow_profiles = ["fake"]', 'allow_profiles = ["fake", "review-claude"]')
  + '\n[profiles.review-claude]\nagent = "claude"\nmodel = "review-model"\n');

// 묶기 전 host가 남긴 3 MiB 기록(t-3330): 서로 다른 대기 250줄 뒤에 같은 한도 대기 9,700번
const limit = "계정 배정 대기 · worker-a: 사용 한도 도달; worker-b: 사용 한도 도달; worker-c: 사용 한도 도달";
const started = Date.UTC(2026, 0, 2, 3);
const oldEvents = [{ at_ms: started, stage: "trigger", state: "queued", reason: "입력 접수" }];
for (let n = 0; n < 250; n++) oldEvents.push({ at_ms: started + n, stage: "policy", state: "waiting", reason: `머신 대기 ${n}` });
for (let n = 0; n < 9700; n++) {
  const at_ms = started + 1000 + n * 5000;
  oldEvents.push({ at_ms, stage: "action", state: "running", reason: "실행 중" },
    { at_ms, stage: "policy", state: "waiting", reason: "다음 판정 대기" }, { at_ms, stage: "policy", state: "waiting", reason: limit });
}
const oldRun = JSON.stringify({ id: "ar-old", name: "receipt-check", input_id: "schedule:old", revision: "rev", source: "routine", created_at_ms: started,
  updated_at_ms: started, state: "cancelled", stage: "policy", reason: limit, receipt: null, thread: null, task: null, report: null, input_file: null,
  processed: false, outcome: null, legacy: false, events: oldEvents });

export default async function () {
  await step("프로젝트 기본 모델 지정", async () => {
    aaa("project", "create", "demo");
    aaa("project", "set", "demo", "thread_profile", "fake");
    fs.writeFileSync(root + "/projects/demo/automations/receipt-check.toml",
      "schema = 2\n[trigger]\nkind = 'schedule'\nevery = '1h'\n[action]\nkind = 'notice'\ntext = '점검 안내'\n");
    aaa("automation", "run", "receipt-check");
    for (const name of ["prior-desktop", "prior-phone"]) {
      fs.writeFileSync(root + "/projects/demo/automations/" + name + ".toml",
        "schema = 2\ntitle = '기존 자동화'\nenabled = false\n[trigger]\nkind = 'event'\nsource = 'thread'\n[condition]\nevents = ['thread_failed']\n[action]\nkind = 'thread'\ntitle = '검토'\ntext = '확인'\n# 후보 우선순위\nprofiles = ['fake', 'review-claude']\n");
    }
  }, { always: true });
  await step("큰 옛 실행 기록을 CLI로 연다", async () => {
    assert.ok(oldRun.length > 2 << 20);
    await seedHost(db => db.prepare("INSERT INTO automation_runs(project,id,name,input_id,updated,data) VALUES('demo','ar-old','receipt-check','schedule:old',1,?)").run(oldRun));
    const listed = aaa("automation", "runs", "receipt-check").runs.find(run => run.id === "ar-old");
    assert.deepEqual(listed.events, []);
    const latest = aaa("automation", "run", "show", "ar-old");
    assert.equal(latest.run.events.length, 200);
    assert.equal(latest.run.events.at(-1).repeat.count, 9700);
    const older = aaa("automation", "run", "show", "ar-old", "--before", String(latest.older));
    assert.equal(older.older, null);
    assert.equal(older.run.events.length, latest.older);
    assert.equal(older.run.events[0].reason, "입력 접수");
    const text = execFileSync(AA, ["automation", "run", "show", "ar-old"], { env, encoding: "utf8" });
    console.log(text.split("\n").filter((line, i) => i < 6 || line.includes("9700번")).join("\n"));
    assert.match(text, /^이전 이력: --before 54$/m);
    assert.match(text, /사용 한도 도달 · 9700번, 마지막 /);
  }, { always: true });
  const wk = await webkit.launch({ headless: true });
  try {
    for (const [engine, device, width, height] of [[browser, "desktop", 1920, 1080], [wk, "phone", 390, 844]]) {
      await step("일정·배정 저장 및 승인 검토 " + device, async () => {
        const { page, errors } = await pairPage(engine, aaa("web", "pair").code, { width, height }, { hash: "#automation=demo/" });
        const id = key => page.getByTestId("automation-" + key);
        const name = "scheduled-" + device;
        try {
          await id("form-name").fill(name);
          await id("form-title").fill("정기 점검");
          await id("form-daily").fill("05:00");
          const next = page.locator(".automation-next strong").filter({ hasText: "host 시각" });
          await next.filter({ hasText: "05:00" }).waitFor();
          await page.getByLabel("반복", { exact: true }).selectOption("every");
          await id("form-every").fill("10");
          await next.waitFor();
          await id("form-action").selectOption("start");
          await id("form-start-title").fill("정기 점검 {date}");
          await id("form-close-idle").fill("10m");
          await id("form-body").fill("최근 변경을 확인하고 결과를 보고한다.");
          assert.equal(await id("field-profile").inputValue(), "");
          assert.equal(await id("field-machine").inputValue(), "");
          assert.equal(await id("field-review-profile").inputValue(), "");
          await id("field-review-profile").selectOption("review-claude");
          await id("save").filter({ hasText: "저장 후 승인 검토" }).waitFor();
          await id("field-profile").evaluate(el => el.scrollIntoView({ block: "center" }));
          await shot(page, "settings-assignment-" + device);
          await id("form-title").scrollIntoViewIfNeeded();
          await shot(page, "settings-editor-" + device);
          await id("save").click();
          const dialog = page.getByRole("alertdialog");
          await dialog.getByText(/처음 요청한 시작 범위/).waitFor();
          assert.match(await dialog.innerText(), /검수 모델: review-claude/);
          await shot(page, "settings-approval-" + device);
          await dialog.getByRole("button", { name: "취소" }).click();
          await id("start-approval").waitFor();
          await shot(page, "settings-detail-" + device);
          const file = fs.readFileSync(root + "/projects/demo/automations/" + name + ".toml", "utf8");
          assert.match(file, /^schema\s*=\s*2/m);
          assert.match(file, /^every\s*=\s*["']10m["']/m);
          assert.match(file, /^project_profile\s*=\s*true/m);
          assert.match(file, /^close_idle\s*=\s*["']10m["']/m);
          await id("detail").getByText(/조용하면 10분 뒤 끝냄/).first().waitFor();
          assert.match(file, /^review_profile\s*=\s*["']review-claude["']/m);
          await page.getByRole("button", { name: "실행 기록", exact: true }).click();
          await id("executions").waitFor();
          await page.getByText(/관측 기록 · 최근/).click();
          await id("runs").waitFor();
          await id("detail").getByRole("button", { name: "설정", exact: true }).click();
          await id("detail-actions").getByRole("button", { name: "고치기" }).click();
          assert.equal(await id("field-review-profile").inputValue(), "review-claude");
          assert.equal(await id("form-every").inputValue(), "10");
          const older = "prior-" + device;
          await page.evaluate(rule => { location.hash = "#automation=demo/" + rule; }, older);
          await id("detail-actions").getByRole("button", { name: "고치기" }).click();
          await id("form-title").fill("고친 제목");
          assert.equal(await id("field-profile").inputValue(), "fake");
          assert.equal(await id("field-review-profile").inputValue(), "");
          await id("save").click();
          await dialog.waitFor();
          const stored = fs.readFileSync(root + "/projects/demo/automations/" + older + ".toml", "utf8");
          assert.match(stored, /# 후보 우선순위\nprofiles = \['fake', 'review-claude'\]/);
          assert.doesNotMatch(stored, /project_profile|review_profile/);
          await dialog.getByRole("button", { name: "취소" }).click();
          await page.evaluate(() => { location.hash = "#automation=demo/receipt-check"; });
          const detail = id("detail");
          await detail.getByText("demo · receipt-check", { exact: true }).waitFor();
          await detail.getByRole("button", { name: "실행 기록", exact: true }).click();
          const receipt = id("execution").filter({ hasText: "안내 전달됨" }).first();
          await receipt.locator("summary").click();
          await receipt.getByText("후속 결과", { exact: true }).waitFor();
          await shot(page, "settings-history-" + device);
          const old = id("execution").filter({ hasText: "ar-old" });
          await old.locator("summary").click();
          const lines = old.getByTestId("automation-run-history").getByRole("listitem");
          await lines.filter({ hasText: "9,700번" }).waitFor();
          assert.equal(await lines.count(), 200);
          await lines.last().scrollIntoViewIfNeeded();
          await shot(page, "settings-history-old-" + device);
          const more = old.getByRole("button", { name: "이전 이력 더 읽기" });
          await more.click();
          await lines.filter({ hasText: "입력 접수" }).waitFor();
          assert.equal(await lines.count(), 254);
          assert.equal(await more.count(), 0);
          assert.deepEqual(errors, []);
        } finally {
          await page.context().close();
        }
      });
    }
  } finally {
    await wk.close();
  }
}
