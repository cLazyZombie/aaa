// 할 일 보드 읽기 모으기(src/coalescedRead.ts, t-3208)
import assert from "node:assert/strict";
import { it } from "node:test";
import { coalescedRead } from "../src/coalescedRead.ts";

const deferred = () => Promise.withResolvers();
it("읽는 동안 온 여러 요청은 끝난 뒤 한 읽기로 모이고 모두 그 결과를 받는다", async () => {
  const reads = [deferred(), deferred(), deferred()];
  const started = [deferred(), deferred(), deferred()];
  let calls = 0;
  const read = coalescedRead(() => { started[calls].resolve(); return reads[calls++].promise; });
  const first = read();
  const waiting = [read(), read(), read()];
  assert.equal(calls, 1);
  reads[0].resolve("저장 전 보드");
  assert.equal(await first, "저장 전 보드");
  await started[1].promise;
  assert.equal(calls, 2);
  reads[1].resolve("저장 뒤 보드");
  assert.deepEqual(await Promise.all(waiting), ["저장 뒤 보드", "저장 뒤 보드", "저장 뒤 보드"]);
  const idle = read();
  assert.equal(calls, 3, "읽기가 없을 때는 바로 읽는다");
  reads[2].resolve("다음 보드");
  assert.equal(await idle, "다음 보드");
});
it("실패한 읽기 뒤에도 기다린 요청은 다시 읽는다", async () => {
  const reads = [deferred(), deferred()];
  let calls = 0;
  const read = coalescedRead(() => reads[calls++].promise);
  const first = read();
  const next = read();
  reads[0].reject(new Error("끊김"));
  await assert.rejects(first, /끊김/);
  reads[1].resolve("다시 읽은 보드");
  assert.equal(await next, "다시 읽은 보드");
  assert.equal(calls, 2);
});
