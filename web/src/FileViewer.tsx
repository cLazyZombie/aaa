// 파일 보기(결정 20 D7, herdr-web-ui `src/components/FileViewer.tsx`·`FileViewer.css` aa624cb). 웹 터미널의 파일 경로 링크로 연다.
// 옮긴 것: 대화 상자(휴대폰은 화면 가득), 경로 찾기(같은 이름이 여럿이면 고르기), 그림·동영상·소리·PDF, HTML 페이지(sandbox
// 안 페이지와 소스), 글(Markdown 미리보기와 소스, 줄 번호, 줄 참조 표시), 새 탭·내려받기·파일 복사·닫기, 문구(참고 i18n.ko.ts).
// 소스는 참고처럼 문법 강조한다(HighlightedCode, 긴 것은 worker). 2,000줄 넘는 소스는 참고처럼 `@pierre/diffs`의 가상화한 줄
// (herdr/VirtualSource.tsx, 제 worker가 5,000줄·256K자까지 칠함)로 그리고, 256KiB 넘는 소스는 8MiB까지 읽는다(plan §8.175).
// 폴더 경로면 그 폴더 목록을 그린다(참고 DirectoryBrowser, plan §8.148). 「파일 뷰어」 설정은 plan §8.149.
// aaa가 다른 곳: 허용 폴더(§6.5) 밖이면 그 까닭을 말한다(참고는 서버 사용자가 읽을 수 있는 것을 다 연다).
// thread 결과물도 이것으로 연다(차이 목록 R1): 결과물 목록의 보기 경로(`/v/`, opaque origin sandbox)로 읽고, 경로는 결과물
// 안 상대 경로다. 문서 안 링크·그림은 결과물 맨 위를 `/`로 두고 풀어 결과물 밖으로 나가지 않는다(plan §8.168).
// 대화 글의 보고서 주소(`/v/<cap>/…`, plan §8.300)도 같은 보기 경로라 목록 없이 그 주소의 HEAD(종류·크기)로 연다.
// md는 꾸민 모습과 원문을 글자 단추로 바꾸고, 문서에서 연 다른 파일은 머리의 돌아가기로 앞 문서·보던 자리로 온다(plan §8.575).
import { imageDrag } from "./imageDrag";
import { lazy, Suspense, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { ArrowLeft, Check, Copy, Download, Ellipsis, ExternalLink, TriangleAlert, X } from "lucide-react";

import { ApiError, call, refreshPaneImage } from "./api.ts";
import { DirectoryBrowser } from "./DirectoryBrowser.tsx";
import type { FileInfo, FilePlace, LibraryFile } from "./gen/proto.ts";
import { Markdown, MarkdownAnchorContext, MarkdownImageContext } from "./Markdown.tsx";
import { isMarkdownPath, scrollToHeading } from "./markdownDoc.ts";
import { ModeSwitch } from "./ModeSwitch.tsx";
import { withoutDocId } from "./filePlace.ts";
import { formatBytes } from "./formatBytes.ts";
import { CodeLines, useHighlightedLines } from "./HighlightedCode.tsx";
import { type MarkdownWidth, useMarkdownWidth, useTerminalToggle } from "./settings";
import { copyText } from "./herdr/clipboard.ts";
import { fileLineTarget, OpenFileContext, pathParts } from "./herdr/filePaths.ts";
import { resolveFromDocument } from "./herdr/fileReader.ts";
import { readFilePreviewText, SOURCE_PREVIEW_LINES, type FilePreviewText } from "./herdr/filePreviewText.ts";
import { canHighlight, countLines, languageForPath, normalizeCode } from "./herdr/highlight.ts";
import { markdownImagePreview } from "./herdr/markdownImages.ts";
import { nativeModalOver, useFocusTrap } from "./herdr/useFocusTrap.ts";
import { useSheetSwipe } from "./herdr/sheets.ts";
import { useMediaQuery } from "./herdr/useMediaQuery.ts";
import { lineRequest, readBudget, shownSource, sourceLayout, virtualHighlightable } from "./herdr/sourcePreview.ts";
import { useAppearance } from "./theme";
import { useFrameImages, useLightbox } from "./Lightbox.tsx";
import { markdownImages } from "./reportImages.ts";
import "./herdr/menu.css";
import "./herdr/FileViewer.css";

// 가상화한 줄과 그 강조는 따로 받는 조각이다: 그것이 필요한 첫 소스와 함께 읽는다(참고 TextFileView)
const VirtualSource = lazy(() => import("./herdr/VirtualSource.tsx"));

/** 그림은 이 크기까지 바로 그린다(참고 markdownImages.ts) */
const MAX_INLINE_IMAGE_BYTES = 20 * 1024 * 1024;
/** 저장한 너비는 설정 값이지 class 이름이 아니다: 한쪽 이름을 바꿔도 다른 쪽은 그대로다(참고 TextFileView MARKDOWN_CLASS) */
/** 결과물 HTML의 sandbox(ThreadPanel 결과물 frame과 같다) */
export const LIBRARY_SANDBOX = "allow-scripts allow-popups allow-popups-to-escape-sandbox allow-downloads";
const MARKDOWN_CLASS: Record<MarkdownWidth, string> = {
  readable: "file-viewer-markdown file-viewer-markdown-readable",
  full: "file-viewer-markdown",
};


/**
 * 파일 보기가 읽는 곳: pane의 파일(허용 폴더 안), thread 결과물, thread 작업 폴더의 파일(보고서 안 링크, plan §8.171),
 * 보기 경로 맨 위(`/v/<cap>/`, 대화의 보고서 주소, plan §8.300), 아직 올리는 대화 첨부 그림
 */
export type FileSource = { pane: string } | { project: string; thread: string } | { worktree: { project: string; thread: string } } | { view: string } | { image: File } | { place: FilePlace };
/** 내용을 보이지 않는 까닭: 비밀값 파일, 고른 폴더 밖을 가리키는 링크, 글·그림이 아닌 파일(파일 화면) */
type Shut = "secret" | "outside" | "binary";
/** 찾은 파일과 그 읽기 경로, 또는 같은 이름의 후보들 */
type Found = { info: FileInfo; url: string | null; shut?: Shut; commit?: string } | { candidates: string[] };
/** 결과물 목록: 보기 경로 맨 위와 상대 경로별 파일 */
type Library = { base: string; files: Map<string, LibraryFile> };

const encodePath = (p: string) => p.split("/").map(encodeURIComponent).join("/");
/** 결과물 파일의 경로는 맨 위를 `/`로 둔 것이다(문서 기준 경로 풀기가 절대 경로를 바란다). 보일 때는 뗀다 */
const libraryInfo = (f: LibraryFile): FileInfo => ({
  path: `/${f.path}`,
  name: f.path.split("/").pop() ?? f.path,
  size: f.size,
  modified_ms: 0,
  mime: f.mime,
  kind: f.kind,
});
const notFound = (path: string) => new ApiError({ code: "not_found", message: `결과물에 없다: ${path}` });
/** 보기 경로가 알린 종류(host `library::content_type`)의 파일 보기 갈래 */
const kindOfMime = (mime: string): FileInfo["kind"] =>
  mime.startsWith("image/") ? "image"
    : mime.startsWith("video/") ? "video"
      : mime.startsWith("audio/") ? "audio"
        : mime === "application/pdf" ? "pdf"
          : mime.startsWith("text/") || mime === "application/json" ? "text"
            : "binary";
/** 보기 경로의 파일: 목록 없이 그 주소의 HEAD로 종류·크기를 읽는다(열람 기록은 문서 탐색만 남는다, host `report_navigation`) */
async function viewFile(base: string, path: string): Promise<Found> {
  const rel = path.replace(/^\/+/, "");
  // 브라우저가 주소의 `..`를 풀어 보기 경로 밖(앱 API)을 읽는다: 여기서 막는다
  if (rel.split("/").some((part) => part === ".." || part === ".")) throw notFound(rel);
  const url = base + encodePath(rel);
  const res = await fetch(url, { method: "HEAD", credentials: "same-origin" });
  if (res.status === 404) throw notFound(rel);
  if (!res.ok) throw new ApiError({ code: "unavailable", message: `보기 경로가 ${res.status}로 답했다(2시간이 지난 주소일 수 있다)` });
  const mime = (res.headers.get("content-type") ?? "").split(";")[0]!.trim() || "application/octet-stream";
  const name = rel.split("/").pop() || "index.html";
  // 압축해 보내는 글(1KB부터)의 답에는 길이가 없다: 압축하지 않는 Range 답에서 전체 크기를 읽는다(읽을 양을 이 크기로 정한다)
  let size = res.headers.get("content-length");
  if (size === null) size = (await fetch(url, { method: "HEAD", credentials: "same-origin", headers: { range: "bytes=0-0" } })).headers.get("content-range")?.split("/")[1] ?? null;
  return { info: { path: `/${rel}`, name, size: Number(size ?? 0), modified_ms: 0, mime, kind: isMarkdownPath(name) ? "text" : kindOfMime(mime) }, url };
}

/** 열 수 없는 까닭. 그 밖의 오류(agent가 파일 보기를 모름·연결 끊김)는 host가 말한 까닭을 붙인다 */
type Problem = { kind: "missing" } | { kind: "outside" } | { kind: "unreadable"; message: string | null };

function CopyFileButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), 1500);
    return () => window.clearTimeout(timer);
  }, [copied]);
  const label = copied ? "파일 복사됨" : "파일 복사";
  return (
    <button type="button" className="icon-button file-viewer-action" aria-label={label} title={label} onClick={() => void copyText(text).then((ok) => ok && setCopied(true))}>
      {copied ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
    </button>
  );
}

