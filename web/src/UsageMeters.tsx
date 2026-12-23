// 목록 아래 설정 옆의 구독 사용량 막대. herdr-web-ui `src/components/UsageMeters.tsx`(aa624cb)를 옮겼다(문구 한국어).
// 구독 표시는 참고와 같은 AgentMark(herdr/AgentMark.tsx)와 PROVIDER_MARK다.
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type FocusEvent, type KeyboardEvent } from "react";
import type { AgySubscriptionUsage, UsageWindow } from "./gen/proto";
import { Icon } from "./icons";
import { AgentMark } from "./herdr/AgentMark.tsx";
import { useUsageSettings, type UsageCount, type UsageGlance } from "./settings";
import { quotaQueryStatus } from "./quotaQueryStatus";
import { quotaAge } from "./accountQuotaModel";
import { usagePlanName } from "./usagePlan";
import { usageProblemLabel, usageProblemText } from "./usageProblem";
import { AGY_LABEL } from "./settingsModel";
import {
  formatPercent,
  formatResetIn,
  glanceWindow,
  HIGH_PERCENT,
  meterPercent,
  meterText,
  orderProviders,
  PROVIDER_MARK,
  PROVIDER_NAME,
  usageEntries,
  usageName,
  type UsageEntry,
  useUsage,
  windowLabel,
} from "./usage";
import { MAX_CHIPS, pickChips, usageChipsThatFit } from "./usageFold";

function level(window: UsageWindow | null): string {
  return window !== null && window.used_percent >= HIGH_PERCENT ? " is-high" : "";
}

/** 끝난 로그인·닿지 못함은 오류다. 늦추라고 했거나 잠겼으면 마지막 숫자가 그대로다 */
function isError(usage: UsageEntry): boolean {
  return usage.problem === "expired" || usage.problem === "failed";
}

function Chip({ usage, now, count, glance }: { usage: UsageEntry; now: number; count: UsageCount; glance: UsageGlance }) {
  const window = glanceWindow(usage, glance);
  const problem = window?.problem ?? usage.problem;
  const observedAt = window?.observed_at ?? usage.checked_at;
  return (
    <span className={`usage-chip${level(window)}${problem ? " has-problem" : ""}`} data-provider={usage.id} title={`${usageProblemText({ ...usage, problem }) ?? usageName(usage)} · ${quotaAge(observedAt ? Date.parse(observedAt) : null, now)}`}>
      <AgentMark agent={PROVIDER_MARK[usage.id]} size={14} />
      <span className="usage-chip-value">{window ? formatPercent(meterPercent(window, count)) : usageProblemLabel(usage)}</span>
      <span className="usage-chip-bar" style={{ "--fill": `${window ? meterPercent(window, count) : 0}%` } as CSSProperties} />
    </span>
  );
}

function Provider({ usage, now, count }: { usage: UsageEntry; now: number; count: UsageCount }) {
  const perWindow = usage.windows.some(window => window.observed_at);
  const problem = usage.problem === "stale" && perWindow ? null : usageProblemText(usage);
  return (
    <section className="usage-provider" aria-label={usageName(usage)}>
      <header className="usage-provider-head">
        <AgentMark agent={PROVIDER_MARK[usage.id]} size={16} />
        <span className="usage-provider-name">{PROVIDER_NAME[usage.id]}</span>
        {usage.plan && <span className="usage-plan" data-testid="usage-plan">{usagePlanName(usage.plan)}</span>}
        {usage.account && (
          <span className="usage-account" title={usage.account}>
            {usage.account}
          </span>
        )}
      </header>
      {usage.checked_at && !perWindow && <p className="usage-note">{quotaAge(Date.parse(usage.checked_at), now)}</p>}
      {problem && <p className={`usage-note${isError(usage) ? " is-problem" : ""}`}>{problem}</p>}
      {quotaQueryStatus(usage.query_status) && <p className="usage-note" data-testid="usage-query-status">{quotaQueryStatus(usage.query_status)}</p>}
      {usage.session_limit === false ? <p className="usage-note" data-testid="usage-session-status">5시간 · 해당 없음</p>
        : usage.input_missing?.includes("session") ? <p className="usage-note" data-testid="usage-session-status">5시간 · 제공 안 됨</p> : null}
      {usage.windows.map((window, index) => {
        const missing = usage.input_missing?.includes(window.kind) === true;
        const history = window.kind === "session" && (usage.session_limit === false || missing || window.problem);
        const reset = formatResetIn(window.resets_at, now);
        const value = meterPercent(window, count);
        const row = (
          <div className={`usage-row${history ? " is-history" : level(window)}`} data-window={window.kind} data-problem={window.problem ?? ""}>
            <span className="usage-row-label">{windowLabel(window)}</span>
            {reset && <span className="usage-row-reset">{reset} 뒤 초기화</span>}
            <span className="usage-row-value">{history || window.problem || missing ? "마지막 " : ""}{meterText(window, count)}</span>
            <span
              className="usage-bar"
              role="meter"
              aria-label={windowLabel(window)}
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={value}
              aria-valuetext={meterText(window, count)}
            >
              {/* 0보다 조금 큰 값도 점이 아니라 막대로 보인다 */}
              <span style={{ width: value > 0 ? `max(4px, ${value}%)` : 0 }} />
            </span>
            {window.observed_at && (
              <span className="usage-row-observation">
                {quotaAge(Date.parse(window.observed_at), now)}
                {window.problem && ` · ${usageProblemLabel({ ...usage, problem: window.problem })}`}
                {missing && " · 제공 안 됨"}
                {(missing || window.problem) && quotaQueryStatus(usage.query_status) && ` · ${quotaQueryStatus(usage.query_status)}`}
              </span>
            )}
          </div>
        );
        return history ? <details key={index} className="usage-history"><summary>지난 {windowLabel(window)} 관측</summary>{row}</details> : <div key={index}>{row}</div>;
      })}
      {usage.input_missing?.filter(kind => kind !== "session" && !usage.windows.some(w => w.kind === kind)).map(kind => <p key={kind} className="usage-note" data-window={kind}>{kind === "session" ? "세션" : "주간"} · 제공 안 됨</p>)}
      {usage.windows.length === 0 && !problem && <p className="usage-note">알린 한도가 없다</p>}
    </section>
  );
}

