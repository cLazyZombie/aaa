// 자동화 배정과 대상 선택에 쓰는 host 목록. 늦게 도착한 이전 조회는 현재 선택을 덮지 않는다.
import { useEffect, useState } from "react";

import { call } from "./api";
import { ignoredFailure } from "./errorDiagnostic.ts";
import type { OwnerChoice, ProfileView } from "./gen/proto";
import {
  machineChoices, profileChoices, repoNames,
  type Choices, type MachineChoice, type ProfileChoice,
} from "./automationChoices";

/** 고르기 목록. 읽는 중이면 null, 읽지 못한 칸은 빈 목록이다 */
export function useAutomationChoices(project: string, forAssignment = false): Choices | null {
  const [choices, setChoices] = useState<Choices | null>(null);
  useEffect(() => {
    let live = true;
    let sequence = 0;
    const refresh = () => {
      const ticket = ++sequence;
      void Promise.allSettled([
        call({ op: "profiles", machine: null }),
        call({ op: "assignable", project, check: null }),
        call({ op: "project_settings", project }),
        forAssignment ? call({ op: "tasks", project }) : Promise.resolve(null),
      ]).then(([p, o, s, board]) => {
        if (!live || ticket !== sequence) return;
        const host: ProfileView[] = p.status === "fulfilled" && p.value.kind === "profiles" ? p.value.profiles : [];
        const owners: OwnerChoice[] | null = o.status === "fulfilled" && o.value.kind === "assignable" ? o.value.owners : null;
        const repos = s.status === "fulfilled" && s.value.kind === "project_settings" ? repoNames(s.value.repos) : [];
        const reviewProfiles = new Map(Object.entries(board.status === "fulfilled" && board.value?.kind === "task_board" ? board.value.review_profiles ?? {} : {}));
        setChoices({ owners, reviewProfiles, refresh, profiles: profileChoices(host, owners), machines: machineChoices(owners), repos });
      }).catch(ignoredFailure("AutomationPickers.tsx:30", () => undefined));
    };
    refresh();
    return () => { live = false; };
  }, [project, forAssignment]);
  return choices;
}

/**
 * profile 칩 글: 이름 · 모델 · 생각 수준. 고르기 목록에 없는 이름은 「모델 모름」이다: host가 아는 profile(기본 profile·끊긴 머신의 profile)일 수
 * 있어 잘못이라고 단정하지 않는다. 풀지 못하는 profile은 host 검사 경고(check.warnings)가 알린다
 */
export function ProfileChipText({ chip }: { chip: ProfileChoice }) {
  return <>{chip.name}<small>{chip.known ? `${chip.model} · ${chip.effort}` : "모델 모름"}</small></>;
}

/** 여러 개 고르기: 누르면 켜고 끄는 칩. 목록에 없는 기존 값은 켜진 채 표지를 달고, 누르면 뺀다 */
export function ChipSelect({ label, options, value, onChange, testid, empty }: { label: string; options: Array<{ value: string; dim?: string }>; value: string[]; onChange: (v: string[]) => void; testid?: string; empty?: string }) {
  const known = new Set(options.map((o) => o.value));
  const all = [...options, ...[...new Set(value)].filter((v) => !known.has(v)).map((v) => ({ value: v, dim: "목록에 없음", unknown: true }))];
  const on = new Set(value);
  return <fieldset className="automation-picker" data-testid={testid}>
    <legend>{label}{empty && <small className="automation-dim">{value.length === 0 ? ` · ${empty}` : ""}</small>}</legend>
    <div className="automation-chips">
      {all.map((o) => <button key={o.value} type="button" role="checkbox" aria-checked={on.has(o.value)} className={`automation-chip is-toggle${"unknown" in o ? " is-unknown" : ""}${o.dim && !("unknown" in o) ? " is-dim" : ""}`}
        onClick={() => onChange(on.has(o.value) ? value.filter((v) => v !== o.value) : [...value, o.value])}>{o.value}{o.dim && <small>{o.dim}</small>}</button>)}
    </div>
  </fieldset>;
}

/** 하나 고르기: 빈 값(host 기본)과 목록. 목록에 없는 기존 값은 「목록에 없음」으로 남긴다 */
export function SelectOne({ label, options, value, onChange, empty, testid }: { label: string; options: string[]; value: unknown; onChange: (v: string) => void; empty: string; testid?: string }) {
  const v = typeof value === "string" ? value : "";
  return <label className="automation-field"><span>{label}</span>
    <select className="input" value={v} onChange={(e) => onChange(e.target.value)} data-testid={testid}>
      <option value="">{empty}</option>
      {options.map((o) => <option key={o} value={o}>{o}</option>)}
      {v && !options.includes(v) && <option value={v}>{v}(목록에 없음)</option>}
    </select></label>;
}

export const machineOptions = (machines: MachineChoice[]) => machines.map((m) => ({ value: m.name, dim: m.connected ? undefined : "끊김" }));
