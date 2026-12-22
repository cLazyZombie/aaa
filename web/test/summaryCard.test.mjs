// thread 작업 요약 카드(src/summaryCard.ts, plan §8.259): 카드는 진행 중인 것과 다음 셋(누르면 전부), 자리는 줄 오른쪽에서
// 모자라면 왼쪽·위로, 단추 점은 요약 뒤 지시가 있을 때.
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { cardLines, decidedLines, hoverPlace, modelName, popoverPlace, speedWord, stepGroups, summaryModel, summaryStale } from "../src/summaryCard.ts";

const entry = (text, extra = {}) => ({ who: null, at: null, text, dropped: false, ...extra });
const view = (over = {}) => ({
  project: "demo", thread: "t-0001", text: "# 목표\n...", goal: "웹 패널 다듬기", origin: null,
  now: ["하나", "둘", "셋", "넷"], decided: [], changed: [], done: [], decisions: [],
  at_ms: 1, by: "coordinator", follow_ups: 3, pending: 0, pending_lines: [], task: null, ...over,
});

describe("작업 요약 카드", () => {
  it("관측한 모델을 보이고, 관측이 없으면 시작 profile이며 풍선이 미확인을 말한다", () => {
    const t = { profile: "sol-high", agent: null };
    assert.deepEqual([summaryModel(t).text, /미확인/.test(summaryModel(t).title)], ["sol-high", true]);
    const observed = { model: "gpt-6-astra", effort: "high", at_ms: 1000 };
    assert.equal(summaryModel({ ...t, agent: { model_observation: observed } }).text, "astra high");
    assert.equal(summaryModel({ ...t, agent: { model_observation: { ...observed, effort: null } } }).text, "astra");
    assert.deepEqual(["gpt-6.1-sol", "claude-opus-5-5", "custom-model"].map(modelName), ["sol", "opus 5.5", "custom-model"]);
  });
  it("fast·ultrafast만 처리 속도로 보이고 표준·모르는 값·옛 agent(칸 없음)는 숨긴다", () => {
    const observed = { model: "claude-opus-5-5", effort: "high", at_ms: 1000 };
    const at = (speed) => summaryModel({ profile: "p", agent: { model_observation: speed === undefined ? observed : { ...observed, speed } } });
    assert.deepEqual(["fast", "ultrafast", undefined, "standard"].map((x) => at(x).speed), ["fast", "ultrafast", null, null]);
    assert.match(at("fast").title, / · fast mode$/);
    assert.deepEqual([speedWord("fast"), speedWord("ultrafast"), speedWord(null), speedWord("priority")], ["fast mode", "ultrafast mode", null, null]);
  });
  it("진행도는 끝난 개수 ÷ 전체 개수이고, 접힌 카드는 다음 셋과 숨긴 수를 말한다", () => {
    const list = (done, working, rest) => [["done", done], ["working", working], ["pending", rest]].flatMap(([state, n]) => Array.from({ length: n }, (_, i) => ({ text: `${state}${i}`, state })));
    const g = stepGroups(view({ progress: list(11, 1, 5), progress_start: 7, dropped: ["뺀 일"] }));
    assert.deepEqual([g.done.length, g.working.length, g.rest.length, g.next.length, g.percent], [11, 1, 5, 3, 64]);
    assert.equal(g.more, "남은 것 2개 더 · 끝난 것 11개 · 뺀 것 1개");
    assert.equal(g.change, "처음 7개 → 지금 17개 · 더함 11 · 뺌 1");
    assert.equal(stepGroups(view({ progress: list(199, 0, 1) })).percent, 99, "다 끝나기 전에는 100이 아니다");
    const plain = stepGroups(view({ progress: list(0, 1, 3), progress_start: 4 }));
    assert.deepEqual([plain.more, plain.change, plain.percent], [null, null, 0]);
    assert.deepEqual([stepGroups(view()).percent, stepGroups(view()).more], [0, null], "옛 host·목록 없음");
  });
  it("지금은 3줄까지, 남은 수를 센다", () => {
    const c = cardLines(view(), "제목");
    assert.deepEqual(c.now, ["하나", "둘", "셋"]);
    assert.equal(c.moreNow, 1);
    assert.equal(c.goal, "웹 패널 다듬기");
    assert.equal(c.auto, false);
  });

  it("최근 바뀐 것은 맨 아래의 그어지지 않은 줄", () => {
    const changed = [entry("앞"), entry("최근"), entry("무효", { dropped: true })];
    assert.equal(cardLines(view({ changed }), "t").latest.text, "최근");
    assert.equal(cardLines(view({ changed: [entry("x", { dropped: true })] }), "t").latest, null);
  });

  it("요약이 없으면 할 일 첫 줄, 그것도 없으면 제목", () => {
    const none = { text: null, goal: null, now: [] };
    assert.deepEqual([cardLines(view({ ...none, task: "할 일" }), "제목").goal, cardLines(view(none), "제목").goal], ["할 일", "제목"]);
    assert.equal(cardLines(view(none), "제목").auto, true);
  });

  it("정한 것 뒤에 agent Decisions를 붙이되 같은 글은 한 번", () => {
    const v = view({ decided: [entry("8px", { who: "사용자" })], decisions: ["8px", "host 한 곳"] });
    assert.deepEqual(decidedLines(v).map((e) => [e.who, e.text]), [["사용자", "8px"], ["agent", "host 한 곳"]]);
  });

  it("단추 점은 요약 뒤 지시가 있을 때만", () => {
    assert.equal(summaryStale(undefined), false);
    assert.equal(summaryStale({ at_ms: 1, pending: 0 }), false);
    assert.equal(summaryStale({ at_ms: null, pending: 2 }), true);
  });
});

describe("카드 자리", () => {
  const view = { width: 1280, height: 800 };
  const card = { width: 320, height: 160 };
  it("줄 오른쪽, 위 끝 맞춤", () => {
    assert.deepEqual(hoverPlace({ top: 100, left: 80, right: 500, bottom: 140 }, card, view), { top: 100, left: 504 });
  });
  it("오른쪽이 모자라면 줄 왼쪽, 아래가 모자라면 위로", () => {
    const p = hoverPlace({ top: 760, left: 1000, right: 1200, bottom: 790 }, card, view);
    assert.deepEqual(p, { top: 800 - 5 - 160, left: 1000 - 4 - 320 });
  });
  it("팝오버는 단추 아래 오른쪽 끝 맞춤, 화면 안", () => {
    assert.deepEqual(popoverPlace({ top: 10, left: 1100, right: 1180, bottom: 34 }, { width: 400, height: 300 }, view), { top: 38, left: 780 });
    assert.equal(popoverPlace({ top: 10, left: 10, right: 60, bottom: 34 }, { width: 400, height: 300 }, view).left, 5);
  });
});
