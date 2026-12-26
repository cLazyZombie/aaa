// 사용자 영상 올리기(t-3539). host `/api/v1/videos`에 조각을 차례로 보내고, 끊기면 host가 받은 위치부터 잇는다.
// 다시 시도하는 때와 간격은 herdr-projects `web/src/uploads.ts`(MIT)를 따른다: 망 문제면 스스로 다시 하고(1·2·4·8·15초, 그다음 30초),
// 화면이 돌아오거나 망이 붙으면 바로 한다. 10분 동안 나아가지 못하면 실패로 알리고, 다시 누르면 받은 위치부터 잇는다.
import { ApiError, readApiResponse } from "./apiOutcome.ts";
import { apiFetch } from "./apiRequest.ts";
import { watchConnectionWake } from "./connectionWake.ts";
import { logIgnoredFailure } from "./errorDiagnostic.ts";

export const VIDEO_ACCEPT = "video/mp4,video/quicktime,video/webm,.mp4,.m4v,.mov,.webm";
const GIVE_UP_MS = 10 * 60_000;
const VIDEO_TYPES = ["video/mp4", "video/webm", "video/quicktime", "video/x-m4v"];

type NamedFile = { name: string; type: string; size: number };

/** 영상 파일인가. 형식을 비워 주는 브라우저는 이름으로 본다 */
export function isVideoFile(f: { name: string; type: string }): boolean {
  if (f.type.startsWith("video/")) return true;
  return (f.type === "" || f.type === "application/octet-stream") && /\.(mp4|m4v|mov|webm|avi|mkv|wmv)$/i.test(f.name);
}

/** 고른 자리에서 알 수 있는 올릴 수 없는 까닭. 크기 한도는 host가 만들기 답으로 알린다 */
export function videoProblem(f: NamedFile): string | null {
  const known = f.type.startsWith("video/") ? VIDEO_TYPES.includes(f.type) : /\.(mp4|m4v|mov|webm)$/i.test(f.name);
  if (!known) return "MP4·MOV·WebM 영상만";
  if (f.size === 0) return "빈 파일";
  return null;
}

export type VideoTarget = { pane: string; insert?: boolean } | { project: string };
export type VideoProgress = { phase: "sending" | "waiting" | "moving"; percent: number };
export type VideoDone = { path: string; inserted: boolean; note: string | null };
type View = { id: string; chunk: number; size: number; received: number } & (
  | { state: "receiving" }
  | { state: "moving"; moved: number }
  | ({ state: "done" } & VideoDone)
  | { state: "failed"; message: string; retry?: boolean }
);

export function progressLabel(p: VideoProgress | null | undefined): string {
  if (!p) return "기다리는 중";
  if (p.phase === "waiting") return "연결 대기";
  return p.phase === "moving" ? "옮기는 중" : `${p.percent}%`;
}

/** 사용자가 취소했다 */
export class VideoCancelled extends Error {}

/** 스스로 다시 해 볼 실패인가: 망 없음·끊김·시간 넘김, 앞단 proxy가 host에 닿지 못함 */
export function transient(e: unknown): boolean {
  if (e instanceof ApiError) return false;
  if (e instanceof MoveError) return true;
  if (e instanceof ProxyError) return e.status === 408 || e.status === 429 || e.status >= 502;
  const name = (e as Error | null)?.name;
  return e instanceof TypeError || name === "TimeoutError" || name === "AbortError" || name === "NetworkError";
}
class ProxyError extends Error {
  readonly status: number;
  constructor(status: number) {
    super(`올리기 응답 ${status}`);
    this.status = status;
  }
}
/** host는 다 받았지만 대상 머신과 끊겨 옮기지 못했다. 받은 파일은 host에 있다 */
class MoveError extends Error {}
export const backoff = (n: number): number => [1000, 2000, 4000, 8000, 15_000][n] ?? 30_000;
/** 요청 하나의 한도: 약한 휴대폰 망(초당 25KB)도 조각 하나는 보낸다 */
const CALL_MS = 60_000;

async function request(path: string, init: RequestInit, signal: AbortSignal): Promise<View> {
  const res = await apiFetch(`/api/v1/videos${path}`, { ...init, credentials: "same-origin", signal });
  if (res.status >= 502 || res.status === 408 || res.status === 429) throw new ProxyError(res.status);
  // 본문을 읽다 끊긴 것도 망 문제다: 먼저 다 읽고 푼다
  return readApiResponse<View>(new Response(await res.text(), { status: res.status }));
}

