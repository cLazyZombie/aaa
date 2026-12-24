import { ThreadStageBadge } from "./ThreadStageBadge";
// 예약의 정본은 host다. 이 파일에는 scheduler나 별도 저장을 두지 않는다. 할 일 한 목록(plan §8.393): 예약 행은 숫자·까닭 글 없이
// 보라 표지만 보이고, 기다리는 특별한 까닭(머신 연결 대기·확인 필요)과 풀면 돌아갈 자리는 여기 상세에만 보인다.
// 상세 정리(t-1097): 예약 상태는 본문 위(`QueueStatus`), 예약 확인은 상세 아래 고정 줄의 그 자리(`ReservePanel`)에 연다. 위쪽 작은 칸 안의
// 스크롤에 「이 내용으로 예약」이 가리지 않게 한다. 확인에는 맡길 글 전체를 다시 그리지 않는다(메모는 본문에 이미 있다).
import { useEffect, useRef, useState } from "react";
import { Clock, X } from "lucide-react";
import { call } from "./api";
import type { AccountView, QueueOp, QueueState, TaskBoard, TaskReservation, TaskView, ThreadStartPreview } from "./gen/proto";
import { queueWhy, unreserveHome } from "./tasksModel";
import { ThreadAutoModeCheck, setThreadAutoMode } from "./ThreadAutoMode";
import { CalmSteps, ReserveNotes, WaitStatus, type WaitActions } from "./TaskWaits";
import { waitStateWord, type TaskWaits } from "./waitsModel.ts";
const words: Record<QueueState, string> = { queued: "예약됨 · 자리 나면 시작", check: "예약 · 확인 필요", starting: "시작 중", running: "진행", finished: "resolve 완료", cancelled: "예약 풀림" };

/** 목록이 연 예약(끌어 놓기·⋯ 「자리 나면 시작 예약」): 내용 확인을 바로 열고, 예약한 뒤 그 차례(host 순번, 없으면 맨 뒤)로 옮긴다 */
export type ReserveRequest = { position: number | null };

/**
 * 확인 창 없이 지금 할 일 그대로 예약한다(함께 예약·되돌리기·그만 기다리기). `position`이 있으면 그 차례로 옮긴다.
 * `like`는 되살리거나 고치는 예약이다: 그때 승인한 내용·모델과 달라졌으면 다시 예약하지 않는다
 */
export async function reserveTask(project: string, task: TaskView, o: { after: string[]; like?: TaskReservation; position?: number }): Promise<void> {
  const name = task.short_id ?? task.title;
  const p = await call({ op: "thread_start_preview", project, from_task: name, task_block: task.block_sha256, omit_task: true });
  if (p.kind !== "thread_start_preview") throw new Error(`예상하지 못한 응답: ${p.kind}`);
  if (o.like && (p.task_block !== o.like.approved_block || p.profile !== o.like.profile || p.profile_revision !== o.like.profile_revision)) throw new Error(`「${task.title}」의 내용이나 모델이 예약할 때와 다르다. 예약을 다시 확인한다`);
  await call({ op: "task_queue", project, action: { op: "reserve", task: name, block: p.task_block, profile: p.profile, profile_revision: p.profile_revision, account: o.like?.account, after_all: o.after } });
  if (o.position !== undefined && task.id) await call({ op: "task_queue", project, action: { op: "move", task_id: task.id, position: o.position } });
}

export interface Queue {
  q: TaskReservation | undefined;
  /** 자리 차례를 기다리는 예약(queued·check) */
  pending: boolean;
  /** 「예약」·「예약 갱신」을 누를 수 있다 */
  canReserve: boolean;
  /** 열린 예약 확인(host 시작 미리보기) */
  preview: ThreadStartPreview | null;
  position: number | null;
  busy: boolean;
  error: string;
  account: string;
  accounts: AccountView[];
  setAccount: (account: string) => void;
  after: string[];
  setAfter: (after: string[]) => void;
  /** 함께 예약할 앞 할 일(예약 안 된 것, 처음은 비어 있다) */
  also: string[];
  setAlso: (also: string[]) => void;
  /** 예약 확인의 auto mode 칸(처음은 할 일의 지금 값). 예약할 때 바뀌었으면 먼저 저장한다 */
  autoMode: boolean;
  setAutoMode: (on: boolean) => void;
  inspect: () => void;
  reserve: () => void;
  close: () => void;
  cancel: () => void;
}

