import { ignoredFailure } from "./errorDiagnostic.ts";
// 자동화 만들기·고치기(관리 GUI W2, plan §8.342). 폼과 TOML 고급 편집이 한 초안을 함께 쓴다: 폼을 고치면 host가 바뀐 칸만
// 원문에 합쳐 돌려주고(`automation_validate`), TOML을 고치면 host가 읽은 값으로 폼을 다시 그린다. 저장은 본 판(sha256)일 때만
// 쓰고, 다르면 host가 `conflict`로 거부한다: 그때 지금 파일과 내 초안의 차이를 보이고 사람이 고른다(자동 병합 없음).
// 틀은 설정 화면과 같은 본문 AutomationPage(t-0628 3A: 떠 있는 창이 아니라 본문에서 고친다), 검토 절은 계획 §2.2 「사건마다 새 thread」.
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { ApiError, call } from "./api";
import { AutomationPage } from "./AutomationDetail";
import { Markdown } from "./Markdown";
import { ChipSelect, SelectOne, useAutomationChoices } from "./AutomationPickers";
import { AutomationAssignment } from "./AutomationAssignment";
import { Clock, Filter, Play, Server } from "lucide-react";
import { flowOf, hostScheduleTime, type Choices } from "./automationChoices";
import type { AutomationCheck, AutomationDoc } from "./gen/proto";
import {
  actionKind, actionKinds, action as actionOf, bodyOf, CI_EVENTS, condition as conditionOf, conditionKind, conditionKinds, GIT_EVENTS, lineDiff,
  listText, newForm, parseList, parsePercent, setAction, setCondition, setField, validName, type ActionKind, type ConditionKind, type Form,
} from "./automationForm";

type Mode = "form" | "toml" | "review";
function pendingApproval(check: AutomationCheck | null) {
  const r = check?.review;
  if (r?.start_approved === false) return r.approval_changes?.[0] || "시작 범위 승인 필요";
  if (r?.command && !r.command_approved) return r.command_approval_reason || "명령·실행 머신 승인 필요";
  return null;
}
type Conflict = { reason: string; latest: AutomationDoc | null; mine: string; mineBody: string | null };

function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return <label className="automation-field"><span>{label}</span>{children}{hint && <small className="automation-dim">{hint}</small>}</label>;
}
function Text({ label, value, onChange, hint, placeholder, testid, mono }: { label: string; value: unknown; onChange: (v: string) => void; hint?: string; placeholder?: string; testid?: string; mono?: boolean }) {
  return <Field label={label} hint={hint}><input className={`input${mono ? " automation-mono" : ""}`} value={typeof value === "string" || typeof value === "number" ? String(value) : ""} placeholder={placeholder} onChange={(e) => onChange(e.target.value)} data-testid={testid} spellCheck={false} /></Field>;
}
function List({ label, value, onChange, hint, testid }: { label: string; value: unknown; onChange: (v: string[]) => void; hint?: string; testid?: string }) {
  // 쓰는 중의 쉼표·빈칸을 지우지 않게 글을 따로 쥔다. 밖에서 값이 바뀌면(TOML에서 고침) 그 값으로 다시 쓴다
  const [draft, setDraft] = useState(listText(value));
  const outside = listText(value);
  useEffect(() => { setDraft((d) => (parseList(d).join(", ") === outside ? d : outside)); }, [outside]);
  return <Text label={label} hint={hint ?? "쉼표로 나눈다"} value={draft} testid={testid} onChange={(v) => { setDraft(v); onChange(parseList(v)); }} />;
}
function Checks({ label, options, value, onChange }: { label: string; options: string[]; value: unknown; onChange: (v: string[]) => void }) {
  const on = new Set(Array.isArray(value) ? (value as string[]) : []);
  return <fieldset className="automation-checks"><legend>{label}</legend>{options.map((o) => <label key={o}><input type="checkbox" checked={on.has(o)} onChange={(e) => onChange(options.filter((x) => (x === o ? e.target.checked : on.has(x))))} />{o}</label>)}</fieldset>;
}
function Toggle({ label, value, onChange }: { label: string; value: unknown; onChange: (v: boolean) => void }) {
  return <label className="automation-toggle"><input type="checkbox" checked={value === true} onChange={(e) => onChange(e.target.checked)} />{label}</label>;
}