/** 영상 하나의 올리기. 실패한 뒤 `run`을 다시 부르면 받은 위치부터 잇는다 */
export class VideoUpload {
  private id: string | null = null;
  private readonly stop = new AbortController();
  private readonly target: VideoTarget;
  private readonly file: Blob;
  private readonly onProgress: (p: VideoProgress) => void;

  constructor(target: VideoTarget, file: Blob, onProgress: (p: VideoProgress) => void) {
    this.target = target;
    this.file = file;
    this.onProgress = onProgress;
  }

  cancel(): void {
    if (this.stop.signal.aborted) return;
    this.stop.abort();
    if (this.id) {
      void apiFetch(`/api/v1/videos/${this.id}`, { method: "DELETE", credentials: "same-origin", keepalive: true })
        .catch((e) => logIgnoredFailure(e, "영상 올리기 취소"));
    }
  }

  async run(): Promise<VideoDone> {
    const size = this.file.size;
    /** 지금 요청과 기다림을 끝낸다(화면 복귀·망 바뀜): 멈춘 연결이 시한까지 붙잡지 않게 한다 */
    let kick: (replace: boolean) => void = () => {};
    const unwatch = watchConnectionWake((replace) => kick(replace));
    const cancelled = () => {
      if (this.stop.signal.aborted) throw new VideoCancelled("올리기를 취소했다");
    };
    const step = async (path: string, init: RequestInit): Promise<View> => {
      const call = new AbortController();
      const end = () => call.abort();
      const timer = setTimeout(end, CALL_MS);
      kick = (replace) => { if (replace) end(); };
      this.stop.signal.addEventListener("abort", end);
      try {
        return await request(path, init, call.signal);
      } finally {
        clearTimeout(timer);
        kick = () => {};
        this.stop.signal.removeEventListener("abort", end);
      }
    };
    const nap = (ms: number) => new Promise<void>((resolve) => {
      const wake = () => {
        clearTimeout(timer);
        kick = () => {};
        this.stop.signal.removeEventListener("abort", wake);
        resolve();
      };
      const timer = setTimeout(wake, ms);
      kick = wake;
      this.stop.signal.addEventListener("abort", wake);
    });
    let view: View | null = null;
    let tries = 0;
    let since = Date.now();
    let best = -1;
    let percent = 0;
    let moveAgain = false;
    try {
      for (;;) {
        cancelled();
        try {
          if (this.id === null) {
            view = await step("", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ ...this.target, size }) });
            this.id = view.id;
            // 만드는 사이 취소했으면 host 쪽 기록도 지운다
            if (this.stop.signal.aborted) {
              void step(`/${this.id}`, { method: "DELETE" }).catch((e) => logIgnoredFailure(e, "영상 올리기 취소"));
            }
          } else if (view === null) {
            view = await step(`/${this.id}`, {});
          } else if (view.state === "done") {
            return { path: view.path, inserted: view.inserted, note: view.note };
          } else if (view.state === "failed" && view.retry) {
            if (!moveAgain) {
              moveAgain = true;
              throw new MoveError(view.message);
            }
            moveAgain = false;
            view = await step(`/${this.id}/finish`, { method: "POST" });
          } else if (view.state === "failed") {
            this.id = null;
            throw new Error(view.message);
          } else if (view.received < size) {
            const at: number = view.received;
            view = await step(`/${this.id}?offset=${at}`, { method: "PUT", body: this.file.slice(at, at + view.chunk) });
          } else {
            view = await step(`/${this.id}/finish`, { method: "POST" });
          }
          if (view.state === "failed") continue;
          tries = 0;
          const reached = view.received + (view.state === "moving" ? view.moved : 0);
          if (reached > best) {
            best = reached;
            since = Date.now();
          }
          percent = Math.floor((view.received / size) * 100);
          this.onProgress({ phase: view.received < size ? "sending" : "moving", percent });
        } catch (e) {
          cancelled();
          // host가 다시 떠 기록을 잃었다: 처음부터 올린다
          if (e instanceof ApiError && e.body.code === "not_found" && this.id !== null) {
            this.id = null;
            view = null;
            best = -1;
            continue;
          }
          if (!transient(e) || Date.now() - since > GIVE_UP_MS) throw e;
          this.onProgress({ phase: "waiting", percent });
          await nap(backoff(tries++));
          view = null;
        }
      }
    } finally {
      unwatch();
    }
  }
}
