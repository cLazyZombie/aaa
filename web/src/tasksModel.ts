import { isVideoFile, videoProblem } from "./videoUpload.ts";
import { logIgnoredFailure } from "./errorDiagnostic.ts";
// 할 일 화면의 순수 규칙(할 일 보기 T1, plan §8.306): 행 상태, 거르기·검색, 활동 막대 배지, 하위 task 깊이. 편집(T2, §8.311)은
// 화면 동작 → host 동작(TaskOp). thread 연결(T3, §8.316)은 확인 필요 상태, coordinator에게 맡기는
// 글, 맡길 수 있는 task, 잇기·풀기 동작, 자동 정리 알림.
// host `tasks`(TaskBoard)는 TASKS.md를 그대로 읽은 것이고, 여기서는 판단하지 않고 보이는 차례와 표지만 정한다.
import type { TaskAnchor, TaskBoard, TaskLogEntry, TaskOp, TaskReservation, TaskView, ThreadGroup, ThreadStartPreview } from "./gen/proto";

/** 행 상태(`data-task-state`): 형식 어긋남 ▲ > 확인 필요 ⚠(이어진 thread가 끝났는데 완료로 판정하지 못함, host `attention`) >
 * 완료 ✓(보관 전 명시 체크) > 진행 중 ◉(열린 thread와 이어짐) > 보류 ⏸(이어진 thread를 보류했다, plan §8.426) > 대기 ○ */
export type TaskState = "problem" | "check" | "run" | "parked" | "wait" | "done";

/** 거르기 칩: 전체·내 일(me)·미할당·대기·진행 중·예약(자리 나면 시작, 한 목록 §8.393)·보류·확인 필요 */
export type TaskFilter = "all" | "mine" | "unassigned" | "waiting" | "running" | "reserved" | "parked" | "check";

export const TASK_FILTERS: readonly { id: TaskFilter; label: string }[] = [
  { id: "all", label: "전체" },
  { id: "mine", label: "내 일" },
  { id: "unassigned", label: "미할당" },
  { id: "waiting", label: "대기" },
  { id: "running", label: "진행 중" },
  { id: "reserved", label: "예약" },
  { id: "parked", label: "보류" },
  { id: "check", label: "확인 필요" },
];

export const TASK_STATE_LABEL: Record<TaskState, string> = { problem: "형식 어긋남", check: "확인 필요", run: "진행 중", parked: "보류", wait: "대기", done: "완료" };

/** thread id → 묶음(App이 가진 thread 목록). 없으면 모르는 thread다 */
export type ThreadGroups = ReadonlyMap<string, ThreadGroup>;

export function taskState(t: TaskView, groups: ThreadGroups): TaskState {
  if (t.problems.length > 0) return "problem";
  if (t.attention) return "check";
  if (t.done) return "done";
  const g = t.thread ? groups.get(t.thread) : undefined;
  if (g === "parked") return "parked";
  return g !== undefined && g !== "resolved" ? "run" : "wait";
}

/** 미할당: 비움·`agent`(tasks.rs `Owner::Unassigned`). 형식 어긋남으로 owner를 읽지 못한 task는 미할당으로 세지 않는다 */
export function unassigned(t: TaskView): boolean {
  return (t.owner === null || t.owner === "agent") && !t.problems.some((p) => p.startsWith("owner 칸이 owner 꼴이 아님"));
}

/**
 * 담당 칩 글: 미할당·나·사람 이름. agent에게 맡긴 task는 없음이다(모델·머신 칩이 따로 보인다, `agentParts`). 형식 어긋남으로 owner를
 * 읽지 못한 task도 없음이다
 */
export function ownerLabel(t: TaskView, agents: readonly string[] = []): string | null {
  if (t.owner === "me") return "나";
  if (unassigned(t)) return "미할당";
  return agentParts(t, agents) ? null : t.owner;
}

/** agent에게 맡긴 task의 모델·머신 칸(plan §8.335, 빈 칸은 null). agent 일이 아니면(미할당·나·사람) null */
export interface AgentParts {
  profile: string | null;
  machine: string | null;
}

/**
 * owner → 모델·머신 칸. host가 나눠 준 값(FRONT_API 1.75 `TaskView.profile`·`machine`)을 쓰고, 옛 host(칸이 없다)면 `모델@머신` 글을
 * 나눈다(맨 이름은 맡길 수 있는 profile 목록에 있을 때만 모델, `ownerKindOf`)
 */
export function agentParts(t: Pick<TaskView, "owner" | "profile" | "machine">, agents: readonly string[] = []): AgentParts | null {
  if (t.profile != null || t.machine != null) return { profile: t.profile ?? null, machine: t.machine ?? null };
  if (t.profile === null && t.machine === null) return null;
  if (ownerKindOf(t.owner, agents) !== "agent") return null;
  const o = t.owner ?? "";
  const at = o.indexOf("@");
  return at < 0 ? { profile: o, machine: null } : { profile: at > 0 ? o.slice(0, at) : null, machine: o.slice(at + 1) || null };
}

/** 모델·머신 칸 → owner 글(host `tasks::agent_owner`): `모델@머신`·`모델`·`@머신`, 둘 다 비면 빈 글(미할당) */
export function agentOwner(profile: string, machine: string): string {
  const p = profile.trim();
  const m = machine.trim();
  return m ? `${p}@${m}` : p;
}

const has = (needle: string, text: string | null | undefined) => (text ?? "").toLowerCase().includes(needle);

/** 전체 외 칩은 서로 겹치지 않는다. 실행 상태·예약을 먼저 보고, 시작 전 일만 담당에 따라 나눈다. */
/** `carried`: 상위 thread가 함께 맡았거나 예약에서 시작 중이라 제 thread 없이도 진행 중이다 */
export function taskCategory(t: TaskView, groups: ThreadGroups, reserved = false, carried = false): Exclude<TaskFilter, "all"> {
  // 예약 확인 필요도 예약 칩에서 내용·차례를 함께 다룬다(기존 예약 UX).
  if (reserved) return "reserved";
  const state = taskState(t, groups);
  if (state === "problem" || state === "check" || state === "done") return "check";
  if (state === "run" || carried) return "running";
  if (state === "parked") return "parked";
  if (t.owner === "me") return "mine";
  return unassigned(t) ? "unassigned" : "waiting";
}