function AgyQuota({ usage, now, count }: { usage: AgySubscriptionUsage; now: number; count: UsageCount }) {
  return (
    <section className="usage-provider" aria-label={`${AGY_LABEL} · ${usage.subscription}`}>
      <header className="usage-provider-head">
        <AgentMark agent="agy" size={16} />
        <span className="usage-provider-name">{AGY_LABEL}</span>
        <span className="usage-account">{usage.subscription}</span>
      </header>
      <p className="usage-note">{[usage.plan, usage.machine, usage.stale ? "최근 표본" : null].filter(Boolean).join(" · ")}</p>
      {usage.buckets.map(bucket => {
        const reset = formatResetIn(bucket.resets_at, now);
        const remaining = bucket.remaining_fraction === null ? null : bucket.remaining_fraction * 100;
        const value = remaining === null ? null : count === "used" ? 100 - remaining : remaining;
        const state = bucket.disabled ? "사용 안 함" : value !== null ? `${count === "used" ? "사용" : "잔량"} ${formatPercent(value)}`
          : bucket.remaining_amount !== null ? `잔량 ${bucket.remaining_amount.toLocaleString()}` : "미관측";
        const label = bucket.id
          .replace(/^gemini-argon(?=-)/, "Gemini Argon").replace(/^gemini-carbon(?=-)/, "Gemini Carbon")
          .replace(/^gemini(?=-)/, "Gemini").replace(/^3p(?=-)/, "Claude·GPT")
          .replace(/-weekly$/, " · 주간").replace(/-5h$/, " · 5시간");
        return (
          <div className="usage-row" key={bucket.id} data-window={bucket.id}>
            <span className="usage-row-label">{label}</span>
            {!bucket.disabled && reset && <span className="usage-row-reset">{reset} 뒤 초기화</span>}
            <span className="usage-row-value">{state}</span>
            {!bucket.disabled && value !== null && (
              <span className="usage-bar" role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100} aria-valuenow={value}>
                <span style={{ width: value > 0 ? `max(4px, ${value}%)` : 0 }} />
              </span>
            )}
            <span className="usage-row-observation">{bucket.observed_at ? quotaAge(Date.parse(bucket.observed_at), now) : "관측 시각 미상"}</span>
          </div>
        );
      })}
      {!usage.buckets.some(bucket => bucket.id.endsWith("-5h")) && <p className="usage-note">5시간 · 미관측</p>}
    </section>
  );
}

/**
 * host 머신에 로그인한 구독의 plan 한도를 설정 옆에: 구독마다 표시와 설정에서 고른 한도(주간·세션).
 * 누르면 모든 한도와 다시 시작하는 때를 연다.
 */
