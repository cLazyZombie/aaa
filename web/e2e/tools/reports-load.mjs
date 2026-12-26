// 보고서가 많은 host에 보고서 화면을 여럿 열고 새 보고를 계속 올리면서 CLI 응답 시간과 host CPU를 잰다(t-3499).
// 시험이 아니다: 단언 없이 숫자를 JSON으로 남긴다. 읽는 법은 docs/testing-library-usage-t-3499.md.
//
// 실행(저장소 루트, 웹 빌드와 실행 파일이 지금 소스로 만들어진 뒤):
//   NODE_PATH=<playwright 1.64.1> AAA_BIN=<실행 파일> AAA_LOAD_OUT=<결과.json> node web/e2e/lib/child.mjs web/e2e/tools/reports-load.mjs
//   AAA_LOAD_REPORTS=8000 목록에 보일 보고서 수, AAA_LOAD_SCREENS=3 보고서 화면 수, AAA_LOAD_SECS=60 새 보고를 올리며 재는 시간(초)
//   AAA_LOAD_ARCHIVED=50 보관함에 넣은 판 수
//   AAA_LOAD_ANSWERS=<파일> 이면 목록·용량·정리 후보의 답을 남긴다. 두 실행 파일의 파일을 diff로 견준다
//   AAA_LOAD_PRUNE=1 이면 새 보고를 올리는 동안 정리 미리 보기를 5초마다 함께 부른다
//   AAA_LOAD_SAMPLE=1 이면 재는 중간에 host를 `sample`(macOS)로 5초 떠서 <결과.json>.sample.txt에 둔다
import fs from "node:fs";
import os from "node:os";
import { execFile, execFileSync } from "node:child_process";
import { AA, aaa, base, browser, domIs, env, pairPage, procs, root, sleep, step } from "../lib/harness.mjs";
import { seedHost } from "../lib/bulk-fixture.mjs";

const REPORTS = Number(process.env.AAA_LOAD_REPORTS ?? 8000);
const SCREENS = Number(process.env.AAA_LOAD_SCREENS ?? 3);
const SECS = Number(process.env.AAA_LOAD_SECS ?? 60);
const OUT = process.env.AAA_LOAD_OUT ?? `${root}/reports-load.json`;
// 목록의 보고서 가운데 thread 보고의 몫. thread 보고는 판이 둘, 나머지는 하나다.
const THREADS = Math.floor(REPORTS * 0.44);
const DONE_TASKS = 1500;
const ARCHIVED = Number(process.env.AAA_LOAD_ARCHIVED ?? 50);

const pad = (n) => String(n).padStart(4, "0");
const quantile = (xs, q) => { const s = [...xs].sort((a, b) => a - b); return s.length ? Math.round(s[Math.min(s.length - 1, Math.ceil(s.length * q) - 1)]) : null; };
const summary = (xs) => ({ count: xs.length, p50: quantile(xs, 0.5), p90: quantile(xs, 0.9), p99: quantile(xs, 0.99), max: quantile(xs, 1) });

/** 프로세스가 지금까지 쓴 CPU 초(`ps`의 [[일-]시:]분:초) */
function cpuSeconds(pid) {
  const text = execFileSync("ps", ["-o", "time=", "-p", String(pid)], { encoding: "utf8" }).trim();
  const [days, clock] = text.includes("-") ? text.split("-") : ["0", text];
  return Number(days) * 86_400 + clock.split(":").reduce((n, part) => n * 60 + Number(part), 0);
}
const rssMb = (pid) => Math.round(Number(execFileSync("ps", ["-o", "rss=", "-p", String(pid)], { encoding: "utf8" })) / 1024);

/** CLI 한 번의 벽시계 시간(ms). 실패도 시간과 함께 센다 */
function timed(args) {
  return new Promise((resolve) => {
    const at = performance.now();
    execFile(AA, ["--json", ...args], { env, encoding: "utf8", maxBuffer: 64 << 20 }, (error) => resolve({ ms: performance.now() - at, failed: !!error }));
  });
}

