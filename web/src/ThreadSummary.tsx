import { ProviderError } from "./ProviderError";
// thread 작업 요약(plan §8.259): 「작업」 트리 thread 줄의 hover 카드(마우스 기기만)와 thread 화면 머리의 「요약」 단추.
// 카드는 지금 할 것만 보인다(t-3294 사용자 결정 1C): 끝난 개수 ÷ 전체, 시작한 뒤 지난 시간, 진행 중인 것과 다음 세 개. 누르면 전체가
// 펼쳐진다. 정한 것·바뀐 것·요약 뒤 지시는 단추 창에서만, 접어 둔다. 카드 모양·지연·자리는 t3code SidebarThreadTooltip
// (150ms, 닫힘 0, 400ms 안 다음 줄은 바로, 오른쪽·위 끝·4px), 단추 창은 데스크톱 팝오버·휴대폰 아래 시트(RowMenu와 같은 틀).
// 휴대폰에는 hover 대안(길게 누름)을 두지 않는다(10-19 사용자): 단추만 있다.
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { createPortal } from "react-dom";
import "./FastMark.css";
import { Check, ChevronRight, CircleCheck, ClipboardList, Clock, History, Plus, TrendingUp, TriangleAlert, Undo2, X, Zap } from "lucide-react";
import type { SummaryEntry, SummaryStep, ThreadSummaryView, ThreadView } from "./gen/proto";
import { ApiError, call } from "./api";
import { useMediaQuery } from "./herdr/useMediaQuery.ts";
import { SHEET_QUERY, useSheetSwipe } from "./herdr/sheets.ts";
import { useSheetHistory } from "./herdr/sheetHistory.ts";
import { cardLines, decidedLines, hoverPlace, popoverPlace, stepGroups, summaryModel, summaryStale, whoWord } from "./summaryCard";
import { threadKey } from "./sidebarModel";
import { StateDot, useThreadState } from "./ThreadState";
import { elapsedMs, elapsedText } from "./threadMark";
import { useNowSecond } from "./nowClock";
import "./ThreadSummary.css";

/** 요약이 바뀌었는지 가르는 열쇠: 요약 시각·요약 뒤 지시 수·보고(Decisions) */
const versionOf = (t: ThreadView) => `${t.summary?.at_ms ?? "-"}:${t.summary?.pending ?? "-"}:${t.report_hash ?? "-"}`;
const cache = new Map<string, { version: string; view: ThreadSummaryView }>();

/** 요약을 읽는다. 같은 판이면 기억한 것을 쓴다(hover마다 묻지 않게) */
function useSummary(t: ThreadView | undefined, enabled: boolean): { view: ThreadSummaryView | null; error: string | null } {
  const key = t ? `${t.project}/${t.id}` : "";
  const version = t ? versionOf(t) : "";
  const hit = cache.get(key);
  const [state, setState] = useState<{ view: ThreadSummaryView | null; error: string | null }>({
    view: hit?.version === version ? hit.view : null,
    error: null,
  });
  useEffect(() => {
    if (!enabled || !t) return;
    const have = cache.get(key);
    if (have?.version === version) {
      setState({ view: have.view, error: null });
      return;
    }
    let live = true;
    call({ op: "thread_summary", project: t.project, thread: t.id }).then(
      (r) => {
        if (!live || r.kind !== "thread_summary") return;
        const { kind: _, ...view } = r;
        cache.set(key, { version, view });
        setState({ view, error: null });
      },
      (e: unknown) => live && setState({ view: null, error: e instanceof ApiError ? e.message : String(e) }),
    );
    return () => {
      live = false;
    };
  }, [enabled, key, version, t?.project, t?.id]);
  return state;
}

function Chip({ e }: { e: SummaryEntry }) {
  if (!e.who) return null;
  return <span className={`summary-chip is-${e.who === "사용자" ? "user" : e.who === "agent" ? "agent" : "coord"}`}>{whoWord(e.who)}</span>;
}

