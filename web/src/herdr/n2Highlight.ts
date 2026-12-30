// n2 문법(t-3706). 낱말은 n2 저장소의 lexer.rs(예약어·문맥 낱말)와 언어 문서의 기본 타입 표를 따른다.
// 규칙 한 벌을 두 강조기가 쓴다: 짧은 글은 TanStack(`n2`), 2,000줄 넘는 파일과 diff는 TextMate(`N2_GRAMMAR`, sourceTheme.ts).
// 두 강조기가 같게 읽도록 한 줄 안에서만 앞뒤를 본다
import { defineLanguage, type HighlightTokenClass, type TokenRange } from "@tanstack/highlight/core";

const ID = "[A-Za-z_][A-Za-z0-9_]*";
const SP = "[ \\t]+";
const words = (list: string) => `\\b(?:${list.split(" ").join("|")})\\b`;

/** 늘 예약어인 낱말(이름으로 쓸 수 없다) */
const RESERVED = words("let var mut if else match for in break continue return assert self asset const while");
/** 이름으로도 쓰는 낱말은 문법이 그 뜻으로 읽는 자리에서만 칠한다 */
const CONTEXTUAL = [
  `${words("import struct component resource enum impl system schedule migrate")}(?=${SP}(?!(?:in|at|where)\\b)[A-Za-z_])`,
  `\\bfn(?=${SP}${ID}[ \\t]*\\()`,
  `\\btype(?=${SP}${ID}[ \\t]*=)`,
  `\\b(?:test|e2e)(?=${SP}${ID}[ \\t]*\\{)`,
  `\\btest(?=${SP}fn\\b)`,
  `\\b(?:from|to)(?=${SP}[0-9])`,
  `\\bparallel(?=${SP}query\\b)`,
  `\\bquery(?=${SP}${ID}[ \\t]*\\()`,
  `(?<=\\) )at(?= )`,
  `\\bwhere(?=${SP}(?:with|without|added|changed)[ \\t]*\\()`,
  `(?<![:.A-Za-z0-9_])(?:with|without|added|changed)(?=\\((?:${ID}::)*[A-Z][A-Za-z0-9_]*\\))`,
  `\\b(?:local|frame)(?=${SP}${ID}[ \\t]*[\\[:])`,
].join("|");
const TYPES = [
  `\\b(?:option|events|ref|gc|view|text|list|array|map|set|deque|bitset|local|frame|asset)(?=<)`,
  `(?<!\\.)${words("bool i8 u8 i16 u16 i32 u32 i64 u64 f32 f64 vec2 vec3")}`,
  // 변수 이름으로도 흔한 타입 이름은 타입을 적는 자리에서만
  `(?<=[<&]|: |> )(?:str|entity|label)(?=[ \\t]*(?:[,)>;={}\\]]|$))`,
  `\\b[A-Z][A-Za-z0-9_]*\\b`,
].join("|");

const RULES: { className: HighlightTokenClass; scope: string; match: string }[] = [
  { className: "meta", scope: "meta.annotation.n2", match: `@${ID}` },
  { className: "number", scope: "constant.numeric.n2", match: "\\b(?:0x[0-9A-Fa-f_]+|[0-9][0-9_]*(?:\\.[0-9][0-9_]*)?(?:[eE][+-]?[0-9][0-9_]*)?)\\b" },
  { className: "type", scope: "entity.name.type.n2", match: TYPES },
  { className: "literal", scope: "keyword.other.literal.n2", match: words("true false none") },
  { className: "keyword", scope: "keyword.other.n2", match: `${RESERVED}|${CONTEXTUAL}` },
  { className: "function", scope: "entity.name.function.n2", match: `\\b${ID}(?=\\()` },
];
/** 글 속에 끼운 식 `{식}`의 여는 중괄호. `{{`는 글자다 */
const FILL = '\\{(?=[^{}"\\n]*\\})';

const TOKEN = new RegExp(`(\\/\\*)|(\\/\\/[^\\n]*)|(")|${RULES.map((r) => `(${r.match})`).join("|")}`, "gm");
/** 끼운 식 안: 주석과 글은 없다 */
const CODE = new RegExp(RULES.map((r) => `(${r.match})`).join("|"), "gm");
const STRING_PART = new RegExp(`\\\\.|\\{\\{|\\}\\}|(${FILL})|(")|$`, "gm");

/** 블록 주석은 겹친다. 닫히지 않으면 끝까지다 */
function commentEnd(code: string, start: number): number {
  const mark = /\/\*|\*\//g;
  mark.lastIndex = start;
  let depth = 0;
  for (let m = mark.exec(code); m; m = mark.exec(code)) if ((depth += m[0] === "/*" ? 1 : -1) === 0) return mark.lastIndex;
  return code.length;
}

function scanFill(code: string, from: number, to: number, out: TokenRange[]): void {
  const token = new RegExp(CODE);
  token.lastIndex = from;
  for (let m = token.exec(code); m && m.index < to; m = token.exec(code))
    out.push({ className: RULES[RULES.findIndex((_, i) => m![i + 1] !== undefined)]!.className, start: m.index, end: token.lastIndex });
}

function scan(code: string, out: TokenRange[]): void {
  const token = new RegExp(TOKEN);
  for (let m = token.exec(code); m; m = token.exec(code)) {
    const start = m.index;
    if (m[1] !== undefined) token.lastIndex = commentEnd(code, start);
    if (m[3] === undefined) {
      const rule = RULES.findIndex((_, i) => m![i + 4] !== undefined);
      out.push({ className: rule < 0 ? "comment" : RULES[rule]!.className, start, end: token.lastIndex });
      continue;
    }
    // 글: 줄 안에서 닫힌다. 끼운 식은 코드로 칠한다
    const part = new RegExp(STRING_PART);
    part.lastIndex = start + 1;
    let open = start;
    for (let p = part.exec(code); p; p = part.exec(code)) {
      if (p[1] !== undefined) {
        const end = code.indexOf("}", p.index);
        out.push({ className: "string", start: open, end: p.index + 1 });
        scanFill(code, p.index + 1, end, out);
        open = end;
        part.lastIndex = end + 1;
      } else if (p[2] !== undefined || p[0] === "") {
        token.lastIndex = p.index + p[0].length;
        out.push({ className: "string", start: open, end: token.lastIndex });
        break;
      }
    }
  }
}

export const n2 = defineLanguage({
  name: "n2",
  tokenize: (code) => {
    const out: TokenRange[] = [];
    scan(code, out);
    return out;
  },
});

/** 같은 규칙의 TextMate 문법 */
export const N2_GRAMMAR = {
  name: "n2",
  scopeName: "source.n2",
  patterns: [{ include: "#comment" }, { include: "#string" }, { include: "#code" }],
  repository: {
    comment: {
      patterns: [
        { name: "comment.line.n2", match: "//.*" },
        { include: "#block" },
      ],
    },
    block: { name: "comment.block.n2", begin: "/\\*", end: "\\*/", patterns: [{ include: "#block" }] },
    string: {
      name: "string.quoted.n2",
      begin: '"',
      end: '"|$',
      patterns: [
        { match: "\\\\." },
        { match: "\\{\\{|\\}\\}" },
        { begin: FILL, end: "\\}", contentName: "meta.embedded.n2", patterns: [{ include: "#code" }] },
      ],
    },
    code: { patterns: RULES.map(({ scope, match }) => ({ name: scope, match })) },
  },
};
