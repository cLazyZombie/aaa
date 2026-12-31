// 「답할 것」 모델(src/asksModel.ts, plan §8.345): 질문 본문이 여는 파일 주소는 그 질문의 `library/…`·`report.md`뿐이고, 주소의
// 질문·답할 것 열쇠는 답한 뒤에도 그때 남긴 기록으로 이어진다(새 보고 뒤의 칩·「답함으로 표시」 뒤의 카드).
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { answeredNow, askFileUrl, choicePicture, correctionDiff, doneCardKey, doneOf, freshAuto, openAsks, questionKey, questionRefLook, reportHead, shortAnswer } from "../src/asksModel.ts";

const BASE = "/api/v1/projects/demo/questions/t-1/abc/";
const thread = (id, questions) => ({ id, title: id, updated_at_ms: 1, questions });
const open = { report_hash: "abc", items: [{ text: "자리", choices: [] }], answer: null };
const rec = (id, kind, subject, done_ms) => ({ id, kind, subject, title: subject, asked_ms: 0, done_ms, by: "Mac · Chrome", summary: "1A", items: [] });

// 방금 답한 질문(t-1767): host가 thread에 기록한 답으로 「답한 것」 모양을 만들고, 뒤에 온 host 기록과 같은 카드로 이어진다.
it("방금 답한 thread는 host 기록을 읽기 전에도 답한 것 모양이 되고 같은 카드로 이어진다", () => {
  const answer = { picks: [0], comments: [], text: null, summary: "1A", by: "iPhone · Safari", at_ms: 1234 };
  const t = { ...thread("t-1", { ...open, answer, files_base: BASE }), project: "demo", title: "자리 정하기", report_id: "r-0001" };
  assert.equal(answeredNow(thread("t-1", open)), null, "답이 없으면 만들지 않는다");
  assert.equal(answeredNow(thread("t-1", null)), null);
  const now = answeredNow(t);
  assert.deepEqual(now, {
    id: "now:demo/t-1", kind: "question", subject: "t-1", title: "자리 정하기", report_id: "r-0001",
    asked_ms: 0, done_ms: 1234, by: "iPhone · Safari", summary: "1A", items: open.items, answer, files_base: BASE,
  });
  const host = { ...rec("01HOSTRECORD", "question", "t-1", 1234), answer };
  assert.equal(doneCardKey(now), doneCardKey(host), "host 기록이 와도 카드를 새로 만들지 않는다");
  assert.notEqual(doneCardKey(now), doneCardKey({ ...host, done_ms: 2000 }), "다음 답은 다른 카드");
  assert.equal(doneCardKey(rec("post", "request", "item", 1234)), "post");
  assert.equal(doneCardKey(rec("closed", "question", "t-1", 1234)), "closed", "답 없이 닫힌 질문 기록은 제 ID");
});

it("q 칩은 현재 질문과 지난 답을 ID로 구별하고 기록 삭제 뒤 중립으로 돌아온다", () => {
  const current = thread("t-1", { ...open, items: [{ id: "q-1001" }] });
  const history = { ...rec("old", "question", "t-1", 1), question_id: "q-1000", items: [{ id: "q-1000" }], answer: { summary: "1B" } };
  assert.equal(questionRefLook("q-1001", [current], [history]).tone, "ask");
  assert.deepEqual(questionRefLook("q-1000", [current], [history]), { label: "q-1000 질문", tone: "done", state: "답함 · 1B" });
  assert.equal(questionRefLook("t-1", [current], [history]).tone, "ask");
  assert.equal(questionRefLook("q-1000", [current], []).tone, "plain");
});

