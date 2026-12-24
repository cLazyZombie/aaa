// 앞 할 일을 기다리는 예약의 화면 부품(t-3407). 목록은 줄을 늘리지 않고 삼각형과 막은 할 일 칩만 단다. 까닭 글·앞뒤 차례·단추는 상세에 둔다.
// 막힌 이슈를 이름과 상태로 보이는 것은 Linear의 Blocked by, 목록 아이콘은 GitHub 이슈 의존, 맨 처음 막힌 것만 알리는 것은 Airflow의
// upstream_failed 방식을 따른다(방식만, 코드는 없음).
import { TriangleAlert } from "lucide-react";
import type { TaskBoard, TaskReservation, TaskView } from "./gen/proto";
import { TaskModal } from "./TaskDialogs";
import type { Queue } from "./TaskQueue";
import { predecessors, waitStateWord, waitWords, type TaskWaits, type WaitCause, type Waiting } from "./waitsModel.ts";
import "./TaskWaits.css";

/** 상세·지우기 창에서 할 수 있는 일(목록이 실제 동작을 한다) */
export interface WaitActions {
  /** 예약 확인을 연다 */
  reserve: (t: TaskView) => void;
  /** 완료로 표시한다(host가 보관하고 뒤 예약이 차례에 든다) */
  finish: (t: TaskView) => void;
  /** 보류한 thread를 이어 하는 창. 그 thread를 모르면 없다 */
  resume: (t: TaskView) => (() => void) | null;
  /** 막힌 앞 할 일만 빼고 다시 예약한다 */
  release: (t: TaskView, q: TaskReservation, drop: readonly string[]) => void;
}

const say = (c: WaitCause) => waitWords(c).join("");

/** 목록 예약 줄의 표지: 삼각형(이 줄이 알린다)·점선 고리(앞에서 멈춤) */
export function WaitMark({ lead }: { lead: boolean }) {
  return lead
    ? <TriangleAlert className="task-state task-wait-stop" role="img" aria-label="예약 · 시작 못 함" />
    : <span className="task-wait-behind" role="img" aria-label="예약 · 앞에서 멈춤" title="앞에서 멈춤" />;
}

/** 막은 할 일 칩: 번호만 쓰고 이름·까닭은 title과 화면 읽기 이름에 둔다. 둘 이상이면 첫째로 가고 나머지는 +N */
export function WaitChip({ causes, onPick }: { causes: readonly WaitCause[]; onPick: (t: TaskView) => void }) {
  const [first] = causes;
  if (!first) return null;
  const words = `${first.label} ${causes.map(say).join(" · ")}`;
  return (
    <button type="button" className={`task-chip task-wait-chip${first.root ? "" : " is-gone"}`} disabled={!first.root} title={words} aria-label={words} data-testid="task-wait-chip"
      onClick={(e) => {
        e.stopPropagation();
        if (first.root) onPick(first.root);
      }}>
      {first.label}{causes.length > 1 && <span>+{causes.length - 1}</span>}
    </button>
  );
}

function Step({ t, name, word, need, me, onPick }: { t?: TaskView; name?: string; word: string; need?: boolean; me?: boolean; onPick: (t: TaskView) => void }) {
  return (
    <li className={`${need ? "is-need" : ""}${me ? " is-me" : ""}`}>
      {me || !t ? <b>{t?.title ?? name}</b> : <button type="button" className="task-wait-link" title={t.short_id ?? undefined} onClick={() => onPick(t)}>{t.title}</button>}
      <span className="task-wait-word">{word}</span>
    </li>
  );
}

type Choice = { id: string; label: string; result: string; run: () => void };
function Choices({ items, disabled }: { items: Choice[]; disabled: boolean }) {
  if (!items.length) return null;
  return (
    <div className="task-wait-choices">
      {items.map((x, i) => (
        <button key={x.id} type="button" className={`task-wait-choice${i ? "" : " is-first"}`} disabled={disabled} data-testid={`task-wait-${x.id}`} onClick={x.run}>
          <b>{x.label}</b>
          <span>{x.result}</span>
        </button>
      ))}
    </div>
  );
}

const Head = ({ children }: { children: string }) => <p className="task-queue-status task-wait-head" data-testid="task-queue-status"><TriangleAlert aria-hidden="true" /><b>{children}</b></p>;