const strings = (v: unknown): string[] => (Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : []);
/** 고르기 목록을 읽는 동안: 글 칸을 잠깐 보였다 바꾸면 쓰던 글·focus를 잃는다 */
const Loading = ({ label }: { label: string }) => <Field label={label}><span className="automation-dim" role="status">읽는 중…</span></Field>;
/** 머신 하나: host가 아는 머신에서 고른다. 목록을 못 읽으면 글 칸 */
function Machine({ label, value, onChange, empty, choices }: { label: string; value: unknown; onChange: (v: string) => void; empty: string; choices: Choices | null }) {
  return !choices ? <Loading label={label} /> : choices.machines.length ? <SelectOne label={label} options={choices.machines.map((m) => m.name)} value={value} onChange={onChange} empty={empty} />
    : <Text label={label} value={value} onChange={onChange} placeholder={`비우면 ${empty}`} />;
}
/** 저장소 하나: project.toml 저장소 이름에서 고른다. 목록을 못 읽으면 글 칸 */
function Repo({ value, onChange, empty, choices, testid }: { value: unknown; onChange: (v: string) => void; empty: string; choices: Choices | null; testid?: string }) {
  return !choices ? <Loading label="저장소" /> : choices.repos.length ? <SelectOne label="저장소" options={choices.repos} value={value} onChange={onChange} empty={empty} testid={testid} />
    : <Text label="저장소" value={value} onChange={onChange} placeholder={empty === "고른다" ? undefined : `비우면 ${empty}`} testid={testid} />;
}

function Timing({ form, update, preview }: { form: Form; update: (f: Form) => void; preview?: [number, number] }) {
  const c = conditionOf(form);
  const daily = typeof c.daily === "string";
  const span = /^(\d*)([smhd])$/.exec(String(c.every ?? ""));
  const set = (key: string, value: unknown) => update(setField(form, "on", key, value));
  return <>
    <div className="automation-grid">
      <Field label="반복"><select aria-label="반복" className="input" value={daily ? "daily" : "every"} onChange={e => {
        const next = e.target.value;
        update(setField(setField(form, "on", daily ? "daily" : "every", null), "on", next, next === "daily" ? "09:00" : "10m"));
      }}><option value="daily">매일</option><option value="every">간격마다</option></select></Field>
      {daily ? <Field label="시각"><input type={/^\d{2}:\d{2}$/.test(String(c.daily)) || !c.daily ? "time" : "text"} className="input" value={String(c.daily)} onChange={e => set("daily", e.target.value)} data-testid="automation-form-daily" /></Field>
        : span ? <div className="automation-interval"><Field label="간격"><input className="input" type="number" min="1" step="1" value={span[1]} data-testid="automation-form-every" onChange={e => set("every", e.target.value + span[2])} /></Field>
          <Field label="단위"><select className="input" value={span[2]} onChange={e => set("every", span[1] + e.target.value)}>
            {span[2] === "s" && <option value="s">초</option>}<option value="m">분</option><option value="h">시간</option><option value="d">일</option>
          </select></Field></div> : <Text label="간격" value={c.every} onChange={v => set("every", v)} testid="automation-form-every" />}
    </div>
    <p className="automation-next" role="status"><Clock aria-hidden="true" />다음 예정 <strong>{form.enabled === false ? "꺼짐" : hostScheduleTime(preview) ?? "—"}</strong></p>
  </>;
}

