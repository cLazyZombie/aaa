import { imageDrag } from "./imageDrag";
import { useCallback, useEffect, useState } from "react";
import { useLightbox } from "./Lightbox";
import { reportMarkdownImage } from "./reportImages";
import { isVideoPath } from "./reportMedia";
import { VideoPoster } from "./VideoThumb";

function chatMediaUrl(src: string): string | null {
  if (/[?#]/.test(src)) return null;
  const base = "/api/v1/chat-media/";
  const url = reportMarkdownImage(base, src);
  if (!url || !/^r-\d{4,}\/.+\.(png|jpe?g|gif|webp|mp4|webm)$/i.test(url.slice(base.length))) return null;
  return url;
}

/** 사용자 업로드와 같은 크기의 미리보기에서 보고 사본의 원본을 연다. */
export function useChatMedia(active: boolean) {
  const lightbox = useLightbox();
  useEffect(() => {
    if (!active) lightbox.close();
  }, [active, lightbox.close]);
  const render = useCallback((src: string, alt: string) => {
    const url = chatMediaUrl(src);
    if (!url) return null;
    const video = isVideoPath(url);
    const label = alt || (video ? "첨부 영상" : "첨부 그림");
    return <ChatMediaThumb key={url} url={url} label={label} video={video} expanded={lightbox.shown}
      onOpen={() => lightbox.open({ items: [{ src: url, alt: label, video: video || undefined }], at: 0 })} />;
  }, [lightbox.open, lightbox.shown]);
  return { render, node: active ? lightbox.node : null };
}

function ChatMediaThumb({ url, label, video, expanded, onOpen }: {
  url: string; label: string; video: boolean; expanded: boolean; onOpen: () => void;
}) {
  const [failed, setFailed] = useState(false);
  return <button type="button" className="chat-attachment-thumb chat-reply-media" title={label}
    data-video={video || undefined} aria-label={`${label} ${video ? "크게 재생" : "확대"}`} disabled={failed} onClick={onOpen}>
    {failed ? <span role="status">{video ? "영상을 표시할 수 없음" : "이미지를 표시할 수 없음"}</span>
      : video ? <VideoPoster src={url} held={expanded} onFail={() => setFailed(true)} />
      : <img {...imageDrag(url)} src={url} alt={label} loading="lazy" onError={() => setFailed(true)} />}
  </button>;
}