/** 한 task의 예약 상태와 조작. task가 없으면(새 task) 아무것도 하지 않는다 */
export function useQueue({ task, board, canEdit, afterApi, afterAllApi, accountApi, autoModeApi, request, onRequested, onUnreserved }: {
  task: TaskView | null;
  board: TaskBoard;
  canEdit: boolean;
  /** 예약 확인에서 앞 할 일을 고른다(host가 그 할 일이 완료 보관될 때까지 기다린다) */
  afterApi?: boolean;
  afterAllApi?: boolean;
  accountApi?: boolean;
  /** host가 할 일·thread별 auto mode를 안다(FRONT_API 1.201) */
  autoModeApi?: boolean;
  request?: ReserveRequest | null;
  /** 요청을 받았다: 목록이 지워 다음에 연 할 일에서 다시 열리지 않게 한다 */
  onRequested?: () => void;
  /** 예약을 풀었다(목록이 원래 자리에서 잠깐 알리고, 뒤에 기다리는 예약이 있으면 되돌리기를 보인다) */
  onUnreserved?: (t: TaskView, q: TaskReservation) => void;
}): Queue {
  const [preview, setPreview] = useState<ThreadStartPreview | null>(null);
  const [position, setPosition] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const q = task ? board.queue?.find((q) => q.task_id === task.id) : undefined;
  const pending = !!q && ["queued", "check"].includes(q.state);
  // 앞 할 일(ULID 목록, 빈 목록은 없음). 예약 내용 갱신도 지금 앞 할 일을 그대로 다시 보낸다
  const [account, setAccount] = useState("");
  const [accounts, setAccounts] = useState<AccountView[]>([]);
  const [after, setAfter] = useState<string[]>([]);
  const [also, setAlso] = useState<string[]>([]);
  const [autoMode, setMode] = useState(false);
  async function action(action: QueueOp) {
    if (busy || !task) return;
    setBusy(true); setError("");
    try {
      await call({ op: "task_queue", project: board.project, action });
      setPreview(null);
      if (action.op === "cancel" && q) onUnreserved?.(task, q);
    }
    catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }
  async function inspect(at: number | null) {
    if (!task) return;
    setPosition(at);
    setBusy(true); setError("");
    try {
      const [r, list] = await Promise.all([call({ op: "thread_start_preview", project: board.project, from_task: task.short_id ?? task.title, task_block: task.block_sha256, omit_task: true }), accountApi ? call({ op: "account_list" }) : Promise.resolve(null)]);
      if (r.kind === "thread_start_preview" && accountApi) {
        const resolved = await call({ op: "profile_resolve", name: r.profile });
        if (resolved.kind !== "profile_resolved" || list?.kind !== "accounts") throw new Error("예약 계정 목록을 읽지 못했다");
        setAccounts(list.accounts.filter((a) => a.harness === resolved.profile.harness));
        setAccount(pending ? q?.account ?? "" : "");
      }
      if (r.kind === "thread_start_preview") { setAfter(pending ? (q?.after_all ?? (q?.after ? [q.after] : [])) : []); setAlso([]); setMode(!!task.auto_mode); setPreview(r); }
    } catch (e) { setError(String(e)); } finally { setBusy(false); }
  }
  async function reserve() {
    if (busy || !task || !preview) return;
    setBusy(true); setError("");
    try {
      const p = preview;
      // 앞 할 일부터 예약한다: 여기서 막히면 이 할 일은 아직 예약하지 않았다
      for (const id of also) {
        const t = board.tasks.find((x) => x.id === id);
        if (!t || board.queue?.some((x) => x.task_id === id && ["queued", "check", "starting", "running"].includes(x.state))) continue;
        try { await reserveTask(board.project, t, { after: [] }); }
        catch (e) { throw new Error(`「${t.title}」 예약: ${e instanceof Error ? e.message : String(e)}`); }
      }
      if (autoModeApi && autoMode !== !!task.auto_mode) await setThreadAutoMode(board.project, task.short_id ?? task.title, autoMode);
      const r = await call({ op: "task_queue", project: board.project, action: { op: "reserve", task: task.short_id ?? task.title, block: p.task_block, profile: p.profile, profile_revision: p.profile_revision, ...(accountApi ? { account: account || undefined } : {}), ...(afterAllApi ? { after_all: after } : afterApi && after.length ? { after: after[0] } : {}) } });
      // 예약은 맨 뒤에 붙는다. 끌어 놓은 자리가 있으면 그 차례로 옮긴다
      const mine = r.kind === "task_queue" ? r.entries.find((e) => (task.id ? e.task_id === task.id : e.task.title === task.title) && e.state === "queued") : undefined;
      if (position !== null && mine) await call({ op: "task_queue", project: board.project, action: { op: "move", task_id: mine.task_id, position } });
      setPreview(null);
      setPosition(null);
    } catch (e) { setError(String(e)); } finally { setBusy(false); }
  }
  // 목록이 연 예약: 같은 요청은 한 번만
  const asked = useRef<ReserveRequest | null>(null);
  useEffect(() => {
    if (!request || request === asked.current || !canEdit) return;
    asked.current = request;
    onRequested?.();
    void inspect(request.position);
  }, [request, canEdit]); // eslint-disable-line react-hooks/exhaustive-deps
  return {
    q,
    pending,
    canReserve: canEdit && !!task && (!q || ["queued", "check", "cancelled", "finished"].includes(q.state)),
    preview,
    position,
    busy,
    error,
    account,
    accounts,
    setAccount,
    after,
    setAfter: (ids) => { setAfter(ids); setAlso([]); },
    also,
    setAlso,
    autoMode,
    setAutoMode: setMode,
    inspect: () => void inspect(null),
    reserve: () => void reserve(),
    close: () => { setPreview(null); setPosition(null); },
    cancel: () => q && void action({ op: "cancel", task_id: q.task_id }),
  };
}