/** 멈춘 예약의 상세: 까닭 → 맨 처음 막힌 할 일부터 이 할 일까지 → 할 수 있는 일 */
export function WaitStatus({ t, q, board, waits, waiting, actions, busy, onPick }: { t: TaskView; q: TaskReservation; board: TaskBoard; waits: TaskWaits; waiting: Waiting; actions?: WaitActions; busy: boolean; onPick: (t: TaskView) => void }) {
  const { causes } = waiting;
  const name = (id: string) => board.tasks.find((x) => x.id === id)?.title ?? id;
  const many = causes.length > 1;
  const items: Choice[] = !actions ? [] : causes.flatMap((c): Choice[] => {
    const root = c.root;
    if (!root) return [];
    const label = (one: string, word: string) => (many ? `${root.title} ${word}` : one);
    if (c.why === "unreserved") return [{ id: `reserve-${c.label}`, label: label(c.path.length > 1 ? "맨 앞 할 일 예약" : "앞 할 일 예약", "예약"), result: many ? "모두 끝나면 이 할 일이 시작" : "끝나면 이 할 일이 시작", run: () => actions.reserve(root) }];
    if (c.why === "mine" || c.why === "person") return [{ id: `finish-${c.label}`, label: label("끝냈음", "끝냈음"), result: many || c.path.length > 1 ? "보관하고 뒤 할 일이 이어짐" : "보관하고 이 할 일이 시작", run: () => actions.finish(root) }];
    if (c.why === "check" || c.why === "reservation") return [{ id: `go-${c.label}`, label: label("확인하러 가기", "확인하러 가기"), result: c.why === "check" ? "결과를 보고 끝낼지 고름" : "예약 내용을 다시 확인", run: () => onPick(root) }];
    const resume = c.why === "parked" ? actions.resume(root) : null;
    return resume ? [{ id: `resume-${c.label}`, label: label("이어 하기", "이어 하기"), result: "보류한 일을 다시 시작", run: resume }] : [];
  });
  const drop = [...new Set(causes.flatMap((c) => c.direct))];
  const kept = predecessors(q).filter((id) => !drop.includes(id));
  if (actions) items.push({ id: "release", label: "그만 기다리기", result: kept.length ? "남은 앞 할 일이 끝나면 시작" : "자리 나면 바로 시작", run: () => actions.release(t, q, drop) });
  const cycle = causes.length === 1 && causes[0]!.why === "cycle" && causes[0]!.key.split(",").includes(q.task_id) ? causes[0]! : null;
  const waitsFor = (x: TaskView) => {
    const row = board.queue?.find((r) => r.task_id === x.id);
    const after = (row ? predecessors(row) : []).filter((id) => cycle!.key.split(",").includes(id)).map(name);
    // 예약이 아닌 상위는 하위인 이 할 일이 끝나기를 기다린다
    return `「${after.length ? after.join("」·「") : t.title}」 기다림`;
  };
  // 길이 겹치면 한 번만 적는다
  const seen = new Set<number>();
  const steps = causes.flatMap((c) => c.path.map((x, i) => ({ x, i, c }))).filter(({ x }) => !seen.has(x.line) && seen.add(x.line));
  return (
    <>
      <Head>시작 못 함</Head>
      {causes.map((c) => { const [a, b, z] = waitWords(c); return <p key={c.key} className="task-wait-why" data-testid="task-queue-why">{a}<b>{b}</b>{z}</p>; })}
      <ol className="task-wait-steps" data-testid="task-queue-after">
        {cycle ? steps.map(({ x }) => <Step key={x.line} t={x} word={waitsFor(x)} need onPick={onPick} />)
          : <>
            {causes.filter((c) => !c.root).map((c) => <Step key={c.key} name={c.label} word={waitStateWord("gone").word} need onPick={onPick} />)}
            {steps.map(({ x, i, c }) => { const s = i === 0 ? c.why : waits.state(x); return <Step key={x.line} t={x} word={waitStateWord(s, x).word} need={i === 0 && !!c.root} onPick={onPick} />; })}
          </>}
        <Step t={t} word={cycle ? waitsFor(t) : "이 할 일"} need={!!cycle} me onPick={onPick} />
      </ol>
      <Choices items={items} disabled={busy} />
    </>
  );
}

/** 그냥 기다리면 되는 예약의 앞뒤 차례 */
export function CalmSteps({ t, waits, waiting, onPick }: { t: TaskView; waits: TaskWaits; waiting: Waiting; onPick: (t: TaskView) => void }) {
  if (!waiting.calm.length) return null;
  return (
    <ol className="task-wait-steps" data-testid="task-queue-after">
      {waiting.calm.map((x) => <Step key={x.line} t={x} word={waitStateWord(waits.state(x), x).word} onPick={onPick} />)}
      <Step t={t} word="이 할 일" me onPick={onPick} />
    </ol>
  );
}

