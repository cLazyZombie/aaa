import { test } from "node:test";
import assert from "node:assert/strict";
import { noteAlert, watchBadgeFocus } from "../src/faviconBadge.ts";

test("완료 보고는 건너뛰고 확인 요청은 자리마다 한 번 센다", (t) => {
  let icon = { remove() { icon = null; } };
  const original = icon;
  const context = { beginPath() {}, arc() {}, fill() {}, fillText() {} };
  globalThis.document = {
    hasFocus: () => false,
    querySelector: () => icon,
    head: { append: (link) => { icon = link; } },
    createElement: (tag) => tag === "canvas"
      ? { getContext: () => context, toDataURL: () => "data:image/png;base64," }
      : { sizes: {}, dataset: {}, remove() { icon = null; } },
  };
  const window = new EventTarget();
  globalThis.window = window;
  t.after(() => {
    delete globalThis.document;
    delete globalThis.window;
  });
  const stop = watchBadgeFocus();
  try {
    noteAlert("report", "reports");
    assert.equal(icon, original);
    noteAlert("request", "asks");
    noteAlert("request", "asks");
    noteAlert("another-report", "reports");
    assert.equal(icon.dataset.badge, "1");
    noteAlert("finished-turn", "work");
    assert.equal(icon.dataset.badge, "2");
    window.dispatchEvent(new Event("focus"));
    assert.equal(icon, original);
  } finally {
    stop();
  }
});