function StepList({ name, tone, steps }: { name: string; tone: string; steps: SummaryStep[] }) {
  if (steps.length === 0) return null;
  return (
    <section className={`summary-group is-${tone}`} aria-label={`${name} ${steps.length}`}>
      <h4>
        {name}
        <span>{steps.length}</span>
      </h4>
      <ul>
        {steps.map((s, i) => (
          <li key={i} className="summary-step" data-state={tone === "dropped" ? "dropped" : s.state}>
            <span className="summary-step-mark" aria-hidden="true">{s.state === "done" && <Check />}</span>
            <span className="summary-step-text" title={s.text}>{s.text}</span>
            {s.added && s.state !== "done" && (
              <span className="summary-added">
                <Plus aria-hidden="true" />
                추가
              </span>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

const RING = 2 * Math.PI * 23;

/** 작업 전체와 진행도. hover 카드·팝오버·휴대폰 시트가 같은 것을 쓴다 */
function Work({ t, v, detail = false }: { t: ThreadView; v: ThreadSummaryView; detail?: boolean }) {
  const now = useNowSecond();
  const state = useThreadState(threadKey(t));
  const [open, setOpen] = useState(false);
  const c = cardLines(v, t.title);
  const g = stepGroups(v);
  const total = v.progress?.length ?? 0;
  return (
    <>
      {/* 창 머리에 같은 제목이 있으면 되풀이하지 않는다 */}
      {!(detail && c.goal === t.title) && (
        <p className="summary-goal">
          <span>{c.goal}</span>
          {/* 창에서는 머리에 점이 있다 */}
          {!detail && <StateDot mark={state?.mark} />}
        </p>
      )}
      {v.origin && detail && <p className="summary-origin">처음: {v.origin}</p>}
      <div className="summary-top" data-testid="summary-progress">
        {total > 0 && (
          <svg viewBox="0 0 56 56" role="img" aria-label={`${g.percent}%`}>
            <circle cx="28" cy="28" r="23" />
            {g.done.length > 0 && <circle cx="28" cy="28" r="23" className="is-on" strokeDasharray={`${(RING * g.done.length) / total} ${RING}`} />}
            <text x="28" y="32.5" aria-hidden="true">{g.percent}%</text>
          </svg>
        )}
        <div>
          {total > 0 && (
            <p className="summary-done">
              {g.done.length}
              <small>/{total} 끝남</small>
            </p>
          )}
          <p className="summary-time" title="시작한 뒤 지난 시간" data-testid="summary-time">
            <Clock aria-hidden="true" />
            {elapsedText(elapsedMs(t, now))}
          </p>
        </div>
      </div>
      {g.change && (
        <p className="summary-change" data-testid="summary-change">
          <TrendingUp aria-hidden="true" />
          {g.change}
        </p>
      )}
      <ProviderError agent={t.agent} />
      {total === 0 && c.now.length === 0 && <p className="summary-dim">아직 작업 목록 없음</p>}
      {total === 0 && c.now.length > 0 && (
        <ul className="summary-now">
          {(detail ? v.now : c.now).map((x) => (
            <li key={x}>{x}</li>
          ))}
          {!detail && c.moreNow > 0 && <li className="summary-more-now">+{c.moreNow}</li>}
        </ul>
      )}
      {total > 0 && (
        <div className={`summary-steps${open && total > 12 ? " is-dense" : ""}`}>
          <StepList name="진행 중" tone="working" steps={g.working} />
          <StepList name={open ? "남은 것" : "다음"} tone="pending" steps={open ? g.rest : g.next} />
          {open && <StepList name="끝난 것" tone="done" steps={g.done} />}
          {open && <StepList name="뺀 것" tone="dropped" steps={g.dropped.map((text) => ({ text, state: "pending" }))} />}
        </div>
      )}
      {g.more && (
        <button type="button" className="summary-more" aria-expanded={open} data-testid="summary-more" onClick={() => setOpen(!open)}>
          {open ? "접기" : g.more}
          <ChevronRight aria-hidden="true" />
        </button>
      )}
    </>
  );
}

/** 맨 아래 한 줄: 모델과 계정 */
function Foot({ t }: { t: ThreadView }) {
  const model = summaryModel(t);
  return (
    <p className="summary-foot">
      <span data-testid="summary-model" title={model.title}>
        {model.text}
        {model.speed && (
          <span className="summary-speed" data-testid="summary-speed">
            <span className="summary-speed-sep" aria-hidden="true">·</span>
            <Zap aria-hidden="true" />
            {model.speed}
          </span>
        )}
      </span>
      {/* 이 thread가 쓰는 계정(`thread show`의 「인증:」, t-1531). 모르면 두지 않는다 */}
      {t.account && <span data-testid="summary-account" title={`계정 ${t.account}`}> · {t.account}</span>}
    </p>
  );
}

/** hover 카드 본문 */
export function SummaryCard({ t, v }: { t: ThreadView; v: ThreadSummaryView }) {
  return (
    <div className="summary-card" data-testid="summary-card">
      <Work t={t} v={v} />
      <Foot t={t} />
    </div>
  );
}

function Fold({ icon, title, count, tone, children }: { icon: ReactNode; title: string; count: number; tone?: string; children: ReactNode }) {
  if (count === 0) return null;
  return (
    <details className={`summary-fold${tone ? ` is-${tone}` : ""}`}>
      <summary>
        {icon}
        <span>{title}</span>
        <span className="summary-count">{count}</span>
      </summary>
      {children}
    </details>
  );
}

function Entries({ list }: { list: SummaryEntry[] }) {
  return (
    <ul>
      {list.map((e) => (
        <li key={`${e.at}${e.text}`} className={e.dropped ? "is-dropped" : undefined}>
          <span className="summary-text">{e.text}</span>
          <Chip e={e} />
        </li>
      ))}
    </ul>
  );
}

/** 단추 창 본문: 카드와 같은 것에, 정한 것·바뀐 것·옛 끝난 것·요약 뒤 지시를 접어 붙인다 */
export function SummaryDetail({ t, v }: { t: ThreadView; v: ThreadSummaryView }) {
  const decided = decidedLines(v);
  const folds = decided.length + v.changed.length + v.done.length + v.pending > 0;
  return (
    <div className="summary-detail">
      <Work t={t} v={v} detail />
      {folds && (
        <div className="summary-folds">
          <Fold icon={<CircleCheck aria-hidden="true" />} title="정한 것" count={decided.length}>
            <Entries list={decided} />
          </Fold>
          <Fold icon={<History aria-hidden="true" />} title="바뀐 것" count={v.changed.length}>
            <Entries list={v.changed} />
          </Fold>
          <Fold icon={<Undo2 aria-hidden="true" />} title="끝난 것" count={v.done.length}>
            <ul>
              {v.done.map((x) => (
                <li key={x}>{x}</li>
              ))}
            </ul>
          </Fold>
          <Fold icon={<TriangleAlert aria-hidden="true" />} title={v.at_ms === null ? "받은 지시" : "요약 뒤 지시"} count={v.pending} tone="warn">
            <ul>
              {v.pending_lines.map((l, i) => (
                <li key={i}>
                  <span className="summary-text">{l.text}</span>
                </li>
              ))}
              {v.pending > v.pending_lines.length && <li className="summary-dim">+{v.pending - v.pending_lines.length}</li>}
            </ul>
          </Fold>
        </div>
      )}
      <Foot t={t} />
    </div>
  );
}

const HOVER_QUERY = "(hover: hover) and (pointer: fine)";
const OPEN_MS = 150;
const WARM_MS = 400;
/** 줄을 떠난 뒤 카드로 옮겨 갈 때까지 닫지 않는 시간. 카드 안을 누르고 굴릴 수 있어야 한다(t-3294) */
const LEAVE_MS = 250;
/** 카드가 열려 있을 때 다른 줄에 이만큼 머물러야 바뀐다: 카드로 비스듬히 가며 스친 줄에 빼앗기지 않는다 */
const SWITCH_MS = 100;
let lastClosed = 0;
/** 지금 열린 카드를 닫는다: 다음 줄의 카드가 뜰 때 앞 카드가 겹쳐 남지 않게 */
let closeOpen: (() => void) | null = null;

/** thread 줄 hover 카드(마우스 기기만). 줄의 title tooltip을 대신한다 */
export function useSummaryHover(t: ThreadView | undefined, suppressed: boolean) {
  const mouse = useMediaQuery(HOVER_QUERY);
  const enabled = mouse && t !== undefined;
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  // 400ms 안에 다음 줄로 옮기면 지연·등장 효과 없이 바로(t3code Tooltip `timeout`·`data-instant`)
  const [instant, setInstant] = useState(false);
  const timer = useRef<number | undefined>(undefined);
  const shown = useRef(false);
  const close = useCallback(() => {
    window.clearTimeout(timer.current);
    if (shown.current) lastClosed = Date.now();
    shown.current = false;
    if (closeOpen === close) closeOpen = null;
    setAnchor(null);
  }, []);
  const leave = () => {
    window.clearTimeout(timer.current);
    if (shown.current) timer.current = window.setTimeout(close, LEAVE_MS);
  };
  const stay = () => window.clearTimeout(timer.current);
  useEffect(() => () => {
    window.clearTimeout(timer.current);
    if (closeOpen === close) closeOpen = null;
  }, [close]);
  useEffect(() => {
    if (!anchor) return;
    // 줄을 포함한 곳을 굴릴 때만 닫는다. 터미널 출력·대화의 scroll은 줄을 움직이지 않는다.
    // 응답을 기다리는 중에도 anchor는 있으므로 무관한 scroll로 닫으면 도착한 요약까지 버리게 된다.
    // 줄에 focus가 있으면 둔다(t3code tooltip.tsx `dismissUnfocused`).
    const onScroll = (event: Event) => {
      if (event.target instanceof Node && event.target.contains(anchor) && !anchor.contains(document.activeElement)) close();
    };
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", close);
    return () => {
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", close);
    };
  }, [anchor, close]);
  const open = anchor !== null && !suppressed;
  const { view } = useSummary(t, open);
  const handlers = enabled
    ? {
        onMouseEnter: (e: React.MouseEvent<HTMLElement>) => {
          const el = e.currentTarget;
          window.clearTimeout(timer.current);
          if (shown.current) return;
          const other = closeOpen !== null;
          const warm = other || Date.now() - lastClosed < WARM_MS;
          timer.current = window.setTimeout(() => {
            closeOpen?.();
            closeOpen = close;
            shown.current = true;
            setInstant(warm);
            setAnchor(el);
          }, other ? SWITCH_MS : warm ? 0 : OPEN_MS);
        },
        onMouseLeave: leave,
        onMouseDown: close,
      }
    : {};
  const card = open && t && view ? <HoverCard anchor={anchor} t={t} v={view} instant={instant} onEnter={stay} onLeave={leave} /> : null;
  return { handlers, card, enabled };
}

function HoverCard({ anchor, t, v, instant, onEnter, onLeave }: { anchor: HTMLElement; t: ThreadView; v: ThreadSummaryView; instant: boolean; onEnter: () => void; onLeave: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState<{ top: number; left: number } | null>(null);
  useLayoutEffect(() => {
    const el = ref.current!;
    // 크기는 offset으로 잰다: 등장 효과(scale .98)가 걸린 rect로 재면 자리가 어긋난다
    const measure = () => setPlace(hoverPlace(anchor.getBoundingClientRect(), { width: el.offsetWidth, height: el.offsetHeight }, { width: innerWidth, height: innerHeight }));
    measure();
    // 펼치면 커진다: 아래가 모자라면 위로 민다
    const watch = new ResizeObserver(measure);
    watch.observe(el);
    return () => watch.disconnect();
  }, [anchor, v]);
  return createPortal(
    <div ref={ref} className={`summary-hover${instant ? " is-instant" : ""}`} role="group" aria-label={`${t.id} 작업 요약`} onMouseEnter={onEnter} onMouseLeave={onLeave} style={place ?? { visibility: "hidden", top: 0, left: 0 }} data-testid="summary-hover">
      <SummaryCard t={t} v={v} />
    </div>,
    document.body,
  );
}

/** thread 화면 머리의 「요약」 단추와 그 창(데스크톱 팝오버, 휴대폰 아래 시트) */
export function SummaryButton({ t, openRequest = 0 }: { t: ThreadView; openRequest?: number }) {
  const btn = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  // 좁은 머리 줄은 이 단추를 숨기고 「더 보기」 항목이 연다(t-1987): 그때 popover는 「더 보기」 단추 아래에 선다
  const asked = useRef(openRequest);
  useEffect(() => {
    if (asked.current === openRequest) return;
    asked.current = openRequest;
    setOpen(true);
  }, [openRequest]);
  const anchor = () => (btn.current!.getClientRects().length ? btn.current! : btn.current!.closest(".term-head")?.querySelector<HTMLElement>("[data-testid='more']") ?? btn.current!);
  const stale = summaryStale(t.summary);
  const label = stale ? "작업 요약 · 반영 안 된 지시 있음" : "작업 요약";
  return (
    <>
      <button
        ref={btn}
        type="button"
        className={`ghost small summary-btn${stale ? " is-stale" : ""}`}
        aria-expanded={open}
        aria-haspopup="dialog"
        aria-label={label}
        title={label}
        data-testid="summary-open"
        onClick={() => setOpen(!open)}
      >
        <ClipboardList aria-hidden="true" />
        <span className="summary-btn-label">요약</span>
        {stale && <span className="summary-dot" aria-hidden="true" />}
      </button>
      {open && <SummaryOverlay t={t} anchor={anchor()} onClose={() => setOpen(false)} />}
    </>
  );
}

/** thread 머리 단추와 작업 목록 메뉴가 같은 상세 보기를 연다. */
export function SummaryOverlay({ t, anchor, onClose }: { t: ThreadView; anchor: HTMLElement; onClose: () => void }) {
  const sheet = useMediaQuery(SHEET_QUERY);
  return sheet ? <SummarySheet t={t} onClose={onClose} /> : <SummaryPopover t={t} anchor={anchor} onClose={onClose} />;
}

const HeadDot = ({ t }: { t: ThreadView }) => <StateDot mark={useThreadState(threadKey(t))?.mark} />;

function Body({ t }: { t: ThreadView }) {
  const { view, error } = useSummary(t, true);
  if (error) return <p className="summary-error" role="alert">{error}</p>;
  if (!view) return <p className="summary-dim">읽는 중…</p>;
  return <SummaryDetail t={t} v={view} />;
}

function SummaryPopover({ t, anchor, onClose }: { t: ThreadView; anchor: HTMLElement; onClose: () => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState<{ top: number; left: number } | null>(null);
  // 자리는 단추 아래·폭으로만 정해진다(높이는 CSS max-height가 맡는다): 글이 늦게 와도 다시 잴 것이 없다
  useLayoutEffect(() => {
    const card = { width: ref.current!.offsetWidth, height: ref.current!.offsetHeight };
    setPlace(popoverPlace(anchor.getBoundingClientRect(), card, { width: innerWidth, height: innerHeight }));
  }, [anchor]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    const onDown = (e: MouseEvent) => {
      const target = e.target as Node;
      if (!ref.current?.contains(target) && !anchor.contains(target)) onClose();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("mousedown", onDown, true);
    window.addEventListener("resize", onClose);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("mousedown", onDown, true);
      window.removeEventListener("resize", onClose);
    };
  }, [anchor, onClose]);
  return createPortal(
    <div ref={ref} className="summary-pop" role="dialog" aria-label={`${t.id} 작업 요약`} style={place ?? { visibility: "hidden", top: 0, left: 0 }} data-testid="summary-pop">
      <div className="summary-pop-head">
        <span className="summary-pop-title">{t.title}</span>
        <HeadDot t={t} />
      </div>
      <Body t={t} />
    </div>,
    document.body,
  );
}

function SummarySheet({ t, onClose }: { t: ThreadView; onClose: () => void }) {
  const surface = useRef<HTMLDivElement>(null);
  useSheetSwipe(surface, onClose);
  // 뒤로 가기는 시트를 닫는다(그 밑 화면이 아니라)
  useSheetHistory(true, onClose);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);
  return createPortal(
    <div className="modal-scrim" onClick={(e) => e.target === e.currentTarget && onClose()}>
      <div ref={surface} className="modal row-sheet summary-sheet" role="dialog" aria-modal="true" aria-label={`${t.id} 작업 요약`} data-testid="summary-sheet">
        <span className="row-sheet-grip" aria-hidden="true" />
        <div className="summary-sheet-head">
          <span className="row-sheet-title">{t.title}</span>
          <HeadDot t={t} />
          <button type="button" className="ghost icon small" aria-label="닫기" onClick={onClose}>
            <X aria-hidden="true" />
          </button>
        </div>
        <div className="summary-sheet-scroll">
          <Body t={t} />
        </div>
      </div>
    </div>,
    document.body,
  );
}
