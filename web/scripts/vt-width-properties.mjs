// 터미널 폭 보정의 Unicode 속성을 생성할 때만 Node의 데이터에서 읽는다.
import { writeFileSync } from "node:fs";

const unicodeVersion = "17.0";
if (process.versions.unicode !== unicodeVersion) {
  throw new Error(`폭 속성 생성에는 Unicode ${unicodeVersion}이 필요하다 (현재 ${process.versions.unicode})`);
}

const properties = {
  SPACING_MARK: /\p{Mc}/u,
  EMOJI_PRESENTATION: /\p{Emoji_Presentation}/u,
  DEFAULT_IGNORABLE: /\p{Default_Ignorable_Code_Point}/u,
};

const escapeCodePoint = (cp) => `\\u{${cp.toString(16)}}`;

function ranges(property) {
  const result = [];
  let first = -1;
  for (let cp = 0; cp <= 0x110000; cp++) {
    if (cp < 0x110000 && property.test(String.fromCodePoint(cp))) {
      if (first === -1) first = cp;
    } else if (first !== -1) {
      const start = escapeCodePoint(first);
      result.push(cp === first + 1 ? start : `${start}-${escapeCodePoint(cp - 1)}`);
      first = -1;
    }
  }
  return result;
}

const output = [
  "// 생성: node web/scripts/vt-width-properties.mjs. 손으로 고치지 않는다.",
  `// Unicode ${unicodeVersion} 속성의 정규식 문자 범위. 고지는 terminalWidthProperties.LICENSE를 본다.`,
  "",
];
for (const [name, property] of Object.entries(properties)) {
  const parts = ranges(property);
  output.push(`export const ${name} = [`);
  for (let i = 0; i < parts.length; i += 5) {
    output.push(`  String.raw\`${parts.slice(i, i + 5).join("")}\`,`);
  }
  output.push('].join("");', "");
}

writeFileSync(new URL("../src/herdr/terminalWidthProperties.ts", import.meta.url), output.join("\n"));