/** 읽는 동안 단추 하나의 자리 */
const SPACER = <span className="icon-button file-viewer-action" aria-hidden="true" />;

/** 휴대폰 머리의 「더 보기」: 꾸밈·원문 단추에 자리를 내준 새 탭·내려받기·복사. 바깥 누름·Esc·고르기로 닫힌다 */
function MoreActions({ href, download, name, text }: { href: string; download: string; name: string; text: string | null }) {
  const [open, setOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const button = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!open) return;
    setCopied(false);
    const outside = (e: PointerEvent): void => { if (!box.current?.contains(e.target as Node)) setOpen(false); };
    // 파일 보기의 Esc(document capture)보다 먼저 받아 메뉴만 닫는다
    const key = (e: KeyboardEvent): void => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      setOpen(false);
      button.current?.focus({ preventScroll: true });
    };
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("keydown", key, true);
    return () => {
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("keydown", key, true);
    };
  }, [open]);
  const close = () => setOpen(false);
  return (
    <div className="file-viewer-more" ref={box}>
      <button ref={button} type="button" className="icon-button file-viewer-action" aria-label="더 보기" title="더 보기" aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen(!open)}>
        <Ellipsis aria-hidden="true" />
      </button>
      {open && (
        <div className="menu" role="menu" aria-label="파일">
          <a className="menu-item" role="menuitem" href={href} target="_blank" rel="noopener" onClick={close}><ExternalLink aria-hidden="true" />새 탭에서 열기</a>
          <a className="menu-item" role="menuitem" href={download} download={name} onClick={close}><Download aria-hidden="true" />내려받기</a>
          {text !== null && (
            <button type="button" className="menu-item" role="menuitem" onClick={() => void copyText(text).then((ok) => ok && setCopied(true))}>
              {copied ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}{copied ? "파일 복사됨" : "파일 복사"}
            </button>
          )}
        </div>
      )}
    </div>
  );
}

