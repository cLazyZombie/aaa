// md 문서를 펼쳐 보는 두 곳(앱 안 파일 보기, 앱 밖 문서 페이지)이 함께 쓰는 것(plan §8.575)

export const isMarkdownPath = (path: string): boolean => /\.(?:md|markdown)$/i.test(path);

/** 제목의 절 이름. GitHub처럼 소문자로 바꾸고 글자·숫자·`-`·`_`만 남기며 빈칸은 `-`다 */
export const headingSlug = (text: string): string => text.trim().toLowerCase().replace(/[^\p{L}\p{M}\p{N}\s_-]/gu, "").replace(/\s/g, "-");

/** `hash`(앞 `#` 없이)가 가리키는 제목의 자리. 같은 이름이 여럿이면 둘째부터 `-1`, `-2`가 붙는다. 없으면 -1 */
export function headingAt(titles: readonly string[], hash: string): number {
  let want = hash;
  try { want = decodeURIComponent(hash); } catch { /* 깨진 %는 글자 그대로 찾는다 */ }
  want = want.toLowerCase();
  const seen = new Map<string, number>();
  return titles.findIndex((title) => {
    const slug = headingSlug(title);
    const n = seen.get(slug) ?? 0;
    seen.set(slug, n + 1);
    return (n === 0 ? slug : `${slug}-${n}`) === want;
  });
}

/** 그 절로 굴린다. 없는 절이면 그대로 둔다 */
export function scrollToHeading(root: Element | null, hash: string): void {
  const headings = [...(root?.querySelectorAll("[data-markdown-heading]") ?? [])];
  headings[headingAt(headings.map((h) => h.textContent ?? ""), hash)]?.scrollIntoView({ block: "start" });
}

/**
 * 문서(`doc`, 보고서 폴더 안 상대 경로)에서 본 상대 링크를 그 폴더 안 경로로. 폴더 밖(`..`가 뿌리를 넘음)·절대 경로·`~`·주소·숨은 파일은
 * null이다. 앱 밖 문서 페이지가 쓴다: 마지막 경계는 host의 목록 대조와 CSP다
 */
export function siblingPath(doc: string, target: string): string | null {
  const bare = target.trim().replace(/[?#].*$/s, "");
  if (bare === "" || /^(?:[\\/~]|[a-z][a-z0-9+.-]*:)/i.test(bare)) return null;
  const out = doc.split("/").slice(0, -1);
  for (const raw of bare.replace(/\\/g, "/").split("/")) {
    let part: string;
    try { part = decodeURIComponent(raw); } catch { return null; }
    if (part === "" || part === ".") continue;
    if (part === "..") { if (out.pop() === undefined) return null; }
    else if (part.startsWith(".") || /[\\/\0]/.test(part)) return null;
    else out.push(part);
  }
  return out.length === 0 ? null : out.join("/");
}
