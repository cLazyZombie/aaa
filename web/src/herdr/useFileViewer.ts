import { useCallback, useEffect, useRef, useState } from "react";
import { outsideSettings } from "./settingsHistory.ts";

// herdr-web-ui src/lib/useFileViewer.ts(aa624cb). aaa: pane ID가 host 전체에서 하나라 머신 ID 대신 pane만 둔다.
// thread 결과물(차이 목록 R1)은 pane 대신 그 thread(`library`)를 둔다: 경로는 결과물 안 상대 경로다.
// 보고서 안 파일 링크(plan §8.171)는 그 thread(`worktree`)를 둔다: 경로는 thread 작업 폴더 기준이다.
// 보기 안에서 고른 다른 파일은 기록 한 칸을 더한다(plan §8.575): 뒤로는 앞 파일로, 닫기는 연 칸을 모두 거둬 한 번에 닫는다.
// 대화의 보고서 주소(plan §8.300)는 그 보기 경로 맨 위(`view`, `/v/<cap>/`)를 둔다: 경로는 그 안 상대 경로다.

type ThreadRef = { project: string; thread: string };
interface FilePreview {
  path: string;
  pane: string | null;
  library?: ThreadRef;
  worktree?: ThreadRef;
  view?: string;
  image?: File;
  /** 처음 갈 절(`#` 없이) */
  anchor?: string;
  /** 이 보기가 쌓은 기록 칸 수(1부터, 없으면 1)와 바로 앞 파일 이름 */
  depth?: number;
  from?: string;
  /** 다른 파일로 넘어갈 때 보던 자리 */
  top?: number;
}

function threadRef(value: unknown): ThreadRef | null {
  if (value === null || typeof value !== "object") return null;
  const v = value as Record<string, unknown>;
  return typeof v.project === "string" && typeof v.thread === "string" ? { project: v.project, thread: v.thread } : null;
}
const HISTORY_KEY = "aaa:file-preview";

export function filePreviewState(state: unknown, preview: FilePreview): Record<string, unknown> {
  // 아직 올리는 그림은 이 문서의 메모리에만 둔다. 기록에는 뒤로 닫을 칸만 남긴다.
  return { ...outsideSettings(state), [HISTORY_KEY]: preview.image ? true : preview };
}

export function filePreviewEntry(state: unknown): FilePreview | true | null {
  if (state === null || typeof state !== "object") return null;
  const preview = (state as Record<string, unknown>)[HISTORY_KEY];
  if (preview === true) return true;
  if (preview === null || typeof preview !== "object") return null;
  const value = preview as Record<string, unknown>;
  if (typeof value.path !== "string" || (value.pane !== null && typeof value.pane !== "string")) return null;
  const shown: FilePreview = { path: value.path, pane: value.pane };
  for (const key of ["library", "worktree"] as const) {
    if (value[key] === undefined) continue;
    const ref = threadRef(value[key]);
    if (ref === null) return null;
    shown[key] = ref;
  }
  if (value.view !== undefined) {
    if (typeof value.view !== "string" || !/^\/(?:v|api\/v1\/projects)\/[^/]/.test(value.view)) return null;
    shown.view = value.view;
  }
  for (const key of ["anchor", "from"] as const) if (typeof value[key] === "string") shown[key] = value[key];
  if (Number.isInteger(value.depth) && (value.depth as number) > 1) shown.depth = value.depth as number;
  if (typeof value.top === "number" && value.top > 0) shown.top = value.top;
  return shown;
}

/**
 * 이 창이 쌓은 칸만 `steps`만큼 물러난다. 보고서 iframe 안에서 옮겨 다닌 칸도 같은 방문 기록에 쌓여 `history.go`의 수가 어긋나므로,
 * 창의 칸만 세는 Navigation API로 자리를 짚는다. 없는 브라우저는 `history.go`다
 */
function rewind(steps: number): void {
  type Navigation = { currentEntry: { index: number } | null; entries: () => { key: string }[]; traverseTo: (key: string) => { committed: Promise<unknown>; finished: Promise<unknown> } };
  const navigation = (window as { navigation?: Navigation }).navigation;
  const key = navigation?.currentEntry ? navigation.entries()[navigation.currentEntry.index - steps]?.key : undefined;
  if (navigation === undefined || key === undefined) return window.history.go(-steps);
  const moved = navigation.traverseTo(key);
  // 그사이 다른 이동이 이기면 거절된다: 화면은 그 이동의 popstate를 따른다
  for (const done of [moved.committed, moved.finished]) done.catch(() => {});
}

function restorablePreview(state: unknown): FilePreview | null {
  const entry = filePreviewEntry(state);
  return entry === true ? null : entry;
}

/** Android Back traverses history: a preview must be an entry above the chat, not just a modal. */
export function useFileViewer() {
  const [viewing, setViewing] = useState(() => restorablePreview(window.history.state));
  const closing = useRef(false);
  // md의 「원문」은 이 보기를 닫을 때까지 이어진다: 문서를 넘기거나 돌아와도 고른 대로다
  const [raw, setRaw] = useState(false);

  useEffect(() => {
    const onPop = (event: PopStateEvent): void => {
      const entry = filePreviewEntry(event.state);
      // 닫는 중인데 아직 이 창의 칸이면(iframe 칸이 끼었다) 마저 물러난다
      if (closing.current && entry !== null) return rewind(entry === true ? 1 : entry.depth ?? 1);
      closing.current = false;
      // 서버 파일은 앞으로 가거나 새로고침해도 원래 위치에서 다시 연다.
      const shown = restorablePreview(event.state);
      if (shown === null) setRaw(false);
      setViewing(shown);
    };
    window.addEventListener("popstate", onPop);
    return () => window.removeEventListener("popstate", onPop);
  }, []);

  /** `top`: 열린 보기 안에서 다른 파일로 넘어갈 때 지금 파일의 굴린 자리 */
  const openFile = useCallback((preview: FilePreview, top = 0) => {
    if (closing.current) return;
    // a preview opened over Settings is no entry of Settings: a reload on it closes Settings and keeps the file
    const previous = window.history.state;
    const under = filePreviewEntry(previous);
    let shown = preview;
    if (under === null) setRaw(false);
    else {
      const file = under === true ? null : under;
      if (file) window.history.replaceState(filePreviewState(previous, { ...file, top }), "");
      shown = { ...preview, depth: (file?.depth ?? 1) + 1, from: file?.path.split("/").pop() };
    }
    window.history.pushState(filePreviewState(previous, shown), "");
    setViewing(shown);
  }, []);

  const closeFile = useCallback(() => {
    if (closing.current) return;
    const entry = filePreviewEntry(window.history.state);
    if (entry !== null) {
      closing.current = true;
      // X, Escape and scrim clicks consume every entry this preview pushed.
      rewind(entry === true ? 1 : entry.depth ?? 1);
    } else setViewing(null);
  }, []);

  const backFile = useCallback(() => { if (!closing.current) rewind(1); }, []);

  return { viewing, openFile, closeFile, backFile, raw, setRaw };
}
