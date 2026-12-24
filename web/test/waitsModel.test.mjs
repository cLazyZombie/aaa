// 앞 할 일을 기다리는 예약이 저절로 시작하는지, 사람 손이 필요한지의 판정(src/waitsModel.ts, t-3407).
import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { josa, taskWaits, waitWords } from "../src/waitsModel.ts";

const groups = new Map([["t-0001", "working"], ["t-0002", "resolved"], ["t-0004", "parked"]]);
const T = (id, over = {}) => ({ id, short_id: `d-${id}`, list: "Backlog", title: `일 ${id}`, owner: null, thread: null, notes: [], done: false, raw: "", block_sha256: id, parent: null, problems: [], ...over });
/** q("B", ["A"]) = B가 A를 기다린다. 자리는 적은 차례 */
const board = (tasks, queue) => ({
  tasks: tasks.map((t, i) => ({ line: i + 1, ...t })),
  queue: queue.map(([id, after, over = {}], i) => ({ task_id: id, task: tasks.find((t) => t.id === id) ?? T(id), position: i + 1, state: "queued", reason: "자리 대기", after_all: after, after_all_short_ids: after.map((x) => `d-${x}`), ...over })),
});
const look = (tasks, queue) => taskWaits(board(tasks, queue), groups);
const causes = (w, id) => (w.of.get(id)?.causes ?? []).map((c) => [c.why, c.label]);
const leads = (w) => Object.fromEntries([...w.leads].map(([id, cs]) => [id, cs.map((c) => c.label)]));