/** 검색(제목·메모·owner)과 거르기 칩에 맞나 */
export function taskMatches(t: TaskView, filter: TaskFilter, query: string, groups: ThreadGroups, reserved = false, carried = false): boolean {
  if (filter !== "all" && taskCategory(t, groups, reserved, carried) !== filter) return false;
  const needle = query.trim().toLowerCase();
  if (needle === "") return true;
  return has(needle, t.short_id) || has(needle, t.title) || has(needle, t.owner) || t.notes.some((n) => has(needle, n));
}

/**
 * 활동 막대 「할 일」 배지(t-0469 §3.1): 사람이 볼 task 수. 확인 필요·형식 어긋남과, 이 기기가 할 일 화면에서 아직 보지 못한 `me`
 * task다. 진행 중·대기는 세지 않는다. `seenMine`이 없으면(이 기기가 처음 읽는다) 새 me task를 세지 않는다
 */
export function taskBadge(board: TaskBoard | null, seenMine: ReadonlySet<string> | null = null): number {
  if (!board) return 0;
  return board.tasks.filter((t) => t.problems.length > 0 || t.attention || (seenMine !== null && t.owner === "me" && !seenMine.has(mineKey(t)))).length;
}

/** 활동 막대 할 일 단추의 파란 배지(t-2965 1B): 아직 시작하지 않은 예약 수. 할 일 화면 맨 위 예약 목록(`pendingQueue`)과 같은 기준이다 */
export function reservedTasks(board: TaskBoard | null): number {
  return pendingQueue(board).length;
}

/** 본 me task를 가리키는 열쇠(제목은 파일 안에서 하나다) */
export function mineKey(t: TaskView): string {
  return t.title.toLowerCase();
}

/** 이 판의 me task 열쇠(할 일 화면을 열면 모두 본 것이 된다) */
export function mineKeys(board: TaskBoard): string[] {
  return board.tasks.filter((t) => t.owner === "me").map(mineKey);
}

/** 하위 task 깊이(상위 task 차례를 따라 올라간다). 없는 상위는 거기서 멈춘다 */
export function taskDepth(t: TaskView, byLine: ReadonlyMap<number, TaskView>): number {
  let depth = 0;
  let up = t.parent;
  const seen = new Set<number>();
  while (up !== null && !seen.has(up)) {
    seen.add(up);
    const p = byLine.get(up);
    if (!p) break;
    depth += 1;
    up = p.parent;
  }
  return depth;
}

// ───────────── 한 목록(plan §8.393, t-0611) ─────────────
// 「## 목록」 머리로 나누지 않고 파일 차례 그대로 한 목록이다(옛 파일의 `##`는 그대로 읽고 쓴다). 맨 위에 host 예약 차례대로 예약을,
// 그 밑에 일반 할 일을 둔다. 예약 차례의 정본은 host 예약 기록이다(t-0564): 화면은 차례를 들고 있지 않고 `board.queue`를 그대로 따른다.

/** 아직 시작하지 않은 예약(자리 대기·확인 필요), 예약 차례대로. 시작한(시작 중·진행) 예약은 원래 자리에 진행 중으로 보인다(1A) */
export function pendingQueue(board: TaskBoard | null): TaskReservation[] {
  return (board?.queue ?? []).filter((q) => q.state === "queued" || q.state === "check").sort((a, b) => a.position - b.position);
}

/** 예약을 기다리게 하는 특별한 까닭(머신 연결 대기·확인 필요 등). 그냥 자리 대기면 없음: 행에는 쓰지 않고 상세에만 보인다 */
export function queueWhy(q: TaskReservation): string | null {
  return q.state === "check" || q.reason !== "자리 대기" ? q.reason : null;
}

/** 저장소 거르기 값: 저장소 이름·`작업 폴더`, 정하지 않은 task는 빈 글 */
export function repoKey(t: Pick<TaskView, "repo">): string {
  return t.repo ?? "";
}

/** 저장소 거르기 고르기(전체 다음): project.toml 차례의 저장소, 작업 폴더, 목록에만 있는 이름, 정하지 않음. task 수를 함께 */
export function repoChoices(board: TaskBoard | null): { key: string; label: string; n: number }[] {
  if (!board) return [];
  const tasks = [...board.tasks, ...pendingQueue(board).filter((q) => !board.tasks.some((t) => t.id === q.task_id)).map((q) => q.task)];
  const count = (k: string) => tasks.filter((t) => repoKey(t) === k).length;
  const keys = [...(board.repos ?? [])];
  for (const k of [REPO_DIR, ...tasks.map(repoKey).filter((k) => k !== "")]) if (!keys.includes(k) && (k === REPO_DIR ? count(k) > 0 : true)) keys.push(k);
  const out = keys.map((k) => ({ key: k, label: k, n: count(k) }));
  if (count("") > 0) out.push({ key: "", label: "정하지 않음", n: count("") });
  return out;
}

/** 한 목록의 행. `active`는 맨 위 작업 중(열린 thread·시작한 예약, 파일 차례), `reserved`는 그 밑 예약(차례대로), `under`는 작업 중·예약한
 * 상위를 따라 올라온 하위(2A), `gap`은 저장소로 거를 때 사이에 숨은 예약, `task`는 일반 할 일(파일 차례). `heir`는 하위를 함께 맡은
 * 상위의 열린 thread다(하위 자신은 thread가 없고 끝나지 않았을 때만) */
export type TaskListRow =
  | { kind: "active"; key: string; t: TaskView; crumb: TaskView | null }
  | { kind: "reserved"; key: string; t: TaskView; q: TaskReservation; crumb: TaskView | null; missing: boolean }
  | { kind: "under"; key: string; t: TaskView; depth: number; heir: string | null }
  | { kind: "gap"; key: string; n: number; repos: string[] }
  | { kind: "task"; key: string; t: TaskView; depth: number; reservedKids: number; heir: string | null };

/**
 * 하위를 함께 맡은 상위 thread: 하위가 형식 어긋남·확인 필요·완료·자기 열린 thread 없이 대기면, 가장 가까운 진행 중 조상의 thread.
 * 하위에 따로 이어진 열린 thread가 있으면 그것이 먼저다(null)
 */
export function heirThread(t: TaskView, byLine: ReadonlyMap<number, TaskView>, groups: ThreadGroups): string | null {
  if (taskState(t, groups) !== "wait") return null;
  const seen = new Set<number>();
  for (let up = t.parent; up !== null && !seen.has(up); up = byLine.get(up)?.parent ?? null) {
    seen.add(up);
    const p = byLine.get(up);
    if (!p) return null;
    if (p.thread && taskState(p, groups) === "run") return p.thread;
  }
  return null;
}

