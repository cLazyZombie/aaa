// 대화 첨부는 저장 → 초안의 @경로 → 보내기 → coordinator의 파일 읽기까지 실제 host·agent로 본다.
// 참고: herdr-web-ui Composer(onPaste/onDrop/uploadImages), compose(imageMention/insertLeadingMention).
import fs from "node:fs";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import { finishFixtureFollowups, aaa, step, browser, webkit, pairPage, inList, domIs, root, repo, AA, procs, sentFrames, waitOutput, shot, until } from "../lib/harness.mjs";
import { pairDevice } from "../lib/devices.mjs";

// CODEX_HOME: agent가 Codex 대화 기록을 읽는 폴더(실험실 안, 실제 ~/.codex는 건드리지 않는다)
export const labEnv = { AAA_TEST_DETECT_GRACE_MS: "0", CODEX_HOME: `${root}/codex` };
/** 웹 ChatComposer `STUCK_MS`·`SLOW_MS`: 전달 확인이 없어 탈출구를 보이는 때, 전달 뒤 보내짐 증거를 기다리는 때. Playwright 시계로 넘긴다 */
const STUCK_MS = 3000;
const SLOW_MS = 10_000;

async function openChat(p, label = "composer") {
  await inList(p, `pane-${label}`);
  if (await p.getByTestId("chat-composer").count() === 0) await p.getByTestId("chat-toggle").click();
  await p.getByTestId("chat-composer").waitFor();
  await domIs(p, "입력 가능", () => !document.querySelector('[aria-label="그림 첨부"]')?.disabled);
  return p.getByRole("textbox", { name: "메시지", exact: true });
}
// 긴 탭 입력까지 쌓이면 첫 글과 seed 그림은 앞 쪽에 있다. 실제 앞 쪽을 읽고 원래 단언을 한다.
async function readSeedPage(page) {
  const start = page.getByTestId("chat-history-start");
  await start.filter({ hasText: /처음이다|앞 기록/ }).waitFor();
  if (await start.locator(".chat-older").count()) {
    await start.locator(".chat-older").evaluate(button => button.click());
    await start.filter({ hasText: "처음이다" }).waitFor();
  }
}
async function fileEvent(box, type, png, text = "", name = "clipboard.png") {
  return box.evaluate((el, { type, b64, text, name }) => {
    const dt = new DataTransfer();
    dt.items.add(new File([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))], name, { type: "image/png" }));
    if (text) dt.setData("text/plain", text);
    if (type === "drop") el.dispatchEvent(new DragEvent("dragover", { dataTransfer: dt, bubbles: true, cancelable: true }));
    const event = type === "paste" ? new ClipboardEvent(type, { clipboardData: dt, bubbles: true, cancelable: true }) : new DragEvent(type, { dataTransfer: dt, bubbles: true, cancelable: true });
    el.dispatchEvent(event);
    return event.defaultPrevented;
  }, { type, b64: png.toString("base64"), text, name });
}

