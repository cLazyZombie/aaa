// md 문서 보기의 순수 규칙(plan §8.575): 절 이름·폴더 안 경로·앱 안에서 열 md 주소·기록 칸
import assert from "node:assert/strict";
import test from "node:test";
import { headingAt, headingSlug, isMarkdownPath, siblingPath } from "../src/markdownDoc.ts";
import { docLink } from "../src/reportLinks.ts";
import { filePreviewEntry, filePreviewState } from "../src/herdr/useFileViewer.ts";
import { parseMarkdown } from "../src/herdr/markdown.ts";

test("절 링크는 GitHub 이름으로 찾고 같은 제목은 순서대로 센다", () => {
  assert.equal(headingSlug(" 2. 바뀐 곳: `a_b` (요약) "), "2-바뀐-곳-a_b-요약");
  const titles = ["개요", "바뀐 곳", "바뀐 곳", "Next Step"];
  assert.equal(headingAt(titles, "바뀐-곳"), 1);
  assert.equal(headingAt(titles, "바뀐-곳-1"), 2);
  assert.equal(headingAt(titles, encodeURIComponent("바뀐-곳")), 1);
  assert.equal(headingAt(titles, "NEXT-step"), 3);
  assert.equal(headingAt(titles, "없는-절"), -1);
  assert.equal(headingAt(titles, "%E0%A4%A"), -1);
});

test("문서의 상대 경로는 보고서 폴더 안에서만 풀린다", () => {
  assert.equal(siblingPath("docs/a.md", "b.md#절"), "docs/b.md");
  assert.equal(siblingPath("docs/a.md", "../pic%20one.png?x=1"), "pic one.png");
  assert.equal(siblingPath("a.md", "./docs//b.md"), "docs/b.md");
  for (const out of ["../b.md", "docs/../../b.md", "%2e%2e/b.md", "..%2fb.md", "..\\b.md", "/etc/passwd", "//example.com/a.png", "~/a.md",
    "https://example.com/a.png", "javascript:alert(1)", "data:text/html,x", "file:///etc/passwd", ".env", "docs/.git/config", "%E0%A4%A", "#절", ""])
    assert.equal(siblingPath("a.md", out), null, out);
});

test("md 첨부 주소만 파일 보기로 연다", () => {
  const O = "https://mac-a.example.ts.net";
  assert.deepEqual(docLink("/v/cap/docs/a%20b.md#절", O), { base: "/v/cap/", path: "docs/a b.md", anchor: "절" });
  assert.deepEqual(docLink("/api/v1/projects/demo/questions/t-0001/hash~r1/library/a.markdown", O),
    { base: "/api/v1/projects/demo/questions/t-0001/hash~r1/", path: "library/a.markdown" });
  assert.deepEqual(docLink("/api/v1/projects/demo/asks/x1/report.md", O), { base: "/api/v1/projects/demo/asks/x1/", path: "report.md" });
  for (const href of ["/v/cap/index.html", "/v/cap/a.md?download=1", "https://example.com/v/cap/a.md", "/api/v1/me/a.md", "/f/cap/a.md",
    "/api/v1/projects/demo/asks/x1/%E0%A4%A.md"]) assert.equal(docLink(href, O), null, href);
  assert.ok(isMarkdownPath("A.MD") && !isMarkdownPath("a.md.html"));
});

test("문서를 넘긴 칸은 깊이·앞 이름·자리를 새로고침 뒤에도 갖고, 깨진 값은 버린다", () => {
  const deep = { path: "b.md", pane: null, view: "/v/cap/", depth: 2, from: "a.md", anchor: "절", top: 60 };
  assert.deepEqual(filePreviewEntry(structuredClone(filePreviewState(null, deep))), deep);
  assert.deepEqual(filePreviewEntry(filePreviewState(null, { path: "b.md", pane: null, view: "/v/cap/", depth: "9", top: -1, from: 3 })),
    { path: "b.md", pane: null, view: "/v/cap/" });
});

test("자동 결정 자료의 보기도 기록 칸으로 되돌아온다", () => {
  const kept = { path: "library/a.md", pane: null, view: "/api/v1/projects/demo/asks/x1/", depth: 2, from: "b.md" };
  assert.deepEqual(filePreviewEntry(filePreviewState(null, kept)), kept);
  for (const view of ["/api/v1/me/", "https://example.com/v/a/", "//v/a/", "/f/a/"]) assert.equal(filePreviewEntry(filePreviewState(null, { ...kept, view })), null, view);
});

test("절 링크는 노드로 남고, 실행되는 주소는 링크가 되지 않는다", () => {
  const kinds = (text) => JSON.stringify(parseMarkdown(text));
  assert.match(kinds("[바뀐 곳](#바뀐-곳)"), /"type":"anchor","hash":"바뀐-곳"/);
  for (const bad of ["[x](javascript:steal())", "[x](JaVaScRiPt:steal())", "[x](data:text/html,<script>1</script>)", "<script>steal()</script>", '<img src=x onerror="steal()">'])
    assert.doesNotMatch(kinds(bad), /"type":"(?:link|file|anchor|image|html)"/, bad);
});
