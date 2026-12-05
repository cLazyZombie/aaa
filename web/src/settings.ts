import { logIgnoredFailure } from "./errorDiagnostic.ts";
// 이 기기의 설정(herdr-web-ui lib/settings.ts). 설정 창(SettingsDialog.tsx)과 키 막대 ⌨ 단추가 바꾼다.
// 참고처럼 「shared」 범위 값(구독 사용량 설정)은 host에 두어 기기끼리 나눈다(preferencesSync.ts, plan §8.79).
// 이 파일은 그 값의 이 기기 사본도 localStorage에 둔다. 나머지는 이 기기 것이다(plan §8.45).
import { useCallback, useSyncExternalStore } from "react";
import { DEFAULT_KEY_BAR_ITEMS, keyBarItemId, sanitizeKeyBarItems, type KeyBarItem } from "./herdr/keyBar.ts";
import { SYMBOLS_FONT, sanitizeFontFamily } from "./herdr/fontFamily.ts";
import { CUSTOM_SHORTCUT_IDS, sanitizeShortcutOverrides, type ShortcutOverrides } from "./herdr/shortcutBindings.ts";
import type { ShortcutId } from "./herdr/shortcuts.ts";
import { sanitizeTerminalColorTheme, type TerminalColorTheme } from "./terminalTheme.ts";
import { sanitizeChatShared, sanitizeSidebarShared, sanitizeUsage, type ChatShared, type SidebarShared, type UsageSettings } from "./preferences.ts";

/** 터미널 입력 방식. auto는 바로 입력이다(herdr-web-ui settings.ts `terminalInputMode`, PaneTerminal 358줄). */
export type TerminalInputMode = "auto" | "line" | "direct";

const KEY = "aaa:terminal-input-mode";
const listeners = new Set<() => void>();

function read(): TerminalInputMode {
  try {
    const v = localStorage.getItem(KEY);
    return v === "line" || v === "direct" ? v : "auto";
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:23");
    return "auto";
  }
}

let mode = read();

function subscribe(f: () => void): () => void {
  listeners.add(f);
  return () => listeners.delete(f);
}

// 같은 기기의 다른 탭이 바꾼 값도 따른다
window.addEventListener("storage", (e) => {
  if (e.key !== KEY && e.key !== FONT_KEY && e.key !== WHEEL_KEY && e.key !== KEY_BAR_KEY && e.key !== UI_FONT_FAMILY_KEY && e.key !== MONO_FONT_FAMILY_KEY && e.key !== FONT_FAMILY_KEY && e.key !== KEEP_SCREEN_KEY && e.key !== COLOR_THEME_KEY) return;
  mode = read();
  fontSize = readFontSize();
  wheelSpeed = readWheelSpeed();
  keyBarItems = readKeyBarItems();
  fontFamily = readFontFamily();
  colorTheme = readColorTheme();
  uiFontFamily = readFontFamily(UI_FONT_FAMILY_KEY);
  monoFontFamily = readFontFamily(MONO_FONT_FAMILY_KEY);
  initDeviceFonts();
  keepScreenOn = readKeepScreenOn();
  listeners.forEach((f) => f());
});

/** 터미널 글자 크기 px(herdr-web-ui settings.ts `terminalFontSize`: 기기마다, 기본 13, 10~22). 핀치도 이것을 바꾼다. */
export const TERMINAL_FONT_MIN = 10;
export const TERMINAL_FONT_MAX = 22;
const DEFAULT_FONT_SIZE = 13;
const FONT_KEY = "aaa:terminal-font-size";

function clampFont(size: number): number {
  return Math.min(TERMINAL_FONT_MAX, Math.max(TERMINAL_FONT_MIN, Math.round(size)));
}

function readFontSize(): number {
  try {
    const raw = localStorage.getItem(FONT_KEY);
    const v = raw === null ? NaN : Number(raw);
    return Number.isFinite(v) ? clampFont(v) : DEFAULT_FONT_SIZE;
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:66");
    return DEFAULT_FONT_SIZE;
  }
}

let fontSize = readFontSize();