/** 예약 상태(본문 위): 상태 글과 앞뒤 차례, 막혔으면 까닭과 단추, 모델/머신, 특별한 까닭, 풀면 돌아갈 자리 */
export function QueueStatus({ task, board, queue, waits, actions, busy = false, onPick }: { task: TaskView; board: TaskBoard; queue: Queue; waits: TaskWaits; actions?: WaitActions; busy?: boolean; onPick: (t: TaskView) => void }) {
  const { q, pending } = queue;
  if (!q) return null;
  const waiting = pending ? waits.of.get(q.task_id) : undefined;
  const stuck = !!waiting?.causes.length;
  const afterWait = q.state === "queued" && !stuck && !!waiting?.calm.length;
  // 앞 할 일을 기다리는 것은 차례로 보인다. 머신 연결 대기처럼 다른 까닭만 글로 적는다
  const why = pending && !stuck && !(q.state === "queued" && q.reason.startsWith("앞 할 일")) ? queueWhy(q) : null;
  return <section className={`task-queue-controls${pending ? " is-reserved" : ""}${waiting ? " task-wait" : ""}`} data-testid="task-queue-controls" data-state={q.state}>
    {stuck ? <WaitStatus t={task} q={q} board={board} waits={waits} waiting={waiting!} actions={actions} busy={busy || queue.busy} onPick={onPick} /> : <p className="task-queue-status" data-testid="task-queue-status">{pending && <span className={`task-reserved-dot${q.state === "check" ? " is-check" : ""}`} aria-hidden="true" />}<ThreadStageBadge stage={q.stage} /><span className="task-queue-word">{afterWait ? "예약됨 · 앞 할 일이 끝나면 저절로 시작" : words[q.state]}</span>{q.thread && ` · ${q.thread}`}</p>}
    {afterWait && <CalmSteps t={task} waits={waits} waiting={waiting!} onPick={onPick} />}
    <p className="task-queue-meta">{q.profile} {q.model} · effort {q.effort || "기본"} · 계정 {q.account ?? "자동"} · 머신 {q.machine ?? "자동"}</p>
    {pending && q.approved_block === task.block_sha256 && q.content_refreshed_ms !== undefined && <p className="task-queue-meta" data-testid="task-queue-content-refresh">내용 바뀜 (자동 갱신)</p>}
    {why && <div className="task-queue-why" role="note" data-testid="task-queue-why"><b>기다리는 까닭: {why}</b></div>}
    {pending && <p className="task-queue-home" data-testid="task-queue-home">풀면 돌아갈 자리: {unreserveHome(board, task)}</p>}
  </section>;
}

