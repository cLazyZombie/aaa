// thread·pane 상태 점의 세 색과 진행 글(src/threadMark.ts, t-3294 사용자 결정): 빨강 멈춤·사용자가 나섬, 파랑 진행, 초록 쉼.
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { elapsedMs, elapsedText, factsLine, paneMark, threadMark, worstMark } from "../src/threadMark.ts";

const agent = (activity, more = {}) => ({ activity, since_ms: 1000, harness: "claude", seen: true, background_wait: false, ...more });
const pane = (a, more = {}) => ({ state: "running", agent: a, ...more });
const thread = (group, more = {}) => ({ group, status: "open", created_at_ms: 0, updated_at_ms: 0, ...more });
const tone = (t, p, now = 0) => threadMark(t, p, now)?.tone ?? null;
const idle = pane(agent("idle"));
const asking = { questions: { answer: null } };

describe("thread 상태 점", () => {
  it("멈췄고 사용자가 나서야 하면 빨강", () => {
    for (const [name, t, p] of [
      ["확인창", thread("working"), pane(agent("question"))],
      ["답 기다림", thread("waiting_on_you"), idle],
      ["시작 실패", thread("waiting_on_you", { status: "failed" }), undefined],
      ["시작 못 함", thread("waiting_on_you", { status: "starting" }), idle],
      ["보고 없이 pane 닫힘", thread("waiting_on_you"), undefined],
      ["답할 질문", thread("ready_for_review", asking), idle],
      ["검수할 보고", thread("ready_for_review", { report_attention: "needs_user", report_hash: "b", acked_hash: "a" }), idle],
      ["한도 중에도 답할 질문", thread("ready_for_review", { ...asking, limited: true, limited_until_ms: 9e15 }), idle],
      ["정리 미완료", thread("waiting_on_you", { cleanup_pending: true }), idle],
      ["보고 없이 답 기다림", thread("waiting_on_you", { brief: "delivered" }), idle],
      ["brief를 받지 못함", thread("waiting_on_you", { brief: "unknown", report_hash: "a" }), idle],
      ["보고하고 닫힌 채 묶음이 확인 필요", thread("waiting_on_you", { brief: "delivered", report_hash: "a" }), undefined],
      ["카드 없는 확인 필요 보고를 coordinator만 확인", thread("waiting_on_you", { brief: "delivered", report_attention: "needs_user", report_hash: "a", acked_hash: "a" }), idle],
      ["풀리는 때를 모르는 한도", thread("idle", { limited: true }), idle],
    ]) assert.equal(tone(t, p), "need", name);
  });
  it("일하는 중이면 질문이 열려 있어도 파랑", () => {
    for (const [name, t, p] of [
      ["작업 중", thread("working"), pane(agent("working"))],
      ["질문을 남기고 계속 일함", thread("ready_for_review", asking), pane(agent("working"))],
      ["시작 준비", thread("working", { status: "starting" }), undefined],
      ["정리", thread("working", { cleanup_pending: true }), idle],
      ["화면을 못 읽는 agent의 진행 보고", thread("working"), pane(agent("started"))],
    ]) assert.equal(tone(t, p), "run", name);
    assert.match(threadMark(thread("working"), pane(agent("working", { compacting: true }))).why, /대화 정리/);
  });
  it("쉬고 있고 사용자가 할 일이 없으면 초록", () => {
    for (const [name, t, p] of [
      ["쉼", thread("idle"), idle],
      ["배경 작업 대기", thread("working"), pane(agent("idle", { background_wait: true }))],
      ["coordinator 확인 대기", thread("ready_for_review"), idle],
      ["답한 질문", thread("ready_for_review", { questions: { answer: {} }, report_attention: "needs_user", report_hash: "b", acked_hash: "a" }), idle],
      ["확인한 보고", thread("idle", { report_attention: "needs_user", report_hash: "a", acked_hash: "a" }), idle],
      ["답한 뒤 남은 「Waiting for you」", thread("waiting_on_you", { brief: "delivered", report_hash: "a", questions: { answer: {} } }), idle],
      ["사용자 몫이 없는 보고의 「Waiting for you」", thread("waiting_on_you", { brief: "delivered", report_hash: "a" }), idle],
      ["보고를 남기고 pane 닫힘", thread("ready_for_review"), undefined],
    ]) assert.equal(tone(t, p), "rest", name);
  });
  it("사용량 한도는 풀리는 때를 알면 초록이고 그때를 풍선에 적는다. 지나면 걷힌다", () => {
    const t = thread("waiting_on_you", { limited: true, limited_until_ms: 3_900_000 });
    assert.deepEqual(threadMark(t, idle, 0), { tone: "rest", why: "쉬는 중 · 사용량 한도 1시간 5분 뒤 풀림" });
    assert.equal(tone(t, idle, 3_900_000), "need");
    assert.equal(tone(t, pane(agent("working")), 0), "run");
  });
  it("끝남·보류는 점이 없다", () => {
    assert.deepEqual([tone(thread("resolved"), undefined), tone(thread("parked"), idle)], [null, null]);
  });
});

