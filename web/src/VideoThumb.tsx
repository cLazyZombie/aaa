// 사용자가 올린 영상의 작은 화면(t-3539). 첫 장면만 그림으로 두고 영상은 놓아준다: 목록에 여러 개 있어도 재생기를 붙잡지 않는다.
import { useCallback, useEffect, useRef, useState } from "react";
import { CirclePlay, FileVideo } from "lucide-react";
import { call } from "./api";

export const CANT_PLAY = "이 브라우저에서 재생할 수 없는 형식";

const videoSize = (bytes: number) => bytes < 1024 * 1024 ? `${Math.max(1, Math.round(bytes / 1024))}KB` : `${(bytes / 1024 / 1024).toFixed(1)}MB`;

const release = (element: HTMLVideoElement) => {
  element.removeAttribute("src");
  element.load();
};

/** 영상의 첫 장면. `held`면 읽지 않는다(같은 영상을 다른 재생기가 연다) */
export function VideoPoster({ src, held = false, onFail }: { src: string; held?: boolean; onFail?: () => void }) {
  const [poster, setPoster] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);
  const preview = useRef<HTMLVideoElement>(null);
  useEffect(() => {
    setPoster(null);
    setFailed(false);
  }, [src]);
  // 첫 장면을 잡기 전에 재생기를 열거나 화면을 떠나면 놓아준다: `src`만 떼면 이미 연 영상은 그대로 잡혀 있다
  useEffect(() => {
    if (held && preview.current) release(preview.current);
  }, [held]);
  useEffect(() => {
    const element = preview.current;
    return () => queueMicrotask(() => { if (element && !element.isConnected) release(element); });
  }, []);
  const fail = () => {
    setFailed(true);
    onFail?.();
  };
  return <>
    {poster ? <img src={poster} alt="" /> : failed ? <span className="video-thumb-fail">재생할 수 없는 형식</span> : (
      <video ref={preview} src={held ? undefined : `${src}#t=0.001`} preload="metadata" muted playsInline aria-hidden="true"
        onError={fail} onLoadedData={(event) => {
          const frame = event.currentTarget;
          // 소리만 풀리고 그림은 못 푸는 형식(HEVC 등)
          if (!frame.videoWidth || !frame.videoHeight) return fail();
          const scale = Math.min(1, 320 / Math.max(frame.videoWidth, frame.videoHeight));
          const canvas = document.createElement("canvas");
          canvas.width = Math.max(1, Math.round(frame.videoWidth * scale));
          canvas.height = Math.max(1, Math.round(frame.videoHeight * scale));
          const context = canvas.getContext("2d");
          if (!context) return;
          context.drawImage(frame, 0, 0, canvas.width, canvas.height);
          setPoster(canvas.toDataURL("image/jpeg"));
          // 같은 영상이 미리보기에서 계속 열려 있으면 WebKit이 재생기의 탐색을 끝내지 못할 수 있다
          release(frame);
        }} />
    )}
    {!failed && <CirclePlay className="video-thumb-play" aria-hidden="true" />}
  </>;
}

/** 읽기 경로(30분)가 끝나기 전에 다시 받는다 */
const URL_FRESH_MS = 25 * 60_000;

/** 대화의 영상: 작은 화면을 누르면 그 자리에서 재생한다 */
export function ChatVideo({ pane, path }: { pane: string; path: string }) {
  const [source, setSource] = useState<{ url: string; at: number; size: number } | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [playing, setPlaying] = useState(false);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => { alive.current = false; };
  }, []);
  const read = useCallback(async () => {
    try {
      const r = await call({ op: "pane_file", pane, path });
      if (!alive.current) return;
      if (r.kind === "pane_file" && r.info?.kind === "video" && r.url !== null) setSource({ url: r.url, at: Date.now(), size: r.info.size });
      else setError("영상을 찾을 수 없음");
    } catch (e) {
      if (alive.current) setError(e instanceof Error ? e.message : "영상을 표시할 수 없음");
    }
  }, [pane, path]);
  useEffect(() => { void read(); }, [read]);
  const name = path.split(/[\\/]/).at(-1);
  if (playing && source && !error) {
    return <video className="chat-user-video" src={source.url} aria-label="첨부 영상" controls autoPlay playsInline
      onLoadedMetadata={(e) => { if (!e.currentTarget.videoWidth) setError(CANT_PLAY); }}
      onError={() => setError(CANT_PLAY)} />;
  }
  if (error) {
    return <div className="chat-video-error" data-state="error" title={path}>
      <FileVideo aria-hidden="true" />
      <div>
        <strong>{name}{source && <span className="muted"> · {videoSize(source.size)}</span>}</strong>
        <span role="status">{error}</span>
        {source && <a href={`${source.url}?download=1`} download={name}>내려받기</a>}
      </div>
    </div>;
  }
  return <button type="button" className="chat-attachment-thumb chat-user-image is-video" aria-label="첨부 영상 재생" title={path}
    disabled={!source} data-state={source ? "ready" : "loading"} onClick={() => {
      if (source && Date.now() - source.at > URL_FRESH_MS) void read().then(() => setPlaying(true));
      else setPlaying(true);
    }}>
    {source ? <VideoPoster src={source.url} onFail={() => setError(CANT_PLAY)} /> : <span role="status">영상 여는 중…</span>}
  </button>;
}
