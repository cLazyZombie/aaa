// 할 일·thread별 auto mode(FRONT_API 1.201, t-2583).
// on이면 일반 질문은 스스로 정하거나 coordinator가 자동 답하고, `[병합 준비됨]` 뒤 묻지 않고 착지 창을 준다.
// 값은 할 일이 있으면 할 일 하나가 정본이고(할 일 없는 worker thread는 thread 단독), 기본 off, 프로젝트 기본값은 없다.
import "./ThreadStageBadge.css";
import "./ThreadAutoMode.css";

import { useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { call, me } from "./api";
import { apiAtLeast } from "./automationModel";
import { ignoredFailure } from "./errorDiagnostic.ts";
import { Toggle } from "./herdr/SettingsControls";
import { Icon } from "./icons";
import type { DeviceRole, ThreadView } from "./gen/proto";

/** 새 thread auto mode 아이콘(q-6448 1A 끝까지 직진: 이중 화살표 + 착지선) */
export function AutoModeIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <path d="M2.4 6.6 8.8 12 2.4 17.4Z" fill="currentColor" stroke="currentColor" strokeWidth="1.4" />
      <path d="M10.4 6.6 16.8 12 10.4 17.4Z" fill="currentColor" stroke="currentColor" strokeWidth="1.4" />
      <line x1="20.6" y1="6" x2="20.6" y2="18" strokeWidth="2.5" />
    </svg>
  );
}

/** host가 할 일·thread별 auto mode를 안다(FRONT_API 1.201) */
export const canThreadAutoMode = (frontApi: string | null | undefined): boolean => apiAtLeast(frontApi, 1, 201);

let knownFrontApi: string | null = null;
let frontApiOnce: Promise<string | null> | null = null;

/** 이 thread 머리줄에서 auto mode를 켜고 끌 수 있다: 사람이 맡긴 열린 Worker, 조작 기기, 그 값을 아는 host */
export function useThreadAutoModeSwitchable(t: ThreadView, role: DeviceRole): boolean {
  const [frontApi, setFrontApi] = useState<string | null>(knownFrontApi);
  useEffect(() => {
    let live = true;
    frontApiOnce ??= me().then((m) => (knownFrontApi = m?.front_api ?? null));
    frontApiOnce.then((v) => live && setFrontApi(v), ignoredFailure("ThreadAutoMode.tsx:me", () => {
      frontApiOnce = null;
    }));
    return () => {
      live = false;
    };
  }, []);
  return role !== "reader" && canThreadAutoMode(frontApi) && t.role === "worker" && !t.automation && t.status !== "resolved";
}

/** 할 일(`d-0001`·제목) 또는 thread(`t-0001`)의 auto mode를 정한다. 값이 같으면 host가 그대로 둔다 */
export async function setThreadAutoMode(project: string, target: string, on: boolean): Promise<void> {
  const r = await call({ op: "thread_auto_mode_set", project, target, on });
  if (r.kind !== "thread_auto_mode") throw new Error(`예상하지 못한 응답: ${r.kind}`);
}

/** 목록·제목 앞 표지: on일 때만 */
export function ThreadAutoModeBadge({ on }: { on?: boolean | null }) {
  if (!on) return null;
  return (
    <span className="thread-stage is-auto-mode" data-testid="auto-mode-badge" title="auto mode: 일반 질문 자동 판단 · 병합 준비되면 묻지 않고 착지 창">
      <AutoModeIcon className="auto-mode-badge-icon" />
      auto mode
    </span>
  );
}

/** 「작업」 목록 줄의 아이콘 표지: 단계 표지 옆, 상태 말 앞. on일 때만 */
export function ThreadAutoModeMark({ on }: { on?: boolean | null }) {
  if (!on) return null;
  return (
    <span className="auto-mode-mark" role="img" aria-label="auto mode" data-testid="auto-mode-mark" title="auto mode: 일반 질문 자동 판단 · 병합 준비되면 묻지 않고 착지 창">
      <AutoModeIcon />
    </span>
  );
}

/** 바로 저장하는 값. 실패하면 원래 값으로 돌리고 까닭을 onError로 알린다 */
function useThreadAutoModeValue(project: string, target: string, on: boolean, onError: (message: string | null) => void) {
  const [value, setValue] = useState(on);
  const [busy, setBusy] = useState(false);
  useEffect(() => setValue(on), [on]);
  const change = (next: boolean) => {
    if (busy) return;
    setValue(next);
    setBusy(true);
    onError(null);
    setThreadAutoMode(project, target, next).then(
      () => setBusy(false),
      (e: unknown) => {
        setValue(!next);
        setBusy(false);
        onError(e instanceof Error ? e.message : String(e));
      },
    );
  };
  return { value, busy, change };
}

