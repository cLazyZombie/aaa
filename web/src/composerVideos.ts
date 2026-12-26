// 대화 초안의 영상 첨부(t-3539). `@`는 harness가 파일을 읽어 넣는 표지라 쓰지 않고, 터미널 첨부와 같은 따옴표 경로로 적는다.
const VIDEO_PATH = /(?:^|\s)'([^'\n]+\.(?:mp4|webm|mov))'(?=\s|$)/gi;

export function videoPaths(text: string): string[] {
  return [...new Set([...text.matchAll(VIDEO_PATH)].map((m) => m[1]!))];
}

export function videoMention(path: string): string {
  return `'${path}' `;
}

/** 말풍선에 그릴 글: 따옴표 없이 경로만(경로 링크 양옆에 따옴표가 떨어져 남지 않게) */
export function unquoteVideoPaths(text: string): string {
  return text.replace(VIDEO_PATH, (all, path: string) => all.replace(`'${path}'`, () => path));
}