/** 뒤에서 이 할 일을 기다리는 예약: 이 할 일 때문에 멈췄으면 몇 개인지와 풀 단추, 아니면 이름만 */
export function BehindStatus({ t, waits, actions, busy, onPick }: { t: TaskView; waits: TaskWaits; actions?: WaitActions; busy: boolean; onPick: (t: TaskView) => void }) {
  if (!t.id) return null;
  const stopped = waits.stopped(t.id);
  if (!stopped.length) {
    const next = waits.waiters(new Set([t.id])).map((q) => q.task);
    if (!next.length) return null;
    return <section className="task-queue-controls" data-testid="task-behind"><p className="task-wait-next">뒤에 기다리는 할 일: {next.map((x, i) => <span key={x.id}>{i > 0 && ", "}<button type="button" className="task-wait-link" onClick={() => onPick(x)}>{x.title}</button></span>)}</p></section>;
  }
  const state = waits.state(t);
  const resume = state === "parked" ? actions?.resume(t) : null;
  const items: Choice[] = !actions ? []
    : state === "unreserved" ? [{ id: "reserve-this", label: "이 할 일 예약", result: "끝나면 뒤 할 일이 차례로 시작", run: () => actions.reserve(t) }]
    : state === "mine" || state === "person" ? [{ id: "finish-this", label: "끝냈음", result: "보관하고 뒤 할 일이 시작", run: () => actions.finish(t) }]
    : resume ? [{ id: "resume-this", label: "이어 하기", result: "끝나면 뒤 할 일이 차례로 시작", run: resume }] : [];
  return (
    <section className="task-queue-controls task-wait" data-testid="task-behind">
      <p className="task-queue-status task-wait-head"><TriangleAlert aria-hidden="true" /><b>뒤에 {stopped.length}개가 멈춤</b></p>
      <ol className="task-wait-steps">
        <Step t={t} word={`이 할 일 · ${waitStateWord(state, t).word}`} need me onPick={onPick} />
        {stopped.map((x) => <Step key={x.id} t={x} word="기다림" onPick={onPick} />)}
      </ol>
      <Choices items={items} disabled={busy} />
    </section>
  );
}

/** 예약 확인에서 고른 앞 할 일 때문에 시작하지 못하면 알리고, 예약 안 된 앞 할 일을 함께 예약할지 묻는다(꺼진 채로) */
export function ReserveNotes({ task, waits, queue }: { task: TaskView; waits: TaskWaits; queue: Queue }) {
  const { causes } = waits.preview(task.id ?? "", queue.after);
  return <>
    {causes.map((c) => { const [a, b, z] = waitWords(c); return <p key={c.key} className="task-wait-note" role="status" data-testid="task-reserve-note"><TriangleAlert aria-hidden="true" /><span>{a}<b>{b}</b>{z}{queue.also.includes(c.key) ? " · 같이 예약함" : " · 이대로면 시작하지 않음"}</span></p>; })}
    {causes.filter((c) => c.why === "unreserved" && c.root).map((c) => (
      <label key={c.key} className="task-wait-also">
        <input type="checkbox" checked={queue.also.includes(c.key)} disabled={queue.busy} data-testid={`task-reserve-also-${c.label}`} onChange={(e) => queue.setAlso(e.target.checked ? [...queue.also, c.key] : queue.also.filter((x) => x !== c.key))} />
        {c.root!.title}도 같이 예약
      </label>
    ))}
  </>;
}

/** 뒤에 기다리는 예약이 있는 할 일을 지울 때: 끝낸 것인지 묻는다 */
export function FinishDialog({ waiters, busy, onFinish, onDelete, onClose }: { waiters: readonly TaskReservation[]; busy: boolean; onFinish: () => void; onDelete: () => void; onClose: () => void }) {
  return (
    <TaskModal label="뒤에 기다리는 할 일" busy={busy} onClose={onClose} testid="task-finish-dialog">
      <header className="modal-header"><h2 className="modal-title">뒤에 기다리는 할 일이 {waiters.length}개 있음</h2></header>
      <div className="modal-body">
        <ul className="task-wait-list">{waiters.map((q) => <li key={q.task_id}>{q.task.short_id} {q.task.title}</li>)}</ul>
        <Choices disabled={busy} items={[
          { id: "dialog-finish", label: "끝냈음", result: "보관하고 뒤 할 일이 시작", run: onFinish },
          { id: "dialog-delete", label: "끝내지 않고 지우기", result: "뒤 할 일은 시작 못 함으로 남음", run: onDelete },
          { id: "dialog-cancel", label: "취소", result: "그대로 둠", run: onClose },
        ]} />
      </div>
    </TaskModal>
  );
}
