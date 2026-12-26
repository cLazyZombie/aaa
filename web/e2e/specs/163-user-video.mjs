// 사용자 영상 올리기(t-3539): 고르기 → 조각 올리기 → 보관 → agent에 경로 → 대화·답·할 일에서 재생까지 실제 host·agent로 본다.
import fs from "node:fs";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import { fileURLToPath } from "node:url";
import { aaa, step, browser, webkit, pairPage, inList, domIs, root, AA, waitOutput, shot, until } from "../lib/harness.mjs";

export const labEnv = { AAA_TEST_DETECT_GRACE_MS: "0" };
const fixture = process.env.AAA_VIDEO_FIXTURE ?? fileURLToPath(new URL("../fixtures/report-video.mp4", import.meta.url));
const sha = (file) => crypto.createHash("sha256").update(fs.readFileSync(file)).digest("hex");
const ext = fixture.split(".").at(-1).toLowerCase();
const mimeType = { mp4: "video/mp4", mov: "video/quicktime", webm: "video/webm" }[ext];

async function openChat(p, label) {
  await inList(p, `pane-${label}`);
  if (await p.getByTestId("chat-composer").count() === 0) await p.getByTestId("chat-toggle").click();
  await p.getByTestId("chat-composer").waitFor();
  await domIs(p, "입력 가능", () => !document.querySelector('[aria-label="그림 첨부"]')?.disabled);
  return p.getByTestId("chat-composer");
}