export function setTerminalFontSize(size: number) {
  fontSize = clampFont(size);
  try {
    if (fontSize === DEFAULT_FONT_SIZE) localStorage.removeItem(FONT_KEY);
    else localStorage.setItem(FONT_KEY, String(fontSize));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:78");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  listeners.forEach((f) => f());
}

export function useTerminalFontSize(): number {
  return useSyncExternalStore(subscribe, () => fontSize);
}

/** 휠 한 칸에 보내는 mouse 보고 수(herdr-web-ui settings.ts `terminalWheelSpeed`: 기기마다, 기본 1, 1~10) */
export const TERMINAL_WHEEL_SPEED_MIN = 1;
export const TERMINAL_WHEEL_SPEED_MAX = 10;
const WHEEL_KEY = "aaa:terminal-wheel-speed";

function clampWheel(speed: number): number {
  return Math.min(TERMINAL_WHEEL_SPEED_MAX, Math.max(TERMINAL_WHEEL_SPEED_MIN, Math.round(speed)));
}

function readWheelSpeed(): number {
  try {
    const raw = localStorage.getItem(WHEEL_KEY);
    const v = raw === null ? NaN : Number(raw);
    return Number.isFinite(v) ? clampWheel(v) : TERMINAL_WHEEL_SPEED_MIN;
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:102");
    return TERMINAL_WHEEL_SPEED_MIN;
  }
}

let wheelSpeed = readWheelSpeed();

export function getTerminalWheelSpeed(): number {
  return wheelSpeed;
}

export function setTerminalWheelSpeed(speed: number) {
  wheelSpeed = clampWheel(speed);
  try {
    if (wheelSpeed === TERMINAL_WHEEL_SPEED_MIN) localStorage.removeItem(WHEEL_KEY);
    else localStorage.setItem(WHEEL_KEY, String(wheelSpeed));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:118");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  listeners.forEach((f) => f());
}

export function useTerminalWheelSpeed(): number {
  return useSyncExternalStore(subscribe, () => wheelSpeed);
}

/** 키 막대 항목(herdr-web-ui settings.ts `keyBarItems`: 기기마다, 기본 DEFAULT_KEY_BAR_ITEMS, 잘못된 저장값은 거른다) */
const KEY_BAR_KEY = "aaa:keybar-items";

function readKeyBarItems(): KeyBarItem[] {
  try {
    const raw = localStorage.getItem(KEY_BAR_KEY);
    return sanitizeKeyBarItems(raw === null ? undefined : JSON.parse(raw));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:135");
    return DEFAULT_KEY_BAR_ITEMS;
  }
}

let keyBarItems = readKeyBarItems();

export function setKeyBarItems(items: readonly KeyBarItem[]) {
  keyBarItems = sanitizeKeyBarItems(items);
  const same = (a: readonly KeyBarItem[], b: readonly KeyBarItem[]) =>
    a.length === b.length && a.every((item, i) => keyBarItemId(item) === keyBarItemId(b[i]!));
  try {
    if (same(keyBarItems, DEFAULT_KEY_BAR_ITEMS)) localStorage.removeItem(KEY_BAR_KEY);
    else localStorage.setItem(KEY_BAR_KEY, JSON.stringify(keyBarItems));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:149");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  listeners.forEach((f) => f());
}

export function useKeyBarItems(): readonly KeyBarItem[] {
  return useSyncExternalStore(subscribe, () => keyBarItems);
}

/**
 * 터미널 글꼴(herdr-web-ui settings.ts `terminalFontFamily`: 기기마다, 기본 ""). 쉼표로 적은 목록이고
 * 기본 글꼴 목록 앞에 붙는다(Term.tsx). 읽을 때도 거른다.
 */
const FONT_FAMILY_KEY = "aaa:terminal-font-family";
const UI_FONT_FAMILY_KEY = "aaa:ui-font-family";
const MONO_FONT_FAMILY_KEY = "aaa:mono-font-family";

function readFontFamily(key = FONT_FAMILY_KEY): string {
  try {
    return sanitizeFontFamily(localStorage.getItem(key));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:170");
    return "";
  }
}

let fontFamily = readFontFamily();

export function setTerminalFontFamily(family: string) {
  fontFamily = sanitizeFontFamily(family);
  try {
    if (fontFamily === "") localStorage.removeItem(FONT_FAMILY_KEY);
    else localStorage.setItem(FONT_FAMILY_KEY, fontFamily);
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:182");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  listeners.forEach((f) => f());
}

export function useTerminalFontFamily(): string {
  return useSyncExternalStore(subscribe, () => fontFamily);
}

/** 터미널 색 테마는 이 기기에만 저장한다. 앱 팔레트를 따르는 기존 동작이 기본이다. */
const COLOR_THEME_KEY = "aaa:terminal-color-theme";
function readColorTheme(): TerminalColorTheme {
  try { return sanitizeTerminalColorTheme(localStorage.getItem(COLOR_THEME_KEY)); }
  catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:196"); return "app"; }
}
let colorTheme = readColorTheme();
export const getTerminalColorTheme = (): TerminalColorTheme => colorTheme;
export function setTerminalColorTheme(value: TerminalColorTheme) {
  colorTheme = sanitizeTerminalColorTheme(value);
  try {
    if (colorTheme === "app") localStorage.removeItem(COLOR_THEME_KEY);
    else localStorage.setItem(COLOR_THEME_KEY, colorTheme);
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:205"); /* 저장이 막혀도 이번 창의 선택은 쓴다. */ }
  listeners.forEach((f) => f());
}
export function useTerminalColorTheme(): TerminalColorTheme {
  return useSyncExternalStore(subscribe, getTerminalColorTheme);
}

// 화면·고정폭도 터미널과 같은 기기별 저장이다. 기본 목록은 CSS 정본을 참조한다.
let uiFontFamily = readFontFamily(UI_FONT_FAMILY_KEY);
let monoFontFamily = readFontFamily(MONO_FONT_FAMILY_KEY);

/** 첫 React 렌더 전에 복원하고, 편집·다른 탭 변경 때도 즉시 적용한다. */
export function initDeviceFonts() {
  const style = document.documentElement.style;
  if (uiFontFamily) style.setProperty("--font-ui", `${uiFontFamily}, var(--font-ui-default)`);
  else style.removeProperty("--font-ui");
  if (monoFontFamily) style.setProperty("--font-mono", `${SYMBOLS_FONT}, ${monoFontFamily}, var(--font-mono-default)`);
  else style.removeProperty("--font-mono");
}

function saveDeviceFont(key: string, family: string) {
  try {
    if (family === "") localStorage.removeItem(key);
    else localStorage.setItem(key, family);
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:229");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  initDeviceFonts();
  listeners.forEach((f) => f());
}

export function setUiFontFamily(family: string) {
  uiFontFamily = sanitizeFontFamily(family);
  saveDeviceFont(UI_FONT_FAMILY_KEY, uiFontFamily);
}

export function setMonoFontFamily(family: string) {
  monoFontFamily = sanitizeFontFamily(family);
  saveDeviceFont(MONO_FONT_FAMILY_KEY, monoFontFamily);
}

export function useUiFontFamily(): string {
  return useSyncExternalStore(subscribe, () => uiFontFamily);
}

export function useMonoFontFamily(): string {
  return useSyncExternalStore(subscribe, () => monoFontFamily);
}

/** 화면 켜짐 유지(herdr-web-ui settings.ts `keepScreenOn`: 기기마다, 기본 꺼짐). pane을 보는 동안 wake lock을 건다 */
const KEEP_SCREEN_KEY = "aaa:keep-screen-on";

function readKeepScreenOn(): boolean {
  try {
    return localStorage.getItem(KEEP_SCREEN_KEY) === "1";
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:260");
    return false;
  }
}

let keepScreenOn = readKeepScreenOn();

export function setKeepScreenOn(on: boolean) {
  keepScreenOn = on;
  try {
    if (on) localStorage.setItem(KEEP_SCREEN_KEY, "1");
    else localStorage.removeItem(KEEP_SCREEN_KEY);
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:272");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  listeners.forEach((f) => f());
}

export function useKeepScreenOn(): boolean {
  return useSyncExternalStore(subscribe, () => keepScreenOn);
}

/**
 * 켜고 끄는 터미널 설정(herdr-web-ui settings.ts: 둘 다 `device` 범위).
 * - paneClipboard(기본 켬): pane 프로그램의 클립보드 쓰기(OSC 52)를 이 기기 클립보드에 넣는다.
 * - releasePaneAway(기본 꺼짐): 다른 창으로 옮기고 1초 뒤 이 탭은 pane을 보기만 하고 크기를 놓는다(다른 웹 화면과 같이 쓸 때).
 * - enterSends(기본 켬): 대화 입력창에서 Enter가 보내고 Shift+Enter가 줄바꿈. 끄면 Mod+Enter가 보낸다(참고 `enterSends`).
 * - wrapCode(기본 꺼짐): 파일 보기가 긴 줄을 옆으로 굴리지 않고 접는다(참고 `wrapCode`, 「파일 뷰어」 설정).
 * 기본값이면 지운다. 값은 "1"·"0".
 */
export type TerminalToggle = "paneClipboard" | "releasePaneAway" | "enterSends" | "wrapCode" | "recentScreens" | "showInboxAndTools";
const TOGGLE_KEYS: Record<TerminalToggle, string> = {
  paneClipboard: "aaa:pane-clipboard",
  releasePaneAway: "aaa:release-pane-away",
  enterSends: "aaa:enter-sends",
  wrapCode: "aaa:wrap-code",
  recentScreens: "aaa:recent-screens",
  showInboxAndTools: "aaa:show-inbox-notices", // 기존 inbox 스위치의 저장값을 이어 쓴다.
};
const TOGGLE_DEFAULTS: Record<TerminalToggle, boolean> = { paneClipboard: true, releasePaneAway: false, enterSends: true, wrapCode: false, recentScreens: true, showInboxAndTools: true };

function readToggle(name: TerminalToggle): boolean {
  try {
    const v = localStorage.getItem(TOGGLE_KEYS[name]);
    return v === "1" ? true : v === "0" ? false : TOGGLE_DEFAULTS[name];
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:303");
    return TOGGLE_DEFAULTS[name];
  }
}

const toggles: Record<TerminalToggle, boolean> = {
  paneClipboard: readToggle("paneClipboard"),
  releasePaneAway: readToggle("releasePaneAway"),
  enterSends: readToggle("enterSends"),
  wrapCode: readToggle("wrapCode"),
  recentScreens: readToggle("recentScreens"),
  showInboxAndTools: readToggle("showInboxAndTools"),
};

window.addEventListener("storage", (e) => {
  const name = (Object.keys(TOGGLE_KEYS) as TerminalToggle[]).find((k) => TOGGLE_KEYS[k] === e.key);
  if (!name) return;
  toggles[name] = readToggle(name);
  listeners.forEach((f) => f());
});

export function setTerminalToggle(name: TerminalToggle, on: boolean) {
  toggles[name] = on;
  try {
    if (on === TOGGLE_DEFAULTS[name]) localStorage.removeItem(TOGGLE_KEYS[name]);
    else localStorage.setItem(TOGGLE_KEYS[name], on ? "1" : "0");
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:327");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  listeners.forEach((f) => f());
}

/** 사건 처리기에서 읽는 지금 값 */
export function terminalToggle(name: TerminalToggle): boolean {
  return toggles[name];
}

export function useTerminalToggle(name: TerminalToggle): boolean {
  return useSyncExternalStore(subscribe, () => toggles[name]);
}

/**
 * 파일 보기 Markdown 너비(herdr-web-ui settings.ts `markdownWidth`: 기기마다, 기본 readable). readable은 대화 열(--chat-w)
 * 너비, full은 파일 보기 너비다. 기본값이면 지운다.
 */
export const MARKDOWN_WIDTHS = ["readable", "full"] as const;
export type MarkdownWidth = (typeof MARKDOWN_WIDTHS)[number];
const MARKDOWN_WIDTH_KEY = "aaa:markdown-width";

function readMarkdownWidth(): MarkdownWidth {
  try {
    return MARKDOWN_WIDTHS.find((width) => width === localStorage.getItem(MARKDOWN_WIDTH_KEY)) ?? "readable";
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:353");
    return "readable";
  }
}

let markdownWidth = readMarkdownWidth();

window.addEventListener("storage", (e) => {
  if (e.key !== MARKDOWN_WIDTH_KEY) return;
  markdownWidth = readMarkdownWidth();
  listeners.forEach((f) => f());
});

export function setMarkdownWidth(width: MarkdownWidth) {
  markdownWidth = width;
  try {
    if (width === "readable") localStorage.removeItem(MARKDOWN_WIDTH_KEY);
    else localStorage.setItem(MARKDOWN_WIDTH_KEY, width);
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:371");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  listeners.forEach((f) => f());
}

export function useMarkdownWidth(): MarkdownWidth {
  return useSyncExternalStore(subscribe, () => markdownWidth);
}

/**
 * 단축키(herdr-web-ui settings.ts `shortcutOverrides`: 기기마다, 기본 {}, 저장값은 `sanitizeShortcutOverrides`로 거른다).
 * 참고 표(herdr/shortcuts.ts `SHORTCUTS`) 가운데 aaa에 그 동작이 있는 것만 켠다. 나머지는 「끄기」(null)로 두어 키가 터미널로
 * 간다: 없는 동작이 Ctrl+Shift+K 같은 터미널 키를 가져가지 않는다. 그 화면이 생기면 이 목록에 더한다.
 */
export const AAA_SHORTCUTS = ["open-coordinator", "open-asks", "open-threads", "open-tasks", "palette", "new-session", "toggle-view", "focus-input", "scroll-up", "scroll-down", "toggle-sidebar", "previous-pane", "next-pane", "settings"] as const satisfies readonly ShortcutId[];
export type AaaShortcutId = (typeof AAA_SHORTCUTS)[number];
const NOT_IN_AAA: ShortcutOverrides = Object.fromEntries(
  CUSTOM_SHORTCUT_IDS.filter((id) => !(AAA_SHORTCUTS as readonly string[]).includes(id)).map((id) => [id, null]),
);
const SHORTCUT_KEY = "aaa:shortcut-overrides";

/** 저장된 것(사용자가 바꾼 것)에 aaa에 없는 동작의 「끄기」를 얹은 값: 단축키 판정과 설정 화면이 쓴다 */
function readShortcuts(): ShortcutOverrides {
  let stored: ShortcutOverrides = {};
  try {
    stored = sanitizeShortcutOverrides(JSON.parse(localStorage.getItem(SHORTCUT_KEY) ?? "{}"));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:398");
    // 막혔거나 깨진 값: 기본값
  }
  return { ...stored, ...NOT_IN_AAA };
}

let shortcuts = readShortcuts();

window.addEventListener("storage", (e) => {
  if (e.key !== SHORTCUT_KEY) return;
  shortcuts = readShortcuts();
  listeners.forEach((f) => f());
});

/** 설정 화면이 바꾼 값(aaa에 없는 동작의 「끄기」는 저장하지 않는다). 비면 지운다 */
export function setShortcutOverrides(next: ShortcutOverrides) {
  const own = sanitizeShortcutOverrides(Object.fromEntries(Object.entries(next).filter(([id]) => !(id in NOT_IN_AAA))));
  shortcuts = { ...own, ...NOT_IN_AAA };
  try {
    if (Object.keys(own).length === 0) localStorage.removeItem(SHORTCUT_KEY);
    else localStorage.setItem(SHORTCUT_KEY, JSON.stringify(own));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:419");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  listeners.forEach((f) => f());
}

/** 사건 처리기(터미널 키 처리)에서 읽는 지금 값 */
export function shortcutOverrides(): ShortcutOverrides {
  return shortcuts;
}

export function useShortcutOverrides(): ShortcutOverrides {
  return useSyncExternalStore(subscribe, () => shortcuts);
}

/**
 * 알림(herdr-web-ui settings.ts `alertsOn`·`alertInput`·`alertDone`·`alertInApp`·`alertSound`: 기기마다).
 * - 켜짐(기본 켬): 이 기기의 알림 전체. 끄면 push 구독도 지운다.
 * - 입력 필요(기본 켬)·작업 완료(기본 켬): 무엇을 알릴지(차이 목록 N3). 앱 안 알림·소리·탭 알림에 쓰고, push 구독과 함께 host에
 *   보내 이 기기로 가는 push에도 쓴다. 참고의 작업 완료는 끄기·긴 작업·매번이지만 aaa는 thread 새 보고라 켜기·끄기만(plan §8.119).
 * - 앱 안(기본 켬): 앱을 보는 동안 위에서 내려오는 알림(Droplet).
 * - 소리(기본 끔): 앱 탭이 열려 있으면 알림마다 소리.
 * - 무음 모드에서도(기본 끔, aaa): iPhone·iPad 무음 스위치를 켜 두어도 소리. 그 소리 동안 다른 앱 소리가 멈춘다(plan §8.83).
 * 기본값이면 지운다. 값은 "1"·"0".
 */
export type AlertSetting = "alertsOn" | "alertInput" | "alertDone" | "alertInApp" | "alertSound" | "alertSilent";
const ALERT_KEYS: Record<AlertSetting, string> = {
  alertsOn: "aaa:alerts-on",
  alertInput: "aaa:alert-input",
  alertDone: "aaa:alert-done",
  alertInApp: "aaa:alert-in-app",
  alertSound: "aaa:alert-sound",
  alertSilent: "aaa:alert-silent",
};
const ALERT_DEFAULTS: Record<AlertSetting, boolean> = {
  alertsOn: true,
  alertInput: true,
  alertDone: true,
  alertInApp: true,
  alertSound: false,
  alertSilent: false,
};

function readAlert(name: AlertSetting): boolean {
  try {
    const v = localStorage.getItem(ALERT_KEYS[name]);
    return v === "1" ? true : v === "0" ? false : ALERT_DEFAULTS[name];
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:466");
    return ALERT_DEFAULTS[name];
  }
}

const alerts: Record<AlertSetting, boolean> = {
  alertsOn: readAlert("alertsOn"),
  alertInput: readAlert("alertInput"),
  alertDone: readAlert("alertDone"),
  alertInApp: readAlert("alertInApp"),
  alertSound: readAlert("alertSound"),
  alertSilent: readAlert("alertSilent"),
};

export function setAlertSetting(name: AlertSetting, on: boolean) {
  alerts[name] = on;
  try {
    if (on === ALERT_DEFAULTS[name]) localStorage.removeItem(ALERT_KEYS[name]);
    else localStorage.setItem(ALERT_KEYS[name], on ? "1" : "0");
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:485");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  listeners.forEach((f) => f());
}

export function alertSetting(name: AlertSetting): boolean {
  return alerts[name];
}

/** 이 기기가 받을 알림 종류(참고 settings.ts `alertPrefs`): push 구독과 함께 host에 보낸다 */
export function alertPrefs(): { input: boolean; done: boolean } {
  return { input: alerts.alertInput, done: alerts.alertDone };
}

export function useAlertSetting(name: AlertSetting): boolean {
  return useSyncExternalStore(subscribe, () => alerts[name]);
}

export function setTerminalInputMode(next: TerminalInputMode) {
  mode = next;
  try {
    if (next === "auto") localStorage.removeItem(KEY);
    else localStorage.setItem(KEY, next);
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:509");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  listeners.forEach((f) => f());
}

/** media query가 맞는지(바뀌면 다시 그린다). 키 막대 ⌨ 단추는 터치 기기(`pointer: coarse`)에만 둔다. */
export function useMedia(query: string): boolean {
  const subscribeMedia = useCallback(
    (f: () => void) => {
      const m = window.matchMedia(query);
      m.addEventListener("change", f);
      return () => m.removeEventListener("change", f);
    },
    [query],
  );
  return useSyncExternalStore(subscribeMedia, () => window.matchMedia(query).matches);
}

export function useTerminalInputMode(): TerminalInputMode {
  return useSyncExternalStore(subscribe, () => mode);
}

// 사용량 막대 설정은 host 공유 설정이라 그 형·기본값·거르기는 preferences.ts에 있다(plan §8.79)
export { DEFAULT_CHAT_SHARED, DEFAULT_USAGE, type ChatShared, type UsageCount, type UsageGlance, type UsageSettings } from "./preferences.ts";

const USAGE_KEY = "aaa:usage-settings";
const usageListeners = new Set<() => void>();

/** 잘못된 저장값은 기본값으로(참고 settings.ts 465줄과 같은 거르기) */
function readUsage(): UsageSettings {
  try {
    return sanitizeUsage(JSON.parse(localStorage.getItem(USAGE_KEY) ?? "{}"));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:542");
    // 막혔거나 깨진 값: 기본값
    return sanitizeUsage({});
  }
}

let usage = readUsage();

window.addEventListener("storage", (e) => {
  if (e.key !== USAGE_KEY) return;
  usage = readUsage();
  usageListeners.forEach((f) => f());
});

export function updateUsageSettings(patch: Partial<UsageSettings>) {
  usage = { ...usage, ...patch };
  try {
    localStorage.setItem(USAGE_KEY, JSON.stringify(usage));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:560");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  usageListeners.forEach((f) => f());
}

function subscribeUsage(f: () => void): () => void {
  usageListeners.add(f);
  return () => usageListeners.delete(f);
}

export const currentUsageSettings = (): UsageSettings => usage;

export function useUsageSettings(): UsageSettings {
  return useSyncExternalStore(subscribeUsage, () => usage);
}

/**
 * pane이 처음 열리는 보기(herdr-web-ui settings.ts `defaultView`, `device` 범위, 기본 auto): 자동은 터치 화면의 agent pane이면
 * 대화, 그 밖은 터미널. pane에서 보기를 바꾸면 이 설정을 다시 바꿀 때까지 그 보기로 열린다(paneLens.ts). 기본값이면 지운다.
 */
export type DefaultView = "auto" | "chat" | "terminal";
const DEFAULT_VIEW_KEY = "aaa:default-view";
const defaultViewListeners = new Set<() => void>();

function readDefaultView(): DefaultView {
  try {
    const v = localStorage.getItem(DEFAULT_VIEW_KEY);
    return v === "chat" || v === "terminal" ? v : "auto";
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:587");
    return "auto";
  }
}

let defaultView = readDefaultView();

window.addEventListener("storage", (e) => {
  if (e.key !== DEFAULT_VIEW_KEY) return;
  defaultView = readDefaultView();
  defaultViewListeners.forEach((f) => f());
});

export function setDefaultView(view: DefaultView) {
  defaultView = view;
  try {
    if (view === "auto") localStorage.removeItem(DEFAULT_VIEW_KEY);
    else localStorage.setItem(DEFAULT_VIEW_KEY, view);
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:605");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  defaultViewListeners.forEach((f) => f());
}

/** 사건 처리기에서 읽는 지금 값 */
export function currentDefaultView(): DefaultView {
  return defaultView;
}

export function useDefaultView(): DefaultView {
  return useSyncExternalStore(
    (f) => {
      defaultViewListeners.add(f);
      return () => defaultViewListeners.delete(f);
    },
    () => defaultView,
  );
}

/** 대화 보기의 공유 설정(preferences.ts `ChatShared`). 모양·사용량처럼 이 기기 사본을 두고 공유 값이 오면 preferencesSync가 놓는다 */
const CHAT_SHARED_KEY = "aaa:chat-shared";
const chatSharedListeners = new Set<() => void>();

function readChatShared(): ChatShared {
  try {
    return sanitizeChatShared(JSON.parse(localStorage.getItem(CHAT_SHARED_KEY) ?? "{}"));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:633");
    return sanitizeChatShared({});
  }
}

let chatShared = readChatShared();

window.addEventListener("storage", (e) => {
  if (e.key !== CHAT_SHARED_KEY) return;
  chatShared = readChatShared();
  chatSharedListeners.forEach((f) => f());
});

export function updateChatShared(patch: Partial<ChatShared>) {
  chatShared = { ...chatShared, ...patch };
  try {
    localStorage.setItem(CHAT_SHARED_KEY, JSON.stringify(chatShared));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:650");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  chatSharedListeners.forEach((f) => f());
}

export const currentChatShared = (): ChatShared => chatShared;

export function useChatShared(): ChatShared {
  return useSyncExternalStore(
    (f) => {
      chatSharedListeners.add(f);
      return () => chatSharedListeners.delete(f);
    },
    () => chatShared,
  );
}

/** 목록의 공유 설정(preferences.ts `SidebarShared`, pane 줄 순서). 대화 공유 설정처럼 이 기기 사본을 두고 공유 값이 오면 preferencesSync가 놓는다 */
const SIDEBAR_SHARED_KEY = "aaa:sidebar-shared";
const sidebarSharedListeners = new Set<() => void>();

function readSidebarShared(): SidebarShared {
  try {
    return sanitizeSidebarShared(JSON.parse(localStorage.getItem(SIDEBAR_SHARED_KEY) ?? "{}"));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:673");
    return sanitizeSidebarShared({});
  }
}

let sidebarShared = readSidebarShared();

window.addEventListener("storage", (e) => {
  if (e.key !== SIDEBAR_SHARED_KEY) return;
  sidebarShared = readSidebarShared();
  sidebarSharedListeners.forEach((f) => f());
});

export function updateSidebarShared(patch: Partial<SidebarShared>) {
  sidebarShared = sanitizeSidebarShared({ ...sidebarShared, ...patch });
  try {
    localStorage.setItem(SIDEBAR_SHARED_KEY, JSON.stringify(sidebarShared));
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "settings.ts:690");
    // 저장이 막혀도 이 화면 동안은 바꾼 대로 둔다
  }
  sidebarSharedListeners.forEach((f) => f());
}

/** 지금 값(훅 밖, 단축키처럼 누를 때 읽는 곳) */
export function currentSidebarShared(): SidebarShared {
  return sidebarShared;
}

export function useSidebarShared(): SidebarShared {
  return useSyncExternalStore(
    (f) => {
      sidebarSharedListeners.add(f);
      return () => sidebarSharedListeners.delete(f);
    },
    () => sidebarShared,
  );
}
