import { useEffect, useRef, useState } from "react";
import { wsUrl } from "./api";
import type { AgyLoginAction, AgyLoginState, FrontRequest, FrontResponse, Outcome } from "./gen/proto";

const labels: Record<AgyLoginState["state"], string> = {
  starting: "로그인 준비 중…",
  authorize: "",
  finishing: "로그인 확인 중…",
  signed_in: "로그인 완료",
  cancelled: "로그인 취소됨",
  failed: "로그인 실패",
};

function openGoogle(url: string) {
  const google = new URL(url);
  if (google.origin !== "https://accounts.google.com"
    || !["/o/oauth2/auth", "/o/oauth2/v2/auth"].includes(google.pathname)
    || google.searchParams.getAll("redirect_uri").join(" ") !== "https://antigravity.google/oauth-callback") {
    throw new Error("Google 로그인 주소를 확인하지 못했다");
  }
  window.open(google.href, "_blank", "noopener,noreferrer");
}

export function GeminiLogin({ machineId, machineName, onClose }: { machineId: string; machineName: string; onClose: () => void }) {
  const [state, setState] = useState<AgyLoginState>({ state: "starting" });
  const [error, setError] = useState<string | null>(null);
  const [working, setWorking] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const send = useRef<(action: AgyLoginAction) => boolean>(() => false);
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    heading.current?.focus();
    const socket = new WebSocket(wsUrl("/api/v1/agy-login"));
    const pending: AgyLoginAction["kind"][] = [];
    let poll: number | undefined;
    let ended = false;
    const request = (action: AgyLoginAction) => {
      if (socket.readyState !== WebSocket.OPEN || ended) return false;
      window.clearTimeout(poll);
      pending.push(action.kind);
      const body: FrontRequest = action.kind === "start" ? { op: "agy_login", machine: machineId, action } : { op: "agy_login", action };
      socket.send(JSON.stringify(body));
      return true;
    };
    const finish = (result: AgyLoginState) => {
      ended = true;
      window.clearTimeout(poll);
      setWorking(false);
      setState(result);
      socket.close();
    };
    send.current = request;
    socket.onopen = () => request({ kind: "start" });
    socket.onclose = () => {
      if (!ended) finish({ state: "failed", error: "로그인 연결이 끊겼다" });
    };
    socket.onmessage = ({ data }) => {
      const action = pending.shift();
      if (ended) return;
      const result = JSON.parse(data) as Outcome<FrontResponse>;
      if ("err" in result) {
        if (pending.length > 0) return;
        if (action === "submit" && result.err.code === "bad_request") {
          setWorking(false);
          setError(result.err.message);
          poll = window.setTimeout(() => request({ kind: "status" }), 2000);
        } else {
          finish({ state: "failed", error: result.err.message });
        }
        return;
      }
      if (result.ok.kind !== "agy_login") {
        finish({ state: "failed", error: "로그인 응답을 읽지 못했다" });
        return;
      }
      const login = result.ok.login;
      if (login.state === "signed_in" || login.state === "cancelled" || login.state === "failed") {
        finish(login);
        return;
      }
      if (pending.length > 0) return;
      setState(login);
      poll = window.setTimeout(() => request({ kind: "status" }), login.state === "authorize" ? 2000 : 250);
    };
    return () => {
      ended = true;
      window.clearTimeout(poll);
      socket.close();
    };
  }, [machineId]);

  const done = state.state === "signed_in" || state.state === "cancelled" || state.state === "failed";
  const tone = state.state === "signed_in" ? "ok" : state.state === "failed" ? "bad" : "";
  const cancel = <button type="button" className="btn" disabled={cancelling} onClick={() => {
    if (!send.current({ kind: "cancel" })) onClose();
    else { setWorking(true); setCancelling(true); }
  }}>취소</button>;
  return <section className={`acct-login acct-gemini-login is-${tone}`} data-testid="gemini-login" data-state={state.state} aria-labelledby="gemini-login-heading">
    <h3 id="gemini-login-heading" ref={heading} tabIndex={-1}>{machineName} · 다시 로그인</h3>
    {state.state !== "authorize" && <p role="status">{labels[state.state]}</p>}
    {state.state === "failed" && <p className="op-warn" role="alert">{state.error}</p>}
    {!done && error && <p className="op-warn" role="alert">{error}</p>}
    {state.state === "authorize" && <form className="acct-rename" onSubmit={event => {
      event.preventDefault();
      const input = event.currentTarget.elements.namedItem("code") as HTMLInputElement;
      if (!working && send.current({ kind: "submit", code: input.value.trim() })) {
        input.value = "";
        setError(null);
        setWorking(true);
      }
    }}>
      <div className="op-buttons">
        <button className="btn" type="button" disabled={working} onClick={() => {
          try { openGoogle(state.url); } catch { setError("Google 로그인 주소를 확인하지 못했다"); }
        }}>Google 로그인 열기</button>
      </div>
      <label className="op-field"><span>일회용 코드</span><input name="code" type="password" autoComplete="off"
        autoCapitalize="none" spellCheck={false} minLength={8} maxLength={1024} required disabled={working} /></label>
      <div className="op-buttons">
        <button type="submit" className="btn btn-primary" disabled={working}>코드 보내기</button>
        {cancel}
      </div>
    </form>}
    {state.state !== "authorize" && <div className="op-buttons">
      {done ? <button type="button" className="btn" onClick={onClose}>닫기</button> : cancel}
    </div>}
  </section>;
}