/** 사본 하나: 판끼리 바뀌지 않은 파일은 host처럼 하드링크로 나눈다 */
function copy(dir, name, revision, previous) {
  const at = `${dir}/library/${name}`;
  fs.mkdirSync(at, { recursive: true });
  const files = [["index.html", 2048, false], ["details.md", 1024, true], ["shot.png", 4096, true]];
  for (const [file, size, same] of files) {
    if (previous && same) fs.linkSync(`${dir}/library/${previous}/${file}`, `${at}/${file}`);
    else fs.writeFileSync(`${at}/${file}`, Buffer.alloc(size, `${name}:${revision}:${file} `));
  }
  const manifest = files.map(([path, size]) => ({ path, size, on_agent: false, mime: "", kind: "binary" }));
  fs.writeFileSync(`${dir}/threads/${name}.files.json`, JSON.stringify(manifest));
}

function seed(db, dir, thread, task) {
  const now = Date.now();
  const reports = db.prepare("INSERT INTO library_reports(project,name,live,updated,to_user,title,sent_at,seen_at,from_thread) VALUES('demo',?,?,?,?,?,?,?,?)");
  const ids = db.prepare("INSERT INTO report_ids(project,seq,id,source,revision,ready,deleted) VALUES('demo',?,?,?,?,1,0)");
  const threads = db.prepare("INSERT INTO threads(project,id,status,data,updated_at) VALUES('demo',?,'resolved',?,1)");
  const links = db.prepare("INSERT INTO library_links(id,project,thread,created,expires) VALUES(?,'demo',?,?,?)");
  const archives = db.prepare("INSERT INTO library_archives(project,name) VALUES('demo',?)");
  const done = db.prepare("INSERT INTO task_archive(project,task_id,data) VALUES('demo',?,?)");
  let seq = 0;
  let copies = 0;
  for (let i = 0; i < REPORTS; i++) {
    const isThread = i < THREADS;
    const name = isThread ? `t-${pad(3000 + i)}` : `note-${pad(i)}`;
    const updated = now - (i + 1) * 60_000;
    if (isThread) threads.run(name, JSON.stringify({ ...thread, id: name, title: `이전 작업 ${i}`, status: "resolved", pane: null, launch: null, resolve_pending: null, park: null,
      questions: [], work_dir: `${root}/work/demo/${name}`, cwd: `${root}/work/demo/${name}`, report_hash: `rev-${name}-1`, copy: "complete" }));
    let previous = null;
    for (let v = 0; v < (isThread ? 2 : 1); v++) {
      const id = `r-${pad(++seq)}`;
      copy(dir, id, v, previous);
      if (isThread) fs.writeFileSync(`${dir}/threads/${id}.md`, `[완료] 이전 작업 ${i} 판 ${v}\n`);
      ids.run(seq, id, name, `rev-${name}-${v}`);
      reports.run(id, null, updated, 0, null, null, null, isThread ? name : null);
      if (seq <= ARCHIVED * 7 && seq % 7 === 0) archives.run(id);
      previous = id;
      copies++;
    }
    copy(dir, name, "latest", null);
    if (isThread) fs.writeFileSync(`${dir}/threads/${name}.md`, `[완료] 이전 작업 ${i} 판 1\n`);
    reports.run(name, null, updated, i % 10 === 0 ? 1 : 0, `보고 ${i}`, updated, updated + 1, isThread ? name : null);
    links.run(i.toString(16).padStart(16, "0"), name, updated, now + 30 * 86_400_000);
    copies++;
  }
  for (let i = 0; i < DONE_TASKS; i++) {
    const id = `done-${i}`;
    const name = `note-${pad(THREADS + i)}`;
    done.run(id, JSON.stringify({ task_id: id, task: { ...task, title: `끝난 일 ${i}`, thread: `t-${pad(3000 + i)}` }, reason: "병합", report: null, completed_ms: now - i * 60_000,
      body: `- [x] 끝난 일 ${i} · t-${pad(3000 + i)}\n  ${i % 20 === 0 ? `[자료](library/${name}/index.html)` : "메모 ".repeat(40)}\n`, restored: false, committed: true, removed_sha256: "", history: [] }));
  }
  return copies;
}

