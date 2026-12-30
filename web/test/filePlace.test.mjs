// 파일 화면 주소(src/filePlace.ts, t-3706)
import assert from "node:assert/strict";
import { it } from "node:test";

import { fileTarget, fromDesign, handoffText, insidePlace, parentDirs, parseTarget, splitLine, withLine, withoutDocId } from "../src/filePlace.ts";

it("자리와 경로는 주소로 갔다가 그대로 돌아온다", () => {
  for (const [place, path] of [[{ at: "main", repo: "app" }, "docs/a b.md"], [{ at: "thread", thread: "t-0001" }, ""], [{ at: "project" }, "uploads/메모.md"], [{ at: "project" }, ""]])
    assert.deepEqual(parseTarget(fileTarget(place, path)), { place, path });
  for (const bad of ["", "main", "main/", "thread/", "pane/x/y"]) assert.equal(parseTarget(bad), null, bad);
});
it("경로 끝의 줄 번호를 나눈다", () => {
  assert.deepEqual(splitLine("src/a.rs:44"), { path: "src/a.rs", line: 44 });
  assert.deepEqual(splitLine("src/a:b.rs"), { path: "src/a:b.rs", line: null });
  // 문서의 링크가 쓰는 꼴도 같은 줄이다. 주소에 다시 적으면 `:줄` 하나만 남는다
  for (const link of ["src/a.rs#L44", "src/a.rs#L44-L50", "src/a.rs:44:5"]) assert.deepEqual(splitLine(link), { path: "src/a.rs", line: 44 }, link);
  assert.equal(withLine("src/a.rs", 44), "src/a.rs:44");
  assert.equal(withLine("src/a.rs", null), "src/a.rs");
});
it("그 파일까지 펼칠 폴더는 위에서부터다", () => {
  assert.deepEqual(parentDirs("a/b/c.md"), ["a", "a/b"]);
  assert.deepEqual(parentDirs("c.md"), []);
});
it("같은 thread에는 경로만, 다른 대화에는 어디의 파일인지 붙여 넘긴다", () => {
  const at = { at: "thread", thread: "t-0001" };
  assert.equal(handoffText(at, "a.rs:4", "t-0001"), "a.rs:4");
  assert.equal(handoffText(at, "a.rs:4", null), "t-0001 a.rs:4");
  assert.equal(handoffText({ at: "main", repo: "app" }, "a.rs", "t-0001"), "app a.rs");
});
it("diff의 저장소 기준 경로를 고른 폴더 기준으로 바꾼다", () => {
  assert.equal(insidePlace("web/src/a.ts", "web/"), "src/a.ts");
  assert.equal(insidePlace("website/a.ts", "web/"), null);
  assert.equal(insidePlace("web/src/a.ts", ""), "web/src/a.ts");
});
it("옛 기획서 주소는 저장소 main의 그 문서다", () => {
  assert.deepEqual(parseTarget(fromDesign("app/docs/loop.md")), { place: { at: "main", repo: "app" }, path: "docs/loop.md" });
});
it("기획 문서의 번호 표지 줄만 그린 글에서 뺀다", () => {
  assert.equal(withoutDocId("# 개요\n<!-- aaa-id: k-0007 -->\n\n글\n"), "# 개요\n\n\n글\n");
  assert.equal(withoutDocId("# 개요\r\n<!-- aaa-id: k-0007 -->\r\n글"), "# 개요\r\n\n글");
  for (const kept of ["글 <!-- aaa-id: k-0007 -->\n", "<!-- 다른 주석 -->\n", "```\n<!-- aaa-id: k-0007 -->\n```\n"]) assert.equal(withoutDocId(kept), kept);
});
