// highlightOffThread.ts의 문서 페이지 판(scripts/doc-page-build.mjs가 바꿔 끼운다): worker 없이 정한 길이까지 바로 칠하고 넘으면 글 그대로다
import { highlightNow, plainLines, type Lines } from "../herdr/highlight.ts";

export interface Highlighted { lines: Lines; tooLong: boolean }
const LIMIT = 64 * 1024;

export const highlightedFrom = (source: string, lines: Lines | null): Highlighted =>
  lines === null ? { lines: plainLines(source), tooLong: true } : { lines, tooLong: false };
export const highlightKnown = (source: string, language: string): Highlighted =>
  source.length <= LIMIT ? { lines: highlightNow(source, language), tooLong: false } : highlightedFrom(source, null);
export const highlightOffThread = (): { cancel: () => boolean; promise: Promise<Lines | null> } => ({ cancel: () => true, promise: Promise.resolve(null) });