export interface TaskListModel {
  /** 맨 위 묶음(작업 중·예약·따라 올라온 하위·숨은 예약 줄) */
  top: TaskListRow[];
  /** 그 밑 일반 할 일 */
  rest: TaskListRow[];
  /** 거르기 칩 수(저장소 거르기 안에서) */
  counts: Record<TaskFilter, number>;
  /** 저장소 거르기 안의 task 수 */
  inRepo: number;
}

/**
 * 한 목록(plan §8.393): 맨 위에 작업 중(열린 thread와 이어졌거나 예약에서 시작한 할 일, 파일 차례), 그 밑에 예약이 예약 차례대로, 그 밑에
 * 일반 할 일이 파일 차례로. 작업 중·예약한 상위의 하위는 그 밑에 함께 올라가고(2A), 하위만 작업 중·예약이면 상위 경로(crumb)가 붙고
 * 상위 행에 「하위 N 예약됨」이 붙는다. 상태 거르기와 저장소 거르기는 함께 걸린다. 저장소로 걸러 숨은 예약은 그 자리에 흐린 한 줄(`gap`)로
 * 남긴다(차례는 그대로다). `repo`가 null이면 전체다.
 */
export function taskList(board: TaskBoard, filter: TaskFilter, query: string, repo: string | null, groups: ThreadGroups): TaskListModel {
  const byLine = new Map(board.tasks.map((t) => [t.line, t]));
  const byId = new Map(board.tasks.filter((t) => t.id).map((t) => [t.id!, t]));
  const pending = pendingQueue(board);
  const reservedLines = new Set(pending.flatMap((q) => { const t = byId.get(q.task_id); return t ? [t.line] : []; }));
  // 예약에서 시작했지만 thread가 아직 묶음에 없는(시작 중) 할 일도 작업 중으로 올린다
  const started = new Set((board.queue ?? []).filter((q) => q.state === "starting" || q.state === "running").map((q) => q.task_id));
  const heirs = new Map(board.tasks.map((t) => [t.line, heirThread(t, byLine, groups)]));
  const heirOf = (t: TaskView) => heirs.get(t.line) ?? null;
  const inRepo = (t: TaskView) => repo === null || repoKey(t) === repo;
  const startingWait = (t: TaskView) => t.id !== null && started.has(t.id) && taskState(t, groups) === "wait";
  const carried = (t: TaskView) => heirOf(t) !== null || startingWait(t);
  const matches = (t: TaskView) => taskMatches(t, filter, query, groups, reservedLines.has(t.line), carried(t));
  const active = (t: TaskView) => !reservedLines.has(t.line) && (taskState(t, groups) === "run" || startingWait(t));
  // 맨 위에 보인 행 중 하위를 데리고 올라간 줄(작업 중·예약)
  const lifted = new Set<number>();
  const ancestorIn = (t: TaskView, lines: ReadonlySet<number>) => {
    const seen = new Set<number>();
    for (let up = t.parent; up !== null && !seen.has(up); up = byLine.get(up)?.parent ?? null) {
      seen.add(up);
      if (lines.has(up)) return true;
    }
    return false;
  };
  const top: TaskListRow[] = [];
  // 이미 맨 위에 보인 줄(예약한 상위 밑에 작업 중인 하위가 두 번 보이지 않게)
  const shown = new Set<number>();
  const lift = (t: TaskView) => {
    lifted.add(t.line);
    if (filter === "reserved") return;
    // 하위는 따로 예약한 것이 아니면 상위 밑에 함께(2A). 따로 예약한 하위는 제 차례에 보인다
    const kids = descendants(board, t);
    const depth = taskDepth(t, byLine);
    for (const k of board.tasks) {
      if (kids.has(k.line) && !reservedLines.has(k.line) && !shown.has(k.line) && inRepo(k) && matches(k)) {
        shown.add(k.line);
        top.push({ kind: "under", key: `u:${k.line}`, t: k, depth: taskDepth(k, byLine) - depth, heir: heirOf(k) });
      }
    }
  };
  for (const t of board.tasks) {
    if (!active(t) || !inRepo(t) || !matches(t) || ancestorIn(t, lifted)) continue;
    shown.add(t.line);
    top.push({ kind: "active", key: `a:${t.line}`, t, crumb: t.parent !== null ? (byLine.get(t.parent) ?? null) : null });
    lift(t);
  }
  let hidden: TaskView[] = [];
  const flush = () => {
    if (hidden.length > 0) top.push({ kind: "gap", key: `gap:${top.length}`, n: hidden.length, repos: [...new Set(hidden.map((t) => repoKey(t) || "정하지 않음"))] });
    hidden = [];
  };
  const reservedFrom = top.length;
  for (const q of pending) {
    const live = byId.get(q.task_id);
    const t = live ?? q.task;
    if (!inRepo(t)) {
      hidden.push(t);
      continue;
    }
    const show = taskMatches(t, filter, query, groups, true);
    if (show) flush();
    const parent = live && t.parent !== null ? (byLine.get(t.parent) ?? null) : null;
    if (show) top.push({ kind: "reserved", key: `q:${q.task_id}`, t, q, crumb: parent, missing: !live });
    if (!live) continue;
    lift(t);
  }
  if (top.slice(reservedFrom).some((r) => r.kind !== "gap")) flush();
  else top.length = reservedFrom;
  const rest: TaskListRow[] = [];
  if (filter !== "reserved") {
    for (const t of board.tasks) {
      if (reservedLines.has(t.line) || ancestorIn(t, reservedLines) || lifted.has(t.line) || ancestorIn(t, lifted) || !inRepo(t) || !matches(t)) continue;
      let reservedKids = 0;
      for (const l of descendants(board, t)) if (reservedLines.has(l)) reservedKids += 1;
      rest.push({ kind: "task", key: `t:${t.line}`, t, depth: taskDepth(t, byLine), reservedKids, heir: heirOf(t) });
    }
  }
  const scoped = board.tasks.filter(inRepo);
  const counts: Record<TaskFilter, number> = {
    all: scoped.length,
    mine: 0, unassigned: 0, waiting: 0, running: 0, parked: 0, reserved: 0, check: 0,
  };
  for (const t of scoped) counts[taskCategory(t, groups, reservedLines.has(t.line), carried(t))] += 1;
  // 연결이 실제로 끊긴 예약도 보이는 행이다. 예약 칩에서 숨기거나 0개로 세지 않는다.
  const missing = pending.filter((q) => !byId.has(q.task_id) && inRepo(q.task));
  counts.all += missing.length;
  counts.reserved += missing.length;
  return { top, rest, counts, inRepo: counts.all };
}

