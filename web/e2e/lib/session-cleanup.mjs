// session host는 agent와 분리되어 있다. 이 실험실의 meta/명령줄로 확인한 PID와 그 자손만 정리한다.
// spec 프로세스는 신호로 끊기면 finally를 돌리지 못한다. 그래서 마지막 정리는 이 파일을 따로 띄운 프로세스가 한다
// (labCleanup): 끝나면 `end`, 끊기면(SIGKILL 포함) 표준 입력 EOF나 부모가 사라진 것으로 안다.
import { execFileSync, spawn } from "node:child_process";
import { once } from "node:events";
import fs from "node:fs";
import path from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

function processes() {
  return execFileSync("ps", ["-axo", "pid=,ppid=,stat="], { encoding: "utf8" })
    .split("\n")
    .flatMap((line) => {
      const m = /^\s*(\d+)\s+(\d+)\s+(\S+)\s*$/.exec(line);
      return m ? [{ pid: Number(m[1]), parent: Number(m[2]), state: m[3] }] : [];
    });
}

// 컴파일러 등 관계없는 긴 argv를 모으면 ps 출력이 Node 버퍼를 넘는다.
// 종료 후보의 명령줄만 따로 읽고 기존 신원 대조는 그대로 유지한다.
function commandOf(pid) {
  try { return execFileSync("ps", ["-p", String(pid), "-o", "command="], { encoding: "utf8" }).trimEnd(); }
  catch (e) { if (e.status === 1) return null; throw e; }
}

const live = (p) => p && !p.state.startsWith("Z");
function signal(p, sig) {
  try { process.kill(p.pid, sig); }
  catch (e) { if (e.code !== "ESRCH") throw e; }
}

async function waitFor(what, done) {
  const deadline = Date.now() + 20_000;
  while (!done()) {
    if (Date.now() >= deadline) throw new Error(`세션 정리 대기: ${what}`);
    await delay(10);
  }
}

async function terminateTree(root) {
  const frozen = [];
  async function freeze(p) {
    const current = processes().find((row) => row.pid === p.pid);
    if (!live(current) || commandOf(p.pid) !== p.command) return;
    // 부모를 먼저 멈춰야 자손 목록을 읽는 동안 새 writer가 생기지 않는다.
    frozen.push(p);
    signal(p, "SIGSTOP");
    await waitFor(`PID ${p.pid} 정지`, () => {
      const row = processes().find((row) => row.pid === p.pid);
      return !live(row) || row.state.startsWith("T");
    });
    for (const child of processes().filter((row) => row.parent === p.pid && live(row))) {
      const command = commandOf(child.pid);
      if (command !== null) await freeze({ ...child, command });
    }
  }
  try {
    await freeze(root);
  } finally {
    // 자손부터 끝내도 부모는 멈춰 있으므로 후속 cp/mkdir를 실행할 수 없다.
    for (const p of frozen.reverse()) signal(p, "SIGKILL");
    await waitFor("session host와 자손 종료", () => {
      const table = processes();
      // 신원 확인은 신호를 보내기 전에 했다. 종료 중 argv가 달라져도 PID가 살아 있으면
      // 폴더를 지울 수 없다. 여기서는 신호를 더 보내지 않고 실제 종료만 기다린다.
      return frozen.every((p) => !live(table.find((row) => row.pid === p.pid)));
    });
  }
}

export async function terminateSessionHosts(dir) {
  if (!fs.existsSync(dir)) return;
  for (const id of fs.readdirSync(dir)) {
    const file = path.join(dir, id, "meta.json");
    let meta;
    try { meta = JSON.parse(fs.readFileSync(file, "utf8")); }
    catch (e) { if (e.code === "ENOENT") continue; throw e; }
    const p = processes().find((p) => p.pid === meta.host_pid);
    if (!live(p)) continue;
    const command = commandOf(p.pid);
    if (command !== null && command.includes(path.join(dir, id))) await terminateTree({ ...p, command });
  }
}