function ConditionFields({ form, update, choices }: { form: Form; update: (f: Form) => void; choices: Choices | null }) {
  const kind = conditionKind(form);
  const c = conditionOf(form);
  const set = (key: string, value: unknown) => update(setField(form, "on", key, value));
  switch (kind) {
    case "schedule": case "command": return <>
      <Toggle label="명령 출력이 바뀔 때" value={kind === "command"} onChange={v => update(setCondition(form, v ? "command" : "schedule"))} />
      {kind === "command" && <><Text label="조회 명령" value={c.command} onChange={v => set("command", v)} mono testid="automation-form-command" />
        <Machine label="조회 머신" value={c.machine} onChange={v => set("machine", v)} empty="host 머신" choices={choices} /></>}
      <Text label="열린 일반 thread 최소 개수" value={c.min_open_threads} onChange={v => set("min_open_threads", v === "" ? null : Number(v))} placeholder="제한 없음" testid="automation-form-min-open-threads" />
      <Field label="놓친 차례"><select className="input" value={c.catch_up === "skip" ? "skip" : "once"} onChange={e => set("catch_up", e.target.value)}><option value="once">한 번으로 모아 돈다</option><option value="skip">기록하고 넘긴다</option></select></Field>
    </>;
    case "thread": return <>
      <List label="사건" value={c.events} onChange={(v) => set("events", v)} hint="예: thread_failed, thread_reported, git_pushed" testid="automation-form-events" />
      {!choices ? <Loading label="저장소" /> : choices.repos.length ? <ChipSelect label="저장소" options={choices.repos.map((r) => ({ value: r }))} value={strings(c.repos)} onChange={(v) => set("repos", v)} empty="모든 저장소" testid="automation-form-repos" />
        : <List label="저장소" value={c.repos} onChange={(v) => set("repos", v)} hint="비우면 모든 저장소" />}
      <Toggle label="다른 자동화가 띄운 thread의 사건도 받는다" value={c.include_automation} onChange={(v) => set("include_automation", v || null)} />
    </>;
    case "ci": case "git": return <>
      <Repo value={c.repo} onChange={(v) => set("repo", v)} empty="고른다" choices={choices} testid="automation-form-repo" />
      <List label="branch" value={c.branches} onChange={(v) => set("branches", v)} />
      {kind === "ci" && <List label="workflow" value={c.workflows} onChange={(v) => set("workflows", v)} hint="비우면 모든 workflow" />}
      <Checks label="사건" options={kind === "ci" ? CI_EVENTS : GIT_EVENTS} value={c.events} onChange={(v) => set("events", v)} />
      <Machine label="조회 머신" value={c.machine} onChange={(v) => set("machine", v)} empty="저장소가 있는 머신" choices={choices} />
    </>;
    default: return <p role="alert">이 조건은 폼으로 고치지 못한다. TOML에서 고친다.</p>;
  }
}

function ActionFields({ form, update, choices }: { form: Form; update: (f: Form) => void; choices: Choices | null }) {
  const kind = actionKind(form);
  const a = actionOf(form);
  const set = (key: string, value: unknown) => update(setField(form, "do", key, value));
  switch (kind) {
    case "command": return <><Text label="실행 명령" value={a.command} onChange={(v) => set("command", v)} mono testid="automation-action-command" /><Machine label="실행 머신" value={a.machine} onChange={(v) => set("machine", v)} empty="host 머신" choices={choices} /></>;
    case "inbox": return <Toggle label="휴대폰에도 알린다(앱 안 알림)" value={a.notify} onChange={(v) => set("notify", v)} />;
    case "message": return <Text label="받는 thread" value={a.thread} onChange={(v) => set("thread", v)} placeholder="owner 또는 t-0123" testid="automation-form-thread" />;
    case "start": return <>
      <Text label="thread 제목" value={a.title} onChange={(v) => set("title", v)} hint="{date}·{machine}·{repo}·{repo_path}를 채운다" testid="automation-form-start-title" />
      {a.repos !== "design" && <Field label="열린 thread"><select className="input" value={a.reuse === "open" ? "open" : "new"} onChange={(e) => update(e.target.value === "open" ? setField(form, "do", "reuse", "open") : setField(setField(setField(form, "do", "reuse", "new"), "do", "memory", null), "do", "close_idle", null))}><option value="new">사건마다 새 thread</option><option value="open">같은 규칙의 열린 thread에 이어 보낸다</option></select></Field>}
      {a.reuse === "open" && <>
        <Toggle label="규칙 기억(memory) 쓰기" value={a.memory} onChange={(v) => set("memory", v)} />
        <Text label="조용하면 끝내기" value={a.close_idle} onChange={(v) => set("close_idle", v)} placeholder="예: 30m" />
      </>}
      <Toggle label="사건 thread의 보고를 붙인다" value={a.reports} onChange={(v) => set("reports", v)} />
    </>;
    case "deploy": return null;
    default: return <p role="alert">이 동작은 폼으로 고치지 못한다. TOML에서 고친다.</p>;
  }
}

function Assignment({ form, update, choices, supported }: { form: Form; update: (f: Form) => void; choices: Choices | null; supported: boolean }) {
  const a = actionOf(form);
  const set = (key: string, value: unknown) => update(setField(form, "do", key, value));
  return <section className="automation-section"><h3><Server />배정</h3>
      <Toggle label="기획 폴더가 있는 저장소마다 thread 하나" value={a.repos === "design"} onChange={(v) => update(v ? setField(setField(setField(form, "do", "repo", null), "do", "reuse", "new"), "do", "repos", "design") : setField(form, "do", "repos", null))} />
      {a.repos !== "design" && <Repo value={a.repo} onChange={(v) => set("repo", v)} empty="작업 폴더(저장소 없음)" choices={choices} />}
    <AutomationAssignment form={form} update={update} choices={choices} supported={supported} />
  </section>;
}

