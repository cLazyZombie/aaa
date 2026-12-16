// 머신 패널 머리줄 오른쪽의 agent 수·CPU·MEM(plan §8.245, §8.256 사용자 결정 10-19 「1안」). 셋 다 lucide 아이콘(Bot·Cpu·MemoryStick)
// + 숫자이고, CPU·MEM 아래에 2px 막대를 둔다(agent는 막대 자리만 비운다). 칸마다 title이 풀이한다. 값·높음 판정은 machineStats.ts다.
import type { CSSProperties } from "react";
import { Bot, Cpu, MemoryStick, type LucideIcon } from "lucide-react";
import { isHigh, type MachineStatsValue } from "./machineStats";
import "./MachineMeters.css";

function Meter({ stat, icon: Icon, value, text, bar, high, empty, title, testid }: { stat: string; icon: LucideIcon; value: number | null; text?: string; bar: boolean; high?: boolean; empty?: boolean; title: string; testid?: string }) {
  // 모름(옛 agent)은 「—」, agent 0은 흐린 「0」: 둘 다 흐리게 두어 줄맞춤을 지킨다
  const isEmpty = empty ?? (value === null || (!bar && value === 0));
  const isHot = high ?? (bar && isHigh(value));
  return (
    <span className={`machine-meter${isHot ? " is-high" : ""}${isEmpty ? " is-empty" : ""}`} data-stat={stat} data-testid={testid} title={title}>
      <Icon aria-hidden="true" />
      <span className="machine-meter-value">{text ?? value ?? "—"}</span>
      {bar && <span className="machine-meter-bar" style={{ "--fill": `${value ?? 0}%` } as CSSProperties} />}
    </span>
  );
}

/** 그 머신에서 도는 agent(일하는 중·답 기다림 포함, Sidebar `machineAgents`) */
export type MachineAgents = { count: number; working: number; waiting: number };

/** 머신의 Worker thread 자리 사용량과 한도 */
export type MachineSlots = { used: number; limit: number | null; compact: string; full: boolean };

/** 머리줄 오른쪽(+ 앞) agent·CPU·MEM */
export function MachineMeters({ stats, agents, slots, name }: { stats: MachineStatsValue; agents: MachineAgents; slots?: MachineSlots | null; name: string }) {
  const slotText = slots ? `thread ${slots.used}/${slots.limit === null ? "무제한" : slots.limit}` : null;
  const agentText = [slotText, `agent ${agents.count} · 일하는 중 ${agents.working} · 답 기다림 ${agents.waiting}`].filter(Boolean).join(" · ");
  return (
    <span className="machine-meters" role="img" title={`${agentText}\n${stats.detail}`} aria-label={`${name} ${agentText} · ${stats.detail}`} data-testid={`machine-stats-${name}`}>
      <Meter
        stat="agents"
        icon={Bot}
        value={slots ? slots.used : agents.count}
        text={slots ? slots.compact : undefined}
        bar={false}
        high={slots?.full}
        empty={slots ? slots.used === 0 && !slots.full : agents.count === 0}
        title={agentText}
        testid={slots ? `machine-slots-${name}` : undefined}
      />
      <Meter stat="cpu" icon={Cpu} value={stats.cpu} bar title={stats.cpu === null ? "CPU 모름(옛 agent)" : `CPU ${stats.cpu}%`} />
      <Meter stat="mem" icon={MemoryStick} value={stats.mem} bar title={stats.mem === null ? "메모리 모름(옛 agent)" : `메모리 ${stats.mem}%`} />
    </span>
  );
}