export default async function ({ page }) {
  const project = `${root}/projects/images`;
  const receipts = `${root}/composer-received.json`;
  const transcript = `${root}/claude/projects/-lab-composer/chat.jsonl`;
  const hold = `${root}/hold-chat`;
  const chatLine = (text) => JSON.stringify({ type: "user", message: { content: text } }) + "\n";
  await step("대화 첨부 실험실 준비", async () => {
    aaa("project", "create", "images");
    fs.mkdirSync(`${root}/claude/projects/-lab-composer`, { recursive: true });
    fs.mkdirSync(`${project}/uploads`, { recursive: true });
    const seed = await page.evaluate(() => {
      const canvas = document.createElement("canvas"); canvas.width = 640; canvas.height = 360;
      const c = canvas.getContext("2d"); c.fillStyle = "#19639b"; c.fillRect(0, 0, 640, 360);
      c.fillStyle = "#41b3a3"; c.fillRect(320, 0, 320, 360);
      c.fillStyle = "white"; c.font = "bold 40px sans-serif"; c.fillText("첨부 이미지", 72, 182);
      return canvas.toDataURL("image/png").split(",")[1];
    });
    fs.writeFileSync(`${project}/uploads/seed.png`, Buffer.from(seed, "base64"));
    fs.writeFileSync(transcript, chatLine("같은 글 재전송") + chatLine(`@${project}/uploads/seed.png`));
    // agent 입력 경계: bracketed paste 안의 CR은 줄바꿈, 바깥 CR만 제출이다. 받은 @경로를 실제로 연다.
    fs.writeFileSync(`${root}/composer.py`, `import os, sys, json, re, hashlib, subprocess
buf=b''; text=b''; depth=0; count=0
print('\\033[?2004hcomposer-ready', flush=True)
while True:
    chunk=os.read(0, 4096)
    if not chunk: break
    buf+=chunk
    while buf:
        if buf.startswith(b'\\x1b'):
            if len(buf)<6: break
            if buf[:6] in (b'\\x1b[200~',b'\\x1b[201~'):
                depth += 1 if buf[:6]==b'\\x1b[200~' else -1
                buf=buf[6:]; continue
        ch=buf[:1]; buf=buf[1:]
        if ch==b'\\r' and depth==0:
            if re.search(rb'(?:^|\\s)@\\S+$',text):
                print('\\r\\nCMP_MENTION_SELECTED',flush=True); continue
            message=text.decode(); text=b''; count+=1
            paths=re.findall(r'@([^\\s]+)',message)
            images=[{'path':p,'sha256':hashlib.sha256(open(p,'rb').read()).hexdigest()} for p in paths]
            open(sys.argv[2],'w').write(json.dumps({'text':message,'images':images},ensure_ascii=False))
            hook=lambda event: subprocess.run([sys.argv[1],'hook','--agent','claude',json.dumps({'hook_event_name':event,'session_id':'composer'})],check=True,stdout=subprocess.DEVNULL)
            # hold: Claude가 받지 못한 것처럼(기록·hook 없음). -queue: 작업 중이라 대기열에 넣는다(Claude는 넣자마자 적는다)
            if not os.path.exists(sys.argv[4]):
                queue=os.path.exists(sys.argv[4]+'-queue')
                recorded=message.replace('\\t','    ')
                recorded='<pasted_content id="local_408">\\n'+recorded+'\\n</pasted_content id="local_408">' if '\\n' in recorded else recorded
                line={'type':'queue-operation','operation':'enqueue','content':recorded} if queue else {'type':'user','message':{'content':recorded}}
                with open(sys.argv[3],'a') as f: f.write(json.dumps(line,ensure_ascii=False)+'\\n')
                if not queue: hook('UserPromptSubmit')
            print('\\r\\nCMP_RECEIVED_'+str(count),flush=True)
        else: text+=b'\\n' if ch==b'\\r' else ch
`);
    aaa("tab", "create", "--machine", "labA", "--label", "composer", "--cwd", project, "--", "/bin/sh", "-c",
      `"$0" hook --agent claude '{"hook_event_name":"SessionStart","session_id":"composer","source":"startup","transcript_path":"${transcript}"}'; stty raw -echo; exec python3 "$1" "$0" "$2" "$3" "$4"`, AA, `${root}/composer.py`, receipts, transcript, hold);
    await waitOutput("composer", "composer-ready");
  }, { always: true });

  let received = 0;
  const press = (p) => p.getByRole("button", { name: "메시지 보내기", exact: true }).click();
  const submit = async (p) => {
    await press(p);
    await waitOutput("composer", `CMP_RECEIVED_${++received}`);
    await domIs(p, "전송 완료", () => document.querySelector('[aria-label="메시지"]').value === "");
    return JSON.parse(fs.readFileSync(receipts, "utf8"));
  };

  await step("재로딩 중 예약된 자동화 조회: 끝나는 문서에서 후속 fetch를 시작하지 않는다(WebKit)", async () => {
    const wk = await webkit.launch();
    let release;
    const gate = new Promise(resolve => { release = resolve; });
    let reached;
    const held = new Promise(resolve => { reached = resolve; });
    let first = true;
    try {
      const client = await pairPage(wk, aaa("web", "pair").code, { width: 1280, height: 800 }, {
        serviceWorkers: "block",
        route: ["**/api/v1/call", async route => {
          if (first && route.request().postDataJSON()?.op === "projects") {
            first = false;
            reached();
            await gate;
          }
          await route.continue().catch(() => {}); // 이전 문서의 요청은 reload가 이미 취소했다.
        }],
      });
      await held;
      // events 연결과 첫 snapshot이 각각 요청한 조회를 하나로 합친 채 첫 HTTP 응답을 보류한다.
      await inList(client.page, "pane-composer");
      await client.page.reload();
      release();
      await openChat(client.page);
      assert.deepEqual(client.errors, [], "문서 종료 뒤 예약된 조회의 페이지 오류");
      const hiddenCalls = await client.page.evaluate(() => {
        const fetch = window.fetch;
        let calls = 0;
        window.fetch = (...args) => { calls++; return fetch(...args); };
        window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: true }));
        window.dispatchEvent(new Event("aaa:automations-changed"));
        window.fetch = fetch;
        return calls;
      });
      assert.equal(hiddenCalls, 0, "끝난 문서에 온 갱신 사건은 조회를 시작하지 않는다");
      const resumed = client.page.waitForRequest(r => r.url().endsWith("/api/v1/call") && r.postDataJSON()?.op === "projects");
      await client.page.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true })));
      await resumed;
      assert.deepEqual(client.errors, [], "pageshow 뒤 조회 재개");
      await client.page.context().close();
    } finally {
      release();
      await wk.close();
    }
  });

  await step("종료 시작의 완료 응답: WebKit 실제 reload에서 projects 뒤 routines를 시작하지 않는다", async () => {
    const wk = await webkit.launch();
    const trace = [];
    let client;
    try {
      client = await pairPage(wk, aaa("web", "pair").code, { width: 1280, height: 800 }, {
        serviceWorkers: "block",
        onPage: (p) => {
          p.on("console", (message) => {
            if (message.text().startsWith("API-EXIT ")) trace.push(message.text());
          });
          p.on("pageerror", (error) => trace.push(`pageerror ${error.stack}`));
          p.on("requestfailed", (request) => {
            if (new URL(request.url()).pathname === "/api/v1/call") trace.push(`failed ${request.failure()?.errorText}`);
          });
        },
        init: () => {
          const returning = sessionStorage.getItem("api-exit-returning") === "yes";
          let leaving = false;
          let first = true;
          const original = window.fetch;
          window.fetch = async (input, options) => {
            let op;
            try { op = JSON.parse(options?.body ?? "null")?.op; } catch {}
            if (leaving && !options?.keepalive) console.log(`API-EXIT fetch ${op ?? String(input)}`);
            const response = await original(input, options);
            if (!returning && first && op === "projects") {
              first = false;
              // 실제 HTTP 응답은 받되 JSON 완료를 종료 시작 사건까지 보류한다.
              const body = await response.clone().json();
              response.json = () => new Promise(resolve => {
                window.__projectsHeld = true;
                window.__releaseProjects = () => resolve(body);
              });
            }
            return response;
          };
          window.addEventListener("beforeunload", () => {
            leaving = true;
            sessionStorage.setItem("api-exit-returning", "yes");
            console.log("API-EXIT beforeunload");
            window.__releaseProjects?.();
          });
          window.addEventListener("pagehide", () => console.log("API-EXIT pagehide"));
        },
      });
      const p = client.page;
      await p.waitForFunction(() => window.__projectsHeld === true);
      const resumed = p.waitForResponse(response => response.url().endsWith("/api/v1/call")
        && response.request().postDataJSON()?.op === "routines").then(response => response.json());
      await p.reload();
      await openChat(p);
      assert.equal((await resumed).ok?.kind, "routines", "새 문서는 실제 후속 조회를 다시 실행한다");
      console.log("API-EXIT trace", JSON.stringify(trace));
      assert.ok(trace.includes("API-EXIT beforeunload"), "실제 종료 시작 사건");
      assert.deepEqual(trace.filter(line => line.startsWith("API-EXIT fetch ")), [], "종료 시작 뒤 실제 fetch를 시작했다");
      assert.deepEqual(client.errors, [], "실제 reload의 처리되지 않은 오류");
    } finally {
      fs.writeFileSync(`${root}/api-exit-trace.json`, JSON.stringify(trace, null, 2));
      await client?.page.context().close();
      await wk.close();
    }
  });

  // t-1894 착지 gate: 부하 아래 끝나는 문서가 터미널에 다시 붙으며 압축 Worker(blob)를 만들어 WebKit이
  // 「Cannot load blob … access control checks」 페이지 오류를 냈다. 떠나기 시작한 뒤에는 새 연결·Worker를 만들지 않는다.
  await step("종료 문서의 터미널: WebKit에서 떠나기 시작한 뒤 끊긴 터미널은 압축 Worker·연결을 새로 만들지 않고 pageshow 뒤 다시 붙는다", async () => {
    const wk = await webkit.launch();
    const routes = [];
    try {
      const client = await pairPage(wk, aaa("web", "pair").code, { width: 1280, height: 800 }, {
        serviceWorkers: "block",
        init: () => {
          const Original = window.Worker;
          window.__terminalWorkers = 0;
          window.Worker = function (url, options) {
            if (options?.name === "aaa-terminal-inflate") window.__terminalWorkers++;
            return new Original(url, options);
          };
          window.Worker.prototype = Original.prototype;
        },
        wsRoute: [/\/api\/v1\/panes\//, (ws) => { ws.connectToServer(); routes.push(ws); }],
      });
      const p = client.page;
      await openChat(p);
      await until("터미널 연결과 압축 Worker", async () => routes.length > 0 && await p.evaluate(() => window.__terminalWorkers) > 0, 30_000);
      const workers = await p.evaluate(() => window.__terminalWorkers);
      const opened = routes.length;
      await p.evaluate(() => window.dispatchEvent(new Event("beforeunload")));
      await routes.at(-1).close({ code: 4000, reason: "e2e: 떠나는 문서의 끊김" });
      // 다시 붙기 타이머가 돈 뒤의 판단: 미룬 표지 또는 새 연결 중 먼저 온 것(sleep으로 타이머를 어림하지 않는다)
      await until("떠나는 문서의 다시 붙기 판단", async () => routes.length > opened
        || await p.evaluate(() => document.querySelector("[data-testid=terminal]")?.dataset.retry === "page-closed"), 30_000);
      assert.equal(await p.evaluate(() => window.__terminalWorkers), workers, "끝나는 문서는 압축 Worker를 새로 만들지 않는다");
      assert.equal(routes.length, opened, "끝나는 문서는 터미널 연결을 새로 열지 않는다");
      await p.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true })));
      await until("pageshow 뒤 다시 붙음", async () => routes.length === opened + 1, 30_000);
      await until("다시 붙은 연결의 압축 Worker", async () => await p.evaluate(() => window.__terminalWorkers) === workers + 1, 30_000);
      assert.deepEqual(client.errors, [], "떠나는 문서의 터미널 끊김에 페이지 오류가 없다");
      await client.page.context().close();
    } finally {
      await wk.close();
    }
  });

  await step("종료 문서 API: WebKit pagehide 뒤 tasks·asks 조회를 시작하지 않고 pageshow 뒤 다시 읽는다", async () => {
    const wk = await webkit.launch();
    try {
      const client = await pairPage(wk, aaa("web", "pair").code, { width: 1280, height: 800 }, {
        serviceWorkers: "block",
        init: () => {
          window.__apiEventSockets = [];
          const WS = window.WebSocket;
          window.WebSocket = class extends WS {
            constructor(...args) {
              super(...args);
              if (String(args[0]).endsWith("/api/v1/events")) window.__apiEventSockets.push(this);
            }
          };
        },
      });
      const p = client.page;
      const receive = op => p.waitForResponse(r => r.url().endsWith("/api/v1/call") && r.request().postDataJSON()?.op === op).then(r => r.finished());
      const notify = () => p.evaluate(() => {
        const socket = window.__apiEventSockets.find(s => s.readyState === WebSocket.OPEN);
        if (!socket) throw new Error("실제 앱 events 연결이 없다");
        for (const event of [{ ev: "tasks", sha256: "0".repeat(64) }, { ev: "asks", requests: 0 }]) {
          socket.dispatchEvent(new MessageEvent("message", { data: JSON.stringify(event) }));
        }
      });
      await p.waitForFunction(() => window.__apiEventSockets.some(s => s.readyState === WebSocket.OPEN));
      // t-0590: 숨긴 알림함 대신 계속 쓰는 「답할 것」 조회로 종료 경계를 검사한다.
      // 먼저 실제 두 조회가 가능한 연결·구독인지 확인한다. listener 부재로 숨김 검사가 통과하면 안 된다.
      await Promise.all([receive("tasks"), receive("asks"), notify()]);
      const hiddenCalls = await p.evaluate(() => {
        const original = window.fetch;
        const calls = [];
        window.fetch = (input, options) => {
          if (!options?.keepalive && new URL(String(input), location.href).pathname.startsWith("/api/")) {
            calls.push(options?.body ?? String(input));
          }
          return original(input, options);
        };
        try {
          window.dispatchEvent(new PageTransitionEvent("pagehide", { persisted: true }));
          const socket = window.__apiEventSockets.find(s => s.readyState === WebSocket.OPEN);
          for (const event of [{ ev: "tasks", sha256: "0".repeat(64) }, { ev: "asks", requests: 0 }, { ev: "asks", requests: 0 }]) {
            socket.dispatchEvent(new MessageEvent("message", { data: JSON.stringify(event) }));
          }
          return calls;
        } finally { window.fetch = original; }
      });
      assert.deepEqual(hiddenCalls, [], "끝나는 문서에서 일반 앱 API를 시작했다");
      await p.evaluate(() => window.dispatchEvent(new PageTransitionEvent("pageshow", { persisted: true })));
      await Promise.all([receive("tasks"), receive("asks"), notify()]);
      assert.deepEqual(client.errors, [], "문서 복귀 뒤 처리되지 않은 오류");
      await p.context().close();
    } finally { await wk.close(); }
  });

  await step("WebCrypto 없는 연결도 짧은 탭·여러 줄 글은 기존 수신 비교로 보낸다", async () => {
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 });
    const p = client.page;
    const box = await openChat(p);
    await p.evaluate(() => {
      Object.defineProperty(crypto, "subtle", { value: undefined });
      Object.defineProperty(crypto, "randomUUID", { value: undefined });
    });
    await box.fill("짧은 호환 입력\t결과\n다음 줄");
    await submit(p);
    await domIs(p, "해시 없는 탭 입력의 수신", () => !document.querySelector(".chat-msg.user.is-pending"));
    if (client.errors.length) throw new Error(client.errors.join("; "));
    await p.context().close();
  });

  await step("긴 글 수신: 4천 자 표시 상한 뒤에도 대기 말이 정리되고 같은 앞부분의 다른 글은 확인이 아니다", async () => {
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 });
    const p = client.page;
    const box = await openChat(p);
    await domIs(p, "기존 기록 준비", () => document.querySelector('[data-role="user"]')?.textContent.includes("같은 글 재전송"));
    const message = "긴 합성 글 ".repeat(700) + "진짜 끝";
    await box.fill(message);
    fs.writeFileSync(hold, "hold");
    await press(p);
    await waitOutput("composer", `CMP_RECEIVED_${++received}`);
    fs.appendFileSync(transcript, chatLine(message.slice(0, -4) + "다른 끝"));
    await domIs(p, "다른 긴 글은 확인 아님", () => [...document.querySelectorAll('[data-role="user"]:not(.is-pending)')].some((el) => el.textContent.includes("긴 합성 글")));
    assert.equal(await p.locator(".chat-msg.user.is-pending").count(), 1, "같은 앞부분은 온전한 수신 증거가 아니다");
    fs.appendFileSync(transcript, chatLine(message));
    await domIs(p, "긴 글도 온전한 수신 확인", () => document.querySelector('[aria-label="메시지"]').value === "" && !document.querySelector(".chat-msg.user.is-pending"));
    fs.unlinkSync(hold);
    await p.context().close();
  });

  // 운영 기록의 원인: 웹이 보낸 탭 14개가 Claude JSONL에서 각각 공백 네 칸이 됐다(t-1314).
  // 화면용 4천 자 상한을 넘겨, 앞부분 비교가 아닌 전체 해시로 같은 글만 확인하는지 본다.
  for (const [name, engine] of [["Chromium", browser], ["WebKit", webkit]]) {
    let owned, client, p, saved;
    const marker = `탭 수신 ${name}`;
    const message = `${marker}\n` + "검증\t결과\t경과\n".repeat(500) + "실제 끝";
    const expanded = message.replace(/\t/g, "    ");
    try {
      await step(`${name}: 탭 수신 화면 준비`, async () => {
        owned = engine === webkit ? await engine.launch() : null;
        client = await pairPage(owned ?? engine, aaa("web", "pair").code, { width: 1280, height: 800 });
        p = client.page;
        await openChat(p);
      });
      await step(`${name}: 긴 탭 붙여넣기 수신과 같은 앞부분 거부`, async () => {
        const box = await openChat(p);
        fs.writeFileSync(hold, "hold");
        await box.fill(message);
        await press(p);
        await waitOutput("composer", `CMP_RECEIVED_${++received}`);
        assert.equal(JSON.parse(fs.readFileSync(receipts, "utf8")).text, message, "실제 전송 원문의 탭은 보존한다");
        await domIs(p, "탭 글 대기 표시", () => document.querySelector('[data-testid="chat-pending"]')?.dataset.stage === "sent");
        saved = await p.evaluate(text => {
          const key = Object.keys(sessionStorage).find(key => key.startsWith("aaa:chat-pending:") && sessionStorage.getItem(key).includes(text));
          return { key, list: JSON.parse(sessionStorage.getItem(key)) };
        }, marker);
        fs.appendFileSync(transcript, chatLine(expanded.slice(0, -4) + "다른 끝"));
        await domIs(p, "같은 앞부분의 다른 탭 글 도착", marker => [...document.querySelectorAll('[data-role="user"]:not(.is-pending)')].some(el => el.textContent.includes(marker)), marker);
        assert.equal(await p.locator(".chat-msg.user.is-pending").count(), 1);
        const wrapped = `<pasted_content id="tabs">\n${expanded}\n</pasted_content id="tabs">`;
        fs.appendFileSync(transcript, chatLine(wrapped));
        await domIs(p, "탭 변환된 전체 글 수신 뒤 대기 없음", () => !document.querySelector(".chat-msg.user.is-pending"));
      });
      await step(`${name}: 탭 경고 복구와 연속 전송의 새로고침 수신 차례`, async () => {
        // 수리 전 저장된 경고를 그대로 되살린다. 보조 해시가 없는 구판 sessionStorage도 새로고침하면 정리한다.
        await p.evaluate(({ key, list }) => sessionStorage.setItem(key, JSON.stringify(list.map(({ tabHash, ...item }) => ({ ...item, stale: true })))), saved);
        await p.reload();
        await openChat(p);
        await domIs(p, "구판의 잘못된 경고도 수신 확인 뒤 저장소에서 제거", key => !sessionStorage.getItem(key)
          && !document.querySelector('[data-testid="chat-pending"]'), saved.key);

        // 같은 글을 탭·공백 꼴로 두 번 보냈다면 기록 한 건은 첫 대기 말만 확인한다.
        const hash = crypto.createHash("sha256").update(expanded).digest("hex");
        await p.evaluate(({ key, list, expanded, hash }) => {
          const { tabHash, ...first } = list[0];
          sessionStorage.setItem(key, JSON.stringify([first, { ...first, id: first.id + 1, text: expanded, hash }]));
        }, { ...saved, expanded, hash });
        await p.reload();
        await openChat(p);
        await domIs(p, "복원 수신 판정 완료", key => {
          const list = JSON.parse(sessionStorage.getItem(key) ?? "[]");
          return list.length === 0 || (list.length === 1 && list[0].before === 1);
        }, saved.key);
        assert.equal(await p.locator(".chat-msg.user.is-pending").count(), 1, "수신 한 건으로 대기 두 건을 없애면 안 된다");
        fs.appendFileSync(transcript, chatLine(expanded));
        await domIs(p, "두 번째 실제 기록 뒤 남은 대기도 제거", key => !sessionStorage.getItem(key)
          && !document.querySelector('[data-testid="chat-pending"]'), saved.key);
        assert.deepEqual(client.errors, []);
      });
    } finally {
      if (fs.existsSync(hold)) fs.unlinkSync(hold);
      await p?.context().close();
      await owned?.close();
    }
  }

  await step("Claude 내부 알림은 사용자 말·수신 확인에서 제외하고 사람이 같은 모양을 보낸 글은 보존한다", async () => {
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 390, height: 844 });
    const p = client.page;
    const box = await openChat(p);
    await readSeedPage(p);
    await domIs(p, "기존 기록 준비", () => document.querySelector('[data-role="user"]')?.textContent.includes("같은 글 재전송"));
    const before = await p.locator('[data-role="user"]').count();
    const text = "<task-notification><task-id>task-1</task-id><status>completed</status><summary>사람이 인용한 알림 예시</summary></task-notification>";
    fs.writeFileSync(hold, "hold");
    await box.fill(text);
    await press(p);
    await waitOutput("composer", `CMP_RECEIVED_${++received}`);
    fs.appendFileSync(transcript, JSON.stringify({ type: "user", origin: { kind: "task-notification", producer: "session-task" }, message: { role: "user", content: text } }) + "\n"
      + JSON.stringify({ type: "assistant", message: { content: [{ type: "text", text: "알림 경계 확인" }] } }) + "\n");
    await domIs(p, "내부 알림 뒤 기록 갱신", () => [...document.querySelectorAll('[data-role="assistant"]')].some(el => el.textContent.includes("알림 경계 확인")));
    assert.equal(await p.locator('[data-role="user"]:not(.is-pending)').count(), before, "비사람 알림은 사용자 말풍선에서 제외");
    assert.equal(await p.locator(".chat-msg.user.is-pending").count(), 1, "내부 알림은 수신 증거가 아니다");
    fs.appendFileSync(transcript, JSON.stringify({ type: "user", origin: { kind: "human" }, message: { role: "user", content: text } }) + "\n");
    await domIs(p, "사람이 보낸 알림 예시 수신", () => document.querySelector('[aria-label="메시지"]').value === "" && !document.querySelector(".chat-msg.user.is-pending"));
    assert.equal(await p.locator('[data-role="user"]').count(), before + 1);
    await shot(p, "claude-internal-notification-literal-mobile");
    fs.unlinkSync(hold);
    await p.context().close();
  });

  await step("그림만 보내기: 마지막 @경로의 자동완성을 닫고 한 번 제출한다", async () => {
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 });
    const box = await openChat(client.page);
    await box.fill("");
    await fileEvent(box, "paste", fs.readFileSync(`${root}/pic.png`));
    await domIs(client.page, "그림만 첨부 완료", () => document.querySelector(".composer-attachment")?.classList.contains("is-ready"));
    const path = (await box.inputValue()).trim().slice(1);
    const got = await submit(client.page);
    if (got.images.length !== 1 || got.images[0].path !== path || got.text.trim() !== `@${path}`) throw new Error("그림만 보낸 글이 바뀌었다");
    await client.page.context().close();
  });

  await step("첨부 기록: @경로 링크·썸네일은 같은 pane의 허용 파일을 열고 확대한다", async () => {
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 390, height: 844 });
    const p = client.page;
    await openChat(p);
    await readSeedPage(p);
    const got = { images: [{ path: `${project}/uploads/seed.png` }] };
    const link = p.getByTestId("chat").locator(".markdown-file").filter({ hasText: got.images[0].path });
    const thumb = p.getByRole("button", { name: "첨부 그림 확대", exact: true }).filter({ has: p.getByAltText("seed.png", { exact: true }) });
    await thumb.waitFor();
    await thumb.scrollIntoViewIfNeeded();
    await thumb.locator("img").evaluate((img) => img.decode());
    const clipped = await thumb.evaluate((el) => {
      const b = el.getBoundingClientRect(), i = el.querySelector("img").getBoundingClientRect();
      return i.height < 80 || i.bottom > b.bottom + 1 || i.right > b.right + 1;
    });
    if (clipped) throw new Error("썸네일이 단추 높이에 잘렸다");
    await shot(p, "chat-image-thumbnail-phone");
    await link.click();
    await domIs(p, "첨부 경로 보기", () => document.querySelector('[data-testid="file-viewer"] img')?.naturalWidth > 0);
    await p.keyboard.press("Escape");
    await p.getByTestId("file-viewer").waitFor({ state: "detached" });
    await thumb.click();
    await domIs(p, "첨부 그림 확대", () => document.querySelector('[data-testid="file-viewer"] img')?.naturalWidth > 0);
    await p.getByTestId("file-viewer").evaluate((el) => Promise.all(el.getAnimations().map((a) => a.finished)));
    await shot(p, "chat-image-expanded-phone");
    await p.keyboard.press("Escape");
    await p.getByTestId("file-viewer").waitFor({ state: "detached" });
    if (!await thumb.evaluate((el) => el === document.activeElement)) throw new Error("확대 닫기 뒤 썸네일 focus를 잃었다");
    await p.context().close();
  });

  await step("초안 첨부 확대: 업로드 중에 열고 Esc로 닫으며, 드롭·삭제·복원 뒤에도 그림을 고른다", async () => {
    const { promise: uploadGate, resolve: releaseUpload } = Promise.withResolvers();
    const uploadUrl = "**/api/v1/panes/*/image";
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 }, {
      serviceWorkers: "block",
      route: [uploadUrl, async (route) => {
        await uploadGate;
        await route.continue();
      }],
    });
    const p = client.page;
    const viewer = p.getByTestId("file-viewer");
    const composer = p.getByTestId("chat-composer");
    const enlarge = composer.getByRole("button", { name: "첨부 그림 확대", exact: true });
    const first = enlarge.filter({ has: p.getByAltText("clipboard.png", { exact: true }) });
    const second = enlarge.filter({ has: p.getByAltText("dropped.png", { exact: true }) });
    const shownWidth = () => viewer.locator("img").evaluate(async (img) => {
      await img.decode();
      return img.naturalWidth;
    });
    const box = await openChat(p);
    try {
      await box.fill("보내기 전 초안");
      const upload = p.waitForRequest(uploadUrl);
      assert.equal(await fileEvent(box, "paste", fs.readFileSync(`${root}/pic.png`)), true);
      await upload;
      await first.press("Enter");
      assert.equal(await shownWidth(), 1);
      assert.match(await viewer.locator("img").getAttribute("src"), /^blob:/);
      await p.keyboard.press("Escape");
      await viewer.waitFor({ state: "detached" });
      assert.equal(await first.evaluate((el) => el === document.activeElement), true);
      assert.equal(await box.inputValue(), "보내기 전 초안");

      assert.equal(await fileEvent(box, "drop", fs.readFileSync(`${project}/uploads/seed.png`), "", "dropped.png"), true);
      releaseUpload();
      await domIs(p, "두 첨부 경로 삽입", () => document.querySelectorAll(".composer-attachment.is-ready").length === 2);
      await second.click();
      assert.equal(await shownWidth(), 640);
      await p.keyboard.press("Escape");
      await viewer.waitFor({ state: "detached" });

      const draftWithBoth = await box.inputValue();
      const remove = composer.getByRole("button", { name: "clipboard.png 첨부 삭제", exact: true });
      await remove.click();
      await first.waitFor({ state: "detached" });
      assert.equal(await viewer.count(), 0, "첨부 삭제는 파일 뷰어를 열지 않는다");
      assert.equal(await enlarge.count(), 1);
      const draft = draftWithBoth.slice(draftWithBoth.indexOf(" ") + 1);
      assert.equal(await box.inputValue(), draft, "선택한 그림의 경로만 초안에서 뺀다");

      await p.reload();
      const restored = await openChat(p);
      assert.equal(await restored.inputValue(), draft);
      await enlarge.click();
      assert.equal(await shownWidth(), 640, "복원된 그림도 같은 파일 뷰어에서 연다");
      await p.keyboard.press("Escape");
      await viewer.waitFor({ state: "detached" });
      assert.deepEqual(client.errors, []);
      await p.context().close();
    } finally {
      releaseUpload();
    }
  });

  await step("초안 첨부 확대: iPhone Safari와 홈 화면 앱에서 탭으로 열고 닫는다", async () => {
    const wk = await webkit.launch();
    try {
      for (const standalone of [false, true]) {
        const client = await pairDevice(wk, aaa("web", "pair").code, "iphone", { standalone });
        const p = client.page;
        await openChat(p);
        const composer = p.getByTestId("chat-composer");
        await composer.locator('input[type="file"]').setInputFiles([
          { name: "small.png", mimeType: "image/png", buffer: fs.readFileSync(`${root}/pic.png`) },
          { name: "wide.png", mimeType: "image/png", buffer: fs.readFileSync(`${project}/uploads/seed.png`) },
        ]);
        await domIs(p, "휴대폰 첨부 두 장 준비", () => document.querySelectorAll(".composer-attachment.is-ready").length === 2);
        const enlarge = composer.getByRole("button", { name: "첨부 그림 확대", exact: true });
        await enlarge.filter({ has: p.getByAltText("wide.png", { exact: true }) }).tap();
        const viewer = p.getByTestId("file-viewer");
        assert.equal(await viewer.locator("img").evaluate(async (img) => {
          await img.decode();
          return img.naturalWidth;
        }), 640);
        await viewer.getByRole("button", { name: "파일 닫기", exact: true }).tap();
        await viewer.waitFor({ state: "detached" });

        await composer.getByRole("button", { name: "wide.png 첨부 삭제", exact: true }).tap();
        await enlarge.filter({ has: p.getByAltText("wide.png", { exact: true }) }).waitFor({ state: "detached" });
        assert.equal(await viewer.count(), 0, "터치로 삭제해도 파일 뷰어를 열지 않는다");
        assert.equal(await enlarge.count(), 1);
        assert.deepEqual(client.errors, []);
        await p.context().close();
      }
    } finally {
      await wk.close();
    }
  });

  await step("첨부 권한: 허용 밖·symlink·reader·미인증 읽기를 막는다", async () => {
    fs.writeFileSync(`${root}/outside.png`, fs.readFileSync(`${root}/pic.png`));
    fs.symlinkSync(`${root}/outside.png`, `${project}/uploads/escape.png`);
    fs.appendFileSync(transcript, chatLine(`@${root}/outside.png @${project}/uploads/escape.png`));
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 });
    const p = client.page;
    await openChat(p);
    await readSeedPage(p);
    await domIs(p, "허용 밖 썸네일 거부", () => document.querySelectorAll('.chat-user-image[data-state="error"]').length === 2);
    const image = p.getByAltText("seed.png", { exact: true });
    const visibility = () => image.evaluate(img => {
      const rect = img.getBoundingClientRect();
      return { connected: img.isConnected, loading: img.loading, complete: img.complete, width: img.naturalWidth, top: Math.round(rect.top), bottom: Math.round(rect.bottom), viewport: innerHeight };
    });
    const beforeImage = await visibility();
    // 긴 기록 뒤에는 맨 앞의 seed 그림이 화면 밖 lazy 상태다. 실제로 보이게 한 뒤 로드 사건을 기다린다.
    await image.scrollIntoViewIfNeeded();
    await domIs(p, "화면에 들어온 허용 그림 로드", () => {
      const img = document.querySelector('img[alt="seed.png"]');
      return img?.complete && img.naturalWidth > 0;
    });
    await image.evaluate((img) => img.decode());
    console.log(`SEED_IMAGE_VISIBILITY ${JSON.stringify({ before: beforeImage, after: await visibility() })}`);
    const url = await image.getAttribute("src");
    const anon = await browser.newContext();
    if ((await anon.request.get(new URL(url, p.url()).href)).status() !== 401) throw new Error("미인증 그림 읽기를 허용했다");
    await anon.close();
    await p.context().close();
    const reader = await pairPage(browser, aaa("web", "pair", "--reader").code, { width: 390, height: 844 });
    await inList(reader.page, "pane-composer");
    if (await reader.page.getByTestId("chat").count() === 0) await reader.page.getByTestId("chat-toggle").click();
    await domIs(reader.page, "reader 대화 읽기", () => document.querySelectorAll('[data-role="user"]').length >= 3);
    if (await reader.page.locator(".chat-user-image").count()) throw new Error("reader가 파일 썸네일을 읽었다");
    const pane = aaa("pane", "list").panes.find((p) => p.name === "composer").id;
    const response = await reader.page.evaluate(async ({ pane, path }) => (await fetch("/api/v1/call", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ op: "pane_file", pane, path }) })).json(), { pane, path: `${project}/uploads/seed.png` });
    if (response.err?.code !== "forbidden") throw new Error(`reader 파일 보기 ${JSON.stringify(response)}`);
    if (await reader.page.evaluate(async (url) => (await fetch(url)).status, url) !== 403) throw new Error("reader가 읽기 경로로 그림을 읽었다");
    await reader.page.context().close();
  });

  await step("보내기 상태: ACK 뒤 입력 가능·늦은 기록과 초안 분리, 3초 탈출구는 Enter를 막는다, 작업 중 대기 말", async () => {
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 });
    const p = client.page;
    const box = await openChat(p);
    await readSeedPage(p);
    await domIs(p, "기존 같은 글 기록", () => document.querySelector('[data-role="user"]')?.textContent.includes("같은 글 재전송"));
    // 시계는 흐르게 두고(기록 다시 읽기의 타이머도 돈다) 3초·10초 창만 넘긴다
    await p.clock.install();
    const phase = (want) => domIs(p, `보내기 단계 ${want}`, (want) => (document.querySelector('[data-testid="chat-send-state"]')?.dataset.state ?? "none") === want, want);
    const readOnly = () => box.evaluate((el) => el.readOnly);
    const submits = async (from) => (await sentFrames(p, from)).filter((f) => f.t === "submit").length;
    const users = (text) => p.evaluate((text) => [...document.querySelectorAll('[data-role="user"]')].filter((el) => el.textContent.trim() === text).length, text);
    const before = (await sentFrames(p)).length;

    // 전달 ACK와 기록 수신을 분리한다. 옛 같은 글·다른 글은 대기 말을 없애지 않는다.
    fs.writeFileSync(hold, "hold");
    await box.fill("같은 글 재전송");
    await press(p);
    await waitOutput("composer", `CMP_RECEIVED_${++received}`);
    await phase("none");
    await domIs(p, "기록 대기", () => document.querySelector(".chat-msg.user.is-pending"));
    assert.equal(await box.inputValue(), "");
    assert.equal(await readOnly(), false);
    await box.fill("다음 초안");
    fs.appendFileSync(transcript, chatLine("다른 기기 메시지"));
    await domIs(p, "다른 기록 도착", () => [...document.querySelectorAll('[data-role="user"]')].some(el => el.textContent.trim() === "다른 기기 메시지"));
    assert.equal(await p.locator(".chat-msg.user.is-pending").count(), 1);
    fs.appendFileSync(transcript, chatLine("같은 글 재전송"));
    await domIs(p, "늦은 수신 확인", () => !document.querySelector(".chat-msg.user.is-pending"));
    assert.equal(await box.inputValue(), "다음 초안");
    assert.equal(await users("같은 글 재전송"), 2);
    assert.equal(await submits(before), 1);
    await shot(p, "chat-send-reflected");
    fs.unlinkSync(hold);

    // 전달 전에 막힘: agent가 멈춰 글 요청이 돌아오지 않는다. 3초 뒤에만 탈출구가 나오고, 누르면 host가 Enter를 보내지 않는다
    const agent = procs.get("agent");
    process.kill(agent.pid, "SIGSTOP");
    try {
      await box.fill("막힌 글");
      await press(p);
      await phase("sending");
      if (await p.getByRole("button", { name: "멈추고 글 돌려받기", exact: true }).count() !== 0) throw new Error("3초 전에 탈출구가 보였다");
      await p.clock.runFor(STUCK_MS + 1);
      await phase("stuck");
      // Enter 즉시 띄운 말풍선(t-1069)도 막힘을 말한다
      await domIs(p, "막힌 말풍선", () => [...document.querySelectorAll(".chat-turn-user")].some((t) => t.textContent.includes("막힌 글") && t.querySelector('[data-testid="chat-pending"]')?.dataset.stage === "stuck"));
      await box.fill("다음 글"); // ACK가 막혀도 편집 가능. 실패한 글이 이 초안을 덮으면 안 된다.
      await shot(p, "chat-send-stuck");
      await p.getByRole("button", { name: "멈추고 글 돌려받기", exact: true }).click();
      await phase("none");
      // 멈춘 글은 대화 끝에서 거두고 보관함으로 돌아간다(같은 글이 두 곳에 보이지 않는다)
      await domIs(p, "멈춘 말풍선 거둠", () => ![...document.querySelectorAll(".chat-turn-user")].some((t) => t.textContent.includes("막힌 글")));
    } finally {
      process.kill(agent.pid, "SIGCONT");
    }
    if (!(await p.getByTestId("chat-note").innerText()).includes("Enter를 보내지 않음") || await box.inputValue() !== "다음 글" || await readOnly()) throw new Error("탈출구가 글을 돌려주지 않았거나 단계를 말하지 않았다");
    assert.equal(await p.getByTestId("chat-queue").getByRole("textbox").inputValue(), "막힌 글", "실패한 앞 글은 수동 보관함에 보존");
    await p.getByTestId("chat-queue").getByRole("button", { name: /버리기/ }).click();
    await shot(p, "chat-send-stopped");
    // 멈춘 글은 agent 입력창에만 남고 제출되지 않았다: 다음 글이 그 뒤에 붙어 한 번에 간다(Enter가 갔다면 따로 왔다)
    await box.fill("다음 글");
    await press(p);
    await waitOutput("composer", `CMP_RECEIVED_${++received}`);
    const got = JSON.parse(fs.readFileSync(receipts, "utf8"));
    if (got.text !== "막힌 글다음 글") throw new Error(`멈춘 submit의 Enter가 갔다: ${JSON.stringify(got)}`);
    await phase("none");
    // Enter가 가지 않은 앞 글과 합쳐졌으므로 수신 증거가 아니다. 입력은 열고 대기 말은 남긴다.
    await domIs(p, "다른 내용은 확인 아님", () => document.querySelector(".chat-msg.user.is-pending"));
    await p.clock.runFor(SLOW_MS + 1);
    // 이 fixture는 UserPromptSubmit으로 working이므로 대기 경고는 턴이 끝나야 센다.
    fs.appendFileSync(transcript, chatLine("다음 글"));
    await domIs(p, "정확한 내용 뒤 확인", () => !document.querySelector(".chat-msg.user.is-pending"));
    await box.fill("");

    // Claude 작업 중: 대기열 줄이 보내짐이다. 풀고 대화 끝 점선 대기 말, 흡수되면 보통 말
    fs.writeFileSync(`${hold}-queue`, "");
    const beforeQueued = (await sentFrames(p)).length;
    await box.fill("작업 중 추가\n두 번째 줄");
    await press(p);
    await waitOutput("composer", `CMP_RECEIVED_${++received}`);
    await domIs(p, "대기 말", () => [...document.querySelectorAll(".chat-msg.user.is-pending")].filter((el) => el.textContent.includes("작업 중 추가")).length === 1
      && document.querySelector('[data-testid="chat-pending"]')?.textContent.includes("대기 중")
      && !document.querySelector('[data-testid="chat-pending"]').textContent.includes("읽습니다")
      && document.querySelector('[aria-label="메시지"]').value === "" && !document.querySelector('[aria-label="메시지"]').readOnly);
    // 같은 모양의 낙관적 대기 말만으로 enqueue 관측을 판단하지 않는다.
    // 현재 submit의 trace가 실제 queue_operation 수신으로 host에 기록된 뒤에만 흡수한다.
    const queuedTrace = (await sentFrames(p, beforeQueued)).find((frame) => frame.t === "submit")?.trace;
    assert.ok(queuedTrace, "여러 줄 submit의 진단 ID");
    const queuedReceipt = await until("현재 여러 줄 입력의 enqueue 수신 진단", () =>
      aaa("debug", "input", "--pane", "composer", "--since", "1h").events.find((event) =>
        event.id.endsWith(`:${queuedTrace}`) && event.event === "ui" && event.detail.includes("event=Receipt method=Some(QueueOperation)")));
    await shot(p, "chat-send-pending");
    fs.appendFileSync(transcript, [
      { type: "queue-operation", operation: "remove", content: '<pasted_content id="local_408">\n작업 중 추가\n두 번째 줄\n</pasted_content id="local_408">', reason: "absorbed_mid_turn" },
      { type: "attachment", attachment: { type: "queued_command", commandMode: "prompt", origin: { kind: "human" }, prompt: '<pasted_content id="local_408">\n작업 중 추가\n두 번째 줄\n</pasted_content id="local_408">' } },
    ].map((l) => JSON.stringify(l) + "\n").join(""));
    await domIs(p, "흡수 뒤 보통 말", () => !document.querySelector('[data-testid="chat-pending"]')
      && [...document.querySelectorAll('[data-role="user"]')].some((el) => el.textContent.includes("작업 중 추가")));
    fs.unlinkSync(`${hold}-queue`);
    const events = aaa("debug", "input", "--pane", "composer", "--since", "1h").events;
    if (!events.some((e) => e.id === queuedReceipt.id && e.event === "received" && e.detail.includes("multiline=true"))) throw new Error("여러 줄 대기 수신 진단이 같은 ID로 이어지지 않았다");
    const stages = events.filter((e) => e.id === queuedReceipt.id);
    const receivedAt = stages.findIndex((e) => e.event === "received");
    const deliveredAt = stages.findIndex((e) => e.event === "delivered");
    const receiptAt = stages.findIndex((e) => e.event === "ui" && e.detail.includes("event=Receipt method=Some(QueueOperation)"));
    assert.ok(receivedAt >= 0 && receivedAt < deliveredAt && deliveredAt < receiptAt, "같은 ID의 received → delivered → QueueOperation receipt 순서");
    for (const stage of ["Pending", "Cancel", "Unlocked"]) if (!events.some((e) => e.event === "ui" && e.detail.includes(`event=${stage}`))) throw new Error(`입력 진단 사건 누락: ${stage}`);
    if (JSON.stringify(events).includes("작업 중 추가") || JSON.stringify(events).includes("먹힌 글")) throw new Error("진단에 사용자 글이 남았다");
    if (client.errors.length) throw new Error(client.errors.join("; "));
    await p.context().close();
  });

  await step("보내기 상태(Codex 작업 중): 기록에 대기를 남기지 않으므로 host 전달이 보내짐이고 대화 끝 대기 말로 기다린다", async () => {
    const thread = "00000000-0000-7000-8000-000000000392";
    const rollout = `${root}/codex/sessions/2026/10/19/rollout-2026-10-19T00-00-00-${thread}.jsonl`;
    const codexReceived = `${root}/codex-received.json`;
    const said = (text) => JSON.stringify({ type: "response_item", payload: { type: "message", role: "user", content: [{ type: "input_text", text }] } }) + "\n";
    fs.mkdirSync(`${root}/codex/sessions/2026/10/19`, { recursive: true });
    fs.writeFileSync(rollout, said("코덱스 첫 요청"));
    fs.mkdirSync(`${root}/bin`, { recursive: true });
    // aaa는 Codex 실행에 --no-daemon을 붙인다(spec 11의 Codex fixture와 같다)
    fs.writeFileSync(`${root}/bin/codex`, "#!/bin/sh\n[ \"${1-}\" = --no-daemon ] && shift\nexec /bin/sh \"$@\"\n", { mode: 0o755 });
    // 작업 중 화면(감지 fixture)을 늘 다시 그린다. 받은 글은 기록하지 않는다(Codex는 다음 도구 호출 뒤 읽을 때 적는다)
    fs.writeFileSync(`${root}/codex.py`, `import os, sys, json, subprocess
screen=open(sys.argv[2]).read().replace('\\n','\\r\\n')
def draw(extra=''):
    sys.stdout.write('\\033[2J\\033[H\\033[?2004h'+extra+screen); sys.stdout.flush()
subprocess.run([sys.argv[1],'hook','--agent','codex',json.dumps({'hook_event_name':'SessionStart','session_id':sys.argv[3]})],check=True,stdout=subprocess.DEVNULL)
draw()
buf=b''; text=b''; depth=0; count=0
while True:
    chunk=os.read(0, 4096)
    if not chunk: break
    buf+=chunk
    while buf:
        if buf.startswith(b'\\x1b'):
            if len(buf)<6: break
            if buf[:6] in (b'\\x1b[200~',b'\\x1b[201~'):
                depth += 1 if buf[:6]==b'\\x1b[200~' else -1
                buf=buf[6:]; continue
        ch=buf[:1]; buf=buf[1:]
        if ch==b'\\r' and depth==0:
            count+=1; open(sys.argv[4],'w').write(json.dumps({'text':text.decode()},ensure_ascii=False)); text=b''
            draw('CDX_RECEIVED_'+str(count)+'\\r\\n')
        else: text+=b'\\n' if ch==b'\\r' else ch
`);
    const pane = aaa("tab", "create", "--machine", "labA", "--label", "codex-chat", "--cwd", project, "--", `${root}/bin/codex`, "-c",
      `stty raw -echo; exec python3 "$1" "$0" "$2" "$3" "$4"`, AA, `${root}/codex.py`, `${repo}/crates/aaa-agent/src/detect/fixtures/codex-working.txt`, thread, codexReceived).tabs.at(-1).root.pane;
    await waitOutput(pane, "esc to interrupt");
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 });
    const p = client.page;
    await p.getByTestId("agent-codex-chat").and(p.locator('[data-tone="run"]')).waitFor({ state: "attached" });
    const box = await openChat(p, "codex-chat");
    await domIs(p, "Codex 기록", () => [...document.querySelectorAll('[data-role="user"]')].some((el) => el.textContent.trim() === "코덱스 첫 요청"));
    await box.fill("코덱스 작업 중 추가");
    await press(p);
    await waitOutput(pane, "CDX_RECEIVED_1");
    await domIs(p, "Codex 대기 말", () => [...document.querySelectorAll(".chat-msg.user.is-pending")].some((el) => el.textContent.trim() === "코덱스 작업 중 추가")
      && document.querySelector('[data-testid="chat-pending"]')?.textContent.includes("대기 중")
      && !document.querySelector('[data-testid="chat-pending"]').textContent.includes("읽습니다")
      && document.querySelector('[aria-label="메시지"]').value === "" && !document.querySelector('[aria-label="메시지"]').readOnly);
    if (JSON.parse(fs.readFileSync(codexReceived, "utf8")).text !== "코덱스 작업 중 추가") throw new Error("Codex가 받은 글이 다르다");
    // Codex가 읽어 기록하면 대기 말이 보통 말이 된다
    fs.appendFileSync(rollout, said("코덱스 작업 중 추가"));
    await domIs(p, "Codex 흡수 뒤 보통 말", () => !document.querySelector('[data-testid="chat-pending"]')
      && [...document.querySelectorAll('[data-role="user"]')].some((el) => el.textContent.trim() === "코덱스 작업 중 추가"));
    if (client.errors.length) throw new Error(client.errors.join("; "));
    await p.context().close();
    aaa("pane", "kill", pane);
  });

  // 대기 메시지 「지금 보내기」(plan §8.271)의 가짜 harness. 받은 bytes를 기록하고 머리 줄에 받은 수·대기 수·보낸 수를 그린다.
  // Claude: 작업 중 Enter 글은 대기열(기록에 enqueue)이고 대기 글 아래 `ctrl+x ctrl+s to send now`(dim)를 그린다(실측 2.1.303).
  //   빈 입력의 Ctrl+X Ctrl+S는 대기열 전부를 지금 보낸다(remove + queued_command). Ctrl+U는 입력을 비운다.
  // Codex: 작업 중 Enter 글은 대기 steering 패널(↳)에 둔다. `-hidden` 표지가 있으면 패널 없이 받은 것으로 둔다(실측 0.163은
  //   작업 중 글을 거의 바로 넘긴다). 빈 입력의 Esc는 패널의 글을 모두 rollout에 적는다
  const steerProgram = String.raw`
import fs from 'node:fs';
import { spawnSync } from 'node:child_process';
const separator = process.argv.indexOf('--', 2);
const [kind, aa, record, session, file] = process.argv.slice(separator + 1);
spawnSync(aa, ['hook', '--agent', kind, JSON.stringify({ hook_event_name: 'SessionStart', session_id: session, source: 'startup', transcript_path: record })], { stdio: 'ignore' });
fs.writeFileSync(file, '');
let draft = '', queue = [], count = 0, steered = 0, ctrlX = false;
const write = (line) => fs.appendFileSync(record, JSON.stringify(line) + '\n');
const said = (text) => kind === 'codex'
  ? write({ type: 'response_item', payload: { type: 'message', role: 'user', content: [{ type: 'input_text', text }] } })
  : write({ type: 'attachment', attachment: { type: 'queued_command', commandMode: 'prompt', origin: { kind: 'human' }, prompt: text } });
function draw() {
  let s = 'received ' + count + ' queued ' + queue.length + ' steered ' + steered + '\r\n';
  if (kind === 'codex') {
    s += '• Working (2s • esc to interrupt)\r\n';
    if (queue.length) s += '• Messages to be submitted after next tool call (press esc to interrupt and send immediately)\r\n' + queue.map((q) => '  ↳ ' + q + '\r\n').join('');
    const row = 3 + (queue.length ? 1 + queue.length : 0);
    s += '› ' + draft + '\r\n\r\n  GPT-6.1 low · /workspace\r\n  ? for shortcuts\r\n\x1b[' + row + ';' + (3 + draft.length) + 'H';
  } else {
    for (const q of queue) s += '❯ ' + q + '\r\n  \x1b[2mctrl+x ctrl+s to send now\x1b[0m\r\n';
    s += '✻ Working… (1s · esc to interrupt)\r\n\r\n────────────────────────\r\n❯ ' + (draft || (queue.length ? '\x1b[2mPress up to edit queued messages\x1b[0m' : '')) + '\r\n────────────────────────\r\n  ? for shortcuts\r\n';
  }
  process.stdout.write('\x1b[2J\x1b[H' + s);
}
function sendNow() {
  if (draft !== '' || queue.length === 0) return;
  for (const q of queue) {
    if (kind === 'claude') write({ type: 'queue-operation', operation: 'remove', content: q, reason: 'absorbed_mid_turn' });
    said(q);
  }
  queue = []; steered++;
}
process.stdin.setRawMode(true);
process.stdin.on('data', (data) => {
  fs.appendFileSync(file, data); count += data.length;
  const text = data.toString().replaceAll('\x1b[200~', '').replaceAll('\x1b[201~', '');
  if (text === '\x1b') { if (kind === 'codex') sendNow(); draw(); return; }
  for (const ch of text) {
    if (ch === '\x18') { ctrlX = true; continue; }
    if (ch === '\x13' && ctrlX && kind === 'claude') sendNow();
    else if (ch === '\x15') draft = '';
    else if (ch === '\r') {
      if (draft === '') continue;
      if (kind === 'claude') write({ type: 'queue-operation', operation: 'enqueue', content: draft });
      if (!fs.existsSync(file + '-hidden')) queue.push(draft);
      draft = '';
    } else if (ch >= ' ') draft += ch;
    ctrlX = false;
  }
  draw();
});
draw();
`;
  const steerPane = async (kind, label, record, session) => {
    const dir = `${root}/steer-${kind}`;
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(`${dir}/${kind}`, `#!${process.execPath}\n${steerProgram}`, { mode: 0o755 });
    aaa("tab", "create", "--machine", "labA", "--label", label, "--cwd", project, "--", `${dir}/${kind}`, "--", kind, AA, record, session, `${dir}/bytes`);
    await waitOutput(label, "received 0 queued 0");
    return { bytes: () => fs.readFileSync(`${dir}/bytes`), hide: (on) => on ? fs.writeFileSync(`${dir}/bytes-hidden`, "") : fs.unlinkSync(`${dir}/bytes-hidden`) };
  };
  const steerButtons = (p) => p.evaluate(() => {
    const buttons = [...document.querySelectorAll('[data-testid="chat-pending-steer"]')];
    const pending = [...document.querySelectorAll(".chat-turn-user")].filter((t) => t.querySelector(".chat-msg.user.is-pending"));
    return { count: buttons.length, onLast: buttons.length === 1 && pending.at(-1)?.contains(buttons[0]), label: buttons[0]?.textContent ?? null, phase: buttons[0]?.dataset.phase ?? null, pending: pending.length };
  });

  await step("대기 메시지 「지금 보내기」(Claude): 대기 말 맨 끝에 단추 하나(N개), 터미널에 쓰던 글이 있으면 보내지 않고 까닭, 누르면 글을 다시 보내지 않고 sendNow 키만 보내 대기 말이 보통 말이 된다, 옛 host는 단추 없음, 입력 진단에 판정·보냄", async () => {
    const record = `${root}/claude/projects/-lab-steer/steer.jsonl`;
    fs.mkdirSync(`${root}/claude/projects/-lab-steer`, { recursive: true });
    fs.writeFileSync(record, chatLine("스티어 첫 요청"));
    const fake = await steerPane("claude", "steer-claude", record, "steer-claude");
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 });
    const p = client.page;
    await p.getByTestId("agent-steer-claude").and(p.locator('[data-tone="run"]')).waitFor({ state: "attached" });
    const box = await openChat(p, "steer-claude");
    await domIs(p, "Claude 기록", () => [...document.querySelectorAll('[data-role="user"]')].some((el) => el.textContent.trim() === "스티어 첫 요청"));
    for (const [i, text] of ["먼저 높이부터", "그리고 다크 테마도"].entries()) {
      await box.fill(text);
      await press(p);
      await waitOutput("steer-claude", `queued ${i + 1}`);
      await domIs(p, "대기 말과 입력창 풀림", ([n]) => document.querySelectorAll(".chat-msg.user.is-pending").length === n && !document.querySelector('[aria-label="메시지"]').readOnly, [i + 1]);
    }
    // 키가 대기열 전부를 보내므로 단추는 맨 끝 말 하나다
    // 입력창은 ACK 전에도 다음 초안을 편집한다. optimistic 말풍선 수/readonly=false는 두 글의 전달 증거가 아니다.
    // 마지막 말의 단추·묶음 수·label·phase를 같은 DOM 상태에서 모두 기다린다.
    await domIs(p, "전달된 대기 두 말의 마지막 단추", () => {
      const buttons = [...document.querySelectorAll('[data-testid="chat-pending-steer"]')];
      const pending = [...document.querySelectorAll(".chat-turn-user")].filter(t => t.querySelector(".chat-msg.user.is-pending"));
      return pending.length === 2 && buttons.length === 1 && pending.at(-1).contains(buttons[0])
        && buttons[0].textContent === "2개 지금 보내기" && buttons[0].dataset.phase === "idle";
    });
    assert.deepEqual(await steerButtons(p), { count: 1, onLast: true, label: "2개 지금 보내기", phase: "idle", pending: 2 });
    await shot(p, "steer-queued-claude");
    // 휴대폰: 손가락 크기 단추
    const phone = await pairPage(browser, aaa("web", "pair").code, { width: 390, height: 844 }, { touch: true });
    await openChat(phone.page, "steer-claude");
    await domIs(phone.page, "휴대폰 단추", () => document.querySelector('[data-testid="chat-pending-steer"]')?.getBoundingClientRect().height >= 32);
    await shot(phone.page, "steer-queued-claude-phone");
    await phone.page.context().close();

    // 터미널 입력창에 쓰던 글: sendNow가 그 글까지 보내므로 host가 거절하고 까닭을 답한다. 답은 쓰기 뒤에 오므로 답이 온 뒤 bytes가 그대로면 보내지 않았다
    aaa("pane", "send-text", "steer-claude", "쓰던");
    await waitOutput("steer-claude", "❯ 쓰던");
    let before = fake.bytes().length;
    await p.getByTestId("chat-pending-steer").click();
    await domIs(p, "거절 까닭", () => document.querySelector('[data-testid="chat-pending-note"]')?.textContent.includes("터미널 입력창에 쓰던 글")
      && document.querySelector('[data-testid="chat-pending-steer"]')?.dataset.phase === "failed" && !document.querySelector('[data-testid="chat-pending-steer"]').disabled);
    assert.equal(fake.bytes().length, before, "거절했는데 키를 보냈다");
    await shot(p, "steer-refused-draft");
    aaa("pane", "send-keys", "steer-claude", "ctrl+u");
    await waitOutput("steer-claude", "Press up to edit queued messages");

    // 옛 host(front에 steer_queued가 없음): 대기 말은 그대로, 단추는 없다
    const old = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 }, {
      wsRoute: [/\/api\/v1\/panes\/[^/]+\/ws/, (socket) => {
        const server = socket.connectToServer();
        server.onMessage((raw) => {
          if (typeof raw === "string" && raw.includes('"t":"front"')) {
            const m = JSON.parse(raw);
            delete m.steer_queued;
            socket.send(JSON.stringify(m));
          } else socket.send(raw);
        });
        socket.onMessage((raw) => server.send(raw));
      }],
    });
    await openChat(old.page, "steer-claude");
    await domIs(old.page, "옛 host 대기 말", () => document.querySelectorAll(".chat-msg.user.is-pending").length === 2 && document.querySelector('[data-testid="chat-composer"]'));
    if (await old.page.getByTestId("chat-pending-steer").count() !== 0) throw new Error("옛 host에 단추가 있다");
    await old.page.context().close();

    // 누름: 글을 다시 보내지 않고 sendNow(Ctrl+X Ctrl+S)만. 대기열 전부가 흡수되어 보통 말이 된다
    before = fake.bytes().length;
    await p.getByTestId("chat-pending-steer").click();
    await waitOutput("steer-claude", "steered 1");
    assert.equal(fake.bytes().subarray(before).toString(), "\x18\x13");
    await domIs(p, "흡수 뒤 보통 말", () => !document.querySelector('[data-testid="chat-pending"]') && !document.querySelector('[data-testid="chat-pending-steer"]')
      && !document.querySelector('[data-testid="chat-pending-note"]')
      && ["먼저 높이부터", "그리고 다크 테마도"].every((t) => [...document.querySelectorAll('[data-role="user"]')].filter((el) => el.textContent.trim() === t).length === 1));
    await shot(p, "steer-sent-claude");
    const events = aaa("debug", "input", "--pane", "steer-claude", "--since", "1h").events;
    if (!events.some((e) => e.event === "steer_queued" && e.detail.includes("reason=Some(Draft)"))) throw new Error("거절 판정 진단 없음");
    const sent = events.find((e) => e.event === "steer_queued" && e.detail.includes('keys=["ctrl+x", "ctrl+s"]') && e.detail.includes("queue_hint=true"));
    if (!sent || !events.some((e) => e.id === sent.id && e.event === "steer_sent")) throw new Error("보냄 판정·전달 진단이 같은 ID로 없다");
    if (JSON.stringify(events).includes("먼저 높이부터")) throw new Error("진단에 사용자 글이 남았다");
    if (client.errors.length) throw new Error(client.errors.join("; "));
    await p.context().close();
    aaa("pane", "kill", "steer-claude");
  });

  await step("대기 메시지 「지금 보내기」(Codex): 대기 steering 패널이 있으면 Esc만 보내 rollout에 오르고, 패널 없이 넘어간 글은 보내지 않고 까닭(이미 읽었을 수 있음)", async () => {
    const thread = "00000000-0000-7000-8000-000000000417";
    const rollout = `${root}/codex/sessions/2026/10/19/rollout-2026-10-19T00-00-01-${thread}.jsonl`;
    fs.mkdirSync(`${root}/codex/sessions/2026/10/19`, { recursive: true });
    fs.writeFileSync(rollout, JSON.stringify({ type: "response_item", payload: { type: "message", role: "user", content: [{ type: "input_text", text: "코덱스 스티어 첫 요청" }] } }) + "\n");
    const fake = await steerPane("codex", "steer-codex", rollout, thread);
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 });
    const p = client.page;
    await p.getByTestId("agent-steer-codex").and(p.locator('[data-tone="run"]')).waitFor({ state: "attached" });
    const box = await openChat(p, "steer-codex");
    await domIs(p, "Codex 기록", () => [...document.querySelectorAll('[data-role="user"]')].some((el) => el.textContent.trim() === "코덱스 스티어 첫 요청"));
    await box.fill("코덱스 방향 바꿔");
    await press(p);
    await waitOutput("steer-codex", "↳ 코덱스 방향 바꿔");
    await domIs(p, "Codex 단추", () => document.querySelector('[data-testid="chat-pending-steer"]')?.textContent === "지금 보내기");
    await shot(p, "steer-queued-codex");
    let before = fake.bytes().length;
    await p.getByTestId("chat-pending-steer").click();
    await waitOutput("steer-codex", "steered 1");
    assert.equal(fake.bytes().subarray(before).toString(), "\x1b");
    await domIs(p, "Codex 흡수 뒤 보통 말", () => !document.querySelector('[data-testid="chat-pending"]')
      && [...document.querySelectorAll('[data-role="user"]')].some((el) => el.textContent.trim() === "코덱스 방향 바꿔"));

    // 패널 없이 넘어간 글(실측 0.163): Esc는 그냥 중단이라 보내지 않는다
    fake.hide(true);
    await box.fill("이미 넘어간 글");
    await press(p);
    await waitOutput("steer-codex", "received");
    await domIs(p, "숨은 대기 말 단추", () => [...document.querySelectorAll(".chat-msg.user.is-pending")].some((el) => el.textContent.trim() === "이미 넘어간 글")
      && document.querySelector('[data-testid="chat-pending-steer"]'));
    before = fake.bytes().length;
    await p.getByTestId("chat-pending-steer").click();
    await domIs(p, "패널 없음 까닭", () => document.querySelector('[data-testid="chat-pending-note"]')?.textContent.includes("Codex 화면에 대기 글이 보이지 않습니다"));
    assert.equal(fake.bytes().length, before, "패널이 없는데 Esc를 보냈다");
    await shot(p, "steer-refused-codex");
    // Codex가 기록하면 대기 말과 까닭 줄이 함께 사라진다
    fs.appendFileSync(rollout, JSON.stringify({ type: "response_item", payload: { type: "message", role: "user", content: [{ type: "input_text", text: "이미 넘어간 글" }] } }) + "\n");
    await domIs(p, "흡수 뒤 까닭 줄 없음", () => !document.querySelector('[data-testid="chat-pending"]') && !document.querySelector('[data-testid="chat-pending-note"]'));
    fake.hide(false);
    const events = aaa("debug", "input", "--pane", "steer-codex", "--since", "1h").events;
    if (!events.some((e) => e.event === "steer_queued" && e.detail.includes("reason=Some(NoQueue)"))) throw new Error("패널 없음 판정 진단 없음");
    if (!events.some((e) => e.event === "steer_queued" && e.detail.includes('keys=["esc"]'))) throw new Error("Esc 판정 진단 없음");
    if (client.errors.length) throw new Error(client.errors.join("; "));
    await p.context().close();
    aaa("pane", "kill", "steer-codex");
  });

  let imageDiagnosticPage;
  await step("대화 이미지: Chrome·iPhone에서 올린 그림을 coordinator가 읽고 task 첨부로 thread에 넘긴다", async () => {
    let imageDevice = "setup", imageMethod = "setup";
    const imageLog = (event, label, extra = {}) => {
      const row = { at: new Date().toISOString(), event, device: imageDevice, method: imageMethod, label, ...extra };
      fs.mkdirSync(`${root}/diagnostics`, { recursive: true });
      fs.appendFileSync(`${root}/diagnostics/image-await.jsonl`, JSON.stringify(row) + "\n");
      console.log("IMAGE-AWAIT " + JSON.stringify(row));
    };
    const imageAwait = async (label, action) => {
      imageLog("before", label);
      try {
        const value = await action();
        imageLog("after", label);
        return value;
      } catch (error) {
        imageLog("error", label, { error: String(error) });
        throw error;
      }
    };
    const png = fs.readFileSync(`${root}/pic.png`);
    const digest = crypto.createHash("sha256").update(png).digest("hex");
    const wk = await imageAwait("webkit.launch()", async () => (webkit.launch()));
    try {
      for (const [name, methods] of [["chrome", ["paste", "drop"]], ["iphone", ["picker"]]]) {
        imageDevice = name; imageMethod = "setup";
        const client = name === "iphone" || name === "ipad" ? await imageAwait("pairDevice(wk, aaa(\"web\", \"pair\").code, name)", async () => (pairDevice(wk, aaa("web", "pair").code, name))) : await imageAwait("pairPage(name === \"chrome\" ? browser : wk, aaa(\"web\", \"pair\").code, { width: 1280, height: 800 })", async () => (pairPage(name === "chrome" ? browser : wk, aaa("web", "pair").code, { width: 1280, height: 800 })));
        const p = client.page;
        imageDiagnosticPage = p;
        p.on("console", (message) => {
          if (message.text().startsWith("IMAGE-DECODE ")) imageLog("decode", message.text());
        });
        const box = await imageAwait("openChat(p)", async () => (openChat(p)));
        const composer = p.getByTestId("chat-composer");
        for (const method of methods) {
          imageMethod = method;
          const before = (await imageAwait("sentFrames(p)", async () => (sentFrames(p)))).length;
          await imageAwait("box.fill(`그림 확인 ${name} ${method}`)", async () => (box.fill(`그림 확인 ${name} ${method}`)));
          if (method === "picker") {
            const choose = p.waitForEvent("filechooser");
            await imageAwait("composer.getByRole(\"button\", { name: \"그림 첨부\", exact: true }).click()", async () => (composer.getByRole("button", { name: "그림 첨부", exact: true }).click()));
            await imageAwait("(await choose).setFiles(name === \"iphone\"", async () => ((await choose).setFiles(name === "iphone"
              ? { name: "IMG_0001.PNG", mimeType: "", buffer: png }
              : `${root}/pic.png`)));
          } else if (!await imageAwait("fileEvent(box, method, png, method === \"paste\" ? \"그림의 대체 텍스트\" : \"\")", async () => (fileEvent(box, method, png, method === "paste" ? "그림의 대체 텍스트" : "")))) throw new Error(`${name} ${method} 파일 사건을 처리하지 않았다`);
          await imageAwait("domIs(p, \"첨부 완료\", () => document.querySelector(\".composer-attachment\")?.classList.contains(\"is-ready", async () => (domIs(p, "첨부 완료", () => document.querySelector(".composer-attachment")?.classList.contains("is-ready"))));
          const text = await imageAwait("box.inputValue()", async () => (box.inputValue()));
          const path = /^@([^\s]+) /.exec(text)?.[1];
          if (path !== `${project}/uploads/${digest.slice(0, 16)}.png` || !fs.readFileSync(path).equals(png)) throw new Error(`${name} ${method}: uploads 이름·원본과 다르다 ${text}`);
          const sent = await imageAwait("sentFrames(p, before)", async () => (sentFrames(p, before)));
          if (sent.some((f) => ["input", "submit", "attach"].includes(f.t))) throw new Error(`보내기 전에 pane에 입력했다 ${JSON.stringify(sent)}`);
          await imageAwait("composer.locator(\".composer-attachment img\").evaluate((img) => img.decode())", async () => (composer.locator(".composer-attachment img").evaluate((img) => img.decode())));
          if (method === "paste") {
            // 대화 → 터미널은 입력창을 실제로 내린다. 초안 경로와 썸네일을 함께 복원해야 한다.
            await imageAwait("p.getByTestId(\"chat-toggle\").click()", async () => (p.getByTestId("chat-toggle").click()));
            await imageAwait("composer.waitFor({ state: \"detached\" })", async () => (composer.waitFor({ state: "detached" })));
            await imageAwait("p.getByTestId(\"chat-toggle\").click()", async () => (p.getByTestId("chat-toggle").click()));
            await imageAwait("composer.waitFor()", async () => (composer.waitFor()));
            await imageAwait("inList(p, \"activity-reports\")", async () => (inList(p, "activity-reports")));
            await imageAwait("domIs(p, \"보고서 화면\", () => document.querySelector('[data-testid=\"reports-view\"]')?.dataset.shown === \"", async () => (domIs(p, "보고서 화면", () => document.querySelector('[data-testid="reports-view"]')?.dataset.shown === "true")));
            await imageAwait("openChat(p)", async () => (openChat(p)));
          } else {
            await imageAwait("p.reload()", async () => (p.reload()));
            await imageAwait("openChat(p)", async () => (openChat(p)));
          }
          assert.equal(await imageAwait("box.inputValue()", async () => (box.inputValue())), text, `${name} ${method}: 화면 이동 뒤 첨부 초안`);
          await imageAwait("composer.locator(\".composer-attachment img\").evaluate((img) => img.decode())", async () => (composer.locator(".composer-attachment img").evaluate((img) => img.decode())));
          assert.equal(await imageAwait("composer.locator(\".composer-attachment\").count()", async () => (composer.locator(".composer-attachment").count())), 1, `${name} ${method}: 복원한 미리보기 하나`);
          if (method === "paste") await imageAwait("shot(p, `composer-image-${name}`)", async () => (shot(p, `composer-image-${name}`)));
          const got = await imageAwait("submit(p)", async () => (submit(p)));
          if (got.images.length !== 1 || got.images[0].path !== path || got.images[0].sha256 !== digest || !got.text.includes(`그림 확인 ${name} ${method}`)) throw new Error(`coordinator가 읽은 그림/글 ${JSON.stringify(got)}`);
          if (method === "paste") {
            // submit ACK는 기록 갱신이 아니다. 임시 말의 이미지는 실제 기록 도착 때 교체된다.
            await imageAwait("실제 그림 기록 수신", () => domIs(p, "실제 그림 기록 수신", (text) =>
              [...document.querySelectorAll(".chat-turn-user")].some((turn) => turn.textContent.includes(text)
                && !turn.querySelector(".is-pending")), `그림 확인 ${name} ${method}`));
            const turn = p.locator(".chat-turn-user").filter({ hasText: `그림 확인 ${name} ${method}` })
              .filter({ hasNot: p.locator(".is-pending") });
            const thumb = turn.getByRole("button", { name: "첨부 그림 확대", exact: true });
            // lazy 이미지는 실제 기록의 썸네일을 화면에 넣은 뒤 decode한다.
            await imageAwait("thumb.scrollIntoViewIfNeeded()", async () => (thumb.scrollIntoViewIfNeeded()));
            await imageAwait("record thumbnail decode", async () => thumb.locator("img").evaluate((img) => {
              const decode = window.__imageDecode = { img, state: "pending", before: {
                connected: img.isConnected, complete: img.complete, naturalWidth: img.naturalWidth,
                pendingMessage: !!img.closest(".chat-turn-user")?.querySelector(".is-pending"),
              } };
              if (!decode.before.connected || decode.before.pendingMessage) throw new Error("실제 기록의 연결된 이미지로 decode해야 한다");
              const log = (event) => console.log("IMAGE-DECODE " + JSON.stringify({ event, before: decode.before,
                connected: img.isConnected, complete: img.complete, naturalWidth: img.naturalWidth }));
              log("start");
              const observer = new MutationObserver(() => { if (!img.isConnected) { log("detached"); observer.disconnect(); } });
              observer.observe(document, { childList: true, subtree: true });
              return img.decode().then(() => { decode.state = "resolved"; log("resolved"); observer.disconnect(); },
                (error) => { decode.state = "rejected"; log("rejected"); observer.disconnect(); throw error; });
            }));
            if (await imageAwait("thumb.evaluate((el) => el.querySelector(\"img\").getBoundingClientRect().bottom > el.getBoundingClient", async () => (thumb.evaluate((el) => el.querySelector("img").getBoundingClientRect().bottom > el.getBoundingClientRect().bottom + 1)))) throw new Error(`${name} 기록 썸네일 잘림`);
            await imageAwait("shot(p, `chat-image-${name}`)", async () => (shot(p, `chat-image-${name}`)));
          }
          await imageAwait("composer.locator(\".composer-attachment\").waitFor({ state: \"detached\" })", async () => (composer.locator(".composer-attachment").waitFor({ state: "detached" })));
          if (method === "picker") {
            // coordinator가 받은 경로를 task 메모에 넣고 실제 thread 시작까지 간다(휴대폰도 같은 경계).
            const title = `대화 그림 ${name}`;
            const image = `uploads/${digest.slice(0, 16)}.png`;
            const before = fs.readdirSync(`${project}/uploads`).sort();
            const taskUpload = await imageAwait("p.evaluate(async (b64) => {", async () => (p.evaluate(async (b64) => {
              const r = await fetch("/api/v1/projects/images/uploads", { method: "POST", body: Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)) });
              return r.json();
            }, png.toString("base64"))));
            assert.equal(taskUpload.ok?.path, image, `${name}: 대화와 task 올리기의 이름`);
            assert.deepEqual(fs.readdirSync(`${project}/uploads`).sort(), before, `${name}: 같은 내용은 파일 하나`);
            const edited = await imageAwait("p.evaluate(async ({ title, image }) => {", async () => (p.evaluate(async ({ title, image }) => {
              const r = await fetch("/api/v1/call", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({
                op: "task_edit", project: "images", base_sha256: null,
                ops: [{ op: "add", list: "Backlog", title, notes: [`![그림](${image})`], person: false }],
              }) });
              return r.json();
            }, { title, image })));
            assert.equal(edited.ok?.kind, "task_edited", `${name}: task 메모 첨부 ${JSON.stringify(edited)}`);
            const started = aaa("thread", "start", "images", "--from-task", title, "--link-task", "--machine", "labA", "--profile", "fake", "--kind", "dir");
            const thread = aaa("thread", "show", "images", started.id);
            const copied = `${thread.work_dir}/attachments/${digest.slice(0, 16)}.png`;
            assert.deepEqual(fs.readFileSync(copied), png, `${name}: thread 첨부 바이트`);
            const task = fs.readFileSync(`${project}/threads/${started.id}.task.md`, "utf8");
            assert.ok(task.includes(`![그림](attachments/${digest.slice(0, 16)}.png)`), `${name}: task 사본 경로`);
            await imageAwait("until(`${name} 첨부 thread 보고`, () => aaa(\"thread\", \"show\", \"images\", started.id).report_hash)", async () => (until(`${name} 첨부 thread 보고`, () => aaa("thread", "show", "images", started.id).report_hash)));
            const brief = fs.readFileSync(`${thread.work_dir}/brief.md`, "utf8");
            assert.ok(brief.includes(`![그림](attachments/${digest.slice(0, 16)}.png)`), `${name}: brief 사본 경로`);
            finishFixtureFollowups(started.id);
            aaa("thread", "resolve", "images", started.id);
          }
        }
        // 삭제와 거부도 같은 입력 경계에서: 저장된 그림의 mention은 삭제되고 형식 오류 때 초안은 남는다.
        await imageAwait("fileEvent(box, \"paste\", png)", async () => (fileEvent(box, "paste", png)));
        await imageAwait("domIs(p, \"삭제할 첨부 완료\", () => document.querySelector(\".composer-attachment\")?.classList.contains(\"is-r", async () => (domIs(p, "삭제할 첨부 완료", () => document.querySelector(".composer-attachment")?.classList.contains("is-ready"))));
        await imageAwait("p.reload()", async () => (p.reload()));
        await imageAwait("openChat(p)", async () => (openChat(p)));
        await imageAwait("composer.locator(\".composer-attachment img\").evaluate((img) => img.decode())", async () => (composer.locator(".composer-attachment img").evaluate((img) => img.decode())));
        // 복원한 그림 뒤에 새 그림을 붙여도 ID가 겹치지 않고 하나씩 지워진다.
        await imageAwait("fileEvent(box, \"paste\", Buffer.concat([png, Buffer.from([0])]))", async () => (fileEvent(box, "paste", Buffer.concat([png, Buffer.from([0])]))));
        await imageAwait("domIs(p, \"복원 뒤 새 첨부 완료\", () => document.querySelectorAll(\".composer-attachment.is-ready\").length ===", async () => (domIs(p, "복원 뒤 새 첨부 완료", () => document.querySelectorAll(".composer-attachment.is-ready").length === 2)));
        await imageAwait("composer.getByRole(\"button\", { name: `${digest.slice(0, 16)}.png 첨부 삭제`, exact: true }).click()", async () => (composer.getByRole("button", { name: `${digest.slice(0, 16)}.png 첨부 삭제`, exact: true }).click()));
        assert.equal(await imageAwait("composer.locator(\".composer-attachment\").count()", async () => (composer.locator(".composer-attachment").count())), 1, `${name}: 복원한 그림만 삭제`);
        assert.ok(!(await imageAwait("box.inputValue()", async () => (box.inputValue()))).includes(`${digest.slice(0, 16)}.png`), `${name}: 삭제한 경로 제거`);
        await imageAwait("composer.getByRole(\"button\", { name: \"clipboard.png 첨부 삭제\" }).click()", async () => (composer.getByRole("button", { name: "clipboard.png 첨부 삭제" }).click()));
        if ((await imageAwait("box.inputValue()", async () => (box.inputValue()))) !== "") throw new Error("삭제한 그림의 경로가 남았다");
        await imageAwait("p.reload()", async () => (p.reload()));
        await imageAwait("openChat(p)", async () => (openChat(p)));
        assert.equal(await imageAwait("composer.locator(\".composer-attachment\").count()", async () => (composer.locator(".composer-attachment").count())), 0, `${name}: 지운 미리보기가 돌아오지 않음`);
        await imageAwait("box.fill(\"실패해도 남을 글\")", async () => (box.fill("실패해도 남을 글")));
        await imageAwait("fileEvent(box, \"paste\", Buffer.from(\"invalid-image\"))", async () => (fileEvent(box, "paste", Buffer.from("invalid-image"))));
        await imageAwait("composer.getByRole(\"alert\").waitFor()", async () => (composer.getByRole("alert").waitFor()));
        if (!(await imageAwait("composer.getByRole(\"alert\").innerText()", async () => (composer.getByRole("alert").innerText()))).includes("PNG·JPEG·GIF·WebP") || (await imageAwait("box.inputValue()", async () => (box.inputValue()))) !== "실패해도 남을 글") throw new Error("형식 거부가 초안을 지웠다");
        if (client.errors.length) throw new Error(client.errors.join("; "));
        await imageAwait("p.context().close()", async () => (p.context().close()));
      }
    } finally { await imageAwait("wk.close()", async () => (wk.close())); }
    // 새 HTTP 경계의 권한·Origin. 본문을 읽기 전 거부한다.
    const rd = await imageAwait("pairPage(browser, aaa(\"web\", \"pair\", \"--reader\").code, { width: 390, height: 844 })", async () => (pairPage(browser, aaa("web", "pair", "--reader").code, { width: 390, height: 844 })));
    const pane = aaa("pane", "list").panes.find((p) => p.name === "composer").id;
    const status = await imageAwait("rd.page.evaluate(async (pane) => (await fetch(`/api/v1/panes/${pane}/image`, { method: \"POST\", body:", async () => (rd.page.evaluate(async (pane) => (await fetch(`/api/v1/panes/${pane}/image`, { method: "POST", body: new Uint8Array([137,80,78,71,13,10,26,10]) })).status, pane)));
    if (status !== 403) throw new Error(`reader upload ${status}`);
    const origin = new URL(rd.page.url()).origin;
    const wrongOrigin = await imageAwait("rd.page.context().request.post(`${origin}/api/v1/panes/${pane}/image`, { headers: { Origin: \"https:/", async () => (rd.page.context().request.post(`${origin}/api/v1/panes/${pane}/image`, { headers: { Origin: "https://example.ts.net" }, data: "image" })));
    if (wrongOrigin.status() !== 403) throw new Error(`다른 Origin upload ${wrongOrigin.status()}`);
    const anonymous = await imageAwait("browser.newContext()", async () => (browser.newContext()));
    const noCookie = await imageAwait("anonymous.request.post(`${origin}/api/v1/panes/${pane}/image`, { headers: { Origin: origin }, data: ", async () => (anonymous.request.post(`${origin}/api/v1/panes/${pane}/image`, { headers: { Origin: origin }, data: "image" })));
    if (noCookie.status() !== 401) throw new Error(`미인증 upload ${noCookie.status()}`);
    await imageAwait("anonymous.close()", async () => (anonymous.close()));
    await imageAwait("rd.page.context().close()", async () => (rd.page.context().close()));
    // 프로젝트 밖의 대화 첨부는 agent에 조각으로 쓰는 별도 저장 경계다(512KiB 넘는 그림).
    const other = aaa("tab", "create", "--machine", "labA", "--label", "composer-other", "--cwd", root, "--", "/bin/sh", "-c",
      '"$0" hook --agent claude \'{"hook_event_name":"SessionStart","session_id":"composer-other","source":"startup"}\'; stty raw -echo; printf "composer-other-ready\\n"; exec cat', AA).tabs.at(-1).root.pane;
    await imageAwait("waitOutput(other, \"composer-other-ready\")", async () => (waitOutput(other, "composer-other-ready")));
    const generic = await imageAwait("pairPage(browser, aaa(\"web\", \"pair\").code, { width: 1280, height: 800 })", async () => (pairPage(browser, aaa("web", "pair").code, { width: 1280, height: 800 })));
    const box = await imageAwait("openChat(generic.page, \"composer-other\")", async () => (openChat(generic.page, "composer-other")));
    const large = Buffer.concat([png, Buffer.alloc(1_200_000, 7)]);
    await imageAwait("fileEvent(box, \"paste\", large)", async () => (fileEvent(box, "paste", large)));
    await imageAwait("domIs(generic.page, \"agent 첨부 응답\", () => document.querySelector(\".composer-attachment:is(.is-ready, ", async () => (domIs(generic.page, "agent 첨부 응답", () => document.querySelector(".composer-attachment:is(.is-ready, .is-error)") !== null)));
    const path = /^@([^\s]+) /.exec(await imageAwait("box.inputValue()", async () => (box.inputValue())))?.[1];
    if (!path?.startsWith(`${root}/s/agent/sessions/`) || !fs.readFileSync(path).equals(large)) throw new Error("agent에 저장한 여러 조각 그림이 다르다");
    await imageAwait("generic.page.context().close()", async () => (generic.page.context().close()));
  }, { diagnose: async () => {
    if (!imageDiagnosticPage || imageDiagnosticPage.isClosed()) return;
    const state = await imageDiagnosticPage.evaluate(() => ({
      decode: window.__imageDecode && {
        state: window.__imageDecode.state, before: window.__imageDecode.before,
        connected: window.__imageDecode.img.isConnected, complete: window.__imageDecode.img.complete,
        naturalWidth: window.__imageDecode.img.naturalWidth,
      },
      images: [...document.querySelectorAll(".chat-user-image img")].map((img) => ({
        complete: img.complete, naturalWidth: img.naturalWidth, loading: img.loading,
        top: img.getBoundingClientRect().top, bottom: img.getBoundingClientRect().bottom,
      })), viewport: innerHeight,
    }));
    fs.mkdirSync(`${root}/diagnostics`, { recursive: true });
    fs.writeFileSync(`${root}/diagnostics/image-state.json`, JSON.stringify(state, null, 2));
    console.log("IMAGE-FAILURE-STATE " + JSON.stringify(state));
  } });

  await step("옛 대화 첨부: 원본을 보존하며 안내하고 다시 올린 새 링크로 시작하면 같은 바이트가 전달된다", async () => {
    const png = fs.readFileSync(`${root}/pic.png`);
    const legacy = `${project}/uploads/0123456789abcdef.png`;
    fs.writeFileSync(legacy, png);
    const client = await pairPage(browser, aaa("web", "pair").code, { width: 390, height: 844 });
    const edit = async (op) => client.page.evaluate(async (op) => {
      const r = await fetch("/api/v1/call", { method: "POST", headers: { "content-type": "application/json" },
        body: JSON.stringify({ op: "task_edit", project: "images", ops: [op], base_sha256: null }) });
      return r.json();
    }, op);
    const title = "옛 대화 그림 복구";
    assert.equal((await edit({ op: "add", list: "Backlog", title, notes: ["![그림](uploads/0123456789abcdef.png)"] })).ok?.kind, "task_edited");
    const start = () => aaa("thread", "start", "images", "--from-task", title, "--machine", "labA", "--profile", "fake", "--kind", "dir");
    assert.throws(start, /이름과 내용 해시가 다르다.*예전 대화 첨부.*할 일에 다시 첨부/);
    assert.deepEqual(fs.readFileSync(legacy), png, "거부한 원본 보존");
    const saved = await client.page.evaluate(async (b64) => {
      const r = await fetch("/api/v1/projects/images/uploads", { method: "POST", body: Uint8Array.from(atob(b64), (c) => c.charCodeAt(0)) });
      return r.json();
    }, png.toString("base64"));
    const expected = `uploads/${crypto.createHash("sha256").update(png).digest("hex").slice(0, 16)}.png`;
    assert.equal(saved.ok?.path, expected);
    assert.equal((await edit({ op: "update", at: { title }, notes: [`![그림](${expected})`] })).ok?.kind, "task_edited");
    const started = start();
    const thread = aaa("thread", "show", "images", started.id);
    assert.deepEqual(fs.readFileSync(`${thread.work_dir}/attachments/${expected.split("/")[1]}`), png);
    assert.deepEqual(fs.readFileSync(legacy), png, "다시 올린 뒤에도 옛 이름·내용 보존");
    await until("새 링크 thread 보고", () => aaa("thread", "show", "images", started.id).report_hash);
    finishFixtureFollowups(started.id);
    aaa("thread", "resolve", "images", started.id);
    await client.page.context().close();
  });

  // 실제 threads JSON 완료만 보류한다. 고정 지연·가짜 목록 없이 초기 자동 선택을 목록 클릭 뒤로 보낸다.
  function holdInitialThreads() {
    const fetch = window.fetch;
    let first = true;
    window.fetch = async (...args) => {
      const response = await fetch(...args);
      if (!first || JSON.parse(args[1]?.body ?? "null")?.op !== "threads") return response;
      first = false;
      const body = await response.clone().json();
      response.json = () => new Promise(resolve => { window.__releaseInitialThreads = () => resolve(body); });
      return response;
    };
  }

  async function enterCase(name) {
    const wk = name === "chrome" ? null : await webkit.launch();
    let client;
    let stage = "페어링";
    try {
      client = name === "iphone" || name === "ipad" ? await pairDevice(wk, aaa("web", "pair").code, name, name === "iphone" ? { init: holdInitialThreads } : {}) : await pairPage(name === "chrome" ? browser : wk, aaa("web", "pair").code, { width: 1280, height: 800 });
      const p = client.page;
      if (name === "iphone") {
        stage = "첫 threads 응답 전 목록 열기";
        await p.waitForFunction(() => typeof window.__releaseInitialThreads === "function");
        assert.equal(await p.evaluate(() => location.hash), "", "첫 자동 선택 전");
        await p.locator(".view [data-testid='drawer-toggle']:visible").click();
        await p.locator("#workspace-drawer.is-open").waitFor();
        stage = "늦은 초기 선택 뒤 열린 목록 보존";
        await p.evaluate(() => window.__releaseInitialThreads());
        await domIs(p, "첫 화면 선택 완료", () => document.querySelector('#workspace-drawer [aria-current="true"]') !== null);
        assert.equal(await p.locator("#workspace-drawer").evaluate(el => el.classList.contains("is-open")), true, "초기 자동 선택이 사용자가 연 목록을 닫았다");
      }
      stage = "대화 입력창 열기";
      const box = await openChat(p);
      stage = "줄바꿈·IME 확정";
      await box.fill("");
      await box.fill("첫 줄");
      const touch = name === "iphone" || name === "ipad";
      let mark = (await sentFrames(p)).length;
      await box.press(touch ? "Enter" : "Shift+Enter");
      await box.pressSequentially("둘째 줄");
      if ((await box.inputValue()) !== "첫 줄\n둘째 줄" || (await sentFrames(p, mark)).some((f) => f.t === "submit")) throw new Error(`${name} 줄바꿈 대신 전송했다`);
      await box.evaluate((el) => {
        el.dispatchEvent(new CompositionEvent("compositionstart", { data: "한", bubbles: true }));
        el.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", isComposing: true, bubbles: true, cancelable: true }));
        el.dispatchEvent(new CompositionEvent("compositionend", { data: "한", bubbles: true }));
        el.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", keyCode: 229, bubbles: true, cancelable: true }));
      });
      if ((await sentFrames(p, mark)).some((f) => f.t === "submit")) throw new Error(`${name} 조합 확정이 전송했다`);
      await shot(p, `composer-multiline-${name}`);
      stage = "버튼 전송·PTY 수신·초안 비움";
      const got = await submit(p);
      if (got.text !== "첫 줄\n둘째 줄") throw new Error(`줄바꿈 전달 ${JSON.stringify(got)}`);
      if (!touch) {
        stage = "Enter 전송·PTY 수신·초안 비움";
        await box.fill("desktop-enter");
        await box.press("Enter");
        await waitOutput("composer", `CMP_RECEIVED_${++received}`);
        await domIs(p, "Enter 전송 완료", () => document.querySelector('[aria-label="메시지"]').value === "");
        if (JSON.parse(fs.readFileSync(receipts, "utf8")).text !== "desktop-enter") throw new Error("desktop Enter 전송이 다르다");
      }
      assert.deepEqual(client.errors, [], `${name} 페이지 오류`);
    } catch (error) {
      const p = client?.page;
      const directory = `${root}/diagnostics`;
      fs.mkdirSync(directory, { recursive: true });
      fs.writeFileSync(`${directory}/composer-enter-${name}.json`, JSON.stringify({
        name, stage, error: error.stack,
        dom: p && !p.isClosed() ? await p.evaluate(() => ({
          drawer: document.getElementById("workspace-drawer")?.className,
          selected: document.querySelector('#workspace-drawer [aria-current="true"]')?.getAttribute("data-testid"),
          composer: Boolean(document.querySelector('[data-testid="chat-composer"]')),
          sendState: document.querySelector('[data-testid="chat-send-state"]')?.getAttribute("data-state"),
        })).catch(e => String(e)) : null,
      }, null, 2));
      // CI annotation이 첫 줄만 수집해도 기기·단계·selector·call log를 남긴다.
      throw new Error(`${name}/${stage}: ${error.message.replace(/\s*\n\s*/g, " ")}`, { cause: error });
    } finally {
      await client?.page.context().close();
      await wk?.close();
    }
  }
  await step("대화 Enter (iphone): 줄바꿈·버튼·한국어 IME 확정 무전송·늦은 초기 선택", () => enterCase("iphone"));
  await step("대화 Enter (chrome): Enter/Shift+Enter·버튼·한국어 IME 확정 무전송", () => enterCase("chrome"));
}