function Limits({ form, update }: { form: Form; update: (f: Form) => void }) {
  const l = form.limits ?? {};
  const set = (key: string, value: unknown) => update(setField(form, "limits", key, value));
  const percent = (key: string) => (v: string) => { const n = parsePercent(v); if (n !== "bad") set(key, n); };
  const number = (key: string) => (v: string) => { const n = Number(v); set(key, v.trim() === "" || !Number.isFinite(n) ? null : Math.max(0, Math.floor(n))); };
  return <div className="automation-grid">
    <Text label="5시간 창 남은 % 아래면 쉼" value={l.usage_session_below} onChange={percent("usage_session_below")} testid="automation-form-usage-session" />
    <Text label="주간 남은 % 아래면 쉼" value={l.usage_week_below} onChange={percent("usage_week_below")} testid="automation-form-usage-week" />
    <Text label="입력 묶는 시간" value={l.batch} onChange={(v) => set("batch", v)} placeholder="없음" />
    <Text label="실행 사이 최소 간격" value={l.min_gap} onChange={(v) => set("min_gap", v)} placeholder="없음" />
    {actionKind(form) === "start" && <Text label="자동화 thread 동시 상한" value={l.max_running} onChange={number("max_running")} placeholder="1" />}
    <Text label="하루 상한" value={l.max_per_day} onChange={number("max_per_day")} placeholder="없음" />
    {actionKind(form) === "deploy" && <Text label="새 커밋 수" value={l.min_commits} onChange={number("min_commits")} placeholder="1" />}
  </div>;
}

function Review({ check, form }: { check: AutomationCheck | null; form: Form }) {
  const r = check?.review;
  if (!r) return <p className="automation-dim">{check?.errors.length ? "오류를 고치면 검토를 보인다." : "검사 중…"}</p>;
  const l = form.limits ?? {};
  const usage = [l.usage_session_below != null && `5시간 창 ${l.usage_session_below}%`, l.usage_week_below != null && `주간 ${l.usage_week_below}%`].filter(Boolean);
  const start = actionKind(form) === "start";
  return <dl className="automation-facts" data-testid="automation-review">
    <div><dt>저장하면</dt><dd>{r.enabled ? "켜진 채 저장한다. 저장만으로는 돌지 않고 다음 일정·사건부터 돈다" : "꺼진 채 저장한다"}</dd></div>
    <div><dt>조건 → 동작</dt><dd>{r.trigger} → {r.action}</dd></div>
    {start && <div><dt>지금 설정이면</dt><dd data-testid="automation-review-start">{r.start_threads === "auto" ? "바로 시작(safety start_threads = auto)" : "제안만 남긴다(safety start_threads = propose)"}</dd></div>}
    {start && <div><dt>자동 시작 범위</dt><dd>{r.start_approved ? "승인한 범위 안" : "승인 필요: 저장한 뒤 「승인 검토」에서 승인해야 시작한다"}{r.start_scope && <pre className="automation-scope">{r.start_scope}</pre>}</dd></div>}
    {r.command && <div><dt>명령</dt><dd><code>{r.command}</code> · {r.machine ?? "host 머신"} · {!r.commands_allowed ? "safety routine_commands 꺼짐" : r.command_approved ? "승인됨" : "승인 필요(저장한 뒤 「명령 승인 검토」)"}</dd></div>}
    <div><dt>사용량 문턱</dt><dd>{usage.length ? `${usage.join("·")} 아래면 쉼` : "없음"}</dd></div>
    {check!.warnings.map((w) => <div key={w}><dt>주의</dt><dd role="note">{w}</dd></div>)}
  </dl>;
}

