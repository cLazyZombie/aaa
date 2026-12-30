// n2 색(src/herdr/n2Highlight.ts, t-3706). 예제는 새로 지은 것이다. 짧은 글과 긴 파일·diff의 강조기가 다르므로 같은 글자에
// 같은 종류를 주는지 글자 단위로 견준다
import assert from "node:assert/strict";
import fs from "node:fs";
import { describe, it } from "node:test";
import { createHighlighterCore } from "@shikijs/core";
import { createJavaScriptRegexEngine } from "@shikijs/engine-javascript";
import { getFiletypeFromFileName } from "@pierre/diffs";

import { highlightNow, languageForFence, languageForPath } from "../src/herdr/highlight.ts";
import { N2_GRAMMAR } from "../src/herdr/n2Highlight.ts";
import "../src/herdr/sourceTheme.ts";

const sample = fs.readFileSync(new URL("fixtures/n2-sample.n2", import.meta.url), "utf8").trimEnd();
/** 줄마다 [글, 종류](빈칸만인 것은 뺀다) */
const short = (code) => highlightNow(code, "n2").map((line) => line.map((t) => [t.text, t.role]));
/** `needle`(그 줄에서 처음)이 받은 종류 */
const roleAt = (lines, line, needle) => {
  const text = lines[line].map(([t]) => t).join("");
  const at = text.indexOf(needle);
  assert.ok(at >= 0, `${needle}이 없다: ${text}`);
  let seen = 0;
  for (const [t, role] of lines[line]) if ((seen += t.length) > at) return role;
};
const FILLS = 'let a = "{x/*}";\nlet b = "{x//y}"; let c = 1;';
const lineOf = (needle) => sample.split("\n").findIndex((l) => l.includes(needle));

describe("n2 색", () => {
  const lines = short(sample);
  const role = (line, needle) => roleAt(lines, lineOf(line), needle);
  it("파일 이름과 코드 칸의 낱말로 고른다", () => {
    assert.equal(languageForPath("/r/play/main.n2"), "n2");
    assert.equal(languageForFence("n2"), "n2");
    assert.equal(getFiletypeFromFileName("play/main.n2"), "n2", "긴 파일과 diff도 같은 이름으로 고른다");
  });
  it("시험 칸, 표시, 글, 숫자, 주석, 타입을 가른다", () => {
    assert.equal(role("test fn harbor", "test"), "keyword");
    assert.equal(role("test fn harbor", "fn"), "keyword");
    assert.equal(role("test fn harbor", "harbor"), "function");
    assert.equal(role("test night_watch", "test"), "keyword");
    assert.equal(role("e2e lighthouse", "e2e"), "keyword");
    assert.equal(role("@extra", "@extra"), "meta");
    assert.equal(role("@extra", "오래"), "string");
    assert.equal(role("0x1f_a0", "0x1f_a0"), "number");
    assert.equal(role("1.0e-2", "1.0e-2"), "number");
    assert.equal(role("겹친 주석", "여기까지"), "comment", "겹친 블록 주석은 바깥이 닫힐 때까지");
    assert.equal(role("struct Lamp", "Lamp"), "type");
    assert.equal(role("struct Lamp", "f32"), "type");
    assert.equal(role("struct Lamp", "list"), "type");
  });
  it("이름으로 쓴 문맥 낱말은 칠하지 않는다", () => {
    assert.equal(role("let list = 0", "list"), null);
    assert.equal(role("if test &&", "test"), null);
    assert.equal(role("if test &&", "from"), null);
    assert.equal(role("resource Tide", "at"), null);
    assert.equal(role("frame[0]", "frame"), null);
    assert.equal(role("let test = harbor", "test"), null);
    assert.equal(role("bits::with", "with"), "function");
  });
  it("같은 낱말도 문법 자리에서는 예약어다", () => {
    assert.equal(role("migrate Boat", "from"), "keyword");
    assert.equal(role("query one", " at ".trim() + " "), "keyword");
    assert.equal(role("parallel query", "with(Boat"), "keyword");
    assert.equal(role("frame count", "frame"), "keyword");
    assert.equal(role("fn at(", "fn"), "keyword", "함수 이름이 문맥 낱말이어도");
    assert.equal(role("fn at(", "at("), "function");
  });
  it("글 속에 끼운 식은 코드이고 두 번 적은 중괄호는 글자다", () => {
    assert.equal(role("let text: str", "list}"), null);
    assert.equal(role("let text: str", "글자"), "string");
    assert.equal(role("let text: str", "끝"), "string");
  });
  it("끼운 식 안의 주석 표시는 식을 넘지 않는다", () => {
    const lines = short(FILLS);
    assert.equal(roleAt(lines, 1, "let"), "keyword");
    assert.equal(roleAt(lines, 1, "let c"), "keyword");
  });
  it("닫히지 않은 글과 주석도 끝난다", () => {
    const open = short('let a = "열림 {x\nlet b = 1; /* 끝 없음');
    assert.equal(roleAt(open, 0, "열림"), "string");
    assert.equal(roleAt(open, 1, "let"), "keyword");
    assert.equal(roleAt(open, 1, "끝"), "comment");
  });
  it("긴 파일·diff의 강조기도 글자마다 같은 종류를 준다", async () => {
    const shiki = await createHighlighterCore({ engine: createJavaScriptRegexEngine(), langs: [N2_GRAMMAR], themes: [{ name: "t", type: "dark", settings: [] }] });
    const KINDS = [["comment", "comment"], ["string", "string"], ["meta.annotation", "meta"], ["constant.numeric", "number"], ["entity.name.type", "type"], ["keyword", "keyword"], ["entity.name.function", "function"], ["meta.embedded", null], ["source", null]];
    for (const code of [sample, FILLS, 'let a = "열림 {x\nlet b = 1; /* 끝 없음']) {
      const long = shiki.codeToTokensBase(code, { lang: "n2", theme: "t", includeExplanation: true });
      const chars = (parts) => parts.flatMap(([text, role]) => [...text].map((c) => [c, c.trim() === "" ? null : role]));
      short(code).forEach((line, i) => {
        const other = long[i].flatMap((t) => t.explanation.map((e) => {
          const scope = e.scopes.at(-1).scopeName;
          return [e.content, KINDS.find(([prefix]) => scope.startsWith(prefix))[1]];
        }));
        assert.deepEqual(chars(other), chars(line), `${i + 1}번째 줄: ${code.split("\n")[i]}`);
      });
    }
  });
});
