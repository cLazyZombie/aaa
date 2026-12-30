// 파일 화면의 본문(t-3706): 연 파일 하나. 내용은 파일 보기(FileViewer)의 것을 그대로 쓰고 머리와 줄 넘기기만 다르다
import { Check, ChevronDown, Copy, Download, Ellipsis, ExternalLink, FileDiff, FileDigit, GitBranch, Lock, MessageSquare, Send, X } from "lucide-react";
import { Fragment, useCallback, useEffect, useState } from "react";
import { DrawerToggle } from "./drawer";
import { fileTarget, handoffText, parseTarget, splitLine, withLine } from "./filePlace";
import { FileViewer, type ViewerParts } from "./FileViewer";
import { formatBytes } from "./formatBytes.ts";
import type { ThreadView } from "./gen/proto";
import { copyText } from "./herdr/clipboard.ts";
import { useMediaQuery } from "./herdr/useMediaQuery.ts";
import { RowMenu, type RowMenuItem } from "./RowMenu";
import { ago } from "./machineDetail";
import type { Files } from "./useFiles";
import "./Files.css";

export type Receiver = { id: string; label: string; hint?: string; thread: string | null; send: (text: string) => void };

function CopyAddress({ text, label, small = false }: { text: string; label: string; small?: boolean }) {
  const [done, setDone] = useState(false);
  useEffect(() => {
    if (!done) return;
    const timer = setTimeout(() => setDone(false), 1500);
    return () => clearTimeout(timer);
  }, [done]);
  return (
    <button type="button" className={small ? undefined : "btn files-act"} title={done ? "복사됨" : text} aria-label={done ? "복사됨" : `${label} 복사`} data-testid={small ? "files-copy-line" : "files-copy"}
      onClick={() => void copyText(text).then((ok) => ok && setDone(true))}>
      {done ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}<span className="files-act-word">{done ? "복사됨" : small ? label : "주소 복사"}</span>
    </button>
  );
}