function DiffBlock({ from, to, testid }: { from: string; to: string; testid?: string }) {
  return <pre className="automation-diff" data-testid={testid}>{lineDiff(from, to).map((d, i) => <span key={i} className={`is-${d.kind}`}>{d.kind === "add" ? "+ " : d.kind === "del" ? "− " : "  "}{d.text}{"\n"}</span>)}</pre>;
}
function ConflictPanel({ conflict, onReopen, onOverwrite }: { conflict: Conflict; onReopen: () => void; onOverwrite: (() => void) | null }) {
  const latest = conflict.latest;
  // 본문 파일이 바뀐 충돌은 본문 차이도 보인다
  const bodyChanged = !!latest?.body_file && conflict.mineBody !== null && (latest.body ?? "") !== conflict.mineBody;
  return <section className="automation-conflict" role="alert" data-testid="automation-conflict">
    <p><strong>그사이 바뀜</strong> · {conflict.reason}</p>
    {latest ? <>
      <p className="automation-dim">− 내 초안에만 있는 줄 · + 지금 파일에만 있는 줄</p>
      <DiffBlock from={conflict.mine} to={latest.text} testid="automation-conflict-diff" />
      {bodyChanged && <><p className="automation-dim">본문 · {latest.body_file}</p><DiffBlock from={conflict.mineBody ?? ""} to={latest.body ?? ""} testid="automation-conflict-body-diff" /></>}
      <div className="automation-actions">
        <button type="button" className="btn" onClick={onReopen}>지금 파일로 다시 열기(내 초안 버림)</button>
        {onOverwrite && <button type="button" className="btn btn-danger" onClick={onOverwrite}>차이를 봤다 · 내 초안으로 저장</button>}
      </div>
    </> : <p>이 자동화는 지워졌다. 되살리려면 목록의 「지운 자동화」에서 되살린다.</p>}
  </section>;
}