export default async function ({ page }) {
  const work = `${root}/video-work`;
  const transcript = `${root}/claude/projects/-lab-video/chat.jsonl`;
  const receipts = `${root}/video-received.json`;
  let wk, phone, path, thread;

  try {
  await step("영상 실험실 준비", async () => {
    aaa("project", "create", "clips");
    for (const dir of [work, `${root}/claude/projects/-lab-video`]) fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(transcript, JSON.stringify({ type: "user", message: { content: "시작" } }) + "\n");
    // 받은 글을 대화 기록에 적고, 따옴표 경로를 실제로 연다
    fs.writeFileSync(`${root}/video.py`, `import os, sys, json, re, hashlib, subprocess
buf=b''; text=b''; depth=0; count=0
print('\\033[?2004hvideo-ready', flush=True)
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
            message=text.decode(); text=b''; count+=1
            files=[{'path':p,'sha256':hashlib.sha256(open(p,'rb').read()).hexdigest()} for p in re.findall(r"'([^']+)'",message)]
            open(sys.argv[2],'w').write(json.dumps({'text':message,'files':files},ensure_ascii=False))
            with open(sys.argv[3],'a') as f: f.write(json.dumps({'type':'user','message':{'content':message}},ensure_ascii=False)+'\\n')
            subprocess.run([sys.argv[1],'hook','--agent','claude',json.dumps({'hook_event_name':'UserPromptSubmit','session_id':'video'})],check=True,stdout=subprocess.DEVNULL)
            print('\\r\\nVIDEO_RECEIVED_'+str(count),flush=True)
        else: text+=ch
`);
    aaa("tab", "create", "--machine", "labA", "--label", "video", "--cwd", work, "--", "/bin/sh", "-c",
      `"$0" hook --agent claude '{"hook_event_name":"SessionStart","session_id":"video","source":"startup","transcript_path":"${transcript}"}'; stty raw -echo; exec python3 "$1" "$0" "$2" "$3"`, AA, `${root}/video.py`, receipts, transcript);
    await waitOutput("video", "video-ready");
    wk = await webkit.launch();
    phone = await pairPage(wk, aaa("web", "pair").code, { width: 390, height: 844 }, { serviceWorkers: "block" });
  }, { always: true });

  await step("채팅: 휴대폰 WebKit에서 고른 영상을 올리고 보낸 말에서 그 자리 재생", async () => {
    const p = phone.page;
    const composer = await openChat(p, "video");
    await composer.locator('input[type="file"]').setInputFiles({ name: `IMG_0001.${ext.toUpperCase()}`, mimeType, buffer: fs.readFileSync(fixture) });
    await composer.locator(".composer-attachment.is-ready").waitFor();
    await composer.locator(".composer-attachment img").waitFor();
    await shot(p, "163-phone-attached");
    await p.getByRole("textbox", { name: "메시지", exact: true }).evaluate((el) => el.setSelectionRange(el.value.length, el.value.length));
    await p.getByRole("textbox", { name: "메시지", exact: true }).pressSequentially("이 화면이 떨려");
    await p.getByRole("button", { name: "메시지 보내기", exact: true }).click();
    await waitOutput("video", "VIDEO_RECEIVED_1");
    const got = JSON.parse(fs.readFileSync(receipts, "utf8"));
    assert.equal(got.files.length, 1);
    path = got.files[0].path;
    assert.equal(got.files[0].sha256, sha(fixture));
    assert.match(got.text, /이 화면이 떨려$/);
    const thumb = p.getByRole("button", { name: "첨부 영상 재생" }).last();
    await thumb.locator("img").waitFor();
    assert.equal(await p.locator(".chat-user-video").count(), 0, "누르기 전에는 재생하지 않는다");
    await shot(p, "163-phone-sent");
    await thumb.click();
    await domIs(p, "그 자리 재생", () => { const v = document.querySelector(".chat-user-video"); return v && v.currentTime > 0.2 && v.videoWidth > 0; });
    await shot(p, "163-phone-playing");
    assert.deepEqual(phone.errors, []);
  });

  await step("올리는 중: 진행을 보이고, 끊기면 기다렸다 받은 곳부터 잇고, 취소하면 지운다", async () => {
    const p = phone.page;
    const composer = await openChat(p, "video");
    const big = Buffer.concat([fs.readFileSync(fixture), Buffer.alloc(5 * 1024 * 1024, 7)]);
    const offsets = [];
    let cut = false;
    let release;
    const gate = new Promise((resolve) => { release = resolve; });
    await p.route(/\/api\/v1\/videos\/[^/?]+\?offset=/, async (route) => {
      const at = Number(new URL(route.request().url()).searchParams.get("offset"));
      offsets.push(at);
      if (at >= 2 << 20 && !cut) {
        cut = true;
        await gate;
        return route.abort("connectionreset");
      }
      return route.continue();
    });
    await composer.locator('input[type="file"]').setInputFiles({ name: `long.${ext}`, mimeType, buffer: big });
    await domIs(p, "진행", () => /^[1-9]\d?%$/.test(document.querySelector(".composer-attachment-state")?.textContent ?? ""));
    await shot(p, "163-phone-progress");
    release();
    await domIs(p, "연결 기다림", () => document.querySelector(".composer-attachment .video-progress")?.dataset.phase === "waiting");
    await shot(p, "163-phone-waiting");
    await composer.locator(".composer-attachment.is-ready").waitFor();
    assert.deepEqual(offsets.filter((at) => at === 0), [0], "처음부터 다시 올리지 않는다");
    await composer.getByRole("button", { name: `long.${ext} 첨부 삭제` }).click();
    // 취소: 멈춰 둔 조각에서 ×를 누르면 host 기록도 지운다
    cut = true;
    await p.unroute(/\/api\/v1\/videos\/[^/?]+\?offset=/);
    let held;
    const paused = new Promise((resolve) => { held = resolve; });
    await p.route(/\/api\/v1\/videos\/[^/?]+\?offset=/, (route) => { held(); void route; });
    await composer.locator('input[type="file"]').setInputFiles({ name: `cancel.${ext}`, mimeType, buffer: big });
    await paused;
    const gone = p.waitForRequest((r) => r.method() === "DELETE" && r.url().includes("/api/v1/videos/"));
    await composer.getByRole("button", { name: `cancel.${ext} 첨부 삭제` }).click();
    await gone;
    await until("host 임시 파일 정리", () => !fs.existsSync(`${root}/s/host/video-uploads`) || fs.readdirSync(`${root}/s/host/video-uploads`).length === 0);
    await p.unroute(/\/api\/v1\/videos\/[^/?]+\?offset=/);
    // 못 받는 형식은 올리기 전에 까닭을 말한다
    await composer.locator('input[type="file"]').setInputFiles({ name: "old.avi", mimeType: "video/x-msvideo", buffer: Buffer.from("RIFF") });
    await p.getByText("MP4·MOV·WebM 영상만").waitFor();
    await shot(p, "163-phone-refused");
  });

  await step("데스크톱: 같은 대화와 터미널 화면에서 영상 넣기", async () => {
    await openChat(page, "video");
    // Chromium은 기계에 따라 HEVC를 못 푼다: 첫 장면이 나오거나, 못 연다고 말하고 내려받기를 준다
    await domIs(page, "첫 장면 또는 까닭", () => document.querySelector(".chat-user-image.is-video img, .chat-video-error a[download]"));
    await shot(page, "163-desktop-chat");
    await page.getByTestId("chat-toggle").click();
    await page.getByTestId("attach-file").setInputFiles({ name: `clip.${ext}`, mimeType, buffer: fs.readFileSync(fixture) });
    const banner = page.getByTestId("attach-banner");
    await until("터미널 영상 저장", async () => /영상 (경로를 넣었다|을 저장했다)/.test(await banner.innerText().catch(() => "")));
    await shot(page, "163-desktop-terminal");
    assert.match(await banner.innerText(), /영상 경로를 넣었다/);
  });

  await step("할 일: 영상을 붙이고 작은 화면을 눌러 재생한다", async () => {
    fs.writeFileSync(`${root}/projects/clips/TASKS.md`, "## Backlog\n- [ ] 떨리는 화면 고치기 (fake@labA) [작업 폴더]\n  처음 메모\n");
    const id = await until("할 일", () => aaa("task", "list").tasks.find((t) => t.title === "떨리는 화면 고치기")?.short_id);
    await page.evaluate((id) => { location.hash = `task=${id}`; }, id);
    await page.getByTestId("task-attach-input").setInputFiles({ name: `clip.${ext}`, mimeType, buffer: fs.readFileSync(fixture) });
    const item = page.getByTestId("task-attach-item");
    await item.locator("img").waitFor();
    await until("메모의 영상 줄", () => /!\[영상\]\(uploads\/[0-9a-f]{16}\.(mp4|mov|webm)\)/.test(fs.readFileSync(`${root}/projects/clips/TASKS.md`, "utf8")));
    await shot(page, "163-desktop-task");
    await phone.page.evaluate((id) => { location.hash = `task=${id}`; }, id);
    await phone.page.getByTestId("task-attach-item").locator("img").waitFor();
    await phone.page.getByTestId("task-attach-item").scrollIntoViewIfNeeded();
    await shot(phone.page, "163-phone-task");
    // 올리는 동안에는 저장하지 못한다: 저장하면 폼이 새로 열려 올리던 영상을 잃는다
    const p = phone.page;
    const chunks = /\/api\/v1\/videos\/[^/?]+\?offset=/;
    let held;
    const paused = new Promise((resolve) => { held = resolve; });
    await p.route(chunks, (route) => { held(); void route; });
    await p.locator(".task-title-input").fill("떨리는 화면 다시 고치기");
    const save = p.getByTestId("task-save");
    assert.equal(await save.isEnabled(), true);
    await p.getByTestId("task-attach-input").setInputFiles({ name: `slow.${ext}`, mimeType, buffer: fs.readFileSync(fixture) });
    await paused;
    assert.equal(await save.isEnabled(), false);
    await p.getByTestId("task-attach-cancel").click();
    await domIs(p, "저장 다시 가능", () => document.querySelector('[data-testid="task-save"]')?.disabled === false);
    await p.unroute(chunks);
    await item.getByRole("button", { name: "영상 1 재생" }).click();
    await domIs(page, "크게 재생", () => { const v = document.querySelector(".lightbox video"); return v && v.currentTime > 0.2; });
    await page.keyboard.press("Escape");
    const t = aaa("thread", "start", "clips", "--from-task", id, "--machine", "labA", "--profile", "fake", "--kind", "dir");
    const dir = `${t.work_dir}/attachments`;
    const copied = await until("작업 폴더의 사본", () => fs.existsSync(dir) && fs.readdirSync(dir).find((n) => n.endsWith(`.${ext}`)));
    assert.equal(sha(`${dir}/${copied}`), sha(fixture));
    thread = aaa("thread", "show", t.id);
  });

  await step("질문 답 칸: 휴대폰에서 영상을 붙여 답하고 thread 작업 폴더로 간다", async () => {
    const p = phone.page;
    await until("brief 전달", () => aaa("thread", "show", thread.id).brief === "delivered");
    fs.writeFileSync(`${thread.work_dir}/report.md`, "[결정 필요] 화면\n\n## Questions\n### 1. 어느 쪽이 맞나요\n\n- A 왼쪽\n- B 오른쪽\n");
    await until("질문", () => aaa("thread", "show", thread.id).questions);
    await p.evaluate((id) => { location.hash = `question=${id}`; }, thread.id);
    const card = p.getByTestId(`thread-ask-${thread.id}`);
    await card.getByTestId("thread-ask-pick-1A").click();
    await card.locator('input[type="file"]').last().setInputFiles({ name: `답.${ext}`, mimeType, buffer: Buffer.concat([fs.readFileSync(fixture)]) });
    await card.locator(".ask-answer-image img").waitFor();
    await card.locator(".ask-answer-image").scrollIntoViewIfNeeded();
    await shot(p, "163-phone-answer");
    await card.getByTestId("thread-ask-send").click();
    await p.getByTestId("ask-done-card").locator(".ask-answer-image img").waitFor();
    await p.getByTestId("ask-done-card").locator(".ask-answer-image").scrollIntoViewIfNeeded();
    await shot(p, "163-phone-answered");
    await waitOutput(thread.pane, "attachments/");
  });
  } finally {
    if (wk) await wk.close();
  }
}