export function UsageMeters() {
  const settings = useUsageSettings();
  const { report, loading, refresh } = useUsage(settings.showUsage);
  const [open, setOpen] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const rootRef = useRef<HTMLDivElement>(null);
  const stripRef = useRef<HTMLButtonElement>(null);
  const measureRef = useRef<HTMLDivElement>(null);
  const [fit, setFit] = useState(MAX_CHIPS);

  // 설정에서 끄면 펼친 창도 닫는다(듣기와 시계도 함께)
  useEffect(() => {
    if (!settings.showUsage) setOpen(false);
  }, [settings.showUsage]);
  // 초기화까지 남은 때는 보고 사이에도 흐른다(닫혀 있어도)
  useEffect(() => {
    if (!settings.showUsage) return;
    setNow(Date.now());
    const tick = setInterval(() => setNow(Date.now()), 30_000);
    return () => clearInterval(tick);
  }, [settings.showUsage, open]);
  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: PointerEvent): void => {
      if (!rootRef.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [open]);

  // Escape와 focus는 focus가 막대 안에 있을 때만 막대 것이다
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>): void => {
    if (event.key !== "Escape" || !open) return;
    event.stopPropagation();
    setOpen(false);
    stripRef.current?.focus();
  };
  const onBlur = (event: FocusEvent<HTMLDivElement>): void => {
    if (event.relatedTarget instanceof Node && !event.currentTarget.contains(event.relatedTarget)) setOpen(false);
  };

  const count = settings.usageCount;
  // 설정에서 숨긴 계정은 줄과 펼친 창 모두에서 뺀다
  const shown = report
    ? orderProviders(usageEntries(report), settings.usageOrder).filter((usage) => !settings.usageHidden.includes(usage.key))
    : [];
  const legacy = (report?.agy ?? []).filter(usage =>
    !report?.agy_machines?.some(machine => machine.subscription === usage.subscription && machine.machine === usage.machine));
  const length = shown.length + legacy.length;
  const present = settings.showUsage && length > 0;
  const firstGemini = shown.findIndex(usage => usage.id === "agy");
  const gemini = firstGemini >= 0 ? firstGemini : legacy.length > 0 ? shown.length : -1;

  // 줄 폭과 칩 폭(숨은 줄)을 재서 들어가는 만큼만 둔다. 그리기 전에 맞춘다
  const place = useRef(() => {});
  place.current = () => {
    const row = measureRef.current;
    const width = row?.parentElement?.getBoundingClientRect().width ?? 0;
    if (!row || width === 0) return;
    const style = getComputedStyle(row);
    const widths = [...row.children].map(node => node.getBoundingClientRect().width);
    const more = widths.pop() ?? 0;
    const room = width - Number.parseFloat(style.paddingLeft) - Number.parseFloat(style.paddingRight);
    setFit(usageChipsThatFit(widths, gemini, more, Number.parseFloat(style.columnGap) || 0, room));
  };
  useLayoutEffect(() => place.current());
  // 옆 칸 폭과 글꼴이 바뀌면 다시 잰다
  useLayoutEffect(() => {
    const row = measureRef.current;
    if (!present || !row?.parentElement) return;
    const observer = new ResizeObserver(() => place.current());
    observer.observe(row.parentElement);
    observer.observe(row);
    return () => observer.disconnect();
  }, [present]);

  if (!present) return null;
  const all = [
    ...shown.map(usage => <Chip key={usage.key} usage={usage} now={now} count={count} glance={settings.usageGlance} />),
    ...legacy.map(usage => <span key={`agy:${usage.subscription}`} className="usage-chip" data-provider="agy" title={usage.subscription}>
      <AgentMark agent="agy" size={14} /><span className="usage-chip-value usage-chip-alias">{usage.subscription}</span>
    </span>),
  ];
  const chips = pickChips(length, gemini, fit).map(index => all[index]);
  const folded = length - chips.length;
  const summary = [
    ...shown.map((usage) => {
      const window = glanceWindow(usage, settings.usageGlance);
      return `${usageName(usage)} ${window ? meterText(window, count) : usageProblemLabel(usage)}${usage.problem ? ` (${usageProblemText(usage)})` : ""}`;
    }),
    ...legacy.map(usage => `${AGY_LABEL} ${usage.subscription}`),
  ].join(", ");

  return (
    <div className="usage" ref={rootRef} onKeyDown={onKeyDown} onBlur={onBlur}>
      <button
        ref={stripRef}
        type="button"
        className="usage-strip"
        data-testid="usage-strip"
        aria-expanded={open}
        aria-label={`구독 사용량: ${summary}`}
        title={summary}
        onClick={() => setOpen(!open)}
      >
        {chips}
        {folded > 0 && <span className="usage-more">+{folded}</span>}
      </button>
      <div className="usage-measure-clip" aria-hidden="true">
        <div className="usage-measure" ref={measureRef}>
          {all}
          <span className="usage-more">+{length}</span>
        </div>
      </div>
      {open && (
        <div className="usage-popover" role="dialog" aria-label="구독 사용량">
          <header className="usage-popover-head">
            <span>구독 사용량</span>
            {/* 꺼진 단추는 focus를 놓고 Escape도 함께 놓는다: 바쁨만 알린다 */}
            <button
              type="button"
              className="ghost icon small"
              aria-label="다시 읽기"
              title="다시 읽기"
              aria-busy={loading}
              onClick={() => {
                if (!loading) refresh();
              }}
            >
              <span className={loading ? "is-spinning" : undefined}>
                <Icon name="refresh" />
              </span>
            </button>
          </header>
          {shown.map((usage) => (
            <Provider key={usage.key} usage={usage} now={now} count={count} />
          ))}
          {legacy.map(usage => <AgyQuota key={usage.subscription} usage={usage} now={now} count={count} />)}
        </div>
      )}
    </div>
  );
}