// 칩에서 바로 답하기(t-1287): 칩은 자기 질문 하나의 선택지만 싣고, 한 질문만 답해도 그 칩은 「답함」이다.
it("q 칩은 자기 질문의 선택지를 싣고 일부 답한 질문은 답함이다", () => {
  const choices = [{ label: "오른쪽 아래", description: null, recommended: true }, { letter: "B", label: "가운데", description: null, recommended: false }];
  const items = [{ id: "q-1001", text: "단추 자리", choices }, { id: "q-1002", text: "눈 아이콘", choices }];
  const t = { ...thread("t-1", { ...open, items, draft: { picks: [1, null], comments: [null, null], text: null, summary: "1B", by: "웹", at_ms: 1 } }), project: "demo" };
  assert.deepEqual(questionRefLook("q-1001", [t], []), { label: "q-1001 질문", tone: "done", state: "답함 · 1B" });
  assert.deepEqual(questionRefLook("q-1002", [t], []).ask, {
    id: "q-1002", project: "demo", text: "눈 아이콘",
    choices: [{ letter: "A", label: "오른쪽 아래", recommended: true, card: false }, { letter: "B", label: "가운데", recommended: false, card: false }],
  });
  // 질문 여러 개를 한꺼번에 가리키는 thread 번호는 단추 없이 카드를 연다.
  assert.equal(questionRefLook("t-1", [t], []).ask, undefined);
  // 검수 카드의 B는 글이 필요해 카드를 연다.
  const review = { ...thread("t-2", { ...open, review: true, items: [{ id: "q-1003", text: "검수", choices }] }), project: "demo" };
  assert.deepEqual(questionRefLook("t-2", [review], []).ask.choices.map((c) => c.card), [false, true]);
});

it("coordinator 평문·구조화 q 칩은 열림·답함·사라짐을 구별한다", () => {
  for (const request of [
    { id: "i1", question_id: "q-1000" },
    { id: "i1", question_id: "q-1001", questions: { ...open, items: [{ id: "q-1001" }, { id: "q-1000" }] } },
  ]) {
    assert.equal(questionRefLook("q-1000", [], [], [request]).tone, "ask");
    const record = { ...rec("done", "request", "i1", 1), question_id: request.question_id, items: request.questions?.items ?? [] };
    assert.equal(questionRefLook("q-1000", [], [record]).tone, "done");
    assert.equal(questionRefLook("q-1000", [], []).tone, "plain");
  }
});

describe("「답할 것」 파일 주소", () => {
  it("그 질문의 library와 보고 사본만 연다", () => {
    assert.equal(askFileUrl(BASE, "library/a b.png"), `${BASE}library/a%20b.png`);
    assert.equal(askFileUrl(BASE, "./library/시안/a.png?x=1#y"), `${BASE}library/%EC%8B%9C%EC%95%88/a.png#y`);
    assert.equal(askFileUrl(BASE, "report.md"), `${BASE}report.md`);
    for (const bad of ["../secret.png", "library/../brief.md", "library/.env", "library/%2e%2e/x", "src/app.ts", "https://example.ts.net/a.png", "/etc/passwd", "library/"])
      assert.equal(askFileUrl(BASE, bad), null, bad);
    assert.equal(askFileUrl(null, "library/a.png"), null);
  });

  it("선택지 본문 맨 앞 그림만 큰 그림이다", () => {
    assert.deepEqual(choicePicture("![B안](library/b.png)\n더 쓴 글"), { alt: "B안", src: "library/b.png", rest: "더 쓴 글" });
    assert.equal(choicePicture("![영상](library/a.mp4)"), null);
    assert.equal(choicePicture("![영상](library/a.webm)"), null);
    assert.equal(choicePicture("글 다음 ![B안](library/b.png)"), null);
  });
});