/**
 * 예약 차례 바꾸기의 host 순번(`QueueOp::Move`의 `position`, 1부터). `id`를 빼고 남은 차례에서 `target` 앞·뒤에 넣는다. 아직 예약하지
 * 않은 task(일반 → 예약 끌기)는 `id`가 차례에 없다. 거른 채 옮겨도 보이는 행 바로 위·아래로 들어가고 숨은 예약의 차례는 그대로다.
 * 같은 자리·없는 대상이면 null
 */
export function queueDropPosition(order: readonly string[], id: string, target: string, side: "before" | "after"): number | null {
  const others = order.filter((x) => x !== id);
  const at = others.indexOf(target);
  if (at < 0 || target === id) return null;
  const i = side === "before" ? at : at + 1;
  if (order.includes(id) && order.indexOf(id) === i) return null;
  return i + 1;
}

/** 예약 위로·아래로·맨 앞으로의 host 순번. 위로·아래로는 보이는(`visible`) 이웃 예약과 자리를 바꾸고 사이에 숨은 예약은 그대로 둔다.
 * 맨 앞으로는 전체 맨 앞이다. 더 갈 곳이 없으면 null */
export function queueStep(order: readonly string[], id: string, dir: MoveDir, visible: (id: string) => boolean = () => true): number | null {
  const at = order.indexOf(id);
  if (at < 0) return null;
  if (dir === "top") return at === 0 ? null : 1;
  const seen = order.filter((x) => x === id || visible(x));
  const k = seen.indexOf(id);
  const other = seen[dir === "up" ? k - 1 : k + 1];
  return other === undefined ? null : queueDropPosition(order, id, other, dir === "up" ? "before" : "after");
}

/** 예약을 풀면 돌아갈 자리(예약 전 자리, 파일 차례): 같은 상위의 다음 일반 할 일 바로 위, 없으면 상위의 하위 끝·목록 맨 끝 */
export function unreserveHome(board: TaskBoard, t: TaskView): string {
  const reserved = new Set(pendingQueue(board).map((q) => q.task_id));
  const sibs = siblings(board, t);
  const next = sibs.slice(sibs.findIndex((x) => x.line === t.line) + 1).find((x) => !x.id || !reserved.has(x.id));
  const name = (x: TaskView) => (x.short_id ? `${x.short_id} ${x.title}` : x.title);
  if (next) return `${name(next)} 바로 위`;
  const parent = t.parent !== null ? board.tasks.find((x) => x.line === t.parent) : undefined;
  return parent ? `${name(parent)} 하위 끝` : "목록 맨 끝";
}

/** 상세가 가리키는 task(제목은 파일 안에서 하나다: `--from-task`가 제목으로 찾는다). 같은 제목이 둘이면 줄이 같은 것 */
export function findTask(board: TaskBoard | null, key: { title: string; line: number } | null): TaskView | null {
  if (!board || !key) return null;
  const same = board.tasks.filter((t) => t.title === key.title);
  return same.find((t) => t.line === key.line) ?? same[0] ?? null;
}

// ───────────── 편집(할 일 편집 T2, plan §8.311) ─────────────
// host `task_edit`는 대상 task를 블록 hash로 찾는다(그사이 바뀌었으면 충돌). 여기서는 화면 동작을 host 동작(TaskOp)으로 바꾸기만 한다.

/** 동작의 대상(host가 이 hash의 블록을 찾는다) */
export function anchorOf(t: TaskView): TaskAnchor {
  return { list: t.list, title: t.title, block_sha256: t.block_sha256, line: t.line };
}

/** 같은 상위의 task(파일 차례). 맨 위 단계는 `##` 목록을 가리지 않는다(한 목록, §8.393) */
export function siblings(board: TaskBoard, t: TaskView): TaskView[] {
  return board.tasks.filter((x) => x.parent === t.parent);
}

/** 그 task 아래의 모든 하위 task 줄 */
export function descendants(board: TaskBoard, t: TaskView): Set<number> {
  const out = new Set<number>();
  let grew = true;
  while (grew) {
    grew = false;
    for (const x of board.tasks) {
      if (x.parent !== null && (x.parent === t.line || out.has(x.parent)) && !out.has(x.line)) {
        out.add(x.line);
        grew = true;
      }
    }
  }
  return out;
}

const move = (t: TaskView, place: { to_list?: string; before?: TaskView; parent?: TaskView }): TaskOp => ({
  op: "move",
  at: anchorOf(t),
  to_list: place.to_list ?? "",
  before: place.before ? anchorOf(place.before) : null,
  parent: place.parent ? anchorOf(place.parent) : null,
});

/** 그 자리(같은 상위)의 끝으로: 하위면 상위의 하위 끝, 아니면 `of`가 든 `##` 목록 끝 */
function toEnd(board: TaskBoard, t: TaskView, of: TaskView): TaskOp {
  const parent = of.parent !== null ? board.tasks.find((x) => x.line === of.parent) : undefined;
  return parent ? move(t, { parent }) : move(t, { to_list: of.list });
}

/**
 * 같은 상위의 `prev`와 `next` 사이로. 화면은 한 목록이지만 파일에는 옛 `##` 목록이 남아 있을 수 있다: 두 이웃의 목록이 다르면 앞 이웃의
 * 목록 끝에 붙인다(옮긴 task의 목록이 뒤 목록 머리 밑으로 바뀌지 않게). 보이는 차례는 어느 쪽이든 같다
 */
function between(board: TaskBoard, t: TaskView, prev: TaskView | undefined, next: TaskView | undefined): TaskOp | null {
  if (next && (!prev || prev.list === next.list || next.parent !== null)) return move(t, { before: next });
  return prev ? toEnd(board, t, prev) : null;
}

export type MoveDir = "up" | "down" | "top";

/**
 * 행 메뉴의 위로·아래로·맨 위로(휴대폰은 끌기 대신 이것, t-0469 §3.3). 그 자리면 없음. `visible`이면 거른 채 보이는 이웃과 자리를 바꾸고
 * 사이에 숨은 task의 차례는 그대로 둔다(§8.393). 맨 위로는 전체 맨 위다
 */
