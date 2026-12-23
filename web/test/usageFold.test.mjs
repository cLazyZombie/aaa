import assert from "node:assert/strict";
import { test } from "node:test";
import { pickChips, usageChipsThatFit } from "../src/usageFold.ts";

const chips = (count) => Array(count).fill(40);

test("자리가 넉넉하면 6개까지 두고 일곱째부터 접는다(+N은 여섯에 들지 않는다)", () => {
  assert.deepEqual([4, 5, 6, 7, 9].map(count => usageChipsThatFit(chips(count), -1, 14, 4, 1000)), [4, 5, 6, 6, 6]);
});

test("좁으면 +N 자리까지 넣고 들어가는 만큼만 둔다", () => {
  // 칩 여섯은 40×6 + 4×5 = 260. 접히는 계정이 있으면 4 + 14가 더 든다
  assert.equal(usageChipsThatFit(chips(6), -1, 14, 4, 260), 6);
  assert.equal(usageChipsThatFit(chips(6), -1, 14, 4, 259), 5);
  assert.equal(usageChipsThatFit(chips(7), -1, 14, 4, 278), 6);
  assert.equal(usageChipsThatFit(chips(7), -1, 14, 4, 277), 5);
  assert.equal(usageChipsThatFit(chips(7), -1, 14, 4, 10), 1);
});

test("Gemini는 접히는 자리에 있어도 마지막 칸에 남고 그 폭으로 센다", () => {
  assert.deepEqual(pickChips(7, 6, 6), [0, 1, 2, 3, 4, 6]);
  assert.deepEqual(pickChips(7, 2, 6), [0, 1, 2, 3, 4, 5]);
  assert.deepEqual(pickChips(5, 4, 1), [4]);
  assert.deepEqual(pickChips(5, -1, 3), [0, 1, 2]);
  assert.equal(usageChipsThatFit([40, 40, 40, 100], 3, 14, 4, 202), 2);
  assert.equal(usageChipsThatFit([40, 40, 40, 100], 3, 14, 4, 206), 3);
});