/** 페이지가 부른 API를 센다 */
function countCalls() {
  const calls = (window.__calls = []);
  const real = window.fetch;
  window.fetch = function (input, init) {
    const promise = real.call(this, input, init);
    if (String(typeof input === "string" ? input : input.url).endsWith("/api/v1/call")) {
      const row = { op: JSON.parse(init.body).op, at: performance.now(), ms: null };
      calls.push(row);
      const end = () => { row.ms = performance.now() - row.at; };
      promise.then((r) => r.clone().arrayBuffer()).then(end, end);
    }
    return promise;
  };
}

/** 한 구간: CLI 표본을 끊임없이 모으고(셋이 차례로), `publish`면 1초마다 새 보고를 올린다 */
async function measure(label, secs, { publish = false, pages = [], probes = 3 } = {}) {
  const pid = procs.get("host").pid;
  for (const page of pages) await page.evaluate(() => { window.__calls.length = 0; });
  const until = performance.now() + secs * 1000;
  const cpu = cpuSeconds(pid);
  const at = performance.now();
  const cli = [];
  let failed = 0;
  const commands = [["status"], ["pane", "list"], ["thread", "show", "t-3000"]];
  const probe = async (n) => {
    for (let i = n; performance.now() < until; i++) {
      const r = await timed(commands[i % commands.length]);
      cli.push(r.ms);
      failed += r.failed ? 1 : 0;
      await sleep(100); // fixed wait: CLI 표본 사이의 간격이다(기다리는 사건이 없다)
    }
  };
  const uploads = [];
  // fixed wait: 요청 없이 host CPU를 재는 시간이다
  const jobs = probes ? Array.from({ length: probes }, (_, i) => probe(i)) : [sleep(secs * 1000)];
  if (publish) jobs.push((async () => {
    const pending = [];
    for (let i = 0; performance.now() < until; i++) {
      const from = `${root}/fresh-${i % 40}`;
      fs.mkdirSync(from, { recursive: true });
      fs.writeFileSync(`${from}/index.html`, `<!doctype html><p>${label} ${i}</p>`);
      pending.push(timed(["library", "publish", from, "--name", `fresh-${i % 40}`]).then((r) => { uploads.push(r.ms); failed += r.failed ? 1 : 0; }));
      await sleep(1000); // fixed wait: 새 보고를 거는 간격(1초마다)이다
    }
    await Promise.all(pending);
  })());
  // 모든 사본을 새로 읽는 정리 미리 보기를 5초마다 섞는다
  const prunes = [];
  if (process.env.AAA_LOAD_PRUNE && publish) jobs.push((async () => {
    while (performance.now() < until) {
      const r = await timed(["library", "prune", "--dry-run"]);
      prunes.push(r.ms);
      failed += r.failed ? 1 : 0;
      await sleep(5000); // fixed wait: 정리 미리 보기를 거는 간격이다
    }
  })());
  // fixed wait: 구간 중간에 표본을 뜬다
  if (process.env.AAA_LOAD_SAMPLE && publish && process.platform === "darwin") jobs.push(sleep(secs * 400).then(() =>
    new Promise((resolve) => execFile("/usr/bin/sample", [String(pid), "5", "-file", `${OUT}.sample.txt`], () => resolve()))));
  await Promise.all(jobs);
  const wall = (performance.now() - at) / 1000;
  const web = {};
  for (const page of pages) for (const c of await page.evaluate(() => window.__calls)) (web[c.op] ??= []).push(c.ms ?? Infinity);
  const result = { label, secs: Math.round(wall), cli_ms: summary(cli), publish_ms: summary(uploads), prune_ms: summary(prunes), failed,
    host_cpu_percent: Math.round(((cpuSeconds(pid) - cpu) / wall) * 100), host_rss_mb: rssMb(pid), load: os.loadavg().map((n) => Math.round(n)),
    web: Object.fromEntries(Object.entries(web).map(([op, xs]) => [op, { ...summary(xs.filter(Number.isFinite)), unanswered: xs.filter((x) => !Number.isFinite(x)).length }])) };
  console.log(`load ${JSON.stringify(result)}`);
  return result;
}