export function moveOp(board: TaskBoard, t: TaskView, dir: MoveDir, visible: (x: TaskView) => boolean = () => true): TaskOp | null {
  const sibs = siblings(board, t);
  const i = sibs.findIndex((x) => x.line === t.line);
  if (i < 0) return null;
  if (dir === "top") return i > 0 ? move(t, { before: sibs[0] }) : null;
  const seen = sibs.filter((x) => x.line === t.line || visible(x));
  const k = seen.findIndex((x) => x.line === t.line);
  const other = seen[dir === "up" ? k - 1 : k + 1];
  if (!other) return null;
  const rest = sibs.filter((x) => x.line !== t.line);
  const j = rest.findIndex((x) => x.line === other.line);
  return dir === "up" ? between(board, t, rest[j - 1], other) : between(board, t, other, rest[j + 1]);
}

/** 끌어 놓기: `target` 앞이나 뒤(그 task와 같은 상위가 된다). 자기·자기 하위 위, 지금 자리면 없음 */
export function dropOp(board: TaskBoard, dragged: TaskView, target: TaskView, side: "before" | "after"): TaskOp | null {
  if (target.line === dragged.line || descendants(board, dragged).has(target.line)) return null;
  const sibs = siblings(board, target).filter((x) => x.line !== dragged.line);
  const i = sibs.findIndex((x) => x.line === target.line);
  const [prev, next] = side === "before" ? [sibs[i - 1], sibs[i]] : [sibs[i], sibs[i + 1]];
  const same = siblings(board, dragged);
  const at = same.findIndex((x) => x.line === dragged.line);
  // 같은 자리에 다시 놓았다
  if (dragged.parent === target.parent && (next ? same[at + 1]?.line === next.line : at === same.length - 1)) return null;
  return between(board, dragged, prev, next);
}

/** owner 글의 종류: 미할당·나·agent(모델·머신)·사람 이름 */
export type OwnerKind = "none" | "me" | "agent" | "person";

/** 편집 폼의 담당: agent(모델·머신 칸, 둘 다 비면 미할당)·나·사람 이름 */
export type DraftWho = "agent" | "me" | "person";

/** 편집 폼의 값 */
export interface TaskDraft {
  title: string;
  list: string;
  who: DraftWho;
  /** 모델(profile) 칸, 빈 글은 정하지 않음(시작할 때 프로젝트 기본) */
  profile: string;
  /** 머신 칸, 빈 글은 정하지 않음(시작할 때 그 저장소가 있는 머신 중 덜 붐비는 곳) */
  machine: string;
  reviewProfile: string;
  reviewAccount: string;
  person: string;
  notes: string;
  /** 상위 task(고른 판의 블록 고정점, 없으면 맨 위 단계). 줄 번호로 들면 그사이 줄이 밀렸을 때 다른 task 밑으로 간다 */
  parent: TaskAnchor | null;
  /** 새 task에 이을 thread(「task로 만들기」, T3) */
  thread: string | null;
  /** 저장소 칸(plan §8.330): 저장소 이름·`작업 폴더`, 빈 글은 정하지 않음 */
  repo: string;
}

/** 저장소 칸의 「저장소 없는 작업 폴더」(host `tasks::REPO_DIR`) */
export const REPO_DIR = "작업 폴더";

/** 저장소 경로의 마지막 이름(host `task_repo::repo_name`, `\`도 구분자) */
export function repoName(path: string): string {
  return path.replace(/[\/\\]+$/, "").split(/[\/\\]/).pop() ?? "";
}

/** 이 owner 글을 agent로 볼까: 맡길 수 있는 profile 목록에 있거나 `@`가 든 것. 그 밖의 이름은 사람이다 */
export function ownerKindOf(owner: string | null, agents: readonly string[]): OwnerKind {
  if (owner === null || owner === "" || owner === "agent") return "none";
  if (owner === "me") return "me";
  return owner.includes("@") || agents.includes(owner) ? "agent" : "person";
}

/** 이 판(`board`)에서 t의 상위 task 고정점 */
export function parentAnchor(board: TaskBoard, t: TaskView): TaskAnchor | null {
  const p = t.parent !== null ? board.tasks.find((x) => x.line === t.parent) : undefined;
  return p ? anchorOf(p) : null;
}

export function draftOf(t: TaskView, agents: readonly string[], parent: TaskAnchor | null): TaskDraft {
  const parts = agentParts(t, agents);
  const kind = parts ? "agent" : ownerKindOf(t.owner, agents);
  return {
    title: t.title,
    list: t.list,
    who: kind === "me" || kind === "person" ? kind : "agent",
    profile: parts?.profile ?? "",
    machine: parts?.machine ?? "",
    reviewProfile: t.review?.profile ?? "",
    reviewAccount: t.review?.account ?? "",
    person: kind === "person" ? (t.owner ?? "") : "",
    notes: t.notes.join("\n"),
    parent,
    thread: null,
    repo: t.repo ?? "",
  };
}

export function emptyDraft(list: string, parent: TaskAnchor | null = null): TaskDraft {
  return { title: "", list, who: "agent", profile: "", machine: "", reviewProfile: "", reviewAccount: "", person: "", notes: "", parent, thread: null, repo: "" };
}

/**
 * 폼 담당 → host owner 글(빈 글은 미할당)과 「사람으로 저장」. 모델·머신은 표기 그대로 `모델@머신` 한 칸으로 보낸다(옛 host도 같은
 * 판정을 한다)
 */
export function draftOwner(d: TaskDraft): { owner: string; person: boolean } {
  switch (d.who) {
    case "me":
      return { owner: "me", person: false };
    case "person":
      return { owner: d.person.trim(), person: true };
    default:
      return { owner: agentOwner(d.profile, d.machine), person: false };
  }
}

/** 메모 글 → 줄(끝 공백·앞뒤 빈 줄을 뗀다, host와 같다) */
export function noteLines(text: string): string[] {
  const lines = text.split("\n").map((l) => l.replace(/\s+$/, ""));
  while (lines.length > 0 && lines[lines.length - 1] === "") lines.pop();
  while (lines.length > 0 && lines[0] === "") lines.shift();
  return lines;
}

const sameNotes = (a: string[], b: string[]) => {
  const n = (x: string[]) => x.map((l) => l.trim()).filter((l) => l !== "");
  return JSON.stringify(n(a)) === JSON.stringify(n(b));
};

