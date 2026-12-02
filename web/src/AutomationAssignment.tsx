import { AssignmentFields } from "./AssignmentFields";
import { action, setField, type Form } from "./automationForm";
import { moveEarlier, type Choices } from "./automationChoices";

function Candidates({ label, names, options, onChange }: {
  label: string; names: string[]; options: string[]; onChange: (names: string[]) => void;
}) {
  const available = options.filter(n => !names.includes(n));
  return <fieldset className="automation-picker"><legend>{label}</legend>
    <div className="automation-chips">{names.map((name, index) => <span className="automation-chip" key={name}>
      {index + 1}. {name}
      {index > 0 && <button type="button" className="automation-chip-btn" aria-label={name + " 앞으로"} onClick={() => onChange(moveEarlier(names, index))}>←</button>}
      <button type="button" className="automation-chip-btn" aria-label={name + " 빼기"} onClick={() => onChange(names.filter(n => n !== name))}>×</button>
    </span>)}</div>
    <select className="input" aria-label={label + " 추가"} value="" onChange={e => onChange([...names, e.target.value])}>
      <option value="" disabled>후보 추가</option>{available.map(n => <option key={n}>{n}</option>)}
    </select>
  </fieldset>;
}

export function AutomationAssignment({ form, update, choices, supported }: {
  form: Form; update: (form: Form) => void; choices: Choices | null; supported: boolean;
}) {
  const a = action(form);
  const profiles = Array.isArray(a.profiles) ? a.profiles as string[] : [];
  const machines = Array.isArray(a.machines) ? a.machines as string[] : [];
  const changeProfiles = (names: string[]) => update(setField(setField(form, "do", "profiles", names), "do", "project_profile", supported && names.length === 0 ? true : null));
  const changeMachines = (names: string[]) => update(setField(form, "do", "machines", names));
  const replaceFirst = (list: string[], value: string) => value ? [value, ...list.slice(1).filter(n => n !== value)] : [];
  const connected = choices?.owners?.filter(o => o.connected) ?? [];
  return <>
    <div className="task-props">
      <AssignmentFields owners={choices?.owners ?? null} machine={machines[0] ?? ""} profile={profiles[0] ?? ""}
        reviewProfile={String(a.review_profile ?? "")} reviewProfiles={supported ? choices?.reviewProfiles ?? new Map() : undefined}
        prefix="automation-field" allowDefault={supported} onRefresh={choices?.refresh} onChange={patch => {
          if (patch.machine !== undefined) changeMachines(replaceFirst(machines, patch.machine));
          if (patch.profile !== undefined) changeProfiles(replaceFirst(profiles, patch.profile));
          if (patch.reviewProfile !== undefined) update(setField(form, "do", "review_profile", patch.reviewProfile));
        }} />
    </div>
    <details className="automation-fold">
      <summary>추가 후보 <span>{[...profiles.slice(1), ...machines.slice(1)].join(", ")}</span></summary>
      <Candidates label="모델 후보" names={profiles} options={[...new Set(connected.filter(o => !machines.length || machines.includes(o.machine)).flatMap(o => o.profiles))]} onChange={changeProfiles} />
      <Candidates label="머신 후보" names={machines} options={connected.map(o => o.machine)} onChange={changeMachines} />
    </details>
  </>;
}
