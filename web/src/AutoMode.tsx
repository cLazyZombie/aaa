import { createContext, useContext, useEffect, useState, type ReactNode } from "react";
import { Check, ChevronDown, Trash2 } from "lucide-react";
import { ConfirmDialog } from "./ConfirmDialog";
import { call } from "./api";
import type { AutoDecision, FrontResponse } from "./gen/proto";
import { reportHead, type AsksData } from "./asksModel";
import { AskMarkdown } from "./AsksView";
import { QuestionReports } from "./QuestionReports";
import { AutoModeIcon } from "./ThreadAutoMode";
import "./AutoMode.css";

type Value = {
  decisions: AutoDecision[];
  canControl: boolean;
  open: (id?: string) => void;
  review: (id: string, answer: string | null) => Promise<void>;
  /** host 원장에서 지운다(모든 기기). `all`이면 모두 */
  forget: (ids: string[], all: boolean) => Promise<void>;
};
const Context = createContext<Value | null>(null);
export const useAutoMode = () => useContext(Context);
export function AutoModeProvider({ data, put, forget, canControl, onPick, children }: {
  data: AsksData | null; put: (r: FrontResponse) => void; forget: Value["forget"]; canControl: boolean; onPick: (key: string) => void; children: ReactNode;
}) {
  const decisions = data?.autoDecisions ?? [];
  const open = (id?: string) => onPick(`a:${id ?? decisions[0]?.id ?? ""}`);
  const review = async (id: string, answer: string | null) => {
    put(await call({ op: "auto_decision_review", project: "", id, answer }));
  };
  return <Context.Provider value={{ decisions, canControl, open, review, forget }}>{children}</Context.Provider>;
}
export function recommendation(d: AutoDecision): string {
  if (!d.question.choices.some((c) => c.recommended)) return "추천 없음";
  return d.pick !== null && d.question.choices[d.pick]?.recommended ? "추천과 같음" : "추천과 다름";
}
// 대화창에는 확인하지 않은 자동 결정만 접은 한 줄로 둔다. 펼치면 줄마다 열기·확인·지우기다.
export function AutoDecisionLines() {
  const auto = useAutoMode();
  const [expanded, setExpanded] = useState(false);
  const [confirm, setConfirm] = useState<AutoDecision | null>(null);
  const [error, setError] = useState<string | null>(null);
  const rows = auto?.decisions.filter((d) => d.outcome === "answered" && !d.reviewed) ?? [];
  if (!auto || rows.length === 0) return null;
  const review = (id: string) => {
    setError(null);
    void auto.review(id, null).catch((e) => setError(e instanceof Error ? e.message : String(e)));
  };
  return <div className="auto-lines" data-testid="auto-lines" aria-label="자동 결정 기록">
    <button type="button" className="auto-lines-toggle" data-testid="auto-lines-toggle" aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
      <AutoModeIcon /><span><strong>자동으로 정함</strong> · 확인 안 함 {rows.length}</span><ChevronDown aria-hidden="true" className="auto-lines-chevron" />
    </button>
    {expanded && <div className="auto-lines-list">{rows.map((d) => <div key={d.id} className="auto-line" data-testid="auto-line" data-id={d.id}>
      <button type="button" className="auto-line-open" title={`${d.question.text} → ${d.choice}`} onClick={() => auto.open(d.id)}>
        <span>{d.question.id && <>{d.question.id} </>}{d.question.text} → <strong>{d.choice}</strong> <span className="muted">({recommendation(d)})</span></span>
      </button>
      {auto.canControl && <>
        <button type="button" className="icon-button" aria-label="확인" title="확인" data-testid="auto-line-review" onClick={() => review(d.id)}><Check aria-hidden="true" /></button>
        <button type="button" className="icon-button" aria-label="지우기" title="지우기" data-testid="auto-line-forget" onClick={() => setConfirm(d)}><Trash2 aria-hidden="true" /></button>
      </>}
    </div>)}</div>}
    {error && <p role="alert">{error}</p>}
    {confirm && <ConfirmDialog title="자동 결정 지우기" body={`「${confirm.question.text}」 자동 결정 기록을 모든 기기에서 지운다. 이미 진행한 일은 되돌리지 않는다.`}
      confirmLabel="지우기" onConfirm={() => auto.forget([confirm.id], false)} onClose={() => setConfirm(null)} />}
  </div>;
}
type ReportCopy = { state: "loading" } | { state: "ok"; text: string } | { state: "missing" };
// 결정할 때의 보고: 사본의 첫 줄·첫 단락과 전체, 그 판의 보고서(웹 보고서 포함) 열기. 사람이 답하는 질문 카드와 같은 근거다.
function AutoDecisionReport({ d }: { d: AutoDecision }) {
  const base = d.files_base;
  const [copy, setCopy] = useState<ReportCopy | null>(base ? { state: "loading" } : null);
  const [full, setFull] = useState(false);
  useEffect(() => {
    if (!base) return setCopy(null);
    let live = true;
    setCopy({ state: "loading" });
    fetch(`${base}report.md`, { credentials: "same-origin" })
      .then((res) => (res.ok ? res.text() : Promise.reject(new Error(`report.md ${res.status}`))))
      .then((text) => { if (live) setCopy({ state: "ok", text }); }, () => { if (live) setCopy({ state: "missing" }); });
    return () => { live = false; };
  }, [base]);
  if (!base && !d.report_id) return null;
  const head = copy?.state === "ok" ? reportHead(copy.text) : null;
  return <div className="auto-report" data-testid="auto-decision-report">
    <h4 className="auto-report-label">그때 보고{d.report_id && <> · {d.report_id}</>}</h4>
    {copy?.state === "loading" && <p className="muted" role="status">보고 사본을 읽고 있다…</p>}
    {copy?.state === "missing" && <p className="muted">그때 보고 사본이 없다</p>}
    {head && <div className="auto-report-head" data-testid="auto-decision-report-head">
      <AskMarkdown className="auto-report-line" base={base}>{head.line}</AskMarkdown>
      {head.lead && <AskMarkdown base={base}>{head.lead}</AskMarkdown>}
    </div>}
    <div className="auto-report-tools">
      <QuestionReports items={[d.question]} reportId={d.report_id} base={base} />
      {copy?.state === "ok" && <button type="button" className="ghost small" aria-expanded={full} data-testid="auto-decision-report-toggle" onClick={() => setFull(!full)}>
        {full ? "그때 보고 접기" : "그때 보고 보기"}
      </button>}
    </div>
    {full && copy?.state === "ok" && <div className="ask-report" data-testid="auto-decision-report-full"><AskMarkdown base={base}>{copy.text}</AskMarkdown></div>}
  </div>;
}
export function AutoDecisionCard({ decision: d, onThread }: { decision: AutoDecision; onThread?: (id: string) => void }) {
  const auto = useAutoMode();
  const [editing, setEditing] = useState(false);
  const [answer, setAnswer] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirm, setConfirm] = useState(false);
  const submit = async (value: string | null) => {
    setBusy(true); setError(null);
    try { await auto?.review(d.id, value); setEditing(false); }
    catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); }
  };
  return <section className="prompt-card ask-card auto-card" data-testid="auto-decision-card">
    <div className="auto-card-head"><span className="auto-decision-label"><AutoModeIcon /> 자동 결정</span><span>{new Date(d.at_ms).toLocaleString("ko-KR")} · {d.decided_by}</span></div>
    {onThread ? <button type="button" className="linkish auto-card-where" data-testid="auto-decision-thread" onClick={() => onThread(d.subject)} title="thread 열기">{d.subject}{d.title && <> · {d.title}</>}</button>
      : <p className="auto-card-where">{d.subject}{d.title && <> · {d.title}</>}</p>}
    <h3>{d.question.id} {d.question.text}{d.review && <>{" "}<span className="prompt-card-tag" data-testid="auto-decision-default-review">기본 검수 카드</span></>}</h3>
    {d.question.body && <AskMarkdown base={d.files_base}>{d.question.body}</AskMarkdown>}
    {d.question.choices.length > 0 && <div className="auto-choices">{d.question.choices.map((c, n) => <div key={n} className={n === d.pick ? "is-chosen" : ""}>
      <span>{c.letter ?? String.fromCharCode(65 + n)}</span><span>{c.label}{c.description && <small>{c.description}</small>}{c.body && <AskMarkdown base={d.files_base}>{c.body}</AskMarkdown>}</span>
      {c.recommended && <span className="badge">추천</span>}{n === d.pick && <strong>coordinator가 고름</strong>}
    </div>)}</div>}
    {d.question.after && <AskMarkdown base={d.files_base}>{d.question.after}</AskMarkdown>}
    {d.pick === null && <div className="auto-answer" data-testid="auto-decision-answer"><strong>고른 답</strong> — {d.choice}</div>}
    <div className="auto-reason"><strong>까닭</strong> — {d.reason}</div>
    <p className="muted">진행함: {d.outcome === "pending" ? "답 전달 여부 확인 필요 · 자동 재전송 안 함" : d.outcome === "failed" ? "답 전달 실패" : d.action} · {d.reversible === null ? "되돌릴 수 있는지 coordinator 확인 필요" : d.reversible ? "되돌릴 수 있음" : "되돌릴 수 없음"}</p>
    <AutoDecisionReport d={d} />
    {d.error && <p role="alert">{d.error}</p>}
    {d.reconsideration && <p>다시 정한 답: {d.reconsideration} · coordinator에 전달함</p>}
    {auto?.canControl && <div className="auto-card-actions">
      <button className="btn btn-primary" disabled={busy || d.reviewed} onClick={() => void submit(null)}>{d.reviewed ? "확인함" : "괜찮음"}</button>
      <button className="btn" disabled={busy} onClick={() => setEditing(!editing)}>다른 답으로 다시 정하기</button>
      <button className="ghost small ask-forget" data-testid="auto-decision-forget" disabled={busy} onClick={() => setConfirm(true)}><Trash2 aria-hidden="true" /> 지우기</button>
    </div>}
    {confirm && auto && <ConfirmDialog title="자동 결정 지우기" body={`「${d.question.text}」 자동 결정 기록과 보존한 원문·그림을 모든 기기에서 지운다. 이미 진행한 일은 되돌리지 않는다.`}
      confirmLabel="지우기" onConfirm={() => auto.forget([d.id], false)} onClose={() => setConfirm(false)} />}
    {editing && <form className="auto-reconsider" onSubmit={(e) => { e.preventDefault(); void submit(answer.trim()); }}>
      <p>이미 진행한 작업은 자동으로 되돌리지 않는다.</p>
      <label>새 답<textarea value={answer} onChange={(e) => setAnswer(e.target.value)} required maxLength={16384} /></label>
      <button className="btn btn-primary" disabled={busy || !answer.trim()}>새 답 보내기</button>
    </form>}
    {error && <p role="alert">{error}</p>}
  </section>;
}
