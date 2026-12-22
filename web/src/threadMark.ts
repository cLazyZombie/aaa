// thread·pane 상태를 점 하나의 세 색으로(t-3294 사용자 결정 12-22): 빨강은 멈췄고 사용자가 나서야 함, 파랑은 진행 중, 초록은 쉬고 있고
// 사용자가 할 일 없음. 점이 없으면 말할 상태가 없다(머신 끊김·보류·끝남·셸). 까닭은 점의 풍선·낭독기 이름에만 쓴다.
import type { PaneView, StepCount, ThreadView } from "./gen/proto";
import { paneAgentStatus, paneProblem } from "./sidebarModel.ts";

export type StateTone = "need" | "run" | "rest";
export interface StateMark {
  tone: StateTone;
  why: string;
}

const need = (why: string): StateMark => ({ tone: "need", why: `확인 필요 · ${why}` });
const run = (why?: string): StateMark => ({ tone: "run", why: why ? `진행 중 · ${why}` : "진행 중" });
const rest = (why?: string): StateMark => ({ tone: "rest", why: why ? `쉬는 중 · ${why}` : "쉬는 중" });

/** `aaa report --activity 'Waiting for you'`: agent가 사용자 답을 기다리며 멈췄다는 말(host orch.rs `WAITING`과 같다). host에 열린 질문이
 * 남는 coordinator와 보고한 thread에는 쓰지 않는다: 물을 것이 없어도 턴 끝에 보고하고, 답한 뒤에도 남는다(t-3299) */
const WAITING = "Waiting for you";

/** agent가 도는 pane 하나(coordinator·기타 pane). 셸과 끝난 pane은 상태가 없다. `asked`: coordinator가 사용자에게 올린 요청이 열려 있다 */
export function paneMark(p: PaneView, asked: boolean): StateMark | null {
  const problem = paneProblem(p);
  const status = paneAgentStatus(p);
  if (status === "blocked") return need("확인창");
  if (status === "working") return run(p.agent?.compacting ? "대화 정리" : undefined);
  if (problem) return need(problem);
  if (status === undefined) return null;
  if (p.coordinator_project && asked) return need("답 기다림");
  if (status === "waiting") return rest("배경 작업 대기");
  // 기타 pane은 질문을 host에 남길 길이 없어 agent의 말이 하나뿐인 근거다. 사용자가 입력하면 host가 지운다
  return !p.coordinator_project && p.agent?.progress === WAITING ? need("답 기다림") : rest();
}

/** 사용자가 답하거나 검수할 보고가 열려 있다. host app_badge.rs의 조건에서 이미 답한 보고만 뺀다(답한 뒤는 agent 차례다) */
const asksUser = (t: ThreadView): boolean => (t.questions ? t.questions.answer === null : t.report_attention === "needs_user" && t.report_hash !== t.acked_hash);

/**
 * host 묶음 「확인 필요」를 사용자 차례로 볼까. pane이 돌고 brief도 받았으면 남는 까닭은 「Waiting for you」 하나다. 보고가 있으면 보고와
 * 질문 카드가 정본이라 이 말만으로는 빨강이 아니다. 아직 보고가 없거나, 카드 없는 확인 필요 보고를 coordinator만 확인했으면 이 말을 따른다.
 */
const stuck = (t: ThreadView, pane: PaneView | undefined): boolean =>
  t.group === "waiting_on_you" && (pane?.state !== "running" || t.brief !== "delivered" || !t.report_hash || (t.report_attention === "needs_user" && !t.questions));

/** thread 줄의 점. 도는 agent가 먼저고(질문이 열려 있어도 일하는 중이면 파랑), 멈췄으면 사용자가 나설 까닭을 찾는다 */
export function threadMark(t: ThreadView, pane: PaneView | undefined, now = Date.now()): StateMark | null {
  if (t.cleanup_pending) return t.group === "waiting_on_you" ? need("정리 미완료") : run("정리");
  if (t.group === "resolved" || t.group === "parked") return null;
  if (t.status === "starting") return t.group === "waiting_on_you" ? need("시작하지 못함") : run("준비");
  const status = pane && paneAgentStatus(pane);
  if (status === "blocked") return need("확인창");
  if (status === "working") return run(pane?.agent?.compacting ? "대화 정리" : undefined);
  if (t.status === "failed") return need("실패");
  const problem = pane && paneProblem(pane);
  if (problem) return need(problem);
  // 한도가 풀리길 기다리는 중이어도 답할 것이 있으면 사용자 차례다
  if (asksUser(t)) return need(t.questions ? "답할 질문" : "검수할 보고");
  if (t.limited_until_ms != null) {
    if (t.limited_until_ms > now) return rest(`사용량 한도 ${elapsedText(t.limited_until_ms - now)} 뒤 풀림`);
  } else if (t.limited) return need("사용량 한도");
  if (stuck(t, pane)) return need(pane?.state === "running" ? "답 기다림" : "pane 닫힘");
  if (status === "waiting") return rest("배경 작업 대기");
  // 화면·hook을 읽지 못하는 agent(`started`)는 host가 진행 보고로 정한 묶음을 따른다
  if (t.group === "working" && (status === undefined || pane?.agent?.activity === "started")) return run();
  return rest(t.group === "ready_for_review" ? "coordinator 확인 대기" : undefined);
}

/** 여러 줄을 대신하는 점(접은 저장소): 가장 급한 색 */
export function worstMark(marks: readonly (StateMark | null)[]): StateMark | null {
  for (const tone of ["need", "run", "rest"] as const) {
    const hits = marks.filter((m) => m?.tone === tone);
    if (hits.length > 0) return { tone, why: `${{ need: "확인 필요", run: "진행 중", rest: "쉬는 중" }[tone]} ${hits.length}` };
  }
  return null;
}

/** 시작한 뒤 지난 시간의 끝: 끝난 thread는 끝난 때에 멈춘다 */
export const elapsedMs = (t: Pick<ThreadView, "group" | "created_at_ms" | "updated_at_ms">, now: number): number =>
  Math.max(0, (t.group === "resolved" ? t.updated_at_ms : now) - t.created_at_ms);

/** 「10시간 44분」. `short`(목록 줄)는 가장 큰 단위 하나만 */
export function elapsedText(ms: number, short = false): string {
  const minutes = Number.isFinite(ms) ? Math.max(0, Math.floor(ms / 60_000)) : 0;
  const hours = Math.floor(minutes / 60);
  const days = Math.floor(hours / 24);
  if (days > 0) return short ? `${days}일` : `${days}일 ${hours % 24}시간`;
  if (hours > 0) return short ? `${hours}시간` : `${hours}시간 ${minutes % 60}분`;
  return `${minutes}분`;
}

export const stepsText = (s: StepCount | undefined): string | null => (s && s.total > 0 ? `${s.done}/${s.total}` : null);

/** 한 줄 사실: 「11/15 · 10시간」. 목록이 없으면 시간만 */
export const factsLine = (t: ThreadView, now: number): string => [stepsText(t.summary?.steps), elapsedText(elapsedMs(t, now), true)].filter(Boolean).join(" · ");
