// 예약이 앞 할 일을 기다리는 까닭(t-3407): 그냥 두면 시작하는지, 사람 손이 필요한지 가린다. 예약·할 일의 정본은 host `board`이고
// 여기서는 앞뒤를 따라가 맨 처음 막힌 할 일을 찾기만 한다(자동으로 예약하지 않는다). 뒤로 여럿이 멈춰도 까닭 하나는 예약 하나만 알린다.
import type { TaskBoard, TaskReservation, TaskView } from "./gen/proto";
import { descendants, heirThread, ownerLabel, pendingQueue, taskState, unassigned, type ThreadGroups } from "./tasksModel.ts";

/** 예약 안 됨·내가 할 일·다른 사람 일·결과 확인·보류·앞 예약 확인 필요·지워짐·서로 기다림 */
export type WaitWhy = "unreserved" | "mine" | "person" | "check" | "parked" | "reservation" | "gone" | "cycle";

export interface WaitCause {
  why: WaitWhy;
  /** 같은 까닭의 열쇠: 맨 처음 막힌 할 일 ID, 서로 기다림은 그 할 일들 */
  key: string;
  /** 맨 처음 막힌 할 일. 지워졌으면 없다 */
  root: TaskView | null;
  /** 막힌 할 일의 표시 ID(지워졌어도 있다) */
  label: string;
  /** 이 예약이 바로 기다리는 앞 할 일 가운데 이 까닭에 닿는 것(그만 기다리면 모두 뺀다) */
  direct: string[];
  /** 막힌 할 일부터 바로 앞 할 일까지. 서로 기다림이면 나머지 할 일들 */
  path: TaskView[];
}

export interface Waiting {
  /** 손이 필요한 까닭. 비었으면 그냥 기다리면 시작한다 */
  causes: WaitCause[];
  /** 손 없이 풀리는 앞 할 일들(맨 앞부터) */
  calm: TaskView[];
}

export interface TaskWaits {
  /** 예약(할 일 ID)마다. 앞 할 일이 없거나 예약 자체를 확인해야 하면 없다 */
  of: ReadonlyMap<string, Waiting>;
  /** 목록에서 삼각형과 칩을 다는 예약 → 그 줄이 알리는 까닭 */
  leads: ReadonlyMap<string, WaitCause[]>;
  /** 이 할 일 때문에 멈춘 예약(차례대로) */
  stopped: (id: string) => TaskView[];
  /** 이 할 일들을 바로 기다리는 예약(차례대로) */
  waiters: (ids: ReadonlySet<string>) => TaskReservation[];
  /** 이 할 일이 풀리지 않으면 함께 멈추는 예약 수(뒤의 뒤까지) */
  behind: (id: string) => number;
  /** `after`를 앞 할 일로 예약하면 어떻게 되나(예약 확인) */
  preview: (id: string, after: readonly string[]) => Waiting;
  /** 앞 할 일의 지금 상태 */
  state: (t: TaskView) => WaitState;
}

export type WaitState = WaitWhy | "running" | "reserved";

/** host `queue_pass`가 앞 할 일이 지워진 예약에 적는 까닭의 머리(그 밖의 확인 필요는 예약 자체의 문제다) */
const GONE = "앞 할 일 ";
const goneOf = (q: TaskReservation) => q.state === "check" && q.reason.startsWith(GONE);
/** 앞 할 일 ID들(옛 예약은 하나만 적었다) */
export const predecessors = (q: TaskReservation): string[] => (q.after_all?.length ? q.after_all : q.after ? [q.after] : []);