export function AutomationEditor({ canV2 = false, assignmentApi = false, project, name: openName, onClose, onSaved }: {
  canV2?: boolean;
  assignmentApi?: boolean;
  project: string;
  /** 없으면 새 자동화 */
  name?: string;
  onClose: () => void;
  onSaved: (doc: AutomationDoc) => Promise<void>;
}) {
  const creating = !openName;
  const choices = useAutomationChoices(project, assignmentApi);
  const [name, setName] = useState(openName ?? "");
  const nameInput = useRef<HTMLInputElement>(null);
  const [mode, setMode] = useState<Mode>("form");
  const [text, setText] = useState("");
  const [form, setForm] = useState<Form>(creating ? newForm() : {});
  const [base, setBase] = useState<{ sha: string | null; bodySha: string | null; bodyFile: string | null }>({ sha: null, bodySha: null, bodyFile: null });
  const [body, setBody] = useState<string | null>(null);
  const [check, setCheck] = useState<AutomationCheck | null>(null);
  const [preview, setPreview] = useState(false);
  // 새 초안도 첫 host 검사가 끝난 뒤 연다. 잠깐 보인 입력칸을 load가 제거하면
  // focus와 실제 글 입력 사이에 대상이 사라져 이름 입력을 잃을 수 있다.
  const [loading, setLoading] = useState(true);
  const [readOnlyReason, setReadOnlyReason] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [conflict, setConflict] = useState<Conflict | null>(null);
  // 검사 차례: 고칠 때마다·다시 읽을 때마다 올린다. 늦게 온 검사 응답은 그 뒤 고침을 덮지 않는다
  const ticket = useRef(0);
  const draft = useRef({ text, form, body, mode });
  draft.current = { text, form, body, mode };
  // 아직 검사하지 않은 고침이 어느 쪽(폼·TOML)에서 왔는가. 탭을 바꾸거나 저장하기 전에 먼저 검사한다
  const pending = useRef<"form" | "toml" | null>(null);
  const last = useRef<"form" | "toml">("form");
  const timer = useRef<number | null>(null);
  const [flushing, setFlushing] = useState(false);
  const checkName = creating ? (validName(name) ? name : "new") : openName!;

  useLayoutEffect(() => {
    if (!creating || loading) return;
    const element = nameInput.current;
    const view = element?.ownerDocument.defaultView;
    if (!element || !view) return;
    // 부모 갱신이 root capture와 bubble 사이에 commit해도 새 이름을 지킨다.
    // 대화·직접 답·계정 별칭과 같은 경계이며 기존 onChange도 유지한다.
    const input = (event: Event) => { if (event.target === element) setName(element.value.trim()); };
    view.addEventListener("input", input, true);
    return () => view.removeEventListener("input", input, true);
  }, [creating, loading]);

  /** host 검사. 폼에서 온 것이면 합친 원문을, TOML에서 온 것이면 읽은 폼을 받는다 */
  const validate = useCallback(async (from: "form" | "toml"): Promise<{ text: string; check: AutomationCheck } | null> => {
    const mine = ticket.current;
    const { text: t, form: f, body: b } = draft.current;
    const r = await call({ op: "automation_validate", project, name: checkName, text: t, ...(from === "form" ? { form: f } : {}), ...(b !== null ? { body: b } : {}) });
    if (r.kind !== "automation_checked") throw new Error("검사 응답이 아니다");
    if (mine !== ticket.current) return null;
    setCheck(r.check);
    if (from === "form") setText(r.text);
    else if (r.check.form) setForm(r.check.form as Form);
    return { text: r.text, check: r.check };
  }, [project, checkName]);

  const load = useCallback(async () => {
    ++ticket.current;
    pending.current = null;
    if (timer.current !== null) { window.clearTimeout(timer.current); timer.current = null; }
    setLoading(true);
    try {
      if (creating) { await validate("form"); return; }
      const r = await call({ op: "automation_read", project, name: openName! });
      if (r.kind !== "automation_doc") throw new Error("자동화 응답이 아니다");
      const d = r.doc;
      setText(d.text); setCheck(d.check); setBody(d.body_file ? d.body ?? "" : null);
      if (d.check.form) setForm(d.check.form as Form);
      setBase({ sha: d.sha256, bodySha: d.body_sha256 ?? null, bodyFile: d.body_file ?? null });
      if (d.web_read_only_reason) setReadOnlyReason(d.web_read_only_reason);
      else if (d.legacy) setError("이전 형식(.md)은 웹에서 고치지 않는다. 목록 머리의 「새 형식으로 바꾸기」를 먼저 한다");
      else if (!d.check.form) setMode("toml");
      setConflict(null);
    } catch (e) { setError(String(e instanceof Error ? e.message : e)); }
    finally { setLoading(false); }
  }, [creating, openName, project, validate]);
  useEffect(() => { void load(); }, []); // eslint-disable-line react-hooks/exhaustive-deps

  /** 기다리던 고침을 지금 검사한다(없으면 마지막 쪽으로 다시 검사). 그사이 더 고쳤으면 null이다 */
  const flush = useCallback(async () => {
    if (timer.current !== null) { window.clearTimeout(timer.current); timer.current = null; }
    const from = pending.current ?? last.current;
    const mine = ticket.current;
    const r = await validate(from);
    if (r && mine === ticket.current) pending.current = null;
    return r;
  }, [validate]);
  // 고친 뒤 잠시 멈추면 host가 검사한다(키마다 부르지 않는다)
  const edited = (from: "form" | "toml") => {
    ++ticket.current;
    // 다른 쪽 고침이 아직 검사 전이면 그쪽 글을 덮지 않게 탭 전환에서 먼저 검사했다(아래 switchMode)
    setCheck(null);
    pending.current = from;
    last.current = from;
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => { timer.current = null; flush().catch((e) => setError(String(e instanceof Error ? e.message : e))); }, 350);
  };
  useEffect(() => () => { if (timer.current !== null) window.clearTimeout(timer.current); }, []);
  const updateForm = (f: Form) => { setForm(f); edited("form"); };
  const updateText = (t: string) => { setText(t); edited("toml"); };
  const updateBody = (b: string) => {
    if (bodyOf(form).file) { setBody(b); edited(mode === "toml" ? "toml" : "form"); }
    else updateForm(setField(form, "do", "text", b));
  };
  /** 탭 바꾸기: 다른 쪽 고침을 먼저 검사해 폼과 TOML이 같은 초안을 보게 한다 */
  const switchMode = async (m: Mode) => {
    if (pending.current) {
      setFlushing(true);
      try { if (!(await flush())) return; }
      catch (e) { setError(String(e instanceof Error ? e.message : e)); return; }
      finally { setFlushing(false); }
    }
    setMode(m);
  };

  const save = async (over?: { sha: string; bodySha: string | null }) => {
    setBusy(true); setError(null);
    try {
      const checked = await flush();
      if (!checked) { setError("저장하는 동안 초안이 바뀌었다. 다시 누른다"); return; }
      if (checked.check.errors.length) { setMode((m) => (m === "review" ? "form" : m)); return; }
      const file = bodyOf(form).file;
      const sendBody = file !== null && body !== null;
      const r = await call({
        op: "automation_save", project, name: creating ? name : openName!, text: checked.text,
        ...((over?.sha ?? base.sha) ? { expected_sha256: (over?.sha ?? base.sha)! } : {}),
        ...(sendBody ? { body: body!, ...((over ? over.bodySha : file === base.bodyFile ? base.bodySha : null) ? { body_expected_sha256: (over ? over.bodySha : base.bodySha)! } : {}) } : {}),
      });
      if (r.kind !== "automation_doc") throw new Error("저장 응답이 아니다");
      // 저장한 뒤 갈 곳(그 규칙 설정)은 부르는 쪽이 정한다
      await onSaved(r.doc);
    } catch (e) {
      if (e instanceof ApiError && (e.body.code === "conflict" || e.body.code === "not_found") && !creating) {
        const latest = await call({ op: "automation_read", project, name: openName! }).then((r) => (r.kind === "automation_doc" ? r.doc : null)).catch(ignoredFailure("AutomationEditor.tsx:288", () => null));
        setConflict({ reason: e.body.message, latest, mine: draft.current.text, mineBody: draft.current.body });
      } else setError(e instanceof Error ? e.message : String(e));
    } finally { setBusy(false); }
  };

  const errors = check?.errors ?? [];
  const legacy = !!error && error.startsWith("이전 형식");
  const body_ = bodyOf(form);
  const bodyText = body_.file ? body ?? "" : body_.inline ?? "";
  const flow = flowOf(form);
  const ck = conditionKind(form);
  const timing = ck === "schedule" || ck === "command";
  const approval = pendingApproval(check);
  const ready = !loading && !legacy && !readOnlyReason && (!creating || validName(name));
  const title = creating ? "새 자동화" : `${(form.title as string) || openName} 고치기`;
  return <AutomationPage title={title} subtitle={`${project} · automations/${creating ? name || "…" : openName}.toml`} onClose={onClose} busy={busy} testid="automation-editor"
    footer={<>
      {approval && <span className="automation-save-reason">{approval}</span>}
      <button type="button" className="btn" onClick={onClose} disabled={busy}>닫기</button>
      <button type="button" className="btn btn-primary" data-testid="automation-save" disabled={!ready || busy || !!conflict} onClick={() => void save()}>{busy ? "저장 중…" : approval ? "저장 후 승인 검토" : "저장"}</button>
    </>}>
    {error && <p role="alert">{error}</p>}
    {readOnlyReason && <p role="status">{readOnlyReason}</p>}
    {conflict && <ConflictPanel conflict={conflict} onReopen={() => void load()} onOverwrite={conflict.latest && !conflict.latest.legacy && !conflict.latest.web_read_only_reason ? () => {
      // 본 지금 판(규칙과, 같은 본문 파일이면 그 본문)을 기대 판으로 삼아 내 초안을 쓴다
      const latest = conflict.latest!;
      const over = { sha: latest.sha256, bodySha: latest.body_file && latest.body_file === bodyOf(form).file ? latest.body_sha256 ?? null : null };
      setConflict(null);
      setBase((b) => ({ ...b, sha: over.sha, bodySha: over.bodySha, bodyFile: latest.body_file ?? b.bodyFile }));
      void save(over);
    } : null} />}
    {loading ? <p role="status">읽는 중…</p> : !legacy && !readOnlyReason && <>
      {creating && <Field label="이름(파일 이름)" hint="영문 소문자·숫자·-·_"><input ref={nameInput} className="input" value={name} onChange={(e) => setName(e.target.value.trim())} data-testid="automation-form-name" spellCheck={false} aria-invalid={name !== "" && !validName(name)} /></Field>}
      <div className="automation-tabs" role="tablist">
        {(["form", "toml", "review"] as Mode[]).map((m) => <button key={m} type="button" role="tab" aria-selected={mode === m} data-testid={`automation-tab-${m}`} disabled={flushing || (m === "form" && !check?.form && !creating && mode === "toml" && errors.length > 0)} onClick={() => void switchMode(m)}>{m === "form" ? "설정" : m === "toml" ? "TOML" : "검토"}</button>)}
      </div>
      <fieldset className="automation-draft" disabled={busy || flushing}>
      {errors.length > 0 && <ul className="automation-errors" role="alert" data-testid="automation-errors">{errors.map((e) => <li key={e}>{e}</li>)}</ul>}
      {mode === "form" && <div className="automation-layout"><div className="automation-sections">
        <section className="automation-section" aria-label="일반">
          <Text label="제목" value={form.title} onChange={(v) => updateForm({ ...form, title: v })} testid="automation-form-title" />
          <Toggle label="켜기" value={form.enabled !== false} onChange={(v) => updateForm({ ...form, enabled: v })} />
        </section>
        <section className="automation-section"><h3><Clock />트리거</h3>
          <div className="automation-tabs" aria-label="트리거"><button type="button" aria-pressed={timing} onClick={() => !timing && updateForm(setCondition(form, "schedule"))}>일정</button><button type="button" aria-pressed={!timing} onClick={() => timing && updateForm(setCondition(form, "ci"))}>이벤트</button></div>
          {timing ? <Timing form={form} update={updateForm} preview={check?.next_schedule} /> : <Field label="사건 출처"><select className="input" data-testid="automation-form-condition" value={ck ?? ""} onChange={e => updateForm(setCondition(form, e.target.value as ConditionKind))}>{conditionKinds.filter(c => c.kind !== "schedule" && c.kind !== "command").map(c => <option key={c.kind} value={c.kind}>{c.label}</option>)}</select></Field>}
          {!timing && <p className="automation-next" role="status"><Clock aria-hidden="true" />다음 예정 <strong>{form.enabled === false ? "꺼짐" : "사건 대기"}</strong></p>}
        </section>
        {timing ? <details className="automation-fold" key={ck === "command" ? "observe" : "schedule"} open={ck === "command" || !!conditionOf(form).min_open_threads || undefined}>
          <summary>조건 <span>{ck === "command" ? "명령 출력 변화" : conditionOf(form).min_open_threads ? "열린 thread 수" : "제한 없음"}</span></summary>
          <ConditionFields form={form} update={updateForm} choices={choices} />
        </details> : <section className="automation-section"><h3><Filter />조건</h3><ConditionFields form={form} update={updateForm} choices={choices} /></section>}
        <section className="automation-section" aria-label="동작">
          <h3><Play />동작</h3>
          <Field label="실행할 동작"><select className="input" data-testid="automation-form-action" value={actionKind(form) ?? ""} onChange={e => {
            const kind = e.target.value as ActionKind;
            const next = setAction(form, kind);
            updateForm(kind === "start" && assignmentApi ? setField(next, "do", "project_profile", true) : next);
          }}>{actionKinds.filter(a => a.kind !== "command" || canV2).map(a => <option key={a.kind} value={a.kind}>{a.label}</option>)}</select></Field>
          <ActionFields form={form} update={updateForm} choices={choices} />
          {actionKind(form) !== "deploy" && actionKind(form) !== "command" && <div className="automation-body">
            <div className="automation-tools"><span>본문{body_.file ? ` · ${body_.file}` : ""} (Markdown)</span><button type="button" className="btn btn-ghost" aria-pressed={preview} onClick={() => setPreview((p) => !p)}>{preview ? "고치기" : "미리보기"}</button></div>
            {preview ? <div className="automation-preview" data-testid="automation-body-preview"><Markdown>{bodyText || "(비었다)"}</Markdown></div>
              : <textarea className="input automation-textarea" value={bodyText} onChange={(e) => updateBody(e.target.value)} aria-label="본문" data-testid="automation-form-body" spellCheck={false} />}
          </div>}
        </section>
        {actionKind(form) === "start" && <Assignment form={form} update={updateForm} choices={choices} supported={assignmentApi} />}
        <details className="automation-fold"><summary>실행 한도</summary><Limits form={form} update={updateForm} /></details>
        </div><aside className="automation-section automation-summary-side"><h3>설정 요약</h3>
          {flow && <dl className="automation-facts">{[["트리거", flow.when.title], ["조건", timing ? [ck === "command" && "명령 출력 변화", conditionOf(form).min_open_threads != null && `열린 thread ${conditionOf(form).min_open_threads}개 이상`].filter(Boolean).join(" · ") || "제한 없음" : flow.when.rows.map(row => row.chips?.join(", ") || row.empty).filter(Boolean).join(" · ")], ["동작", flow.what.title],...flow.where.rows.map(r => [r.label,r.chips?.join(", ") || r.empty])].map(([k,v]) => <div key={k}><dt>{k}</dt><dd>{v}</dd></div>)}</dl>}
          {approval && <div className="automation-callout is-notice"><h4>저장 후 승인 검토</h4><p>{approval}</p></div>}
        </aside></div>}
      {mode === "toml" && <section className="automation-section" aria-label="TOML">
        <textarea className="input automation-textarea automation-mono" value={text} onChange={(e) => updateText(e.target.value)} aria-label="TOML 원문" data-testid="automation-toml" spellCheck={false} rows={18} />
      </section>}
      {mode === "review" && <section className="automation-section" aria-label="검토"><Review check={check} form={form} /></section>}
      </fieldset>
    </>}
  </AutomationPage>;
}
