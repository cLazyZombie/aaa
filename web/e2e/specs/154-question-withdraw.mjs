import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fs from "node:fs";
import { AA, aaa, root, step, until, waitOutput } from "../lib/harness.mjs";

const first = "### 1. 거둘 질문\n![시안](library/old.png)\n- A 진행\n- B 보류\n";
const second = "### 2. 남길 질문\n- A 적용\n- B 유지\n";
const reason = "새 지시로 대체됨";
const title = "[결정 필요] 질문 선택\n\n## Questions\n";
const hash = text => createHash("sha256").update(text).digest("hex");

async function withdraw(coord, id, attempt) {
  const path = `${root}/withdraw-${attempt}`;
  const done = `withdraw-${attempt}-finished`;
  fs.writeFileSync(`${path}.sh`,
    `'${AA}' --json question withdraw '${id}' --reason '${reason}' > '${path}.out' 2> '${path}.err'\nprintf '%s' "$?" > '${path}.rc'\nprintf '${done}\\n'\n`);
  aaa("pane", "run", coord, `post-probe ${path}.sh`);
  await waitOutput(coord, done);
  const rc = Number(fs.readFileSync(`${path}.rc`, "utf8"));
  const output = fs.readFileSync(`${path}.${rc === 0 ? "out" : "err"}`, "utf8").trim();
  return [rc, JSON.parse(output.split("\n").at(-1))];
}

export default async function ({ page }) {
  await step("시험 프로젝트 준비", async () => {
    aaa("project", "create", "demo");
    fs.writeFileSync(`${root}/withdraw-task.md`, "보고 질문 철회 시험\n");
  }, { always: true });
  await step("coordinator가 미답 질문만 거두면 웹과 보류된 보고가 갱신된다", async () => {
    const task = `${root}/withdraw-task.md`;
    const t = aaa("thread", "start", "--title", "질문 철회", "--machine", "labA", "--profile", "fake", "--kind", "dir", "--task-file", task);
    const show = () => aaa("thread", "show", t.id);
    await until("첫 보고와 brief 확인", () => show().brief === "delivered" && show().report_hash);
    fs.copyFileSync(`${root}/pic.png`, `${t.work_dir}/library/old.png`);
    const report = `${t.work_dir}/report.md`;
    const write = text => fs.writeFileSync(report, text);
    write(title + first + second);
    const q = await until("두 질문 발행", () => show().questions?.items.length === 2 && show().questions);
    const [withdrawn, kept] = q.items.map(item => item.id);
    aaa("question", "answer", kept, "B");
    await page.evaluate(id => { location.hash = `question=${id}`; }, withdrawn);
    const open = page.getByTestId(`thread-ask-${t.id}`);
    await open.getByText("거둘 질문", { exact: false }).first().waitFor();
    assert.throws(() => aaa("question", "withdraw", withdrawn, "--reason", reason), /coordinator만/);

    // 철회 전에는 같은 파일이 미답 질문 누락으로 보류된다.
    const revised = title + second.replace("### 2.", "### 1.");
    write(revised);
    await until("미답 질문 누락으로 보류", () =>
      aaa("inbox", "list", "--all", "--peek").items.some(i =>
        i.subject === t.id && i.event === "report drops an unanswered question" && i.body.includes(withdrawn)));
    assert.equal(show().report_hash, hash(title + first + second));

    const coord = aaa("project", "open", "demo", "--profile", "fake").pane.id;
    await waitOutput(coord, "fake>");
    const [answeredCode, answered] = await withdraw(coord, kept, "draft");
    assert.equal(answeredCode, 1);
    assert.equal(answered.error.code, "conflict");
    assert.match(answered.error.message, /일부 답/);
    assert.deepEqual(await withdraw(coord, withdrawn, "open"), [0, { kind: "done" }]);
    const [againCode, again] = await withdraw(coord, withdrawn, "again");
    assert.equal(againCode, 1);
    assert.equal(again.error.code, "conflict");
    assert.match(again.error.message, /이미 거둔/);
    assert.throws(() => aaa("question", "answer", withdrawn, "A"), /이미 거둔/);

    const after = await until("보류된 보고를 다시 회수", () => {
      const v = show();
      return v.report_hash === hash(revised) && v;
    });
    assert.deepEqual(after.questions.items.map(item => item.id), [kept]);
    assert.deepEqual(after.questions.draft.picks, [1]);
    assert.equal(after.questions.answer ?? null, null);

    const noticePath = `${t.work_dir}/inbox/question-withdrawn-${withdrawn}.json`;
    const notice = await until("작성 thread에 철회 알림 저장", () =>
      fs.existsSync(noticePath) && JSON.parse(fs.readFileSync(noticePath, "utf8")));
    assert.equal(notice.kind, "question-withdrawn");
    assert.equal(notice.question, withdrawn);
    assert.equal(notice.reason, reason);
    assert.match(notice.note, /답이나 승인이 없다/);

    const entries = aaa("question", "list", "--all").questions.filter(item => item.id === withdrawn);
    assert.equal(entries.length, 1);
    assert.equal(entries[0].state, "gone");
    assert.equal(entries[0].answer, null);
    assert.equal(entries[0].withdrawal.by, "coordinator");
    assert.equal(entries[0].withdrawal.reason, reason);
    assert.ok(entries[0].withdrawal.at_ms > 0);

    const history = page.getByTestId("ask-done-card");
    assert.equal(await history.getByTestId("ask-withdrawal-reason").textContent(), reason);
    assert.match(await history.getByTestId("ask-done-when").textContent(), /거둔 때.+coordinator/);
    const picture = history.locator("img").first();
    await picture.scrollIntoViewIfNeeded();
    await picture.evaluate(image => image.decode());
    await page.evaluate(id => { location.hash = `question=${id}`; }, kept);
    await open.getByText("남길 질문", { exact: false }).first().waitFor();
    assert.equal(await open.getByText("거둘 질문", { exact: false }).count(), 0);
    assert.equal(await open.getByTestId("thread-ask-pick-1B").getAttribute("aria-checked"), "true");
  });

  await step("마지막 질문 철회 뒤 같은 질문을 남긴 수정 보고를 회수한다", async () => {
    const t = aaa("thread", "start", "--title", "마지막 질문 철회", "--machine", "labA", "--profile", "fake", "--kind", "dir", "--task-file", `${root}/withdraw-task.md`);
    const show = () => aaa("thread", "show", t.id);
    await until("첫 보고와 brief 확인", () => show().brief === "delivered" && show().report_hash);
    const choices = second.replace("### 2.", "### 1.");
    const report = `${t.work_dir}/report.md`;
    fs.writeFileSync(report, title + choices);
    const id = await until("마지막 질문 발행", () => show().questions?.items[0]?.id);
    const coord = aaa("project", "open", "demo", "--profile", "fake").pane.id;
    await waitOutput(coord, "fake>");
    assert.deepEqual(await withdraw(coord, id, "last"), [0, { kind: "done" }]);
    assert.equal(show().questions ?? null, null);
    assert.equal(show().report_attention ?? null, null);
    assert.ok(!aaa("question", "list").questions.some(q => q.id === id));
    const revised = title.replace("질문 선택", "진행 기록 추가") + choices;
    fs.writeFileSync(report, revised);
    const after = await until("남겨 둔 질문을 열지 않고 수정 보고 회수", () => {
      const v = show();
      return v.report_hash === hash(revised) && v;
    });
    assert.equal(after.questions ?? null, null);
    assert.equal(after.report_attention ?? null, null);
  });
}