describe("「답할 것」 열쇠", () => {
  it("같은 질문을 가리키는 알림 여러 개는 카드 한 줄이고, 카드 없는 post는 남는다", () => {
    const titles = ["요약 aaa:question/t-1", "보충 aaa:question/t-1", "아침 정리", "없는 질문 aaa:question/t-9", "보고서 aaa:report/t-1", "t-1 이름만 언급", "답한 질문 aaa:question/t-2"];
    const data = { requests: titles.map((title, i) => ({ id: `i${i}`, title, body: "aaa:question/t-1", created_ms: i })), done: [], keepDays: 14 };
    const threads = [thread("t-1", open), thread("t-2", { ...open, answer: { summary: "1A" } })];
    assert.deepEqual(openAsks(threads, data, []).map((a) => a.key), ["q:t-1", "r:i2", "r:i3", "r:i4", "r:i5"]);
    // 질문이나 보존한 카드가 없으면 평소 post로 남긴다.
    assert.equal(openAsks([], data, []).length, titles.length);
    assert.deepEqual(openAsks([], { ...data, done: [rec("done", "question", "t-9", 1)] }, []).map((a) => a.key), ["r:i0", "r:i1", "r:i2", "r:i4", "r:i5", "r:i6"]);
  });

  it("질문 주소는 열린 질문, 답했으면 마지막 답한 기록, 둘 다 없으면 없음", () => {
    const done = [rec("old", "question", "t-1", 1), rec("new", "question", "t-1", 5), rec("x", "request", "t-1", 9)];
    assert.equal(questionKey("t-1", [thread("t-1", open)], done), "q:t-1");
    assert.equal(questionKey("t-1", [thread("t-1", null)], done), "d:new");
    assert.equal(questionKey("t-2", [], done), null);
  });

  it("답해서 목록에서 빠진 것은 그 종류·대상의 기록으로 이어진다", () => {
    const done = [rec("q1", "question", "t-1", 1), rec("r1", "request", "item-7", 2), rec("k1", "task", "로그인", 3)];
    assert.equal(doneOf("q:t-1", done)?.id, "q1");
    assert.equal(doneOf("r:item-7", done)?.id, "r1");
    assert.equal(doneOf("t:로그인", done)?.id, "k1");
    assert.equal(doneOf("r:t-1", done), null);
    assert.equal(doneOf("d:q1", done), null);
  });

  it("목록은 질문, 확인 필요 post, 할 일 확인 필요 순", () => {
    const data = { requests: [{ id: "i2", title: "늦음", body: "", created_ms: 9 }, { id: "i1", title: "이름", body: "", created_ms: 3 }], done: [], keepDays: 14 };
    const tasks = [{ title: "볼 일", attention: "확인 필요" }, { title: "그냥", attention: null }];
    const keys = openAsks([thread("t-1", open), thread("t-2", { ...open, answer: { summary: "1A" } })], data, tasks).map((a) => a.key);
    assert.deepEqual(keys, ["q:t-1", "r:i1", "r:i2", "t:볼 일"]);
  });
});

// 짧은 질문 ID는 기존 thread 참조와 같은 카드로, post·보존본으로도 이어진다.
it("q ID 링크와 연결 post는 같은 항목 하나로 묶는다", () => {
  const t = { ...thread("t-1", { ...open, items: [{ id: "q-1000", text: "자리", choices: [] }] }), project: "demo" };
  const r = { id: "i1", title: "요약 aaa:question/q-1000", body: "알림", created_ms: 1, question_id: "q-1000" };
  assert.equal(questionKey("q-1000", [t], [], [r]), "q:t-1");
  const waiting = { ...t, questions: { ...t.questions, answer: { summary: "1A", delivery: "waiting" } } };
  assert.equal(questionKey("q-1000", [waiting], [], [r]), "q:demo/t-1");
  assert.deepEqual(questionRefLook("q-1000", [waiting], [], [r]), {
    label: "q-1000 질문", tone: "ask", state: "전달 대기 · 1A",
  });
  const delivered = { ...t, questions: { ...t.questions, answer: { summary: "1A" } } };
  assert.equal(questionKey("q-1000", [delivered], [], [r]), null);
  assert.deepEqual(openAsks([t], { requests: [r], done: [], keepDays: 14 }, []).map((a) => a.key), ["q:t-1"]);
  const standalone = { ...r, title: "직접 질문", question_id: "q-1001" };
  assert.equal(questionKey("q-1001", [], [], [standalone]), "r:i1");
  const done = { ...rec("answer", "request", "i1", 1), question_id: "q-1001" };
  assert.equal(questionKey("q-1001", [], [done]), "d:answer");
  assert.equal(questionKey("q-1000", [], [{ ...done, items: [{ id: "q-1000", text: "자리", choices: [] }] }]), "d:answer");
  const history = { ...rec("answered", "question", "t-1", 1), items: [{ id: "q-1000", text: "자리", choices: [] }] };
  assert.equal(questionKey("q-1000", [], [history], [r]), "d:answered");
  assert.deepEqual(openAsks([], { requests: [r], done: [history], keepDays: 14 }, []), []);
});

