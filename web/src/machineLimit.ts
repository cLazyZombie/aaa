// 머신별 최대 동시 Worker thread 수 표기·판정(FRONT_API 1.210).
import type { MachineThreadLimit, MachineView } from "./gen/proto";

export const DEFAULT_MACHINE_MAX_THREADS = 3;

/** 유효 최대 동시 Worker thread 수(무제한이면 null) */
export function effectiveMachineLimit(limit: MachineThreadLimit | undefined): number | null {
  if (limit === undefined || limit === "default") return DEFAULT_MACHINE_MAX_THREADS;
  if (limit === "unlimited") return null;
  return limit.count;
}

/** 머신 목록 머리줄 짧은 표기(`2/3`, 무제한은 `2/∞`) */
export function machineSlotCompact(m: Pick<MachineView, "worker_threads" | "max_threads">): string | null {
  if (m.worker_threads === undefined && m.max_threads === undefined) return null;
  const used = m.worker_threads ?? 0;
  const cap = effectiveMachineLimit(m.max_threads);
  return cap === null ? `${used}/∞` : `${used}/${cap}`;
}

/** 머신 정보·상세 표기(`2/3 (기본)`, `2/5`, `2/무제한`) */
export function machineLimitText(m: Pick<MachineView, "worker_threads" | "max_threads">): string {
  const used = m.worker_threads ?? 0;
  const limit = m.max_threads ?? "default";
  if (limit === "default") return `${used}/${DEFAULT_MACHINE_MAX_THREADS} (기본)`;
  if (limit === "unlimited") return `${used}/무제한`;
  return `${used}/${limit.count}`;
}

/** 머신 한도가 찼는지 여부(무제한이면 false) */
export function isMachineFull(m: Pick<MachineView, "worker_threads" | "max_threads">): boolean {
  const cap = effectiveMachineLimit(m.max_threads);
  return cap !== null && (m.worker_threads ?? 0) >= cap;
}