describe("pane 점과 접은 묶음", () => {
  it("셸·끝난 pane은 점이 없고 agent는 같은 세 색이다", () => {
    assert.deepEqual([pane(null), pane(agent("working"), { state: "exited" })].map((p) => paneMark(p, true)), [null, null]);
    assert.deepEqual([agent("question"), agent("working"), agent("idle"), agent("idle", { progress: "Waiting for you" })].map((a) => paneMark(pane(a), true).tone),
      ["need", "run", "rest", "need"]);
  });
  it("coordinator는 사용자에게 올린 요청이 열려 있을 때만 답 기다림이다(t-3299)", () => {
    const mark = (a, asked) => paneMark(pane(a, { coordinator_project: "demo" }), asked).tone;
    const waiting = agent("idle", { progress: "Waiting for you" });
    assert.deepEqual([mark(waiting, false), mark(waiting, true), mark(agent("idle"), true)], ["rest", "need", "need"]);
    assert.deepEqual([mark(agent("idle", { background_wait: true }), true), mark(agent("working"), true)], ["need", "run"]);
    assert.deepEqual([mark(agent("question"), false), mark(agent("error"), false)], ["need", "need"]);
  });
  it("접은 묶음은 가장 급한 색", () => {
    const [need, run, rest] = ["need", "run", "rest"].map((t) => ({ tone: t, why: "" }));
    assert.equal(worstMark([rest, run, need]).tone, "need");
    assert.deepEqual(worstMark([rest, null, run, run]), { tone: "run", why: "진행 중 2" });
    assert.equal(worstMark([null]), null);
  });
});

describe("시작한 뒤 지난 시간과 개수", () => {
  it("목록 줄은 가장 큰 단위 하나, 카드는 둘", () => {
    const ms = [0, 59 * 60_000, 3_900_000, 26 * 3_600_000, NaN];
    assert.deepEqual(ms.map((x) => elapsedText(x)), ["0분", "59분", "1시간 5분", "1일 2시간", "0분"]);
    assert.deepEqual(ms.map((x) => elapsedText(x, true)), ["0분", "59분", "1시간", "1일", "0분"]);
  });
  it("끝난 thread의 시간은 끝난 때에 멈춘다", () => {
    const t = { created_at_ms: 1000, updated_at_ms: 61_000 };
    assert.equal(elapsedMs({ ...t, group: "resolved" }, 999_000), 60_000);
    assert.equal(elapsedMs({ ...t, group: "idle" }, 121_000), 120_000);
  });
  it("목록이 없으면 시간만", () => {
    assert.equal(factsLine(thread("idle", { summary: { steps: { done: 11, working: 1, total: 15 } } }), 7_200_000), "11/15 · 2시간");
    assert.equal(factsLine(thread("idle"), 7_200_000), "2시간");
  });
});