export function taskWaits(board: TaskBoard | null, groups: ThreadGroups): TaskWaits {
  const tasks = board?.tasks ?? [];
  const byId = new Map(tasks.flatMap((t) => (t.id ? [[t.id, t] as const] : [])));
  const byLine = new Map(tasks.map((t) => [t.line, t]));
  const queue = pendingQueue(board);
  const pending = new Map(queue.map((q) => [q.task_id, q]));
  const started = new Set((board?.queue ?? []).filter((q) => q.state === "starting" || q.state === "running").map((q) => q.task_id));

  const direct = new Map(queue.map((q) => [q.task_id, predecessors(q)]));
  const walk = (from: string, next: (id: string) => readonly string[]): Set<string> => {
    const seen = new Set<string>();
    const todo = [...next(from)];
    for (let id = todo.pop(); id !== undefined; id = todo.pop()) {
      if (seen.has(id)) continue;
      seen.add(id);
      todo.push(...next(id));
    }
    return seen;
  };
  const above = (t: TaskView): TaskView[] => {
    const out: TaskView[] = [];
    for (let p = t.parent === null ? undefined : byLine.get(t.parent); p && !out.includes(p); p = p.parent === null ? undefined : byLine.get(p.parent)) out.push(p);
    return out;
  };
  /** 따로 예약하지 않은 하위는 예약된 가장 가까운 상위가 시작하면 함께 맡는다. 그 상위가 이 하위를 기다리면 아니다 */
  const heir = (id: string): readonly string[] => {
    const t = byId.get(id);
    const up = t && !pending.has(id) && taskState(t, groups) === "wait" ? above(t).find((p) => !!p.id && pending.has(p.id)) : undefined;
    return up && !walk(up.id!, (x) => direct.get(x) ?? []).has(id) ? [up.id!] : [];
  };

  const running = (t: TaskView): boolean => {
    const state = taskState(t, groups);
    // 완료 체크는 host가 곧 보관한다
    if (state === "run" || state === "done") return true;
    return state === "wait" && ((!!t.id && started.has(t.id)) || heirThread(t, byLine, groups) !== null);
  };
  const state = (t: TaskView): WaitState => {
    const q = t.id ? pending.get(t.id) : undefined;
    if (q) return q.state === "check" && !goneOf(q) ? "reservation" : "reserved";
    if (running(t)) return "running";
    const s = taskState(t, groups);
    if (s === "check" || s === "problem") return "check";
    if (s === "parked") return "parked";
    // 상위 할 일은 하위가 진행되는 동안 기다리면 된다. 하위가 막힌 것은 그 하위의 줄이 알린다
    if (board && [...descendants(board, t)].some((l) => { const k = byLine.get(l); return !!k && (running(k) || (!!k.id && pending.has(k.id))); })) return "running";
    if (t.id && heir(t.id).length) return "reserved";
    if (t.owner === "me") return "mine";
    return ownerLabel(t) !== null && !unassigned(t) ? "person" : "unreserved";
  };

  /** 앞으로 따라가 닿는 할 일 전부(예약 안 된 것·지워진 것까지) */
  const reached = new Map<string, Set<string>>();
  const reach = (id: string): Set<string> => {
    let seen = reached.get(id);
    if (!seen) reached.set(id, (seen = walk(id, (x) => direct.get(x) ?? heir(x))));
    return seen;
  };

  const wait = (id: string, after: readonly string[], q: TaskReservation | undefined): Waiting => {
    const causes = new Map<string, WaitCause>();
    const calm: TaskView[] = [];
    /** 앞 할 일 → 그것을 기다리는 할 일(짧은 길) */
    const next = new Map<string, string>();
    const todo: string[] = [];
    const step = (who: string, ids: readonly string[]) => {
      for (const p of ids) if (!next.has(p)) { next.set(p, who); todo.push(p); }
    };
    const line = (from: string): string[] => {
      const out = [from];
      for (let at = next.get(from); at !== undefined && at !== id; at = next.get(at)) out.push(at);
      return out;
    };
    const add = (why: WaitWhy, at: string, key: string, label: string, path = line(at)) => {
      const ids = key.split(",");
      const drop = after.filter((a) => ids.includes(a) || ids.some((x) => reach(a).has(x)));
      if (!causes.has(key)) causes.set(key, { why, key, root: byId.get(at) ?? null, label, direct: drop, path: path.flatMap((x) => byId.get(x) ?? []) });
    };
    step(id, after);
    for (let p = todo.shift(); p !== undefined; p = todo.shift()) {
      const label = byId.get(p)?.short_id ?? p;
      if (p === id) {
        const ring = line(next.get(p)!);
        add("cycle", ring.at(-1)!, [id, ...ring].sort().join(), byId.get(ring.at(-1)!)?.short_id ?? ring.at(-1)!, ring);
        continue;
      }
      const t = byId.get(p);
      if (!t) {
        const who = next.get(p)!;
        const holder = who === id ? q : pending.get(who);
        const ids = holder ? predecessors(holder) : [];
        const name = holder?.after_all_short_ids?.[ids.indexOf(p)] ?? holder?.after_short_id ?? p;
        // 목록에 없는 앞 할 일은 대개 완료 보관된 것이다. host가 없다고 적었을 때만 지워진 것으로 본다
        if (holder && goneOf(holder) && new RegExp(`${name}(?!\\d)`).test(holder.reason)) add("gone", p, p, name);
        continue;
      }
      const s = state(t);
      const who = next.get(p)!;
      const waiter = byId.get(who);
      if (s === "reserved") {
        const mine = reach(p);
        if (mine.has(p) && !mine.has(id)) add("cycle", p, [...mine].filter((x) => reach(x).has(p!)).sort().join(), label);
        else calm.unshift(t);
        step(p, direct.get(p) ?? heir(p));
      } else if (waiter && !running(t) && above(waiter).includes(t)) {
        // 상위는 하위가 끝나야 보관된다: 하위가 상위를 기다리면 둘 다 끝나지 않는다
        add("cycle", p, [who, p].sort().join(), label);
      } else if (s === "running") calm.unshift(t);
      else add(s, p, p, label);
    }
    return { causes: [...causes.values()], calm };
  };

  const of = new Map<string, Waiting>();
  const leads = new Map<string, WaitCause[]>();
  const told = new Set<string>();
  for (const q of queue) {
    const after = direct.get(q.task_id)!;
    if (!after.length || (q.state === "check" && !goneOf(q))) continue;
    const w = wait(q.task_id, after, q);
    of.set(q.task_id, w);
    for (const c of w.causes) {
      // 막힌 할 일을 바로 기다리는(서로 기다림은 그 안의) 첫 예약만 알린다. 뒤로 이어진 예약은 조용히 멈춘 표지만 단다
      const near = c.why === "cycle" ? c.key.split(",").includes(q.task_id) : after.includes(c.key);
      if (!near || told.has(c.key)) continue;
      told.add(c.key);
      leads.set(q.task_id, [...(leads.get(q.task_id) ?? []), c]);
    }
  }
  const view = (id: string) => byId.get(id) ?? pending.get(id)!.task;
  return {
    of,
    leads,
    state,
    stopped: (id) => queue.filter((q) => of.get(q.task_id)?.causes.some((c) => c.why !== "cycle" && c.key === id)).map((q) => view(q.task_id)),
    waiters: (ids) => queue.filter((q) => !ids.has(q.task_id) && direct.get(q.task_id)!.some((p) => ids.has(p))),
    behind: (id) => queue.filter((q) => q.task_id !== id && reach(q.task_id).has(id)).length,
    preview: (id, after) => wait(id, after, undefined),
  };
}