/** 목록·용량·정리 후보의 답을 파일로 남긴다. 두 실행 파일의 답을 diff로 견준다(시각처럼 실행마다 다른 칸은 뺀다) */
async function answers(page, out) {
  const ask = (request) => page.evaluate(async (request) => (await (await fetch("/api/v1/call", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(request) })).json()), request);
  const steady = (value) => JSON.parse(JSON.stringify(value, (key, v) => (["updated_at_ms", "link", "expires_ms", "created_ms"].includes(key) ? undefined : v)));
  const retention = (await ask({ op: "library_retention" })).ok;
  const result = { usage: await ask({ op: "library_usage" }), reports: await ask({ op: "library_reports", project: null }) };
  for (const days of [1, 2, 4]) result[`older_than_${days}`] = await ask({ op: "library_prune_preview", project: null, older_than_days: days });
  await ask({ op: "library_retention_set", max_days: 3, max_mb: 40, expected: retention.rev });
  result.capacity = await ask({ op: "library_prune_preview", project: null, older_than_days: null });
  const names = result.capacity.ok?.candidates?.slice(0, 20).map((c) => c.name) ?? [];
  console.log(`answers ${JSON.stringify({ reports: result.reports.ok?.reports?.length, candidates: Object.fromEntries(Object.entries(result).map(([k, v]) => [k, v.ok?.candidates?.length ?? null])), first: names.slice(0, 3), errors: Object.entries(result).filter(([, v]) => !v.ok).map(([k, v]) => [k, v]) })}`);
  fs.writeFileSync(out, `${JSON.stringify(steady(result), null, 1)}\n`);
}

export default async function () {
  const result = { at: new Date().toISOString(), version: execFileSync(AA, ["--version"], { encoding: "utf8" }).trim(), reports: REPORTS, screens: SCREENS, archived: ARCHIVED, phases: [] };
  await step("보고서 자료", async () => {
    aaa("project", "create", "demo");
    fs.writeFileSync(`${root}/load-task.md`, "측정\n");
    aaa("task", "add", "끝난 일 원본");
    const task = aaa("task", "list").tasks[0];
    const t = aaa("thread", "start", "demo", "--title", "원본", "--machine", "labA", "--profile", "fake", "--kind", "dir", "--task-file", `${root}/load-task.md`);
    const dir = `${root}/projects/demo`;
    fs.mkdirSync(`${dir}/library`, { recursive: true });
    await seedHost((db) => {
      const thread = JSON.parse(db.prepare("SELECT data FROM threads WHERE id=?").get(t.id).data);
      result.copies = seed(db, dir, thread, task);
    });
  }, { always: true });
  const save = () => fs.writeFileSync(OUT, `${JSON.stringify(result, null, 2)}\n`);
  // 단계 시한(2분)은 시험용이다. 느린 판을 끝까지 재려고 아래는 단계 밖에서 돈다.
  result.phases.push(await measure("화면 없음", Math.min(10, SECS)));
  save();
  const pages = [];
  for (let i = 0; i < SCREENS; i++) {
    const { page } = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 }, { serviceWorkers: "block", init: countCalls });
    await page.goto(`${base}#reports`);
    await domIs(page, "보고서 목록", () => document.querySelector('[data-testid="reports-panel"]')?.dataset.status === "ready", null, 300_000);
    pages.push(page);
  }
  result.phases.push(await measure("화면 열림", Math.min(10, SECS), { pages }));
  if (process.env.AAA_LOAD_ANSWERS) await answers(pages[0], process.env.AAA_LOAD_ANSWERS);
  // CLI 표본 없이 host가 스스로 쓰는 CPU
  result.phases.push(await measure("화면 열림, 요청 없음", Math.min(10, SECS), { pages, probes: 0 }));
  save();
  result.phases.push(await measure("화면 열림, 1초마다 새 보고", SECS, { publish: true, pages }));
  save();
  const ask = (op) => pages[0].evaluate(async (op) => (await (await fetch("/api/v1/call", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ op }) })).json()).ok, op);
  result.usage = await ask("library_usage");
  save();
}
