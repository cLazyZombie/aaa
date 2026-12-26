// 사용자 영상 올리기(src/videoUpload.ts, t-3539): 무엇을 받고, 어떤 실패를 스스로 다시 하며, 끊긴 뒤 어디서 잇는가.
import assert from "node:assert/strict";
import { afterEach, beforeEach, describe, it } from "node:test";
import { unquoteVideoPaths, videoMention, videoPaths } from "../src/composerVideos.ts";
import { addAnswerImage, answerBody, answerImages } from "../src/answerImages.ts";
import { attachmentLine, pickAttachable } from "../src/tasksModel.ts";
import { ApiError } from "../src/apiOutcome.ts";
import { VideoCancelled, VideoUpload, backoff, isVideoFile, transient, videoProblem } from "../src/videoUpload.ts";

const file = (name, type, size = 10) => ({ name, type, size });

describe("영상 고르기", () => {
  it("형식을 비운 파일은 이름으로 보고, 못 받는 것은 까닭을 말한다", () => {
    assert.ok(isVideoFile(file("IMG_1.MOV", "")));
    assert.ok(isVideoFile(file("a", "video/quicktime")));
    assert.ok(!isVideoFile(file("a.png", "image/png")));
    for (const [name, type] of [["a.mp4", "video/mp4"], ["a.MOV", ""], ["a.webm", "video/webm"]]) assert.equal(videoProblem(file(name, type)), null);
    assert.match(videoProblem(file("a.avi", "video/x-msvideo")), /MP4·MOV·WebM/);
    assert.equal(videoProblem(file("a.mp4", "video/mp4", 0)), "빈 파일");
  });
  it("할 일과 답의 영상 줄은 그림 줄과 같은 자리에 선다", () => {
    const target = "uploads/0123456789abcdef.mov";
    assert.equal(attachmentLine({ kind: "video", target, label: "영상" }), `![영상](${target})`);
    const text = addAnswerImage("이 부분", target);
    assert.equal(text, `이 부분\n![영상](${target})`);
    assert.deepEqual([answerImages(text), answerBody(text)], [[target], "이 부분"]);
    const { skipped } = pickAttachable([file("a.mov", "video/quicktime", 200 << 20), file("b.avi", "video/avi")]);
    assert.equal(skipped.length, 1);
    assert.match(skipped[0], /^b\.avi/);
  });
  it("빈칸이 있는 경로도 따옴표로 찾고, 말풍선에는 따옴표를 벗긴다", () => {
    for (const path of ["/srv/app support/x/0123456789abcdef.mov", "C:\\a b\\0123456789abcdef.mp4"]) {
      const text = `${videoMention(path)}여기가 떨려`;
      assert.deepEqual(videoPaths(text), [path]);
      assert.equal(unquoteVideoPaths(text), `${path} 여기가 떨려`);
    }
    assert.deepEqual(videoPaths("don't open a.mp4 it's"), []);
  });
});

