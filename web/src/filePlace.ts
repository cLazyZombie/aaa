// 파일 화면(t-3706)의 주소 규칙: `main/<저장소>/<경로>`, `thread/<번호>/<경로>`, `project/<경로>`. 경로 끝에 `:줄`이 붙을 수 있다
import type { FilePlace } from "./gen/proto";
import { fileLineTarget } from "./herdr/filePaths.ts";

export const placeKey = (p: FilePlace): string => (p.at === "main" ? `main/${p.repo}` : p.at === "thread" ? `thread/${p.thread}` : "project");
export const fileTarget = (p: FilePlace, path = ""): string => (path ? `${placeKey(p)}/${path}` : placeKey(p));

export function parseTarget(value: string): { place: FilePlace; path: string } | null {
  const [at, ...rest] = value.split("/");
  if (at === "project") return { place: { at }, path: rest.join("/") };
  const [name, ...path] = rest;
  if (!name) return null;
  if (at === "main") return { place: { at, repo: name }, path: path.join("/") };
  if (at === "thread") return { place: { at, thread: name }, path: path.join("/") };
  return null;
}

/** 문서의 링크는 `#L12`, `:12:5`로도 줄을 적는다. 주소에는 `:줄`만 남긴다 */
export const splitLine = fileLineTarget;
export const withLine = (path: string, line: number | null): string => (line === null ? path : `${path}:${line}`);

/** 그 파일까지 펼칠 폴더(위에서부터) */
export function parentDirs(path: string): string[] {
  const parts = path.split("/").slice(0, -1);
  return parts.map((_, i) => parts.slice(0, i + 1).join("/"));
}

/** 저장소 기준 경로를 고른 폴더 기준으로. 그 폴더 밖이면 null(`prefix`는 저장소 안의 자리, `web/`) */
export const insidePlace = (path: string, prefix: string): string | null => (path.startsWith(prefix) ? path.slice(prefix.length) : null);

/** 다른 대화에 넘길 글: 같은 thread면 경로만, 아니면 어디의 파일인지 앞에 붙인다 */
export function handoffText(place: FilePlace, address: string, thread: string | null): string {
  if (place.at === "thread") return place.thread === thread ? address : `${place.thread} ${address}`;
  return place.at === "main" ? `${place.repo} ${address}` : `project ${address}`;
}

/** 기획 문서의 번호 표지 줄(`<!-- aaa-id: k-0012 -->`, t-1957)은 그린 글에서 뺀다. 코드 울타리 안의 예시는 글이다 */
export function withoutDocId(text: string): string {
  const m = /^[ \t]*<!--[ \t]*aaa-id:[ \t]*k-\d+[ \t]*-->[ \t]*\r?$/m.exec(text);
  return m && !/^ {0,3}(?:```|~~~)/m.test(text.slice(0, m.index)) ? text.slice(0, m.index) + text.slice(m.index + m[0].length) : text;
}

/** 옛 기획서 주소(`<저장소>/<경로>`)를 파일 화면 주소로 */
export const fromDesign = (doc: string): string => `main/${doc}`;