export function FilesView({ shown, files, threads, receivers, onGo, onDiff }: {
  shown: boolean; files: Files; threads: ThreadView[]; receivers: Receiver[];
  onGo: (target: string) => void; onDiff: (thread: string, path: string) => void;
}) {
  const narrow = useMediaQuery("(max-width: 768px)");
  const [raw, setRaw] = useState(false);
  const [menu, setMenu] = useState<{ el: HTMLElement; kind: "send" | "more" } | null>(null);
  const close = useCallback(() => setMenu(null), []);
  useEffect(close, [files.current, shown, close]);
  const at = files.current === null ? null : parseTarget(files.current);
  if (at === null || at.path === "") {
    return (
      <section className={`thread-view files-view${shown ? "" : " is-hidden"}`} data-testid="files-view" aria-hidden={!shown}>
        <header className="term-head files-head"><DrawerToggle /><div className="term-title files-title"><span className="files-crumb"><strong>파일</strong></span></div></header>
        <p className="files-empty">{narrow ? "목록에서 파일을 고른다" : "왼쪽에서 파일을 고른다"}</p>
      </section>
    );
  }
  const { place } = at;
  const { path, line } = splitLine(at.path);
  const parts = path.split("/");
  const name = parts.at(-1)!;
  const mark = files.marks.get(path);
  const address = withLine(path, line);
  // diff의 경로는 저장소 기준이다
  const showDiff = () => { if (place.at === "thread") onDiff(place.thread, files.prefix + path); };
  const setLine = (next: number | null) => onGo(fileTarget(place, withLine(path, next)));
  const where = place.at === "main" ? [`${place.repo} main`, files.commit?.slice(0, 7)] : place.at === "project" ? ["project 폴더"] : [threads.find((t) => t.id === place.thread)?.title ?? place.thread];
  const openSend = (el: HTMLElement) => setMenu((m) => (m?.kind === "send" ? null : { el, kind: "send" }));

  const draw = ({ info, shut, lines, modes, url, notes, body, virtual }: ViewerParts) => {
    const facts = [lines === null ? null : `${lines.toLocaleString("ko")}줄`, info ? formatBytes(info.size) : null, ...where, info && info.modified_ms > 0 && place.at !== "main" ? `${ago(info.modified_ms, Date.now())} 고침` : null].filter(Boolean);
    const more: RowMenuItem[] = url === null ? [] : [
      ...(narrow && mark && place.at === "thread" ? [{ id: "diff", label: "diff", icon: FileDiff, run: showDiff }] : []),
      { id: "tab", label: "새 탭에서 열기", icon: ExternalLink, run: () => { window.open(url, "_blank", "noopener"); } },
      { id: "down", label: "내려받기", icon: Download, run: () => { const a = document.createElement("a"); a.href = `${url}?download=1`; a.download = name; a.click(); } },
    ];
    return (
      <section className={`thread-view files-view${shown ? "" : " is-hidden"}`} data-testid="files-view" aria-hidden={!shown}>
        <header className="term-head files-head">
          <DrawerToggle />
          <div className="term-title files-title">
            <span className="files-crumb" title={path}>
              {!narrow && parts.slice(0, -1).map((p, i) => <Fragment key={i}><span>{p}</span><i>/</i></Fragment>)}<strong>{name}</strong>
            </span>
            {mark && <span className={`files-git is-${mark}`}>{mark}</span>}
          </div>
          {!narrow && modes}
          {mark && place.at === "thread" && !narrow && <button type="button" className="btn files-act" data-testid="files-diff" onClick={showDiff}><FileDiff aria-hidden="true" />diff</button>}
          <CopyAddress text={address} label="주소" />
          {receivers.length > 0 && (
            <button type="button" className={`btn files-act${menu?.kind === "send" ? " is-on" : ""}`} aria-label="넘기기" aria-haspopup="menu" aria-expanded={menu?.kind === "send"} data-testid="files-send" onClick={(e) => openSend(e.currentTarget)}>
              <Send aria-hidden="true" /><span className="files-act-word">넘기기</span><ChevronDown className="files-act-word" aria-hidden="true" />
            </button>
          )}
          {more.length > 0 && <button type="button" className="icon-button" aria-label="더 보기" title="더 보기" aria-haspopup="menu" aria-expanded={menu?.kind === "more"} onClick={(e) => { const el = e.currentTarget; setMenu((m) => (m?.kind === "more" ? null : { el, kind: "more" })); }}><Ellipsis aria-hidden="true" /></button>}
          {menu?.kind === "more" && <RowMenu anchor={menu.el} title={name} items={more} onClose={close} />}
          {menu?.kind === "send" && (
            <RowMenu anchor={menu.el} title={`${withLine(name, line)} 넘기기`} header={<p className="files-send-head">{withLine(name, line)}을 입력창에 넣기</p>} onClose={close}
              items={receivers.map((r) => ({ id: r.id, label: r.label, hint: r.hint, icon: r.thread === null ? MessageSquare : GitBranch, run: () => r.send(handoffText(place, address, r.thread)) }))} />
          )}
        </header>
        <div className="files-meta">
          {facts.map((f) => <span key={f}>{f}</span>)}
          {notes.map((n) => <span key={n} className="is-note">{n}</span>)}
          {narrow && modes}
        </div>
        <div className={`files-body${virtual ? " is-virtual" : ""}`}>
          {shut ? <div className="files-shut" data-testid="files-shut">{shut === "binary" ? <FileDigit aria-hidden="true" /> : <Lock aria-hidden="true" />}<strong>{name}</strong><span>{shut === "secret" ? "비밀값 파일이라 내용을 열지 않음" : shut === "outside" ? "고른 폴더 밖을 가리키는 링크" : ["볼 수 없는 파일", info ? formatBytes(info.size) : null].filter(Boolean).join(" · ")}</span></div> : body}
        </div>
        {line !== null && lines !== null && (
          <div className="files-line" role="group" aria-label={`${line}줄`} data-testid="files-line">
            <CopyAddress small text={address} label={`${line}줄 주소`} />
            {receivers.length > 0 && <button type="button" onClick={(e) => openSend(e.currentTarget)}><Send aria-hidden="true" />넘기기</button>}
            <button type="button" aria-label="줄 고르기 끝내기" onClick={() => setLine(null)}><X aria-hidden="true" /></button>
          </div>
        )}
      </section>
    );
  };
  return (
    <FileViewer key={`${files.key}\n${files.rev}`} path={address} source={{ place }} place={{ raw, onRaw: setRaw, onBack: close }} onClose={close}
      onOpen={(next) => { const to = splitLine(next.replace(/^\/+/, "")); onGo(fileTarget(place, withLine(to.path, to.line))); }}
      embed={{ draw, onLine: setLine, wrap: narrow, commit: files.commit, onCommit: files.onCommit }} />
  );
}