/**
 * 폼 → host 동작. 새 task는 더하기 하나, 있는 task는 바뀐 칸만 고치기와(목록·상위가 바뀌었으면) 옮기기다. 같은 요청의 옮기기는
 * 고치기가 바꾼 hash를 host가 따라간다. 바뀐 것이 없으면 빈 목록. `wasParent`는 편집을 시작한 판의 상위 고정점이다(상위를 바꿨는지
 * 블록 hash로 본다). 고른 상위가 그사이 바뀌었으면 host가 쓰지 않고 충돌로 돌려준다.
 */
export function draftOps(t: TaskView | null, d: TaskDraft, wasParent: TaskAnchor | null = null): TaskOp[] {
  const { owner, person } = draftOwner(d);
  const notes = noteLines(d.notes);
  const parent = d.parent;
  if (!t) {
    const review = d.reviewProfile || d.reviewAccount ? { profile: d.reviewProfile || undefined, account: d.reviewAccount || undefined } : undefined;
    return [{ op: "add", list: parent ? parent.list : d.list.trim(), title: d.title.trim(), owner: owner || null, person, profile: null, machine: null, ...(review && { review }), notes, parent, before: null, thread: d.thread, repo: d.repo || null }];
  }
  const ops: TaskOp[] = [];
  const title = d.title.trim() !== t.title ? d.title.trim() : null;
  const was = t.owner === "agent" ? "" : (t.owner ?? "");
  const ownerChanged = owner !== was;
  const notesChanged = !sameNotes(notes, t.notes);
  const repoChanged = d.repo !== (t.repo ?? "");
  const profile = d.reviewProfile !== (t.review?.profile ?? "") ? d.reviewProfile : undefined;
  const account = d.reviewAccount !== (t.review?.account ?? "") ? d.reviewAccount : undefined;
  const review = profile !== undefined || account !== undefined ? { profile, account } : undefined;
  if (title !== null || ownerChanged || notesChanged || repoChanged || review) {
    ops.push({ op: "update", at: anchorOf(t), title, owner: ownerChanged ? owner : null, person: ownerChanged && person, profile: null, machine: null, ...(review && { review }), notes: notesChanged ? notes : null, thread: null, done: null, repo: repoChanged ? d.repo : null });
  }
  if ((parent?.block_sha256 ?? null) !== (wasParent?.block_sha256 ?? null) || (parent === null && d.list.trim() !== t.list)) {
    ops.push(parent ? { op: "move", at: anchorOf(t), to_list: "", before: null, parent } : move(t, { to_list: d.list.trim() }));
  }
  return ops;
}

/** 정규형 줄 미리보기(host `task_line`과 같은 꼴) */
export function canonicalLine(title: string, owner: string | null, repo: string | null, thread: string | null, done = false): string {
  const o = owner ? ` (${owner})` : "";
  const r = repo ? ` [${repo}]` : "";
  const th = thread ? ` · ${thread}` : "";
  return `- [${done ? "x" : " "}] ${title}${o}${r}${th}`;
}

// ───────────── thread 연결(할 일 T3, plan §8.316) ─────────────

/** 「coordinator에게 맡기기」가 coordinator 입력칸에 채우는 글(t-0469 §3.4, 사람이 보내기를 누른다). 「다시 맡기기」는 앞 thread와 까닭을 붙인다 */
export function handOffText(t: TaskView, again = false): string {
  const ref = t.short_id ?? `「${t.title}」`;
  if (!again) return `${ref} task를 thread로 맡겨 줘`;
  const why = t.attention ? `(앞 ${t.thread ?? "thread"}: ${t.attention})` : "";
  return `${ref} task를 thread로 다시 맡겨 줘${why}`;
}

/**
 * thread로 맡길 수 있는 task: owner가 미할당·agent이고(`me`·사람은 host가 거부한다, `--from-task`) 형식 어긋남이 없고 열린 thread와
 * 이어지지 않았다. agent·사람 구분은 맡길 수 있는 profile 목록으로 한다(`ownerKindOf`)
 */
export function startable(t: TaskView, groups: ThreadGroups, agents: readonly string[]): boolean {
  if (t.done) return false;
  // 보류한 thread와 이어진 task는 새로 맡기지 않고 그 thread를 이어 한다
  if (t.problems.length > 0 || taskState(t, groups) === "run" || taskState(t, groups) === "parked") return false;
  return unassigned(t) || agentParts(t, agents) !== null;
}

/**
 * task의 모델·머신 칸이 정한 것. host `--from-task`는 이와 다른 값을 거부하므로 「바로 시작」 창이 고르기를 잠근다. 옛 host(칸이
 * 없다)면 owner 글을 그대로 나눈다(사람은 맡길 수 없어 창이 열리지 않는다)
 */
export function ownerFixes(t: Pick<TaskView, "owner" | "profile" | "machine">): { profile: boolean; machine: boolean } {
  const owner = t.owner;
  if (owner === null || owner === "" || owner === "agent" || owner === "me") return { profile: false, machine: false };
  const parts = agentParts(t, [owner.split("@")[0]]);
  return { profile: !!parts?.profile, machine: !!parts?.machine };
}

/** 「바로 시작」의 저장소 이름마다 그 저장소가 있는 머신과 경로(plan §8.330). 머신이 빈 저장소 줄은 host 로컬 머신이다(없으면 뺀다) */
export function repoMachines(p: Pick<ThreadStartPreview, "repos" | "local_machine">): Map<string, { machine: string; path: string }[]> {
  const out = new Map<string, { machine: string; path: string }[]>();
  for (const r of p.repos) {
    const machine = r.machine ?? p.local_machine ?? null;
    const name = repoName(r.path);
    if (machine === null || name === "") continue;
    out.set(name, [...(out.get(name) ?? []), { machine, path: r.path }]);
  }
  return out;
}

/** 「바로 시작」 기본 머신: 덜 붐비는 차례(`machine_order`)에서 후보에 든 첫 머신, 아니면 후보가 하나면 그것, 아니면 빈 글(host가 고른다) */
export function defaultMachine(cands: readonly string[], order: readonly string[]): string {
  return order.find((m) => cands.includes(m)) ?? (cands.length === 1 ? cands[0] : "");
}

/** 「task에 잇기」·「연결만 풀기」: thread 칸만 바꾼다(빈 글은 풀기) */
export function linkOp(t: TaskView, thread: string): TaskOp {
  return { op: "update", at: anchorOf(t), title: null, owner: null, person: false, profile: null, machine: null, notes: null, thread, done: null, repo: null };
}

