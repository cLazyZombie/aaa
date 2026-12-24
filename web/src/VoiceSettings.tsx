import { useCallback, useEffect, useRef, useState } from "react";
import type { DeviceRole, FrontRequest, VoiceView } from "./gen/proto";
import { call, me } from "./api";
import { copyText } from "./herdr/clipboard";
import { SettingsGroup, SettingsRow, Toggle } from "./herdr/SettingsControls.tsx";
import { voiceGuide } from "./voiceGuide";

const say = (e: unknown) => e instanceof Error ? e.message : String(e);

export function VoiceSettings({ role }: { role: DeviceRole }) {
  const [view, setView] = useState<VoiceView | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [note, setNote] = useState("");
  const copy = useRef<HTMLButtonElement>(null);
  const run = useCallback(async (req: FrontRequest) => {
    const r = await call(req);
    if (r.kind === "voice") setView(r);
  }, []);
  useEffect(() => {
    if (role === "reader") return;
    let live = true;
    me().then(async (m) => {
      const [major, minor] = (m?.front_api ?? "").split(".").map(Number);
      if (major !== 1 || !(minor >= 214)) throw new Error("host 업데이트가 필요하다");
      if (live) await run({ op: "voice" });
    }).catch((e: unknown) => live && setError(say(e)));
    return () => { live = false; };
  }, [role, run]);
  if (role === "reader") return <p className="op-muted">보기 전용 기기</p>;

  const set = async (on: boolean, renew: boolean, done: string) => {
    setBusy(true);
    setError(null);
    setNote("");
    try {
      await run({ op: "voice_set", on, renew });
      setNote(done);
    } catch (e) {
      setError(say(e));
    } finally {
      setBusy(false);
    }
  };
  return <div className="op-page" data-testid="settings-voice">
    {error && <p role="alert" className="op-warn">{error}</p>}
    {!view && !error && <p className="op-muted">읽는 중…</p>}
    {view && <SettingsGroup title="음성 API · host 전체">
      <SettingsRow label={view.on ? "켜짐" : "꺼짐"}>
        <Toggle label="음성 API" checked={view.on} disabled={busy} onChange={(on) => void set(on, false, "")} />
      </SettingsRow>
      {view.on && <>
        <SettingsRow label="주소" stacked><code data-testid="voice-url">{view.url}</code></SettingsRow>
        <SettingsRow label="토큰 파일" stacked><code data-testid="voice-token-file">{view.token_file}</code></SettingsRow>
        <SettingsRow label="마지막으로 온 말"><span>{view.last_ms === null ? "없음" : new Date(view.last_ms).toLocaleString("ko-KR")}</span></SettingsRow>
        <div className="settings-item">
          <button ref={copy} type="button" className="btn btn-primary" onClick={() => void copyText(voiceGuide(view.url, view.token_file), copy.current!).then((ok) => setNote(ok ? "복사됨" : "복사하지 못했다"))}>사용 안내 복사</button>{" "}
          <button type="button" className="btn" disabled={busy} onClick={() => void set(true, true, "새 토큰을 만들었다")}>토큰 다시 만들기</button>{" "}
          <span role="status">{note}</span>
        </div>
      </>}
    </SettingsGroup>}
  </div>;
}