it("자동 결정 첫 쪽은 다른 기기에서 지운 결정을 남기지 않고, 더 본 이전 쪽만 이어 둔다", () => {
  const d = (id, at_ms) => ({ id, at_ms });
  const loaded = [d("a5", 5), d("a4", 4), d("a3", 3), d("a2", 2), d("a1", 1)];
  // 첫 쪽(5·3)에서 4가 지워졌다: 4는 빠지고 첫 쪽보다 오래된 이전 쪽(2·1)은 남는다
  assert.deepEqual(freshAuto([d("a5", 5), d("a3", 3)], "a3", loaded).map(x => x.id), ["a5", "a3", "a2", "a1"]);
  // 이전 쪽이 없으면(모두 지움 포함) 첫 쪽만 남는다
  assert.deepEqual(freshAuto([d("a5", 5)], null, loaded).map(x => x.id), ["a5"]);
  assert.deepEqual(freshAuto([], null, loaded), []);
});

// 답 고치기(t-2117): 바뀐 질문만 「1A→1B」로, 그대로인 답은 짧은 꼴로 보인다. 의견·공통 답 변화도 바뀐 것이다(host ask_correct.rs와 같은 판정)
describe("답 고치기 차이", () => {
  const items = [
    { text: "나누기", choices: [{ label: "세 할 일" }, { label: "한 번에" }] },
    { source_number: 7, text: "눈 아이콘", choices: [{ label: "넣는다" }, { letter: "C", label: "뺀다" }] },
  ];
  const now = { picks: [0, 0], comments: [], text: null, summary: "1A 7A", by: "iPhone", at_ms: 1 };
  it("바뀐 질문은 화살표, 그대로인 질문은 짧은 꼴", () => {
    assert.deepEqual(correctionDiff(items, now, { picks: [1, 0], comments: ["", ""], text: "" }), { arrows: ["1A→1B"], same: ["7A"] });
    assert.deepEqual(correctionDiff(items, now, { picks: [0, 0], comments: ["", ""], text: "" }), { arrows: [], same: ["1A", "7A"] });
    assert.deepEqual(correctionDiff(items, now, { picks: [0, 1], comments: ["", "  "], text: "" }).arrows, ["7A→7C"]);
  });
  it("의견·직접 답·공통 답의 변화도 바뀐 것이다", () => {
    assert.deepEqual(correctionDiff(items, now, { picks: [0, 0], comments: ["크게", ""], text: "" }).arrows, ["1A→1A+의견"]);
    assert.deepEqual(correctionDiff(items, now, { picks: [null, 0], comments: ["둘 다", ""], text: "" }).arrows, ["1A→1직접"]);
    assert.deepEqual(correctionDiff(items, now, { picks: [0, 0], comments: ["", ""], text: "메모" }).arrows, ["직접 쓴 답 고침"]);
    assert.equal(shortAnswer(items[0], 0, null, null), "1직접", "공통 직접 답이 대신한 질문");
  });
});

// 자동 결정 카드의 그때 보고 머리(t-3114): 첫 줄(표지와 결론)과 바로 아래 첫 단락만 뽑는다.
describe("reportHead", () => {
  it("첫 줄과 첫 단락을 뽑고 빈 줄·절 머리·code 울타리에서 멈춘다", () => {
    assert.deepEqual(reportHead("\n[검수 대기] 시안을 다듬었다\n\n가장자리를 다듬었다.\n[웹](library/index.html)에서 본다.\n\n## Report\n- 남음\n"),
      { line: "[검수 대기] 시안을 다듬었다", lead: "가장자리를 다듬었다.\n[웹](library/index.html)에서 본다." });
    assert.deepEqual(reportHead("[완료] 끝\r\n\r\n원인 줄\r\n## Next\r\n"), { line: "[완료] 끝", lead: "원인 줄" });
    assert.deepEqual(reportHead("[진행 중] 작업\n원인\n```\ncode\n```\n"), { line: "[진행 중] 작업", lead: "원인" });
  });
  it("첫 단락이 없거나 보고가 비면 그만큼만 준다", () => {
    assert.deepEqual(reportHead("# 보고\n\n## Questions\n### 1. 색\n"), { line: "보고", lead: "" });
    assert.equal(reportHead("\n  \n"), null);
  });
});