// 독립 배포 감시(재시작 rollout, W6c)도 agent의 자식이 아니다(setsid). 기록 PID의 명령줄이 이 실험실 상태 폴더의
// `deployment-guard`일 때만 끝낸다.
export async function terminateDeployGuards(stateDir) {
  const dir = path.join(stateDir, "agent", "deployments");
  if (!fs.existsSync(dir)) return;
  for (const name of fs.readdirSync(dir).filter((n) => n.endsWith(".guard.json"))) {
    let view;
    try { view = JSON.parse(fs.readFileSync(path.join(dir, name), "utf8")); }
    catch (e) { if (e.code === "ENOENT") continue; throw e; }
    const p = processes().find((p) => p.pid === view.worker_pid);
    if (!live(p)) continue;
    const command = commandOf(p.pid);
    if (command !== null && command.includes("deployment-guard") && command.includes(stateDir)) await terminateTree({ ...p, command });
  }
}

function startOf(pid) {
  try {
    const [, parent, started] = /^\s*(\d+)\s+(.*\S)\s*$/.exec(execFileSync("ps", ["-p", String(pid), "-o", "ppid=,lstart="], { encoding: "utf8" }));
    return { parent: Number(parent), started };
  } catch (e) { if (e.status === 1) return null; throw e; }
}

/** 실험실 하나의 정리 프로세스를 띄운다. `own`은 spec이 띄운 직접 자식을 알리고, `end`는 모두 끝난 뒤 돌아온다. */
export function labCleanup(root) {
  // detached: spec의 process group에 온 신호로 함께 끝나지 않는다.
  const p = spawn(process.execPath, [fileURLToPath(import.meta.url), root, String(process.pid)], { detached: true, stdio: ["pipe", "ignore", "inherit"] });
  const ended = once(p, "exit");
  // 실험실을 만들기만 하고 끝나는 도구를 붙잡지 않는다.
  p.unref();
  p.stdin.unref();
  // 정리 프로세스가 먼저 죽어도 spec을 끊지 않는다. 그 실패는 end가 종료 코드로 알린다.
  p.stdin.on("error", () => {});
  return {
    own: (pid) => p.stdin.write(`${pid}\n`),
    async end() {
      p.ref();
      p.stdin.end("end\n");
      const [code, signal] = await ended;
      if (code !== 0) throw new Error(`실험실 프로세스 정리 실패(${signal ?? code}): ${root}`);
    },
  };
}

async function waitEnd(parent, owned) {
  const lines = createInterface({ input: process.stdin });
  // 다른 자식이 pipe 쓰기 끝을 물려받으면 EOF가 오지 않는다. 그때는 부모가 바뀐 것으로 안다.
  const orphaned = setInterval(() => { if (process.ppid !== parent) lines.close(); }, 1000);
  lines.on("line", (line) => {
    if (line === "end") return lines.close();
    const child = startOf(Number(line));
    // 시험이 먼저 죽었으면 자식의 부모도 이 프로세스의 새 부모와 같다.
    if (child && [parent, process.ppid].includes(child.parent)) owned.set(Number(line), child.started);
  });
  await once(lines, "close");
  clearInterval(orphaned);
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  for (const sig of ["SIGINT", "SIGTERM", "SIGHUP"]) process.on(sig, () => {});
  const [root, parent] = process.argv.slice(2);
  const owned = new Map();
  await waitEnd(Number(parent), owned);
  // 하나가 실패해도 나머지를 끝낸다.
  const attempt = async (work) => {
    try { await work(); }
    catch (error) { console.error(error); process.exitCode = 1; }
  };
  for (const [pid, started] of owned) await attempt(async () => {
    if (startOf(pid)?.started !== started) return;
    const command = commandOf(pid);
    if (command !== null) await terminateTree({ pid, command });
  });
  // 상태 폴더 이름은 실험실이 정한다(harness `s`, showcase `s`·`sb`).
  for (const name of fs.existsSync(root) ? fs.readdirSync(root) : []) {
    await attempt(() => terminateSessionHosts(path.join(root, name, "agent/sessions")));
    await attempt(() => terminateDeployGuards(path.join(root, name)));
  }
  process.exit();
}