describe("앞 할 일을 기다리는 예약", () => {
  it("진행 중이거나 예약된 앞 할 일은 정상 대기다", () => {
    const w = look([T("0001", { thread: "t-0001" }), T("0002"), T("0003")], [["0002", ["0001"]], ["0003", ["0002"]]]);
    assert.deepEqual(causes(w, "0002"), []);
    assert.deepEqual(causes(w, "0003"), []);
    assert.deepEqual(w.of.get("0003").calm.map((t) => t.id), ["0001", "0002"], "맨 앞부터");
    assert.equal(w.leads.size, 0);
  });

  it("손이 필요한 앞 할 일의 까닭을 가린다", () => {
    const cases = [
      [{}, "unreserved", "일 0001이 예약되지 않음"],
      [{ owner: "me" }, "mine", "내가 일 0001을 끝내야 함"],
      [{ owner: "Priya", profile: null, machine: null }, "person", "Priya가 일 0001을 끝내야 함"],
      [{ thread: "t-0002", attention: "보고를 확인한다" }, "check", "일 0001 결과를 확인해야 함"],
      [{ problems: ["형식"] }, "check", "일 0001 형식을 확인해야 함"],
      [{ thread: "t-0004" }, "parked", "일 0001이 보류됨"],
    ];
    for (const [over, why, words] of cases) {
      const w = look([T("0001", over), T("0002")], [["0002", ["0001"]]]);
      assert.deepEqual(causes(w, "0002"), [[why, "d-0001"]], why);
      assert.equal(waitWords(w.of.get("0002").causes[0]).join(""), words);
      assert.deepEqual(leads(w), { "0002": ["d-0001"] });
    }
  });

  it("줄줄이 멈추면 막은 할 일을 바로 기다리는 첫 예약만 알린다", () => {
    const w = look([T("0001"), T("0002"), T("0003"), T("0004")], [["0003", ["0002"]], ["0002", ["0001"]], ["0004", ["0001"]]]);
    assert.deepEqual(leads(w), { "0002": ["d-0001"] });
    assert.deepEqual(causes(w, "0003"), [["unreserved", "d-0001"]]);
    assert.deepEqual(w.of.get("0003").causes[0].path.map((t) => t.id), ["0001", "0002"]);
    assert.deepEqual(w.of.get("0003").causes[0].direct, ["0002"], "그만 기다리면 바로 앞 할 일을 뺀다");
    assert.deepEqual(w.stopped("0001").map((t) => t.id), ["0003", "0002", "0004"]);
    assert.equal(w.behind("0001"), 3);
    assert.equal(w.behind("0002"), 1);
    assert.deepEqual(w.waiters(new Set(["0001"])).map((q) => q.task_id), ["0002", "0004"]);
  });

  it("막은 할 일이 둘이면 둘 다 알리고, 하나가 풀리면 나머지만 남는다", () => {
    const tasks = [T("0001"), T("0002", { owner: "me" }), T("0003")];
    assert.deepEqual(leads(look(tasks, [["0003", ["0001", "0002"]]])), { "0003": ["d-0001", "d-0002"] });
    assert.deepEqual(leads(look(tasks, [["0001", []], ["0003", ["0001", "0002"]]])), { "0003": ["d-0002"] });
  });

  it("서로 기다리면 차례가 앞선 예약만 상대를 가리킨다", () => {
    const w = look([T("0001"), T("0002"), T("0003")], [["0002", ["0001"]], ["0001", ["0002"]], ["0003", ["0001"]]]);
    assert.deepEqual(leads(w), { "0002": ["d-0001"] });
    assert.deepEqual(causes(w, "0001"), [["cycle", "d-0002"]]);
    assert.deepEqual(causes(w, "0003").map(([why]) => why), ["cycle"], "뒤에서 기다리는 예약도 멈췄다");
    assert.equal(waitWords(w.of.get("0002").causes[0]).join(""), "일 0001과 서로 기다림");
  });

  it("세 할 일이 돌아도 까닭은 하나다", () => {
    const w = look([T("0001"), T("0002"), T("0003")], [["0001", ["0002"]], ["0002", ["0003"]], ["0003", ["0001"]]]);
    assert.equal(w.leads.size, 1);
    assert.deepEqual([...w.leads.keys()], ["0001"]);
    for (const id of ["0001", "0002", "0003"]) assert.equal(w.of.get(id).causes.length, 1, id);
  });

  it("목록에 없는 앞 할 일은 host가 없다고 적었을 때만 지워진 것이다", () => {
    const gone = { state: "check", reason: "앞 할 일 d-0009이 활성 목록과 완료 보관에 없다 · 예약 갱신 필요" };
    const w = look([T("0002"), T("0003")], [["0002", ["0008", "0009"], gone], ["0003", ["0002"]]]);
    assert.deepEqual(causes(w, "0002"), [["gone", "d-0009"]], "0008은 완료 보관됐다");
    assert.deepEqual(leads(w), { "0002": ["d-0009"] });
    assert.equal(w.of.get("0002").causes[0].root, null);
    assert.deepEqual(causes(w, "0003"), [["gone", "d-0009"]]);
    assert.deepEqual(causes(look([T("0002")], [["0002", ["0009"]]]), "0002"), []);
  });

  it("예약 자체를 확인해야 하면 그 줄은 지금 표지를 쓰고, 뒤 예약이 그것을 알린다", () => {
    const w = look([T("0001"), T("0002")], [["0001", [], { state: "check", reason: "알려지지 않은 모델" }], ["0002", ["0001"]]]);
    assert.equal(w.of.has("0001"), false);
    assert.deepEqual(causes(w, "0002"), [["reservation", "d-0001"]]);
  });

  it("상위 할 일은 하위가 진행되거나 예약된 동안 정상이다", () => {
    const kid = { parent: 1, raw: "  - [ ] 하위" };
    assert.deepEqual(causes(look([T("0001"), T("0005", { ...kid, thread: "t-0001" }), T("0002")], [["0002", ["0001"]]]), "0002"), []);
    assert.deepEqual(causes(look([T("0001"), T("0005", kid), T("0002")], [["0002", ["0001"]]]), "0002"), [["unreserved", "d-0001"]]);
  });

  it("예약된 상위가 함께 맡을 하위는 정상이다. 그 상위가 하위를 기다리면 아니다", () => {
    const tasks = [T("0001"), T("0005", { parent: 1, raw: "  - [ ] 하위" }), T("0002")];
    const w = look(tasks, [["0001", []], ["0002", ["0005"]]]);
    assert.deepEqual(causes(w, "0002"), []);
    assert.deepEqual(w.of.get("0002").calm.map((t) => t.id), ["0001", "0005"]);
    // 상위가 막히면 그 하위를 기다리는 예약도 멈춘다
    const stuck = look([...tasks, T("0009")], [["0001", ["0009"]], ["0002", ["0005"]]]);
    assert.deepEqual(causes(stuck, "0002"), [["unreserved", "d-0009"]]);
    assert.deepEqual(leads(stuck), { "0001": ["d-0009"] });
    assert.deepEqual(causes(look(tasks, [["0001", ["0005"]]]), "0001"), [["unreserved", "d-0005"]]);
  });

  it("자기 상위를 기다리는 하위 예약은 서로 기다림이다", () => {
    const tasks = [T("0001"), T("0005", { parent: 1, raw: "  - [ ] 하위" })];
    const w = look(tasks, [["0005", ["0001"]]]);
    assert.deepEqual(causes(w, "0005"), [["cycle", "d-0001"]]);
    assert.deepEqual(leads(w), { "0005": ["d-0001"] });
    assert.deepEqual(look(tasks, []).preview("0005", ["0001"]).causes.map((c) => c.why), ["cycle"]);
    // 상위가 진행 중이면 그 thread가 하위도 맡는다
    assert.deepEqual(causes(look([T("0001", { thread: "t-0001" }), tasks[1]], [["0005", ["0001"]]]), "0005"), []);
  });

  it("지워진 앞 할 일은 뒤 예약이 앞 차례여도 바로 기다리는 예약이 알린다", () => {
    const gone = { state: "check", reason: "앞 할 일 d-0009이 활성 목록과 완료 보관에 없다 · 예약 갱신 필요" };
    const w = look([T("0002"), T("0003")], [["0003", ["0002"]], ["0002", ["0009"], gone]]);
    assert.deepEqual(leads(w), { "0002": ["d-0009"] });
  });

  it("그만 기다리기는 같은 까닭에 닿는 앞 할 일을 모두 뺀다", () => {
    const w = look(["0001", "0002", "0003", "0004", "0005"].map((x) => T(x, x === "0005" ? { thread: "t-0001" } : {})), [["0002", ["0001"]], ["0003", ["0001"]], ["0004", ["0002", "0003", "0005"]]]);
    assert.deepEqual(w.of.get("0004").causes.map((c) => c.direct), [["0002", "0003"]]);
  });

  it("예약 확인: 고른 앞 할 일로 예약하면 막히는지 미리 본다", () => {
    const w = look([T("0001"), T("0002", { thread: "t-0001" }), T("0003")], []);
    assert.deepEqual(w.preview("0003", ["0002"]).causes, []);
    assert.deepEqual(w.preview("0003", ["0001", "0002"]).causes.map((c) => c.label), ["d-0001"]);
    const back = look([T("0001"), T("0003")], [["0001", ["0003"]]]);
    assert.deepEqual(back.preview("0003", ["0001"]).causes.map((c) => c.why), ["cycle"]);
  });

  it("조사는 끝소리에 맞춘다", () => {
    assert.deepEqual(["시안", "구현하기", "일 3", "일 2", "웹(새 창)", "API"].map((w) => josa(w, "이", "가")), ["이", "가", "이", "가", "이", "가"]);
  });

  it("board가 없으면 비었다", () => assert.equal(taskWaits(null, groups).of.size, 0));
});
