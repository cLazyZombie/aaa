import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { DEFAULT_MACHINE_MAX_THREADS, effectiveMachineLimit, isMachineFull, machineLimitText, machineSlotCompact } from "../src/machineLimit.ts";

describe("머신 동시 thread 한도 표기", () => {
  it("미설정·기본은 3개, 명시 숫자는 그 수, 무제한은 null로 해석한다", () => {
    assert.equal(DEFAULT_MACHINE_MAX_THREADS, 3);
    assert.equal(effectiveMachineLimit(undefined), 3);
    assert.equal(effectiveMachineLimit("default"), 3);
    assert.equal(effectiveMachineLimit({ count: 0 }), 0);
    assert.equal(effectiveMachineLimit({ count: 5 }), 5);
    assert.equal(effectiveMachineLimit("unlimited"), null);
  });
  it("목록 짧은 표기와 상세 표기, 한도 참 여부를 구분한다", () => {
    assert.equal(machineSlotCompact({}), null);
    assert.equal(machineSlotCompact({ worker_threads: 2, max_threads: "default" }), "2/3");
    assert.equal(machineSlotCompact({ worker_threads: 2, max_threads: { count: 2 } }), "2/2");
    assert.equal(machineSlotCompact({ worker_threads: 4, max_threads: "unlimited" }), "4/∞");
    assert.equal(machineLimitText({ worker_threads: 1, max_threads: "default" }), "1/3 (기본)");
    assert.equal(machineLimitText({ worker_threads: 2, max_threads: { count: 5 } }), "2/5");
    assert.equal(machineLimitText({ worker_threads: 4, max_threads: "unlimited" }), "4/무제한");
    assert.equal(isMachineFull({ worker_threads: 2, max_threads: "default" }), false);
    assert.equal(isMachineFull({ worker_threads: 3, max_threads: "default" }), true);
    assert.equal(isMachineFull({ worker_threads: 0, max_threads: { count: 0 } }), true);
    assert.equal(isMachineFull({ worker_threads: 99, max_threads: "unlimited" }), false);
  });
});
