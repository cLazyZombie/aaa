// 실제 앱이 받은 thread·머신 사건으로 중앙 숫자가 바뀌는지 본다.
import assert from "node:assert/strict";
import { aaa, browser, domIs, drawerSettled, pairPage, shot, step, webkit } from "../lib/harness.mjs";

const machine = (index, connection = "connected", problems = []) => ({
  id: `machine-${index}`, name: `mac-${index}`, local: false, connection, os: "macos",
  boot_id: null, dev_mode: false, last_seen_ms: null, clock_skew_ms: null,
  problems, health: null,
});

const thread = (index, group, role = "worker") => ({
  ev: "thread", id: `t-${String(index).padStart(4, "0")}`, project: "demo",
  title: "예제 작업", machine: "mac-1", profile: "fake", role, thread_kind: "dir", holds: [],
  status: "open", group, brief: "delivered", pane: null, cwd: null, work_dir: null, branch: null,
  report_hash: null, acked_hash: null, next: [], copy: null, error: null, agent: null,
  created_at_ms: 1, updated_at_ms: 1,
});

async function counts(page, work, machines) {
  await domIs(page, `작업 ${work} · 머신 ${machines} 가운데 수`, ([work, machines]) => {
    const text = count => count > 99 ? "99+" : String(count);
    return document.querySelector('[data-testid="activity-count-work"]')?.textContent === text(work)
      && document.querySelector('[data-testid="activity-count-machines"]')?.textContent === text(machines);
  }, [work, machines]);
  const workTab = page.getByRole("tab", { name: `작업, 작업 중 ${work}`, exact: true });
  const machineTab = page.getByRole("tab", { name: `머신, 동작 가능 ${machines}`, exact: true });
  await workTab.waitFor();
  await machineTab.waitFor();

  for (const [tab, top, bottom] of [[workTab, 7, 19], [machineTab, 4, 16]]) {
    const shape = await tab.evaluate(button => {
      const svg = button.querySelector("svg");
      const number = svg.querySelector("text");
      const { x, width } = number.getBBox();
      // SVG 글꼴 상자에는 획 바깥의 여백이 포함된다. 세로는 실제 글자 획으로 잰다.
      const style = getComputedStyle(number);
      const metrics = document.createElement("canvas").getContext("2d");
      metrics.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
      const { actualBoundingBoxAscent, actualBoundingBoxDescent } = metrics.measureText(number.textContent);
      const baseline = Number(number.getAttribute("y"));
      return {
        left: x, right: x + width, top: baseline - actualBoundingBoxAscent, bottom: baseline + actualBoundingBoxDescent,
        icon: svg.getBoundingClientRect().width, button: button.getBoundingClientRect().width,
        fill: style.fill, color: getComputedStyle(button).color, stroke: style.stroke,
        badge: !!button.querySelector(".activity-badge"),
      };
    });
    assert.ok(shape.icon === 24 && shape.button === 48
      && shape.left > 3 && shape.right < 21 && shape.top > top && shape.bottom < bottom
      && shape.fill === shape.color && shape.stroke === "none" && !shape.badge,
    `숫자는 24px 아이콘 내부에서 아이콘과 같은 색으로 보인다: ${JSON.stringify(shape)}`);
  }
}

async function scenario(engine, width, theme) {
  let socket;
  let useFixture = false;
  const { page, errors } = await pairPage(engine, aaa("web", "pair").code, { width, height: 844 }, {
    serviceWorkers: "block",
    init: () => localStorage.setItem("aaa:appearance", JSON.stringify({ theme: "system", palette: "amber" })),
    colorScheme: theme,
    wsRoute: ["**/api/v1/events", route => {
      socket = route;
      // 실제 연결에서 머신 상태만 이 단계의 입력으로 바꾼다. 그 밖의 사건과 클라이언트 전송은 그대로 흐른다.
      route.connectToServer().onMessage(raw => {
        if (!useFixture || JSON.parse(raw).ev !== "state") route.send(raw);
      });
    }],
  });
  try {
    await domIs(page, "thread 목록과 테마 준비", theme => document.documentElement.dataset.theme === theme
      && Number(document.querySelector(".app")?.getAttribute("data-threads-sync")) > 0, theme);
    if (width === 390) {
      await page.locator(".view [data-testid='drawer-toggle']:visible").click();
      await drawerSettled(page, true);
    }

    useFixture = true;
    const send = event => socket.send(JSON.stringify(event));
    const setMachines = (n, disconnected = 101) => send({ ev: "state", panes: [], machines: [
      ...Array.from({ length: n }, (_, index) => machine(index + 1)),
      machine(disconnected, "disconnected"),
      machine(102, "connected", [{ code: "disk", text: "디스크 공간 부족" }]),
    ] });

    send(thread(101, "working", "coordinator"));
    send(thread(102, "waiting_on_you"));
    send(thread(103, "ready_for_review"));
    setMachines(0);
    await counts(page, 0, 0);

    setMachines(7);
    send(thread(1, "working"));
    await counts(page, 1, 7);

    for (let n = 2; n <= 24; n++) send(thread(n, "working"));
    setMachines(24);
    await counts(page, 24, 24);
    await page.getByTestId("activity-machines").click();
    assert.equal(await page.getByTestId("activity-machines").getAttribute("aria-selected"), "true");
    await counts(page, 24, 24);
    await shot(page, `148-activity-${engine.browserType().name()}-${width}-${theme}`);

    setMachines(100);
    for (let n = 25; n <= 100; n++) send(thread(n, "working"));
    await counts(page, 100, 100);

    // 이미 센 thread가 쉬고 머신이 끊기면 각각 하나씩 줄어든다.
    setMachines(99, 100);
    send(thread(1, "idle"));
    await counts(page, 99, 99);
    assert.deepEqual(errors, []);
  } finally {
    await page.context().close();
  }
}

export default async function () {
  await step("활동 막대 중앙 수: Chromium 데스크톱·휴대폰과 WebKit 휴대폰의 밝음·어두움", async () => {
    const safari = await webkit.launch({ headless: true });
    try {
      for (const theme of ["light", "dark"]) {
        await scenario(browser, 1280, theme);
        await scenario(browser, 390, theme);
        await scenario(safari, 390, theme);
      }
    } finally {
      await safari.close();
    }
  });
}