/** 「task에 잇기」 고르기 목록: 형식 어긋남이 없고 열린 thread와 이어지지 않은 task(줄을 다시 쓰면 제목 검사를 거친다) */
export function linkCandidates(board: TaskBoard, groups: ThreadGroups, query: string): TaskView[] {
  const needle = query.trim().toLowerCase();
  return board.tasks.filter((t) => t.problems.length === 0 && taskState(t, groups) !== "run" && (needle === "" || has(needle, t.short_id) || has(needle, t.title) || t.notes.some((n) => has(needle, n))));
}

/** 아직 알리지 않은 자동 정리(되살리지 않은 것, `seen`보다 새 기록). 최신이 앞이다 */
export function newAutoCleans(log: readonly TaskLogEntry[], seen: number): TaskLogEntry[] {
  return log.filter((e) => e.action === "auto_clean" && e.restored_by === null && e.id > seen);
}

/** 기록의 가장 큰 id(처음 읽은 기기는 여기까지를 본 것으로 둔다) */
export function lastLogId(log: readonly TaskLogEntry[]): number {
  return log.reduce((n, e) => Math.max(n, e.id), 0);
}

// task 첨부(plan §8.327): 메모의 한 줄이 첨부 하나다. 그림 `![그림](uploads/<16 hex>.<ext>)`, 올린 문서 `[제목](uploads/<16 hex>.md|html)`,
// 보고서 안 문서 `[제목](library/<보고서>/<경로>.md|html)`, 바깥 주소 `[제목](https://…)`. 올린 파일은 프로젝트 uploads/에 있고(host가
// 내용 hash로 이름을 정한다) 메모 줄을 고쳐 붙이고 뗀다. 줄 가운데 섞인 참조는 메모 글로 둔다(Markdown이 그린다).
const IMAGE_LINE = /^\s*!\[([^\]\n]*)\]\((uploads\/[0-9a-f]{16}\.(?:png|jpg|gif|webp))\)\s*$/;
const VIDEO_LINE = /^\s*!\[([^\]\n]*)\]\((uploads\/[0-9a-f]{16}\.(?:mp4|webm|mov))\)\s*$/;
const LINK_LINE = /^\s*\[([^\]\n]+)\]\(([^()\s]+)\)\s*$/;
const UPLOAD_DOC = /^uploads\/[0-9a-f]{16}\.(?:md|html)$/;
const REPORT_DOC = /^library\/([a-z0-9_-][a-z0-9_.-]*)\/((?:[^/.][^/]*\/)*[^/.][^/]*\.(?:md|html|htm))$/i;
const URL_TARGET = /^https?:\/\/[^\s<>]+$/i;
/** image: 올린 그림, video: 올린 영상, upload: 올린 문서, report: 보고서(library) 안 문서, url: 바깥 주소 */
export type TaskAttachmentKind = "image" | "video" | "upload" | "report" | "url";
export type TaskAttachment = { kind: TaskAttachmentKind; target: string; label: string };
/** 받는 그림 형식과 한 개 상한(host와 같다) */
export const ATTACH_TYPES = ["image/png", "image/jpeg", "image/gif", "image/webp"] as const;
export const DOC_ACCEPT = ".md,.markdown,.html,.htm,text/markdown,text/html";
export const ATTACH_MAX_BYTES = 16 * 1024 * 1024;

/** 줄 하나가 첨부면 그 첨부 */
export function attachmentOfLine(line: string): TaskAttachment | null {
  const img = IMAGE_LINE.exec(line);
  if (img) return { kind: "image", target: img[2] ?? "", label: img[1] ?? "" };
  const video = VIDEO_LINE.exec(line);
  if (video) return { kind: "video", target: video[2] ?? "", label: video[1] ?? "" };
  const link = LINK_LINE.exec(line);
  if (!link) return null;
  const [, label = "", target = ""] = link;
  const kind: TaskAttachmentKind | null = UPLOAD_DOC.test(target) ? "upload" : REPORT_DOC.test(target) ? "report" : URL_TARGET.test(target) ? "url" : null;
  return kind ? { kind, target, label } : null;
}

/** 메모의 첨부들(줄 차례, 같은 대상은 한 번) */
export function attachmentsOf(notes: string): TaskAttachment[] {
  const out: TaskAttachment[] = [];
  for (const line of notes.split("\n")) {
    const a = attachmentOfLine(line);
    if (a && !out.some((x) => x.target === a.target)) out.push(a);
  }
  return out;
}

/** 첨부 줄을 뺀 메모(그린 메모는 첨부를 따로 보인다) */
export function withoutAttachments(notes: string): string {
  return noteLines(notes.split("\n").filter((l) => attachmentOfLine(l) === null).join("\n")).join("\n");
}

/** 메모에 적을 첨부 줄. 제목의 `[`·`]`·줄바꿈은 줄 꼴을 깨므로 바꾼다 */
export function attachmentLine(a: TaskAttachment): string {
  if (a.kind === "image") return `![그림](${a.target})`;
  if (a.kind === "video") return `![영상](${a.target})`;
  const label = a.label.replace(/[[\]\s]+/g, " ").trim() || a.target;
  return `[${label}](${a.target})`;
}

/** 첨부 줄 하나를 메모 끝에 더한다. 이미 있으면 그대로 */
export function addAttachment(notes: string, a: TaskAttachment): string {
  if (attachmentsOf(notes).some((x) => x.target === a.target)) return notes;
  return notes === "" ? attachmentLine(a) : `${notes}\n${attachmentLine(a)}`;
}

/** 메모 입력칸이 보이는 글: 첨부 줄을 뺀 나머지(첨부는 첨부 칸이 보인다). 다듬지 않는다(치는 중인 빈 줄을 지키려고) */
export function memoText(notes: string): string {
  return notes.split("\n").filter((l) => attachmentOfLine(l) === null).join("\n");
}

/** 입력칸 글을 고친 메모: 글 뒤에 첨부 줄을 차례대로 둔다(첨부 줄이 메모 가운데 있었으면 끝으로 옮겨진다) */
export function withMemoText(notes: string, text: string): string {
  const lines = notes.split("\n").filter((l) => attachmentOfLine(l) !== null);
  if (lines.length === 0) return text;
  return text === "" ? lines.join("\n") : `${text}\n${lines.join("\n")}`;
}

