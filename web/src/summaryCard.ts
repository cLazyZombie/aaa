// thread 작업 요약 카드의 규칙(plan §8.259). 화면(ThreadSummary.tsx)과 나눠 node --test로 본다.
import type { SummaryEntry, SummaryMark, SummaryStep, ThreadSummaryView, ThreadView } from "./gen/proto";

/** 익숙한 모델 계열만 줄인다. 알 수 없는 이름은 원문을 유지한다. */
export function modelName(model: string): string {
  const codex = /^gpt-6(?:\.\d+)?-(astra|sol|luna)$/.exec(model);
  if (codex) return codex[1]!;
  const claude = /^claude-(opus|sonnet|haiku|fable)-(\d+)-(\d+)(?:-\d{8})?(?:\[1m\])?$/.exec(model);
  if (claude) return `${claude[1]} ${claude[2]}.${claude[3]}`;
  return model;
}

/** 모델 관측의 처리 속도 등급을 보일 말. 표준이거나 모르는 값이면 null(그리지 않는다) */
export function speedWord(speed: string | null | undefined): string | null {
  if (speed === "fast") return "fast mode";
  if (speed === "ultrafast") return "ultrafast mode";
  return null;
}

/** 카드 맨 아래의 모델 한 줄. 아직 관측이 없으면 시작 profile이다(/model 선택 직후 기록이 없을 수 있다) */
export function summaryModel(t: ThreadView): { text: string; title: string; speed: string | null } {
  const observed = t.agent?.model_observation;
  if (!observed) return { text: t.profile, title: `시작 profile ${t.profile} · 도는 모델 미확인`, speed: null };
  const speed = speedWord(observed.speed) ? observed.speed! : null;
  return {
    text: [modelName(observed.model), observed.effort].filter(Boolean).join(" "),
    title: [observed.model, observed.effort, speedWord(speed)].filter(Boolean).join(" · "),
    speed,
  };
}

/** 카드가 접혔을 때 보이는 남은 작업 수(사용자 결정 1C: 지금 할 것만) */
const NEXT = 3;

export interface StepGroups {
  working: SummaryStep[];
  rest: SummaryStep[];
  done: SummaryStep[];
  dropped: string[];
  /** 접힌 카드의 「다음」 */
  next: SummaryStep[];
  /** 접힌 카드가 숨긴 것: 「남은 것 13개 더 · 끝난 것 11개」. 숨긴 것이 없으면 null */
  more: string | null;
  /** 끝난 개수 ÷ 전체 개수. 다 끝나기 전에는 100이 되지 않게 버린다 */
  percent: number;
  /** 도중에 늘거나 줄었을 때 「처음 5개 → 지금 15개 · 더함 11 · 뺌 1」 */
  change: string | null;
}

export function stepGroups(v: ThreadSummaryView): StepGroups {
  const steps = v.progress ?? [];
  const of = (state: SummaryStep["state"]) => steps.filter((s) => s.state === state);
  const [working, rest, done, dropped] = [of("working"), of("pending"), of("done"), v.dropped ?? []];
  const start = v.progress_start ?? steps.length;
  const added = steps.length - start + dropped.length;
  const more = [rest.length > NEXT ? `남은 것 ${rest.length - NEXT}개 더` : null, done.length > 0 ? `끝난 것 ${done.length}개` : null, dropped.length > 0 ? `뺀 것 ${dropped.length}개` : null].filter(Boolean).join(" · ");
  return {
    working, rest, done, dropped,
    next: rest.slice(0, NEXT),
    more: more || null,
    percent: steps.length === 0 ? 0 : Math.floor((100 * done.length) / steps.length),
    change: added > 0 || dropped.length > 0
      ? [`처음 ${start}개 → 지금 ${steps.length}개`, added > 0 ? `더함 ${added}` : null, dropped.length > 0 ? `뺌 ${dropped.length}` : null].filter(Boolean).join(" · ")
      : null,
  };
}

/** hover 카드가 보이는 「지금 할 것」 줄 수. 카드는 훑어보는 것이다 */
const CARD_NOW = 3;

export interface CardLines {
  /** 목표(요약이 없으면 할 일 첫 줄, 그것도 없으면 제목) */
  goal: string;
  /** 요약 파일이 없다 */
  auto: boolean;
  now: string[];
  /** 카드에 못 실은 「지금」 줄 수 */
  moreNow: number;
  /** 가장 최근에 바뀐 것: `## 바뀜` 맨 아래에서 그어지지 않은 줄 */
  latest: SummaryEntry | null;
  pending: number;
}

export function cardLines(v: ThreadSummaryView, title: string): CardLines {
  const auto = v.text === null;
  const goal = v.goal ?? v.task ?? title;
  const now = v.now.slice(0, CARD_NOW);
  const latest = [...v.changed].reverse().find((e) => !e.dropped) ?? null;
  return { goal, auto, now, moreNow: v.now.length - now.length, latest, pending: v.pending };
}

/** 정한 것: coordinator 요약의 줄 뒤에 agent 보고 `## Decisions` 줄(같은 글은 한 번) */
export function decidedLines(v: ThreadSummaryView): SummaryEntry[] {
  const seen = new Set(v.decided.map((e) => e.text));
  const agent = v.decisions.filter((d) => !seen.has(d)).map((text) => ({ who: "agent", at: null, text, dropped: false }));
  return [...v.decided, ...agent];
}

/** 「요약」 단추의 점: 요약 뒤에 지시가 있다(요약이 없는데 지시가 쌓인 것도) */
export const summaryStale = (m: SummaryMark | undefined): boolean => (m?.pending ?? 0) > 0;

/** 칩의 「누가」: coordinator는 짧게 */
export const whoWord = (who: string | null): string => (who === "coordinator" ? "coord" : (who ?? ""));

export interface Box {
  top: number;
  left: number;
  right: number;
  bottom: number;
}
export interface Size {
  width: number;
  height: number;
}

/**
 * hover 카드 자리(t3code SidebarThreadTooltip: 줄 오른쪽, 위 끝 맞춤, 4px 띄움). 오른쪽이 모자라면 줄 왼쪽으로,
 * 아래가 모자라면 위로 민다. 화면 가장자리는 t3code tooltip.tsx `COLLISION_PADDING`(5px)만큼 남긴다.
 */
export function hoverPlace(row: Box, card: Size, view: Size, gap = 4, edge = 5): { top: number; left: number } {
  let left = row.right + gap;
  if (left + card.width > view.width - edge) left = Math.max(edge, row.left - gap - card.width);
  const top = Math.max(edge, Math.min(row.top, view.height - edge - card.height));
  return { top, left };
}

/** 머리 단추 팝오버 자리: 단추 아래, 오른쪽 끝 맞춤(RowMenu align end와 같다). 왼쪽이 모자라면 가장자리에 붙인다 */
export function popoverPlace(button: Box, card: Size, view: Size, gap = 4, edge = 5): { top: number; left: number } {
  const left = Math.max(edge, Math.min(button.right - card.width, view.width - edge - card.width));
  return { top: button.bottom + gap, left };
}