/** 예약 확인(상세 아래 고정 줄 자리): 모델·머신·저장소 한 줄, 앞 할 일, 예약·취소 */
export function ReservePanel({ task, board, afterApi, afterAllApi, accountApi, autoModeApi, queue, waits }: { task: TaskView; board: TaskBoard; afterApi?: boolean; afterAllApi?: boolean; accountApi?: boolean; autoModeApi?: boolean; queue: Queue; waits: TaskWaits }) {
  const { preview, position, busy, after, q } = queue;
  if (!preview) return null;
  const choices = board.tasks.filter((t) => t.id && t.id !== task.id && !t.done);
  const ready = !!task.repo && task.notes.length > 0;
  return <div className="task-reserve" data-testid="task-reserve-confirm">
    <div className="task-reserve-head"><Clock aria-hidden="true" /><span>{queue.pending ? "예약 내용 갱신" : "자리 나면 시작 예약"}</span>
      <button type="button" className="task-reserve-x" aria-label="예약 닫기" disabled={busy} onClick={queue.close}><X aria-hidden="true" /></button>
    </div>
    <p className="task-reserve-sum">{preview.profile}{preview.model && ` ${preview.model}`} · effort {preview.effort || "기본"} · 머신 {preview.machine ?? "자동 배정"} · {task.repo ?? "저장소 정하지 않음"}{position !== null && ` · 예약 ${position}번째 자리에`}</p>
    {accountApi && <label className="task-reserve-after"><span>계정</span>
      <select className="input" aria-label="예약 계정" value={queue.account} disabled={busy} onChange={(e) => queue.setAccount(e.target.value)}>
        <option value="">자동 선택</option>
        {queue.account && !queue.accounts.some((a) => a.name === queue.account) && <option value={queue.account}>{queue.account} · 등록 없음</option>}
        {queue.accounts.map((a) => <option key={a.name} value={a.name}>{a.name}</option>)}
      </select>
    </label>}
    {afterAllApi ? <fieldset className="task-reserve-after-many" disabled={busy} data-testid="task-reserve-after">
      <legend>앞 할 일</legend>
      {after.filter((id) => !choices.some((t) => t.id === id)).map((id) => <label key={id}>
        <input type="checkbox" checked onChange={() => queue.setAfter(after.filter((v) => v !== id))} />
        {q?.after_all_short_ids?.[q.after_all?.indexOf(id) ?? -1] ?? q?.after_short_id ?? id} · 목록에 없음
      </label>)}
      {choices.map((t) => <label key={t.id}>
        <input type="checkbox" checked={after.includes(t.id!)} onChange={(e) => queue.setAfter(e.target.checked ? [...after, t.id!] : after.filter((id) => id !== t.id))} />
        <span>{t.short_id ? `${t.short_id} · ` : ""}{t.title}</span>
        {(() => { const s = waitStateWord(waits.state(t), t); return <span className={`task-wait-word${s.need ? " is-need" : ""}`} aria-hidden="true">{s.word}</span>; })()}
      </label>)}
      {!choices.length && !after.length && <span>앞 할 일 없음</span>}
    </fieldset> : afterApi && <label className="task-reserve-after"><span>앞 할 일</span>
      <select className="input" value={after[0] ?? ""} disabled={busy} onChange={(e) => queue.setAfter(e.target.value ? [e.target.value] : [])} data-testid="task-reserve-after">
        <option value="">없음 · 자리 나면 바로 시작</option>
        {after[0] && !choices.some((t) => t.id === after[0]) && <option value={after[0]}>{q?.after_short_id ?? after[0]} · 목록에 없음</option>}
        {choices.map((t) => <option key={t.id} value={t.id!}>{t.short_id ? `${t.short_id} · ` : ""}{t.title}</option>)}
      </select>
    </label>}
    {afterAllApi && after.length > 0 && <ReserveNotes task={task} waits={waits} queue={queue} />}
    {autoModeApi && <ThreadAutoModeCheck checked={queue.autoMode} disabled={busy} onChange={queue.setAutoMode} testid="task-reserve-auto-mode" />}
    {!ready && <p className="task-reserve-need" role="alert">먼저 메모와 저장소(또는 작업 폴더)를 저장한다.</p>}
    <div className="task-detail-actions">
      <button className="btn btn-primary" type="button" disabled={busy || !ready} onClick={queue.reserve} data-testid="task-reserve-go"><Clock aria-hidden="true" />이 내용으로 예약</button>
      <button className="btn" type="button" disabled={busy} onClick={queue.close}>취소</button>
    </div>
  </div>;
}