/** 이 보기를 연 자리: 기록 칸에 남은 앞 파일 이름·굴린 자리·절, 문서를 넘겨도 이어지는 md 「원문」 선택(useFileViewer) */
export type FileViewerPlace = { from?: string; top?: number; anchor?: string; raw: boolean; onRaw: (raw: boolean) => void; onBack: () => void };

/** 창 대신 화면 본문에 놓을 때(파일 화면, t-3706) 머리를 그리는 쪽이 받는 것 */
export type ViewerParts = {
  info: FileInfo | null; shut: Shut | null; url: string | null;
  /** 보이는 글의 줄 수(글로 볼 때만) */
  lines: number | null;
  modes: ReactNode; notes: string[]; body: ReactNode; virtual: boolean;
};
export type ViewerEmbed = { draw: (parts: ViewerParts) => ReactNode; /** 줄 번호를 눌렀다 */ onLine: (line: number) => void; /** 긴 줄을 늘 접는다(좁은 화면) */ wrap?: boolean;
  /** 트리가 읽은 main의 판. 이보다 앞서 읽은 다른 판이면 다시 읽는다 */ commit?: string | null; /** 이 파일을 읽은 판 */ onCommit?: (commit: string) => void };

/** 누른 자리가 줄 번호면 그 줄(번호는 `.hl-line::before`라 자리로 가른다) */
function pressedLine(e: React.MouseEvent): number | null {
  const line = e.target instanceof Element ? e.target.closest<HTMLElement>(".hl-line") : null;
  const code = line?.closest("code");
  if (!line || !code) return null;
  // 번호 칸은 code의 왼쪽 안여백이다. 옆으로 굴리면 code와 함께 움직인다
  const left = code.getBoundingClientRect().left + Number.parseFloat(getComputedStyle(code).paddingLeft);
  return e.clientX < left ? Number(line.dataset.line) : null;
}

