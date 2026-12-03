import type { OwnerChoice } from "./gen/proto";

/** 모델 칸 고르기 값(plan §8.335): 연결된 머신의 profile. 머신을 골랐으면 그 머신의 것만이고, 지금 값이 없으면 앞에 둔다 */
function modelOptions(owners: readonly OwnerChoice[], machine: string, current: string): string[] {
  const on = owners.filter((o) => o.connected && (machine === "" || o.machine === machine));
  const names = [...new Set(on.flatMap((o) => o.profiles))];
  if (current && !names.includes(current)) names.unshift(current);
  return names;
}

/** 머신 칸 고르기 값: 모든 머신(끊긴 머신은 고를 수 없고, 지금 값이 목록에 없으면 앞에 둔다) */
function machineOptions(owners: readonly OwnerChoice[], current: string): { value: string; label: string; disabled: boolean }[] {
  const out = owners.map((o) => ({ value: o.machine, label: o.connected ? o.machine : `${o.machine}(끊김)`, disabled: !o.connected && o.machine !== current }));
  if (current && !owners.some((o) => o.machine === current)) out.unshift({ value: current, label: `${current}(모르는 머신)`, disabled: false });
  return out;
}

type Assignment = { profile: string; machine: string; reviewProfile: string };

export function AssignmentProfileField({ owners, profile, machine, disabled, onRefresh, onChange, prefix, allowDefault = true, label = "모델", currentProfile }: {
  owners: readonly OwnerChoice[] | null; profile: string; machine: string; disabled?: boolean;
  onRefresh?: () => void; onChange: (profile: string) => void; prefix: string; allowDefault?: boolean; label?: string; currentProfile?: string;
}) {
  return <label className="task-prop"><span>{label}</span>
    <select className="input" value={profile} title={allowDefault ? "자동: 시작할 때 프로젝트 기본 profile" : undefined} disabled={disabled}
      onFocus={onRefresh} onChange={e => onChange(e.target.value)} data-testid={prefix + "-profile"}>
      <option value="" disabled={!allowDefault}>{allowDefault ? "자동" : "모델 선택"}</option>
      {modelOptions(owners ?? [], machine, currentProfile ?? profile).map(p => <option key={p} value={p}>{p === currentProfile ? `${p} · 현재` : p}</option>)}
      {owners === null && <option disabled>모델 목록 읽는 중</option>}
    </select>
  </label>;
}

export function AssignmentFields({ owners, profile, machine, reviewProfile, reviewProfiles, reviewLabel = "검수 모델",
  disabled, onRefresh, onChange, prefix, allowDefault = true }: Assignment & {
  owners: readonly OwnerChoice[] | null; reviewProfiles?: ReadonlyMap<string, string>; reviewLabel?: string;
  disabled?: boolean; onRefresh?: () => void; onChange: (patch: Partial<Assignment>) => void; prefix: string; allowDefault?: boolean;
}) {
  return <>
    <AssignmentProfileField owners={owners} profile={profile} machine={machine} disabled={disabled} onRefresh={onRefresh}
      onChange={profile => onChange({ profile })} prefix={prefix} allowDefault={allowDefault} />
    <label className="task-prop"><span>머신</span>
      <select className="input" value={machine} title="자동: 시작할 때 그 저장소가 있는 머신 중 덜 붐비는 곳" disabled={disabled}
        onFocus={onRefresh} onChange={e => onChange({ machine: e.target.value })} data-testid={prefix + "-machine"}>
        <option value="">자동</option>
        {machineOptions(owners ?? [], machine).map(m => <option key={m.value} value={m.value} disabled={m.disabled}>{m.label}</option>)}
        {owners === null && <option disabled>머신 목록 읽는 중</option>}
      </select>
    </label>
    {reviewProfiles && <label className="task-prop"><span>{reviewLabel}</span>
      <select className="input" value={reviewProfile} disabled={disabled} onFocus={onRefresh}
        onChange={e => onChange({ reviewProfile: e.target.value })} data-testid={prefix + "-review-profile"}>
        <option value="">구현 모델과 같음</option>
        {modelOptions(owners ?? [], "", reviewProfile).map(p => <option key={p} disabled={p !== reviewProfile && !reviewProfiles.has(p)}>{p}</option>)}
      </select>
    </label>}
  </>;
}