/** 그 대상의 첨부 줄을 뗀다(파일은 uploads/에 남는다: 기록의 되살리기가 줄을 돌려놓으면 다시 보인다) */
export function removeAttachment(notes: string, target: string): string {
  return noteLines(notes.split("\n").filter((l) => attachmentOfLine(l)?.target !== target).join("\n")).join("\n");
}

/** 올린 파일의 주소 바탕(host `GET /api/v1/projects/<p>/uploads/<이름>`, 보기 권한도) */
export function uploadsBase(project: string): string {
  return `/api/v1/projects/${encodeURIComponent(project)}/uploads/`;
}
export function taskImageUrl(project: string, path: string): string {
  return uploadsBase(project) + encodeURIComponent(path.replace(/^uploads\//, ""));
}

/** 보고서 안 문서 대상의 (보고서 이름, 보고서 안 경로) */
export function reportDoc(target: string): { name: string; path: string } | null {
  const m = REPORT_DOC.exec(target);
  return m ? { name: m[1] ?? "", path: m[2] ?? "" } : null;
}

/** 붙인 글(주소·`library/…` 경로)을 링크 첨부로. 첨부 꼴이 아니면 null */
export function linkFromText(text: string, label?: string): TaskAttachment | null {
  let target = text.trim();
  if (/\s/.test(target)) return null;
  const kind: TaskAttachmentKind | null = REPORT_DOC.test(target) ? "report" : URL_TARGET.test(target) ? "url" : null;
  if (!kind) return null;
  // 괄호는 첨부 줄 `[제목](대상)`을 깬다: 주소는 풀어 쓴 꼴로 바꾸고, 괄호 든 보고서 경로는 받지 않는다
  if (kind === "url") target = target.replace(/\(/g, "%28").replace(/\)/g, "%29");
  else if (/[()]/.test(target)) return null;
  const tail = target.replace(/[?#].*$/, "").replace(/\/+$/, "").split("/").pop() ?? target;
  return { kind, target, label: label?.trim() || (kind === "url" ? target.replace(/^https?:\/\//i, "") : tail) };
}

/**
 * 붙인 주소가 aaa 보고서 주소면 그 꼴(plan §8.327): 보기 경로 `/v/<cap>/<경로>`(공유 링크·앱 보기 경로. cap 48자가 보고서를 가리므로
 * host 이름은 보지 않는다)와 이 앱의 `/#report=<프로젝트>/<이름>`(reportLinks `inAppLink`와 같은 꼴). 첨부 `library/<이름>/<경로>`로
 * 바꾸는 것은 host가 cap을 풀어 준 뒤다(TaskAttachments `resolveReportLink`)
 */
export type ReportUrl = { kind: "view"; cap: string; path: string } | { kind: "report"; project: string; name: string };
export function reportUrlOf(target: string, origin: string): ReportUrl | null {
  let url: URL;
  try {
    url = new URL(target);
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "tasksModel.ts:716");
    return null;
  }
  try {
    const view = /^\/v\/([0-9a-f]{48})\/(.*)$/.exec(url.pathname);
    if (view) return { kind: "view", cap: view[1]!, path: view[2]!.split("/").map(decodeURIComponent).join("/") };
    const report = /^#report=(.+)$/.exec(url.hash);
    if (url.origin !== origin || url.pathname !== "/" || !report) return null;
    const key = decodeURIComponent(report[1]!);
    const at = key.indexOf("/");
    return at > 0 && at < key.length - 1 ? { kind: "report", project: key.slice(0, at), name: key.slice(at + 1) } : null;
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "tasksModel.ts:727");
    return null;
  }
}

/** 보고서 안 문서의 첨부(「할 일에 추가」). 첨부 줄로 쓸 수 없는 경로(md·html이 아님, 공백·괄호)는 null: 그 줄에는 단추를 두지 않는다 */
export function reportDocLink(name: string, path: string): TaskAttachment | null {
  return linkFromText(`library/${name}/${path}`, path === "index.html" ? name : undefined);
}

/** 「할 일에 추가」(보고서·thread 결과물의 문서)로 링크를 붙일 task: 형식이 맞고 그 문서를 아직 링크하지 않은 것, 제목·메모 검색 */
export function docLinkCandidates(board: TaskBoard, link: TaskAttachment, query: string): TaskView[] {
  const needle = query.trim().toLowerCase();
  return board.tasks.filter(
    (t) =>
      t.problems.length === 0 &&
      !attachmentsOf(t.notes.join("\n")).some((a) => a.target === link.target) &&
      (needle === "" || has(needle, t.short_id) || has(needle, t.title) || t.notes.some((n) => has(needle, n))),
  );
}

/** 문서를 링크한 새 task의 처음 제목: 링크 이름에서 문서 확장자를 뺀 것 */
export function docTaskTitle(link: TaskAttachment): string {
  return link.label.replace(/\.(md|markdown|html?)$/i, "");
}

/** 파일 종류: 그림·md·html, 받지 않는 것은 null(브라우저가 md 형식을 비워 보내는 일이 흔해 이름도 본다) */
export function fileKind(f: { name: string; type: string }): "image" | "video" | "md" | "html" | null {
  if ((ATTACH_TYPES as readonly string[]).includes(f.type)) return "image";
  if (isVideoFile(f)) return "video";
  const ext = /\.([a-z0-9]+)$/i.exec(f.name)?.[1]?.toLowerCase() ?? "";
  if (f.type === "text/markdown" || ext === "md" || ext === "markdown") return "md";
  if (f.type === "text/html" || ext === "html" || ext === "htm") return "html";
  return null;
}

/** 클립보드·끌어 놓기·고르기로 온 파일 중 첨부할 것과, 뺀 까닭 */
export function pickAttachable(files: readonly { name: string; type: string; size: number }[]): { ok: number[]; skipped: string[] } {
  const ok: number[] = [];
  const skipped: string[] = [];
  files.forEach((f, i) => {
    const kind = fileKind(f);
    const problem = kind === "video" ? videoProblem(f) : null;
    if (problem) skipped.push(`${f.name || "이름 없음"}: ${problem}`);
    else if (kind === "video") ok.push(i);
    else if (kind === null) skipped.push(`${f.name || "이름 없음"}: 그림(PNG·JPEG·GIF·WebP)·영상·md·html만`);
    else if (f.size === 0 || f.size > ATTACH_MAX_BYTES) skipped.push(`${f.name || "이름 없음"}: 1바이트부터 16MiB까지`);
    else ok.push(i);
  });
  return { ok, skipped };
}
