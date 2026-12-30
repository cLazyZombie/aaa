// Rust 문법(t-3706). @tanstack/highlight에는 Rust가 없다. 한 번 훑어 겹치지 않는 토큰을 낸다
import { defineLanguage, type HighlightTokenClass, type TokenRange } from "@tanstack/highlight/core";

const TOKEN = new RegExp([
  String.raw`(?<comment>\/\/[^\n]*|\/\*[\s\S]*?\*\/)`,
  String.raw`(?<string>\b(?:br|cr|r)(?<hash>#*)"[\s\S]*?"\k<hash>|\b[bc]?"(?:\\[\s\S]|[^"\\])*"|"(?:\\[\s\S]|[^"\\])*"|b?'(?:\\(?:u\{[^}\n]*\}|x[\da-fA-F]{2}|.)|[^'\\\n])')`,
  String.raw`(?<meta>#!?\[[^\]\n]*\]|'[A-Za-z_]\w*)`,
  String.raw`(?<number>\b(?:0x[\da-fA-F_]+|0b[01_]+|0o[0-7_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:[eE][+-]?\d[\d_]*)?)(?:[iu](?:8|16|32|64|128|size)|f32|f64)?\b)`,
  String.raw`(?<keyword>\b(?:as|async|await|break|const|continue|crate|dyn|else|enum|extern|fn|for|if|impl|in|let|loop|match|mod|move|mut|pub|ref|return|self|static|struct|super|trait|type|union|unsafe|use|where|while|yield)\b)`,
  String.raw`(?<literal>\b(?:true|false)\b)`,
  String.raw`(?<type>\b(?:bool|char|str|[iu](?:8|16|32|64|128|size)|f32|f64)\b|\b[A-Z]\w*)`,
  String.raw`(?<function>\b[a-z_]\w*(?:!(?!=)|(?=\s*(?:::<[^>\n]*>)?\()))`,
].join("|"), "g");
const CLASSES: HighlightTokenClass[] = ["comment", "string", "meta", "number", "keyword", "literal", "type", "function"];

export const rust = defineLanguage({
  name: "rust",
  aliases: ["rs"],
  tokenize: (code) => {
    const out: TokenRange[] = [];
    for (const m of code.matchAll(TOKEN)) {
      const className = CLASSES.find((c) => m.groups![c] !== undefined);
      if (className) out.push({ className, start: m.index, end: m.index + m[0].length });
    }
    return out;
  },
});