describe("영상 올리기", () => {
  const saved = {};
  let calls, answer, deleted;
  beforeEach(() => {
    calls = [];
    deleted = [];
    for (const key of ["fetch", "document", "window"]) saved[key] = Object.getOwnPropertyDescriptor(globalThis, key);
    saved.navigator = Object.getOwnPropertyDescriptor(globalThis, "navigator");
    globalThis.window = new EventTarget();
    globalThis.document = Object.assign(new EventTarget(), { visibilityState: "visible" });
    Object.defineProperty(globalThis, "navigator", { value: { onLine: true }, configurable: true });
    globalThis.fetch = async (url, init = {}) => {
      const call = { method: init.method ?? "GET", path: url.replace("/api/v1/videos", ""), size: init.body?.size };
      if (call.method === "DELETE") {
        deleted.push(call.path);
        return Response.json({ ok: null });
      }
      calls.push(call);
      return answer(call, init);
    };
  });
  afterEach(() => {
    for (const [key, d] of Object.entries(saved)) d ? Object.defineProperty(globalThis, key, d) : delete globalThis[key];
  });
  const view = (received, more = { state: "receiving" }) => Response.json({ ok: { id: "v1", chunk: 4, size: 10, received, ...more } });
  const done = { state: "done", path: "uploads/a.mp4", inserted: false, note: null };

  it("답이 없던 조각은 host가 받은 위치를 물어 거기서 잇는다", async () => {
    let received = 0;
    let lost = false;
    answer = (call) => {
      if (call.method === "PUT") {
        received = Number(call.path.split("=")[1]) + call.size;
        if (received === 8 && !lost) {
          lost = true;
          throw new TypeError("Load failed");
        }
      }
      return view(received, call.path.endsWith("/finish") ? done : undefined);
    };
    const phases = [];
    const upload = new VideoUpload({ project: "p" }, new Blob(["0123456789"]), (p) => {
      phases.push(p.phase);
      // 망이 다시 붙은 사건으로 기다림을 끝낸다
      if (p.phase === "waiting") queueMicrotask(() => window.dispatchEvent(new Event("online")));
    });
    assert.equal((await upload.run()).path, "uploads/a.mp4");
    assert.deepEqual(calls.map((c) => `${c.method} ${c.path}`), ["POST ", "PUT /v1?offset=0", "PUT /v1?offset=4", "GET /v1", "PUT /v1?offset=8", "POST /v1/finish", ]);
    assert.ok(phases.includes("waiting"));
  });

  it("응답 본문을 읽다 끊겨도 다시 한다", async () => {
    let broken = false;
    answer = (call) => {
      if (call.method === "PUT" && !broken) {
        broken = true;
        return new Response(new ReadableStream({ start: (c) => c.error(new TypeError("network lost")) }));
      }
      return call.path.endsWith("/finish") ? view(10, done) : view(call.method === "PUT" ? Number(call.path.split("=")[1]) + call.size : 0);
    };
    const upload = new VideoUpload({ project: "p" }, new Blob(["0123456789"]), (p) => {
      if (p.phase === "waiting") queueMicrotask(() => window.dispatchEvent(new Event("online")));
    });
    assert.equal((await upload.run()).path, "uploads/a.mp4");
    assert.ok(broken);
  });

  it("대상 머신과 끊기면 다시 올리지 않고 옮기기만 다시 한다", async () => {
    let finishes = 0;
    const failed = { state: "failed", message: "agent 연결이 끊겼다", retry: true };
    answer = (call) => {
      if (call.path.endsWith("/finish")) return ++finishes < 3 ? view(10, failed) : view(10, done);
      if (call.method === "PUT") return view(Number(call.path.split("=")[1]) + call.size);
      return call.method === "POST" ? view(0) : view(10, failed);
    };
    const phases = [];
    const upload = new VideoUpload({ project: "p" }, new Blob(["0123456789"]), (p) => {
      phases.push(p.phase);
      if (p.phase === "waiting") queueMicrotask(() => window.dispatchEvent(new Event("online")));
    });
    assert.equal((await upload.run()).path, "uploads/a.mp4");
    assert.equal(finishes, 3);
    assert.equal(calls.filter((c) => c.method === "PUT" && c.path.endsWith("=0")).length, 1);
    assert.ok(phases.includes("waiting"));
  });

  it("host가 기록을 잃으면 처음부터, 거절하면 그 까닭으로 끝난다", async () => {
    let forgot = false;
    answer = (call) => {
      if (call.path === "" ) return view(0);
      if (!forgot) {
        forgot = true;
        return Response.json({ err: { code: "not_found", message: "없다" } }, { status: 404 });
      }
      return call.path.endsWith("/finish") ? view(10, done) : view(Number(call.path.split("=")[1]) + call.size);
    };
    await new VideoUpload({ project: "p" }, new Blob(["0123456789"]), () => {}).run();
    assert.equal(calls.filter((c) => c.path === "").length, 2);
    answer = () => Response.json({ err: { code: "too_large", message: "영상은 256MiB까지 올린다" } }, { status: 413 });
    await assert.rejects(new VideoUpload({ project: "p" }, new Blob(["0"]), () => {}).run(), /256MiB까지/);
  });

  it("취소하면 보내던 조각을 끊고 host 기록을 지운다", async () => {
    let started;
    const sending = new Promise((resolve) => { started = resolve; });
    answer = (call, init) => call.method !== "PUT" ? view(0) : new Promise((_, reject) => {
      init.signal.addEventListener("abort", () => reject(init.signal.reason));
      started();
    });
    const upload = new VideoUpload({ project: "p" }, new Blob(["0123456789"]), () => {});
    const run = upload.run();
    await sending;
    upload.cancel();
    await assert.rejects(run, VideoCancelled);
    assert.deepEqual(deleted, ["/v1"]);
  });

  it("망 문제만 스스로 다시 한다", () => {
    assert.ok(transient(new TypeError("Failed to fetch")));
    assert.ok(transient(new DOMException("", "AbortError")));
    assert.ok(!transient(new ApiError({ code: "bad_request", message: "" })));
    assert.ok(!transient(new Error("x")));
    assert.deepEqual([0, 1, 2, 3, 4, 5, 9].map(backoff), [1000, 2000, 4000, 8000, 15_000, 30_000, 30_000]);
  });
});
