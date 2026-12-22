// thread 상태 점과 진행 막대(t-3294). 목록·카드·머리·할 일이 같은 조각을 쓴다. 규칙은 threadMark.ts.
import { createContext, useCallback, useContext, type AnimationEvent } from "react";
import type { PaneView, StepCount, ThreadView } from "./gen/proto";
import { useAppearance } from "./theme";
import { elapsedMs, elapsedText, paneMark, stepsText, type StateMark, type StateTone } from "./threadMark";
import "./ThreadState.css";

/** 점과 개수는 App이 한 번만 셈하고 모든 화면이 읽는다. 열쇠는 `프로젝트/ID`(threadKey)이고, ID만 아는 할 일 화면을 위해 ID로도 찾는다 */
export const ThreadStates = createContext<ReadonlyMap<string, { mark: StateMark | null; steps?: StepCount }>>(new Map());
export const useThreadState = (id: string) => useContext(ThreadStates).get(id);

/** coordinator가 사용자에게 올린 요청(「답할 것」의 확인 필요 post)이 열려 있나. 사용자에게 요청할 수 있는 것은 coordinator뿐이다(host post.rs) */
export const CoordinatorAsked = createContext(false);
/** thread가 아닌 pane의 점. 목록·머리·빠른 찾기가 같은 셈을 쓴다 */
export function usePaneMark(): (p: PaneView) => StateMark | null {
  const asked = useContext(CoordinatorAsked);
  return useCallback((p: PaneView) => paneMark(p, asked), [asked]);
}

/** 숨쉬는 점은 모두 문서 시계의 같은 박자(참고 herdr-web-ui Sidebar.tsx `alignBreath`) */
function alignBreath(event: AnimationEvent<HTMLSpanElement>) {
  for (const animation of event.currentTarget.getAnimations()) animation.startTime = 0;
}

const SYMBOL: Record<StateTone, string> = { need: "×", run: "◐", rest: "✓" };

/** 상태 점. 뜻은 풍선과 낭독기 이름으로만 말한다. 설정 「상태 표시」가 기호면 모양만 바뀌고 색은 같다 */
export function StateDot({ mark, testid }: { mark: StateMark | null | undefined; testid?: string }) {
  const symbols = useAppearance().appearance.statusIndicators === "symbols";
  return (
    <span className="state-cell" data-tone={mark?.tone} data-testid={testid} role={mark ? "img" : undefined} aria-label={mark?.why} title={mark?.why}>
      {mark && (
        <span className={symbols ? "state-symbol" : "state-dot"} aria-hidden="true" onAnimationStart={mark.tone === "run" ? alignBreath : undefined}>
          {symbols ? SYMBOL[mark.tone] : null}
        </span>
      )}
    </span>
  );
}

/** 막대와 끝난 개수, 시작한 뒤 지난 시간. 목록이 없으면 시간만 */
export function ThreadProgress({ t, now, bar = true }: { t: ThreadView; now?: number; bar?: boolean }) {
  const steps = t.summary?.steps;
  const count = stepsText(steps);
  return (
    <span className="thread-progress">
      {bar && count && (
        <span className="step-bar" aria-hidden="true">
          <i style={{ width: `${(100 * steps!.done) / steps!.total}%` }} />
          <b style={{ width: `${(100 * steps!.working) / steps!.total}%` }} />
        </span>
      )}
      {count && (
        <span className="step-count" aria-label={`작업 ${steps!.total}개 중 ${steps!.done}개 끝남`}>
          {count}
        </span>
      )}
      {now !== undefined && (
        <span className="thread-elapsed" title="시작한 뒤 지난 시간">
          {elapsedText(elapsedMs(t, now), true)}
        </span>
      )}
    </span>
  );
}
