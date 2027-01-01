// herdr-web-ui aa624cb src/lib/compose.ts의 첨부 경로 삽입. MIT 고지: README.md.
const MAX_COMPOSER_CHARS = 100_000;
/** 초안에서는 같은 그림도 붙인 횟수만큼 미리 보기와 삭제 단추가 있어야 한다. */
export function draftImagePaths(text: string): string[] {
  return [...text.matchAll(/(?:^|\s)@(\S+\.(?:png|jpe?g|gif|webp))(?=\s|$)/gi)].map((m) => m[1]!);
}
/** 보낸 말은 한 경로에 한 장씩만 그린다. */
export function imagePaths(text: string): string[] {
  return [...new Set(draftImagePaths(text))];
}
export function imageMention(path: string): string {
  return `@${path} `;
}

/**
 * Where an attached file's mention goes: at the start of the message, after a leading `/command`
 * (it must stay first to be one), and after the mentions of files picked before it in the same
 * batch that are still there, so a batch reads in pick order however its uploads finish. An upload
 * finishes while the user may be typing, so the mention never goes where the caret is: the caller
 * shifts the caret and selection by `length` when they sit at or after `at`. The mention goes in
 * whole, with its separating space, or not at all (`length` 0): a cut `@path` would name a file
 * that does not exist, so the caller keeps the attachment waiting until there is room; `missing`
 * says how many characters the message is short of it.
 */
export function insertLeadingMention(
  text: string,
  mention: string,
  earlier: readonly string[],
): { text: string; at: number; length: number; missing?: number } {
  let at = /^\/\S+\s*/u.exec(text)?.[0].length ?? 0;
  for (const previous of earlier) {
    // 같은 그림은 같은 경로로 저장된다. 앞서 찾은 경로를 다시 세지 않는다.
    const found = text.indexOf(previous, at);
    if (found >= 0) at = found + previous.length;
  }
  const before = text.slice(0, at);
  const snippet = before.length > 0 && !/\s$/u.test(before) ? ` ${mention}` : mention;
  const missing = text.length + snippet.length - MAX_COMPOSER_CHARS;
  if (missing > 0) return { text, at, length: 0, missing };
  return { text: before + snippet + text.slice(at), at, length: snippet.length };
}

/** 같은 경로를 여러 번 붙였을 때 누른 미리 보기에 해당하는 것만 뺀다. */
export function removeMention(text: string, mention: string, occurrence: number): string {
  let at = 0;
  for (let i = 0; i <= occurrence; i++) {
    const found = text.indexOf(mention, at);
    if (found < 0) return text;
    at = found + mention.length;
  }
  return text.slice(0, at - mention.length) + text.slice(at);
}