/** 파일 보기 안에서 고른 다른 파일(Markdown의 링크·경로)은 `onOpen`으로 연다. `top`은 지금 파일의 굴린 자리다 */
export function FileViewer({ path: asked, source: from, place, onClose, onOpen: openAt, embed }: { path: string; source: FileSource; place: FileViewerPlace; onClose: () => void; onOpen: (path: string, top: number) => void; embed?: ViewerEmbed }) {
  const scroller = useRef<HTMLDivElement>(null);
  const onOpen = (path: string) => openAt(path, Math.round(scroller.current?.scrollTop ?? 0));
  const narrow = useMediaQuery("(max-width: 600px)");
  const pane = "pane" in from ? from.pane : null;
  const project = "project" in from ? from.project : null;
  const thread = "thread" in from ? from.thread : null;
  // 보고서 안 링크는 pane 대신 그 thread의 머신·작업 폴더에서 찾는다. 찾은 뒤는 pane 파일과 같은 읽기 경로(`/f/`)다
  const worktree = "worktree" in from ? from.worktree : null;
  const viewBase = "view" in from ? from.view : null;
  const image = "image" in from ? from.image : null;
  // 자리는 이 보기가 사는 동안 그대로다(부르는 쪽이 key로 가른다). 경로는 자리 맨 위 기준이다
  const [browse] = useState<FilePlace | null>("place" in from ? from.place : null);
  const isLibrary = project !== null || viewBase !== null;
  // 결과물 목록은 한 번 받는다(보기 경로는 2시간 산다)
  const library = useRef<Promise<Library> | null>(null);
  const locate = useCallback(
    async (path: string): Promise<Found> => {
      if (pane !== null) {
        const r = await call({ op: "pane_file", pane, path });
        if (r.kind !== "pane_file") throw new Error("pane_file");
        return r.info === null ? { candidates: r.candidates } : { info: r.info, url: r.url };
      }
      if (worktree !== null) {
        const r = await call({ op: "thread_file", project: worktree.project, thread: worktree.thread, path });
        if (r.kind !== "pane_file") throw new Error("thread_file");
        return r.info === null ? { candidates: r.candidates } : { info: r.info, url: r.url };
      }
      if (browse !== null) {
        const rel = path.replace(/^\/+/, "");
        const r = await call({ op: "files_open", place: browse, path: rel });
        if (r.kind !== "files_open") throw new Error("files_open");
        const shut = r.file.secret ? "secret" : r.file.outside ? "outside" : undefined;
        // 문서 안 상대 링크는 자리 맨 위를 `/`로 두고 푼다(머신의 실제 경로는 쓰지 않는다)
        return { info: { ...r.file.info, path: `/${rel}` }, url: r.url, ...(shut ? { shut } : {}), ...(r.file.commit ? { commit: r.file.commit } : {}) };
      }
      if (viewBase !== null) return viewFile(viewBase, path);
      library.current ??= call({ op: "thread_library", project: project ?? "", thread: thread ?? "" }).then((r) => {
        if (r.kind !== "library") throw new Error("thread_library");
        return { base: r.base, files: new Map(r.files.map((f) => [f.path, f])) };
      });
      const lib = await library.current;
      const rel = path.replace(/^\/+/, "");
      const f = lib.files.get(rel);
      if (f === undefined) throw notFound(rel);
      return { info: libraryInfo(f), url: lib.base + encodePath(rel) };
    },
    [pane, project, thread, worktree?.project, worktree?.thread, viewBase, browse],
  );
  // 후보에서 고른 경로. 다른 파일을 열면(asked가 바뀌면) 같은 그림에서 바로 버린다
  const [picked, setPicked] = useState<{ asked: string; path: string } | null>(null);
  const path = picked?.asked === asked ? picked.path : asked;
  const target = useMemo(() => image ? { path: image.name, line: null } : fileLineTarget(path), [image, path]);
  const wrapCode = useTerminalToggle("wrapCode") || embed?.wrap === true;
  const markdownWidth = useMarkdownWidth();
  const { resolvedTheme } = useAppearance();
  const [info, setInfo] = useState<FileInfo | null>(null);
  const [url, setUrl] = useState<string | null>(null);
  const [candidates, setCandidates] = useState<string[] | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [shut, setShut] = useState<Shut | null>(null);
  // 폴더 경로였으면 그 폴더(실제 경로): 파일 대신 폴더 목록을 그린다
  const [directory, setDirectory] = useState<string | null>(null);
  const [loaded, setLoaded] = useState<FilePreviewText | null>(null);
  // 줄 참조가 있으면 고르기 전까지 원문, 아니면 이 보기에서 고른 대로(처음은 꾸밈)
  const [chosen, setChosen] = useState<string | null>(null);
  const mode = chosen !== path && target.line !== null ? "code" : place.raw ? "code" : "preview";
  // HTML 파일은 페이지로 보이고, 고르면 소스로. 줄 참조면 소스로 연다
  const [source, setSource] = useState(false);
  const surface = useFocusTrap<HTMLElement>(embed === undefined);
  useSheetSwipe(surface, onClose);
  // 결과물 페이지(보기 경로)·Markdown의 그림을 누르면 크게(plan §8.353)
  const lightbox = useLightbox();
  const page = useRef<HTMLIFrameElement>(null);
  const closeLightbox = lightbox.close;
  useEffect(() => closeLightbox(), [path, closeLightbox]);
  useEffect(() => setSource(target.line !== null), [path, target.line]);

  const treeCommit = embed?.commit ?? null;
  const onCommit = embed?.onCommit;
  const readAt = useRef<{ tree: string | null; commit: string | null }>({ tree: null, commit: null });
  const [again, setAgain] = useState(0);
  useEffect(() => {
    readAt.current = { tree: treeCommit, commit: null };
    setInfo(null);
    setUrl(null);
    setCandidates(null);
    setProblem(null);
    setShut(null);
    setLoaded(null);
    setDirectory(null);
    if (image !== null) {
      // 입력창에서 업로드·정리가 끝나도 이 창에서 보는 그림을 유지한다.
      const preview = URL.createObjectURL(image);
      setInfo({ path: image.name, name: image.name, size: image.size, modified_ms: image.lastModified, mime: image.type, kind: "image" });
      setUrl(preview);
      return () => URL.revokeObjectURL(preview);
    }
    let cancelled = false;
    const abort = new AbortController();
    let deadline: ReturnType<typeof setTimeout> | undefined;
    void (async () => {
      try {
        const r = await locate(target.path);
        if (cancelled) return;
        if ("candidates" in r) {
          setCandidates(r.candidates);
          return;
        }
        if (r.commit) {
          readAt.current.commit = r.commit;
          onCommit?.(r.commit);
        }
        setInfo(r.info);
        setUrl(r.url);
        setShut(r.shut ?? null);
        if (r.info.kind !== "text" || r.url === null) return;
        // 글은 정한 만큼만 오간다: 크기와 상관없는 Range와 줄 상한(readBudget: Markdown은 미리보기 예산, 더 큰 소스는 소스 예산).
        // 시한은 요청에 걸고 읽기는 그 남은 시간을 쓴다. 느린 연결이면 그때까지 온 것을 잘린 앞부분으로 보인다(참고 FileViewer)
        const budget = readBudget(languageForPath(r.info.path), r.info.size);
        const started = Date.now();
        deadline = setTimeout(() => abort.abort(), budget.timeoutMs);
        try {
          const res = await fetch(r.url, { signal: abort.signal, headers: { range: `bytes=0-${budget.bytes - 1}` } });
          clearTimeout(deadline);
          const timeoutMs = Math.max(1, budget.timeoutMs - (Date.now() - started));
          const body = await readFilePreviewText(res, budget.bytes, { signal: abort.signal, maxLines: budget.lines, timeoutMs, partialOnTimeout: true });
          if (!cancelled) setLoaded(body);
        } finally {
          clearTimeout(deadline);
        }
      } catch (e) {
        if (cancelled) return;
        // 폴더는 파일처럼 pane 폴더 기준으로 읽는다(참고 FileViewer: 404면 폴더 목록을 물어 본다). 폴더도 아니면 파일 오류 그대로.
        // 결과물 목록에는 폴더가 없다
        if (pane !== null && e instanceof ApiError && e.body.code === "not_found") {
          try {
            const r = await call({ op: "pane_dir", pane, path: target.path, hidden: false });
            if (cancelled) return;
            if (r.kind === "pane_dir") {
              setDirectory(r.listing.path);
              return;
            }
          } catch (dirError) {
            // 허용 폴더 밖 폴더는 그 까닭을 말한다. 읽을 수 있는 폴더가 아니면 파일 오류를 둔다
            if (cancelled) return;
            if (dirError instanceof ApiError && dirError.body.code === "forbidden") {
              setProblem({ kind: "outside" });
              return;
            }
          }
          if (cancelled) return;
        }
        if (e instanceof ApiError && e.body.code === "not_found") setProblem({ kind: "missing" });
        else if (e instanceof ApiError && e.body.code === "forbidden") setProblem({ kind: "outside" });
        else setProblem({ kind: "unreadable", message: e instanceof ApiError ? e.message : null });
      }
    })();
    return () => {
      cancelled = true;
      clearTimeout(deadline);
      abort.abort();
    };
  }, [image, locate, pane, target.path, again]); // eslint-disable-line react-hooks/exhaustive-deps
  // 위 읽기보다 뒤에 둔다: 처음 그릴 때는 방금 적은 판과 견준다
  useEffect(() => {
    if (treeCommit !== null && readAt.current.tree !== treeCommit && readAt.current.commit !== treeCommit) setAgain((n) => n + 1);
  }, [treeCommit]);

  const embedded = embed !== undefined;
  useLayoutEffect(() => {
    if (embedded) return;
    // 첫 focus rAF 전이나 터미널 재부착 뒤에도 Escape는 파일 보기 몫이다.
    // xterm의 target 처리보다 먼저 받되, window capture의 상위 창·그림 크게 보기·native dialog는 먼저 둔다.
    const onKey = (event: KeyboardEvent): void => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing || event.keyCode === 229 ||
          lightbox.shown || nativeModalOver(surface.current)) return;
      event.preventDefault();
      event.stopPropagation();
      onClose();
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [onClose, surface, lightbox.shown, embedded]);

  // Markdown의 링크는 그 문서가 있는 폴더 기준이다(참고 TextFileView openLink). 앱은 다시 그릴 때마다 새 onOpen을 주므로
  // ref로 읽어, 문맥 값은 파일이 바뀔 때만 바뀌고 memo한 Markdown은 그대로 둔다
  const documentPath = info?.path ?? null;
  const toAnchor = useCallback((hash: string) => scrollToHeading(scroller.current, hash), []);
  const onOpenRef = useRef(onOpen);
  const documentRef = useRef(documentPath);
  useLayoutEffect(() => {
    documentRef.current = documentPath;
    onOpenRef.current = onOpen;
  });
  const openLink = useCallback((href: string) => {
    if (documentPath === null) return;
    // 결과물 문서의 링크는 주소라 `%20`을 푼다. pane 파일은 디스크 경로 그대로다
    let target = href;
    if (isLibrary || browse !== null) try { target = decodeURIComponent(href); } catch { /* 깨진 %는 글자 그대로 찾는다 */ }
    const near = resolveFromDocument(documentPath, target);
    if (browse === null || /^[./~]/.test(target)) return onOpenRef.current(near);
    // 저장소 문서는 맨 위 기준으로도 적는다(`docs/b.md`): 문서 폴더에 없고 맨 위에 있을 때만 그 파일이다
    const read = (path: string) => locate(fileLineTarget(path).path).then(() => true, (e: unknown) => !(e instanceof ApiError && e.body.code === "not_found"));
    const from = documentPath;
    void read(near).then(async (here) => here || !(await read(`/${target}`))).then((here) => {
      if (documentRef.current === from) onOpenRef.current(here ? near : `/${target}`);
    });
  }, [documentPath, isLibrary, browse, locate]);
  // Markdown의 그림도 파일처럼 이 pane의 파일 보기로 읽는다(허용 폴더 안만). 읽기 경로는 그림마다 받는다
  const imagePreview = useCallback((src: string) => {
    if (documentPath === null) return Promise.resolve(null);
    const urls = new Map<string, string>();
    return markdownImagePreview(
      src,
      documentPath,
      async (path) => {
        const r = await locate(path);
        if ("candidates" in r) return r;
        if (r.url !== null) urls.set(r.info.path, r.url);
        return r.info;
      },
      (path, download) => `${urls.get(path) ?? ""}${download ? "?download=1" : ""}`,
    );
  }, [documentPath, locate]);
  const fullPath = info?.path ?? target.path;
  const shownPath = isLibrary ? fullPath.replace(/^\/+/, "") : fullPath;
  const { stem, extension } = pathParts(info?.name ?? shownPath);
  const { folder } = pathParts(shownPath);
  const textFile = info?.kind === "text";
  const markdown = textFile && isMarkdownPath(info.name);
  // 읽는 동안에도 md 창의 크기와 단추 자리를 지킨다
  const docShape = markdown || (info === null && problem === null && candidates === null && directory === null && isMarkdownPath(target.path));
  // 제 script로 그리는 페이지: origin도 network도 없는 sandbox(host PAGE_CSP). 결과물은 보기 경로가 이미 sandbox 페이지다
  // (host VIEW_CSP: 제 폴더의 형제 파일을 읽는다)
  const htmlPage = textFile && info.mime === "text/html";
  const pageUrl = url === null ? null : isLibrary ? url : `${url}?render=1`;
  // 할 일 첨부의 원문은 브라우저가 오래 둔다: 새 탭이 그 원문 대신 host의 꾸민 페이지를 받게 다른 주소로 연다
  const tabUrl = (at: string): string => (htmlPage && !source ? (pageUrl ?? at) : markdown && at.startsWith("/api/") ? `${at}?page=1` : at);
  useFrameImages(page, htmlPage && !source && isLibrary ? pageUrl : null, lightbox.open);
  const view = markdown && mode === "preview" ? "markdown" : "code";
  // 소스는 보이는 대로의 글(잘린 앞부분은 마지막 줄바꿈 뒤 줄 없이)이다. VIRTUAL_SOURCE_LINES를 넘으면 가상화한 줄로, 작으면
  // 그 worker가 칠하고(virtualHighlightable) 아니면 글 그대로 알림과 함께. 그 아래는 CodeLines(참고 FileViewer)
  const codeShown = textFile && loaded !== null && view === "code" && (!htmlPage || source);
  const language = languageForPath(info?.path ?? target.path);
  const sourceText = useMemo(() => (codeShown ? shownSource(normalizeCode(loaded.text), loaded.truncated) : ""), [codeShown, loaded]);
  const sourceLines = useMemo(() => countLines(sourceText), [sourceText]);
  const layout = sourceLayout(sourceLines);
  const colorable = canHighlight(language);
  const virtual = useMemo(
    () => (codeShown && layout === "virtual" ? { text: sourceText, colored: colorable && virtualHighlightable(sourceText.length, sourceLines) } : null),
    [codeShown, layout, sourceText, colorable, sourceLines],
  );
  // CodeLines의 code는 제 길이 상한이 없다(layout이 묶는다): 포기한 worker만 글 그대로 둔다
  const code = useHighlightedLines(codeShown && layout === "elements" ? sourceText : "", codeShown ? language : null);
  const sourceRef = useRef<HTMLPreElement>(null);
  // 잘린 것은 글을 볼 때만 말한다(페이지는 파일 전체를 그린다). 바이트 예산에서 잘린 것은 크기로, 줄 상한은 줄로, 시한(느린
  // 연결)은 일부만 보인다고만 말한다(그 크기는 예산이 아니다)
  const cutShort = textFile && (!htmlPage || source) && loaded?.truncated === true;
  const budget = textFile ? readBudget(language, info.size) : null;
  const cutBytes =
    cutShort && budget !== null && loaded.truncatedBy !== "lines" && loaded.truncatedBy !== "time" && (loaded.total ?? info.size) > budget.bytes
      ? { shown: budget.bytes, total: loaded.total ?? info.size }
      : null;
  // 표시할 줄: 잘린 앞부분의 줄은 읽은 쪽이 센 온전한 줄이다(상한 바로 뒤 줄은 보이지 않는다, 참고 lineRequest)
  const request = useMemo(() => (codeShown ? lineRequest(target.line, sourceText, loaded.truncated, loaded.lines) : null), [codeShown, target.line, sourceText, loaded]);
  const marked = request?.kind === "shown" ? request.line : null;
  const notes: string[] = [];
  if (request?.kind === "past-preview") notes.push(`${request.line}번째 줄은 미리보기 범위를 벗어납니다. 나머지를 읽으려면 다운로드하세요.`);
  else if (request?.kind === "past-end") notes.push(`이 파일은 ${request.lines}줄이며 ${request.line}번째 줄은 없습니다.`);
  if (cutShort)
    notes.push(
      loaded.truncatedBy === "lines"
        ? `이 파일의 처음 ${SOURCE_PREVIEW_LINES.toLocaleString("ko")}줄만 보입니다. 나머지를 읽으려면 다운로드하세요.`
        : cutBytes !== null
          ? `전체 ${formatBytes(cutBytes.total)} 중 처음 ${formatBytes(cutBytes.shown)}만 보입니다.`
          : "파일의 일부만 표시됩니다. 나머지는 다운로드해 확인하세요.",
    );
  if (codeShown && (code.tooLong || (virtual !== null && colorable && !virtual.colored))) notes.push("너무 길어 강조 표시를 생략했습니다");
  // 표시한 줄을 가운데로. worker의 색은 자리를 바꾸지 않으니 줄·보기·글이 바뀔 때만 굴린다(참고 TextFileView). 가상화한 줄은
  // VirtualSource가 제 줄에 맞춰 굴린다
  useLayoutEffect(() => {
    if (virtual !== null || marked === null) return;
    const line = sourceRef.current?.querySelector(".hl-line.is-marked");
    // 본문에서 줄 번호를 눌러 고른 줄은 이미 보인다: 화면을 옮기지 않는다
    const view = embedded ? scroller.current?.getBoundingClientRect() : undefined;
    const at = line?.getBoundingClientRect();
    if (view && at && at.top >= view.top && at.bottom <= view.bottom) return;
    line?.scrollIntoView({ block: "center", inline: "nearest" });
  }, [path, view, source, virtual, marked, loaded]);

  // 처음 자리: 돌아온 문서는 보던 자리, 절을 가리킨 링크는 그 제목. 그림이 늦게 자라면 사람이 굴리기 전까지 다시 맞춘다
  // 창은 문서를 넘겨도 그대로라, 자리는 새 글이 온 때에만 옮긴다(그 전에는 앞 문서가 아직 보인다)
  const start = useRef(place);
  useLayoutEffect(() => {
    start.current = place;
  });
  useLayoutEffect(() => {
    const el = scroller.current;
    const { top = 0, anchor } = start.current;
    if (loaded === null || el === null) return;
    if (!markdown || (top === 0 && anchor === undefined)) {
      if (target.line === null) el.scrollTop = 0;
      return;
    }
    // 맞추는 동안은 브라우저의 굴림 고정을 끈다: 그림 높이가 바뀔 때 브라우저가 옮긴 자리는 사람이 굴린 것과 가릴 수 없다
    el.style.setProperty("overflow-anchor", "none");
    let last = -1;
    const stop = (): void => {
      observer.disconnect();
      changes.disconnect();
      el.removeEventListener("scroll", watch);
      el.removeEventListener("load", put, true);
      el.style.removeProperty("overflow-anchor");
    };
    // 글이 짧아져 끝까지 밀린 자리는 사람이 굴린 것이 아니다
    const moved = (): boolean => last >= 0 && Math.abs(el.scrollTop - Math.min(last, el.scrollHeight - el.clientHeight)) > 1;
    const watch = (): void => { if (moved()) stop(); };
    // 보는 자리까지 높이가 바뀔 그림이 남았는가. 다 정해지면 끝내, 그 뒤 화면을 돌려도 브라우저가 읽던 문단을 지키게 한다
    const waiting = (): boolean => {
      const end = el.getBoundingClientRect().bottom;
      return [...el.querySelectorAll(".image-slot.is-loading, [data-image-pending], img")].some((e) => !(e instanceof HTMLImageElement && e.complete) && e.getBoundingClientRect().top < end);
    };
    const put = (): void => {
      if (moved()) return stop();
      if (top > 0) el.scrollTop = top;
      else if (anchor !== undefined) scrollToHeading(el, anchor);
      last = el.scrollTop;
      if (!waiting() && last >= top - 1) stop();
    };
    const observer = new ResizeObserver(put);
    // 높이가 그대로인 채 정해지는 그림(읽기 실패·같은 크기)도 끝을 알린다
    const changes = new MutationObserver(put);
    changes.observe(el, { childList: true, subtree: true, attributes: true, attributeFilter: ["class"] });
    el.addEventListener("load", put, true);
    if (el.firstElementChild) observer.observe(el.firstElementChild);
    el.addEventListener("scroll", watch, { passive: true });
    put();
    return stop;
  }, [loaded]);

  const body = (() => {
    if (directory !== null && pane !== null) return <DirectoryBrowser key={directory} start={directory} pane={pane} onOpenFile={onOpen} />;
    if (problem !== null)
      return (
        <p className="file-viewer-note" role="alert">
          {problem.kind === "missing"
            ? isLibrary
                ? "결과물에 이 파일이 없습니다."
                : "이 경로에 읽을 수 있는 파일이 없습니다."
            : problem.kind === "outside"
              ? "허용한 폴더 밖의 파일이라 열지 않습니다. 그 머신 agent.toml의 [agent] file_roots에 폴더를 넣으면 열 수 있습니다."
              : `파일을 열 수 없습니다.${problem.message ? ` ${problem.message}` : ""}`}
        </p>
      );
    if (candidates !== null)
      return (
        <div className="file-viewer-choices">
          <p className="file-viewer-note">같은 이름의 파일이 여럿입니다: {target.path.split("/").pop()}</p>
          <ul>
            {candidates.map((c) => (
              <li key={c}>
                <button type="button" className="btn btn-ghost" onClick={() => setPicked({ asked, path: c + path.slice(target.path.length) })}>
                  {c}
                </button>
              </li>
            ))}
          </ul>
        </div>
      );
    if (info === null || url === null) return <p className="file-viewer-note">여는 중…</p>;
    switch (info.kind) {
      case "image":
        return info.size > MAX_INLINE_IMAGE_BYTES ? (
          <p className="file-viewer-note">이 이미지는 {formatBytes(info.size)}입니다. 보려면 다운로드하세요.</p>
        ) : (
          <img {...(pane && !embed ? imageDrag(url, { close: onClose, refresh: () => refreshPaneImage(pane, info) }) : {})} className="file-viewer-media" src={url} alt={info.name} />
        );
      // 흘려 받아 바로 틀고 넘긴다(Range)
      case "video":
        return <video className="file-viewer-media" src={url} controls playsInline preload="metadata" />;
      case "audio":
        return <audio className="file-viewer-audio" src={url} controls preload="metadata" />;
      case "pdf":
        return <iframe className="file-viewer-pdf" src={url} title={info.name} />;
      case "text":
        if (htmlPage && !source)
          return (
            <iframe
              ref={page}
              className="file-viewer-page"
              src={pageUrl ?? undefined}
              sandbox={isLibrary ? LIBRARY_SANDBOX : "allow-scripts"}
              title={info.name}
            />
          );
        if (loaded === null) return <p className="file-viewer-note">여는 중…</p>;
        // 참고 TextFileView: Markdown 너비와 긴 줄 바꿈은 「파일 뷰어」 설정(이 기기)
        return (
          <>
            <div
              className={virtual !== null && view === "code" ? "file-viewer-content file-viewer-content-virtual" : "file-viewer-content"}
              data-testid={view === "markdown" ? "file-viewer-markdown" : "file-viewer-code"}
              onClick={(e) => {
                const line = embed && view === "code" ? pressedLine(e) : null;
                if (line !== null) return embed!.onLine(line);
                const got = view === "markdown" ? markdownImages(e.currentTarget, e.target) : null;
                if (!got) return;
                e.preventDefault();
                lightbox.open(got);
              }}
            >
              {view === "markdown" ? (
                <OpenFileContext.Provider value={openLink}>
                  <MarkdownImageContext.Provider value={imagePreview}>
                    <MarkdownAnchorContext.Provider value={toAnchor}>
                      <Markdown className={MARKDOWN_CLASS[markdownWidth]}>{withoutDocId(loaded.text)}</Markdown>
                    </MarkdownAnchorContext.Provider>
                  </MarkdownImageContext.Provider>
                </OpenFileContext.Provider>
              ) : virtual === null ? (
                <CodeLines ref={sourceRef} className="file-viewer-text" lines={code.lines} open={null} lineNumbers wrap={wrapCode} markedLine={marked} />
              ) : (
                <Suspense fallback={<p className="file-viewer-note">여는 중…</p>}>
                  <VirtualSource name={info.path} text={virtual.text} colored={virtual.colored} wrap={wrapCode} theme={resolvedTheme} markedLine={marked} onLineNumber={embed?.onLine} />
                </Suspense>
              )}
            </div>
          </>
        );
      default:
        return (
          <p className="file-viewer-note">
            {info.mime}, {formatBytes(info.size)}. 여기서는 볼 수 없는 파일입니다. 내려받아 여세요.
          </p>
        );
    }
  })();

  // 가상화한 소스는 보기를 채운다: 그 줄은 굴려 보는 창이라, 몸은 글을 따라 자라지 않고 정한 높이를 scroll root에 준다
  const virtualBody = virtual !== null && view === "code";
  const modes = (docShape || htmlPage) && (
    <ModeSwitch raw={docShape ? mode === "code" : source} rich={docShape ? undefined : "페이지"}
      onRaw={(raw) => {
        if (!docShape) return setSource(raw);
        setChosen(path);
        place.onRaw(raw);
      }} />
  );
  if (embed)
    return (
      <>
        {embed.draw({
          info, shut: shut ?? (info?.kind === "binary" ? "binary" : null), url: url === null ? null : tabUrl(url), lines: codeShown ? sourceLines - (sourceText.endsWith("\n") ? 1 : 0) : null, modes: shut ? null : modes, notes, virtual: virtualBody,
          body: <div ref={scroller} className={virtualBody ? "file-viewer-body file-viewer-body-virtual" : "file-viewer-body"}>{body}</div>,
        })}
        {lightbox.node}
      </>
    );
  return (
    <div className="modal-scrim file-viewer-scrim" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
      <section className={`modal file-viewer${virtualBody ? " file-viewer-virtual" : docShape ? " file-viewer-doc" : ""}`} role="dialog" aria-modal="true" aria-label={info?.name ?? path} ref={surface} tabIndex={-1} data-testid="file-viewer">
        {/* 머리는 어느 폭에서나 한 줄이다(plan §8.302): 참고의 좁은 화면 두 줄(file-viewer-header-stacked)은 휴대폰 내용 칸을 줄였다 */}
        <header className="modal-header file-viewer-header">
          {place.from !== undefined && (
            <button type="button" className="icon-button file-viewer-action" aria-label={`${place.from || "앞 파일"}로 돌아가기`} title={`${place.from || "앞 파일"}로 돌아가기`} data-testid="file-viewer-back" onClick={place.onBack}>
              <ArrowLeft aria-hidden="true" />
            </button>
          )}
          <div className="file-viewer-title">
            <h2 className="modal-title">
              <span className="file-viewer-stem">{stem}</span>
              {extension}
            </h2>
            <p className="file-viewer-meta" title={shownPath}>
              {info &&
                (notes.length > 0 ? (
                  <span className="file-viewer-notice" title={notes.join("\n")}>
                    <TriangleAlert aria-hidden="true" />
                    <span>{cutBytes !== null ? `${formatBytes(cutBytes.total)} 중 ${formatBytes(cutBytes.shown)}` : formatBytes(info.size)}</span>
                    <span className="visually-hidden">{notes.join(". ")}</span>
                  </span>
                ) : (
                  <span className="file-viewer-size">{formatBytes(info.size)}</span>
                ))}
              {folder !== "" && (
                <span className="file-viewer-path">
                  <span dir="ltr">
                    {info && (
                      <span className="file-viewer-dot" aria-hidden="true">
                        ·
                      </span>
                    )}
                    {folder}
                  </span>
                </span>
              )}
            </p>
          </div>
          <div className="file-viewer-actions">
            {/* HTML의 페이지·소스도 Markdown과 같은 머리 토글이다(참고 t3code FilePreviewPanel의 rendered/source 토글, plan §8.302) */}
            {modes}
            {/* host 확인 전의 로컬 blob은 img 안에서만 연다. */}
            {url === null && docShape ? <div className="file-viewer-group">{SPACER}{!narrow && <>{SPACER}{SPACER}</>}</div> : url !== null && image === null && narrow && (markdown || htmlPage) ? (
              <MoreActions href={tabUrl(url)} download={`${url}?download=1`} name={info?.name ?? ""} text={loaded !== null && !loaded.truncated ? loaded.text : null} />
            ) : url !== null && image === null && (
              <div className="file-viewer-group">
                <a
                  className="icon-button file-viewer-action"
                  href={tabUrl(url)}
                  target="_blank"
                  rel="noopener"
                  aria-label="새 탭에서 열기"
                  title="새 탭에서 열기"
                >
                  <ExternalLink aria-hidden="true" />
                </a>
                <a className="icon-button file-viewer-action" href={`${url}?download=1`} download={info?.name ?? true} aria-label="내려받기" title="내려받기">
                  <Download aria-hidden="true" />
                </a>
                {textFile && loaded !== null && !loaded.truncated && <CopyFileButton text={loaded.text} />}
                {docShape && loaded === null && SPACER}
              </div>
            )}
          </div>
          <button type="button" className="icon-button file-viewer-action file-viewer-close" aria-label="파일 닫기" title="파일 닫기" onClick={onClose}>
            <X aria-hidden="true" />
          </button>
        </header>
        <div ref={scroller} className={virtualBody ? "file-viewer-body file-viewer-body-virtual" : "file-viewer-body"}>{body}</div>
      </section>
      {lightbox.node}
    </div>
  );
}