/** 받침에 맞춘 조사. 한글·숫자·영문 끝소리만 본다(괄호·따옴표는 건너뛴다) */
export function josa(word: string, closed: string, open: string): string {
  const last = /[가-힣0-9a-z](?=[^가-힣0-9a-z]*$)/i.exec(word)?.[0] ?? "";
  if (/[가-힣]/.test(last)) return (last.charCodeAt(0) - 0xac00) % 28 ? closed : open;
  return /[013678lmnr]/i.test(last) ? closed : open;
}

/** 멈춘 까닭 한 마디: [앞말, 할 일 이름, 뒷말] */
export function waitWords(c: WaitCause): [string, string, string] {
  const name = c.root?.title ?? c.label;
  const is = josa(name, "이", "가");
  const of = josa(name, "을", "를");
  switch (c.why) {
    case "unreserved": return ["", name, `${is} 예약되지 않음`];
    case "mine": return ["내가 ", name, `${of} 끝내야 함`];
    case "person": { const who = c.root?.owner ?? ""; return [`${who}${josa(who, "이", "가")} `, name, `${of} 끝내야 함`]; }
    case "check": return ["", name, c.root?.problems.length ? " 형식을 확인해야 함" : " 결과를 확인해야 함"];
    case "parked": return ["", name, `${is} 보류됨`];
    case "reservation": return ["", name, " 예약을 확인해야 함"];
    case "gone": return ["앞 할 일 ", c.label, `${josa(c.label, "이", "가")} 지워짐`];
    case "cycle": return ["", name, `${josa(name, "과", "와")} 서로 기다림`];
  }
}

/** 앞 할 일의 상태 한 마디와 손이 필요한지 */
export function waitStateWord(s: WaitState, t?: TaskView | null): { word: string; need: boolean } {
  switch (s) {
    case "running": return { word: "진행 중", need: false };
    case "reserved": return { word: "예약됨", need: false };
    case "unreserved": return { word: "예약 안 됨", need: true };
    case "mine": return { word: "내 일", need: true };
    case "person": return { word: `${t?.owner ?? "사람"} 일`, need: true };
    case "check": return { word: "확인 필요", need: true };
    case "parked": return { word: "보류", need: true };
    case "reservation": return { word: "예약 확인 필요", need: true };
    case "gone": return { word: "지워짐", need: true };
    case "cycle": return { word: "서로 기다림", need: true };
  }
}