/** thread 화면 맨 윗줄: 넓은 화면은 아이콘+글자+스위치, 휴대폰·좁은 머리줄은 아이콘 단추(켜면 청록 바탕) */
export function ThreadAutoModeHeadSwitch({ project, target, on, compact, onError, toggleRequest = 0 }: { project: string; target: string; on: boolean; compact: boolean; onError: (message: string | null) => void; toggleRequest?: number }) {
  const { value, busy, change } = useThreadAutoModeValue(project, target, on, onError);
  const asked = useRef(toggleRequest);
  useEffect(() => {
    if (asked.current === toggleRequest) return;
    asked.current = toggleRequest;
    change(!value);
  });
  if (compact) {
    return (
      <button
        type="button"
        className="ghost small auto-mode-head-btn"
        role="switch"
        aria-checked={value}
        aria-label="auto mode"
        title="auto mode"
        disabled={busy}
        data-testid="thread-auto-mode-switch"
        data-on={value ? "true" : "false"}
        onClick={() => change(!value)}
      >
        <AutoModeIcon />
      </button>
    );
  }
  return (
    <span className="auto-mode-switch auto-mode-head" data-testid="thread-auto-mode-switch" data-on={value ? "true" : "false"} data-busy={busy ? "true" : "false"}>
      <AutoModeIcon className="auto-mode-head-icon" />
      <span className="auto-mode-label">auto mode</span>
      <Toggle checked={value} label="auto mode" disabled={busy} onChange={change} />
    </span>
  );
}

/** 머리줄 폭이 700px 이하다 */
function useNarrowHead(ref: RefObject<HTMLElement | null>, on: boolean): boolean {
  const [narrow, setNarrow] = useState(false);
  useLayoutEffect(() => {
    const head = on ? ref.current?.closest<HTMLElement>(".term-head") : null;
    if (!head) return;
    const check = () => setNarrow(head.getBoundingClientRect().width <= 700);
    check();
    const ro = new ResizeObserver(check);
    ro.observe(head);
    return () => ro.disconnect();
  }, [ref, on]);
  return narrow;
}

/** thread pane 머리줄: 제목 줄 상태 표시 왼쪽. 켜고 끌 수 없는 기기·thread는 켜졌을 때만 표지 */
export function PaneAutoMode({ t, role, toggleRequest }: { t: ThreadView; role: DeviceRole; toggleRequest?: number }) {
  const switchable = useThreadAutoModeSwitchable(t, role);
  const [error, setError] = useState<string | null>(null);
  const ref = useRef<HTMLSpanElement>(null);
  const shown = switchable || !!t.auto_mode;
  const narrow = useNarrowHead(ref, shown);
  if (!shown) return null;
  return (
    <span className="pane-auto-mode" ref={ref} data-narrow={narrow ? "" : undefined}>
      {!switchable ? (
        narrow ? <ThreadAutoModeMark on /> : <ThreadAutoModeBadge on />
      ) : (
        <ThreadAutoModeHeadSwitch project={t.project} target={t.id} on={!!t.auto_mode} compact={narrow} onError={setError} toggleRequest={toggleRequest} />
      )}
      {error && (
        <span className="banner err pane-auto-mode-error" role="alert">
          {error}
          <button type="button" className="ghost icon small" onClick={() => setError(null)} aria-label="닫기">
            <Icon name="close" />
          </button>
        </span>
      )}
    </span>
  );
}

/** 좁은 머리 줄의 「더 보기」 항목: 켜고 끌 수 없으면 켜졌을 때만 상태로 보인다(누를 수 없다) */
export function AutoModeMenuItem({ t, role, onToggle }: { t: ThreadView; role: DeviceRole; onToggle: () => void }) {
  const switchable = useThreadAutoModeSwitchable(t, role);
  if (!switchable && !t.auto_mode) return null;
  return (
    <button role="menuitemcheckbox" aria-checked={!!t.auto_mode} disabled={!switchable} data-testid="auto-mode-item" onClick={onToggle}>
      <AutoModeIcon className="i" />
      <span className="more-label">auto mode</span>
    </button>
  );
}

/** 바로 저장하는 스위치(할 일 상세). 실패하면 원래 값으로 돌리고 까닭을 보인다 */
export function ThreadAutoModeSwitch({ project, target, on, disabled, testid = "thread-auto-mode-switch" }: { project: string; target: string; on: boolean; disabled?: boolean; testid?: string }) {
  const [error, setError] = useState<string | null>(null);
  const { value, busy, change } = useThreadAutoModeValue(project, target, on, setError);
  return (
    <span className="auto-mode-switch" data-testid={testid} data-on={value ? "true" : "false"} data-busy={busy ? "true" : "false"}>
      <span className="auto-mode-label">auto mode</span>
      <Toggle checked={value} label="auto mode" disabled={disabled || busy} onChange={change} />
      {error && <span className="auto-mode-error" role="alert">{error}</span>}
    </span>
  );
}

/** 확인창의 체크 칸(바로 시작·예약): 고른 값은 확인할 때 저장한다 */
export function ThreadAutoModeCheck({ checked, disabled, onChange, testid }: { checked: boolean; disabled?: boolean; onChange: (on: boolean) => void; testid: string }) {
  return (
    <label className="auto-mode-check">
      <input type="checkbox" checked={checked} disabled={disabled} onChange={(e) => onChange(e.target.checked)} data-testid={testid} />
      <AutoModeIcon className="auto-mode-check-icon" />
      <span>auto mode</span>
    </label>
  );
}
