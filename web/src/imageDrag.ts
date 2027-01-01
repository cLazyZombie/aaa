// 끌기 자료는 다른 앱도 읽고 쓸 수 있다. 주소(특히 /f/ 읽기 키)는 이 탭 안에만 두고
// 한 번 쓰는 표지만 넘긴다. 놓을 때도 주소·HTML에서 파일 경로를 만들지 않는다.
import type { DragEvent } from "react";
import { apiFetch } from "./apiRequest.ts";
import { ATTACH_MAX_BYTES, ATTACH_TYPES } from "./tasksModel.ts";

const IMAGE = "application/x-aaa-image";
export type DraggedImage = { src: string; name: string; refresh?: () => Promise<string> };
let current: { key: string; image: DraggedImage; close?: () => void } | null = null;

function imageSource(src: string): DraggedImage | null {
  // 질문 본문의 크게 보기는 img.currentSrc(절대 주소)를 넘긴다.
  if (src.startsWith(location.origin + "/")) src = src.slice(location.origin.length);
  if (!src.startsWith("/") || src.startsWith("//") || /[?#\\]/.test(src)) return null;
  const url = new URL(src, location.origin);
  if (url.origin !== location.origin || url.pathname !== src || !/\.(png|jpe?g|gif|webp)$/i.test(src)) return null;
  if (!/^\/api\/v1\/chat-media\/r-\d{4,}\/.+/.test(src)
    && !/^\/f\/[^/]+\/[^/]+$/.test(src)
    && !/^\/api\/v1\/projects\/[^/]+\/(uploads|questions|requests|asks)\/.+/.test(src)) return null;
  const name = src.slice(src.lastIndexOf("/") + 1);
  try { return { src, name: decodeURIComponent(name) }; }
  catch { return null; }
}

export function imageDrag(src: string, { close, refresh }: { close?: () => void; refresh?: () => Promise<string> } = {}) {
  const image = imageSource(src);
  if (!image) return {};
  return {
    draggable: true,
    onDragStart(e: DragEvent<HTMLImageElement>) {
      const img = e.currentTarget;
      if (!img.naturalWidth || img.currentSrc !== new URL(src, location.origin).href) {
        e.preventDefault();
        return;
      }
      const key = crypto.getRandomValues(new Uint32Array(4)).join("-");
      e.dataTransfer.clearData();
      e.dataTransfer.effectAllowed = "copy";
      e.dataTransfer.setData(IMAGE, key);
      const drag = current = { key, image: { ...image, refresh }, close };
      // 원본을 없애면 브라우저가 끌기를 취소한다. 끌기 그림을 만든 뒤 입력칸을 드러낸다.
      const overlay = close && img.closest<HTMLElement>(".lightbox, .file-viewer-scrim");
      const frame = requestAnimationFrame(() => overlay?.classList.add("is-dragging-image"));
      img.addEventListener("dragend", () => {
        cancelAnimationFrame(frame);
        overlay?.classList.remove("is-dragging-image");
        if (current === drag) current = null;
      }, { once: true });
    },
  };
}

export function hasAttachment(data: DataTransfer): boolean {
  if (data.types.includes(IMAGE)) return current !== null;
  return data.types.includes("Files") && !data.types.includes("text/html") && !data.types.includes("text/uri-list");
}

export function takeAttachment(data: DataTransfer): { files: File[]; image?: DraggedImage } | null {
  if (!hasAttachment(data)) return null;
  if (!data.types.includes(IMAGE)) return { files: Array.from(data.files) };
  if (!current || data.getData(IMAGE) !== current.key) return null;
  const { image, close } = current;
  current = null;
  close?.();
  return { files: [], image };
}

export async function readImage({ src, name, refresh }: DraggedImage): Promise<File> {
  if (refresh) {
    const fresh = imageSource(await refresh());
    if (!fresh?.src.startsWith("/f/") || fresh.name !== name) throw new Error("그림을 다시 열 수 없습니다.");
    src = fresh.src;
  }
  const res = await apiFetch(src, { mode: "same-origin", credentials: "same-origin", redirect: "error" });
  if (!res.ok) throw new Error(`그림을 읽지 못했습니다 (HTTP ${res.status}).`);
  const type = res.headers.get("content-type")?.split(";")[0] ?? "";
  if (!ATTACH_TYPES.some(t => t === type)) throw new Error("PNG·JPEG·GIF·WebP 그림만 첨부할 수 있습니다.");
  const sizeError = "그림은 1바이트부터 16MiB까지 붙여 넣습니다.";
  if (Number(res.headers.get("content-length")) > ATTACH_MAX_BYTES) throw new Error(sizeError);
  const blob = await res.blob();
  if (!blob.size || blob.size > ATTACH_MAX_BYTES) throw new Error(sizeError);
  return new File([blob], name, { type });
}
