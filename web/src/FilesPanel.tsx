// 파일 화면의 사이드바 칸(t-3706): 어디의 파일인지 고르는 단추, 이름 찾기, 트리
import { Check, ChevronDown, ChevronRight, ChevronsDownUp, Eye, EyeOff, Folder, FolderGit2, FolderOpen, GitBranch, Layers, Link2, Lock, RefreshCw, Search, X } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import { ApiError, call } from "./api";
import { buildDiffTree, visibleRows } from "./diffTree";
import { fileTarget, insidePlace, placeKey } from "./filePlace";
import type { BrowseEntry, FilePlace, ThreadView } from "./gen/proto";
import { FileGlyph } from "./herdr/FileGlyph";
import { ago } from "./machineDetail";
import { isMacPlatform } from "./herdr/shortcuts.ts";
import { markOf, type Files, type Mark } from "./useFiles";
import "./herdr/menu.css";
import "./Files.css";

const PlaceIcon = ({ at }: { at: FilePlace["at"] }) => (at === "main" ? <FolderGit2 aria-hidden="true" /> : at === "thread" ? <GitBranch aria-hidden="true" /> : <Layers aria-hidden="true" />);
const repoOf = (t: ThreadView) => t.repo?.split(/[/\\]/).filter(Boolean).pop() ?? null;
const threadHint = (t: ThreadView) => [t.id, repoOf(t), t.machine].filter(Boolean).join(" · ");

function describe(files: Files, threads: ThreadView[]): { name: string; hint: string } {
  const p = files.place;
  if (p === null) return { name: "파일", hint: "" };
  if (p.at === "project") return { name: files.project || "project", hint: "project 폴더" };
  if (p.at === "main") {
    const machine = files.repos?.find((r) => r.repo === p.repo)?.machine;
    return { name: p.repo, hint: ["main", files.committedMs ? ago(files.committedMs, Date.now()) : null, machine].filter(Boolean).join(" · ") };
  }
  const t = threads.find((t) => t.id === p.thread);
  return t ? { name: t.title, hint: threadHint(t) } : { name: p.thread, hint: "thread" };
}

function PlaceMenu({ anchor, files, threads, onPick, onClose }: { anchor: HTMLElement; files: Files; threads: ThreadView[]; onPick: (p: FilePlace) => void; onClose: () => void }) {
  const [query, setQuery] = useState("");
  const box = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState<CSSProperties>({ opacity: 0 });
  useLayoutEffect(() => {
    const r = anchor.getBoundingClientRect();
    const width = Math.min(Math.max(r.width, 340), innerWidth - 16);
    setAt({ top: r.bottom + 4, left: Math.min(r.left, innerWidth - width - 8), width, maxHeight: innerHeight - r.bottom - 12 });
  }, [anchor]);
  useEffect(() => {
    const outside = (e: PointerEvent) => { if (!box.current?.contains(e.target as Node) && !anchor.contains(e.target as Node)) onClose(); };
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("resize", onClose);
    return () => { document.removeEventListener("pointerdown", outside, true); window.removeEventListener("resize", onClose); };
  }, [anchor, onClose]);
  const q = query.trim().toLowerCase();
  const groups: { title: string; items: { place: FilePlace; name: string; hint: string }[] }[] = [
    { title: "저장소 main", items: (files.repos ?? []).map((r) => ({ place: { at: "main", repo: r.repo }, name: r.repo, hint: r.machine })) },
    { title: "열린 thread", items: threads.map((t) => ({ place: { at: "thread", thread: t.id }, name: t.title, hint: threadHint(t) })) },
    { title: "project 폴더", items: files.project ? [{ place: { at: "project" }, name: files.project, hint: "project 폴더" }] : [] },
  ];
  const shown = groups.map((g) => ({ ...g, items: g.items.filter((i) => `${i.name} ${i.hint}`.toLowerCase().includes(q)) })).filter((g) => g.items.length > 0);
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); onClose(); anchor.focus(); return; }
    const items = [...(box.current?.querySelectorAll<HTMLElement>("[role=menuitemradio]") ?? [])];
    const step = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
    if (step === 0) { if (e.key === "Enter" && e.target instanceof HTMLInputElement) items[0]?.click(); return; }
    e.preventDefault();
    items[(items.indexOf(document.activeElement as HTMLElement) + step + items.length) % items.length]?.focus();
  };
  return createPortal(
    <div ref={box} className="menu files-places" style={at} onKeyDown={onKey} data-testid="files-places">
      <label className="files-search"><Search aria-hidden="true" /><input autoFocus value={query} placeholder="저장소, thread 찾기" aria-label="저장소, thread 찾기" onChange={(e) => setQuery(e.target.value)} /></label>
      <div className="files-places-list" role="menu" aria-label="어디의 파일">
        {shown.map((g) => (
          <div key={g.title} role="group" aria-label={g.title}>
            <p>{g.title}</p>
            {g.items.map((i) => {
              const on = placeKey(i.place) === files.key;
              return (
                <button key={placeKey(i.place)} type="button" role="menuitemradio" aria-checked={on} className="menu-item files-place" onClick={() => onPick(i.place)}>
                  <PlaceIcon at={i.place.at} /><span className="menu-item-main">{i.name}<small>{i.hint}</small></span>{on && <Check aria-hidden="true" />}
                </button>
              );
            })}
          </div>
        ))}
        {shown.length === 0 && <p>없음</p>}
      </div>
    </div>,
    document.body,
  );
}

type RowProps = { path: string; name: ReactNode; depth: number; icon: ReactNode; open?: boolean; selected?: boolean; entry?: BrowseEntry; mark?: Mark | null; dot?: boolean; hint?: string; onClick: () => void };
function Row({ path, name, depth, icon, open, selected, entry, mark, dot, hint, onClick }: RowProps) {
  return (
    <button type="button" role="treeitem" aria-level={depth + 1} aria-expanded={open} aria-selected={selected ?? false} tabIndex={-1} title={path} data-path={path}
      className={`files-row${selected ? " is-selected" : ""}${entry?.ignored ? " is-ignored" : ""}`} style={{ "--d": depth } as CSSProperties} onClick={onClick}>
      <span className="files-chev" aria-hidden="true">{open === undefined ? null : open ? <ChevronDown /> : <ChevronRight />}</span>
      <span className="files-ico" aria-hidden="true">{icon}</span>
      <span className={`files-name${mark ? ` is-${mark}` : ""}`}>{name}</span>
      {entry?.secret && <span className="files-tag" title="비밀값 파일"><Lock aria-label="비밀값 파일" /></span>}
      {entry?.outside && <span className="files-tag">폴더 밖 링크</span>}
      {hint && <span className="files-hint">{hint}</span>}
      {mark ? <span className={`files-git is-${mark}`}>{mark}</span> : dot ? <span className="files-dot" aria-label="바뀐 파일 있음" /> : null}
    </button>
  );
}

function Tree({ files, dir, depth, onOpen }: { files: Files; dir: string; depth: number; onOpen: (path: string) => void }) {
  const f = files.folder(dir);
  if (!f?.listing) return <p className={`files-state${f?.error ? " is-error" : ""}`} style={{ "--d": depth } as CSSProperties} role={f?.error ? "alert" : "status"}>{f?.error ?? "불러오는 중"}</p>;
  if (f.listing.entries.length === 0) return <p className="files-state" style={{ "--d": depth } as CSSProperties}>비어 있음</p>;
  return (
    <>
      {f.listing.entries.map((e) => {
        const path = dir ? `${dir}/${e.name}` : e.name;
        if (!e.dir) return <Row key={path} path={path} name={e.name} depth={depth} entry={e} icon={e.outside ? <Link2 /> : <FileGlyph name={e.name} />} selected={files.file === path} mark={files.marks.get(path)} onClick={() => onOpen(path)} />;
        const open = files.opened.has(path);
        const end = open ? files.chain(path) : path;
        return (
          <div key={path} role="none">
            <Row path={end} name={dir ? end.slice(dir.length + 1) : end} depth={depth} entry={e} open={open} icon={open ? <FolderOpen /> : <Folder />} dot={files.touched.has(path)} onClick={() => files.toggle(path)} />
            {open && <Tree files={files} dir={end} depth={depth + 1} onOpen={onOpen} />}
          </div>
        );
      })}
      {f.listing.truncated && <p className="files-state" style={{ "--d": depth } as CSSProperties}>처음 {f.listing.entries.length.toLocaleString("ko")}개만 보임</p>}
    </>
  );
}

function ChangedTree({ files, onOpen, onDeleted }: { files: Files; onOpen: (path: string) => void; onDeleted: (path: string) => void }) {
  const [closed, setClosed] = useState<Record<string, boolean>>({});
  const c = files.changes;
  if (c.status === "failed") return <p className="files-state is-error" role="alert">{c.message}</p>;
  if (c.status === "loading") return <p className="files-state" role="status">불러오는 중</p>;
  if (c.status === "none" || c.files.length === 0) return <p className="files-state">바뀐 파일 없음</p>;
  const marks = new Map(c.files.map((f) => [f.path, markOf(f)]));
  return visibleRows(buildDiffTree(c.files), closed, true).map(({ node, depth }) => {
    if (node.kind === "directory") {
      const open = closed[node.path] ?? true;
      return <Row key={`d:${node.path}`} path={node.path} name={node.name} depth={depth} open={open} icon={open ? <FolderOpen /> : <Folder />} onClick={() => setClosed({ ...closed, [node.path]: !open })} />;
    }
    const mark = marks.get(node.path) ?? "M";
    // 지웠거나 고른 폴더 밖의 파일은 여기서 열 수 없다: diff로 연다
    const inside = mark === "D" ? null : insidePlace(node.path, files.prefix);
    return <Row key={node.path} path={node.path} name={node.name} depth={depth} icon={<FileGlyph name={node.name} />} selected={files.file === inside} mark={mark} onClick={() => (inside === null ? onDeleted(node.path) : onOpen(inside))} />;
  });
}

type Found = { query: string; paths: string[]; truncated: boolean; error: string | null };
function useFind(files: Files, query: string): Found | null {
  const [found, setFound] = useState<Found | null>(null);
  const place = files.place;
  useEffect(() => {
    if (query === "" || place === null) { setFound(null); return; }
    let live = true;
    // 치는 동안의 글마다 저장소 전체 이름을 읽지 않는다
    const timer = setTimeout(() => {
      call({ op: "files_find", place, query }).then(
        (r) => { if (live && r.kind === "files_found") setFound({ query, paths: r.paths, truncated: r.truncated, error: null }); },
        (e: unknown) => { if (live) setFound({ query, paths: [], truncated: false, error: e instanceof ApiError ? e.message : String(e) }); },
      );
    }, 120);
    return () => { live = false; clearTimeout(timer); };
  }, [query, files.key, files.rev, files.commit]); // eslint-disable-line react-hooks/exhaustive-deps
  return found;
}

export function FilesPanel({ files, threads, visible, onGo, onDeleted }: {
  files: Files; threads: ThreadView[]; visible: boolean;
  /** 주소(`filePlace.ts`)를 연다. 자리만 고르면 파일이 없다 */
  onGo: (target: string, file: boolean) => void;
  /** 지운 파일과 고른 폴더 밖의 바뀐 파일은 thread diff로 연다 */
  onDeleted: (thread: string, path: string) => void;
}) {
  const [menu, setMenu] = useState<HTMLElement | null>(null);
  const close = useMemo(() => () => setMenu(null), []);
  const [query, setQuery] = useState("");
  const q = query.trim();
  const [only, setOnly] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const tree = useRef<HTMLDivElement>(null);
  const found = useFind(files, q);
  const at = describe(files, threads);
  const place = files.place;
  const changed = files.changes.status === "ready" ? files.changes.files.length : null;
  const isThread = place?.at === "thread";
  const open = (path: string) => { if (place) onGo(fileTarget(place, path), true); };
  useEffect(() => { setQuery(""); }, [files.key]);
  // ⌘P(그 밖은 Ctrl+P): 이 칸이 보일 때만 이름 찾기로 간다
  const mac = isMacPlatform();
  useEffect(() => {
    if (!visible) return;
    const onKey = (e: globalThis.KeyboardEvent) => {
      if (e.key.toLowerCase() !== "p" || e.shiftKey || e.altKey || !(mac ? e.metaKey && !e.ctrlKey : e.ctrlKey && !e.metaKey)) return;
      if (e.target instanceof Element && e.target.closest(".xterm")) return;
      e.preventDefault();
      input.current?.focus();
      input.current?.select();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [visible, mac]);
  // 연 파일의 줄이 보이게 굴린다(그 줄이 처음 그려질 때 한 번)
  const shownFor = useRef("");
  useEffect(() => {
    const id = `${files.key}/${files.file}`;
    if (!visible || !files.file || shownFor.current === id) return;
    const row = tree.current?.querySelector(".files-row.is-selected");
    if (!row) return;
    shownFor.current = id;
    row.scrollIntoView({ block: "nearest" });
  });
  const onTreeKey = (e: KeyboardEvent<HTMLDivElement>) => {
    const rows = [...(tree.current?.querySelectorAll<HTMLElement>(".files-row") ?? [])];
    const i = rows.indexOf(document.activeElement as HTMLElement);
    const row = rows[i];
    const to = e.key === "ArrowDown" ? rows[i + 1] ?? rows[i] : e.key === "ArrowUp" ? rows[Math.max(0, i - 1)] : e.key === "Home" ? rows[0] : e.key === "End" ? rows.at(-1) : null;
    if (to) { e.preventDefault(); to.focus(); return; }
    if (!row) return;
    const expanded = row.getAttribute("aria-expanded");
    if (e.key === "ArrowRight" && expanded === "false") row.click();
    else if (e.key === "ArrowRight" && expanded === "true") rows[i + 1]?.focus();
    else if (e.key === "ArrowLeft" && expanded === "true") row.click();
    else if (e.key === "ArrowLeft") rows.slice(0, i).reverse().find((r) => Number(r.ariaLevel) < Number(row.ariaLevel))?.focus();
    else return;
    e.preventDefault();
  };
  return (
    <section className="files-panel" aria-label="파일" data-testid="files-panel">
      <button type="button" className={`files-from${menu ? " is-open" : ""}`} aria-haspopup="menu" aria-expanded={menu !== null} data-testid="files-from" onClick={(e) => { const el = e.currentTarget; setMenu((m) => (m ? null : el)); }}>
        <PlaceIcon at={place?.at ?? "main"} /><span><strong>{at.name}</strong><small>{at.hint}</small></span><ChevronDown aria-hidden="true" />
      </button>
      {menu && <PlaceMenu anchor={menu} files={files} threads={threads} onClose={close} onPick={(p) => { close(); onGo(fileTarget(p), false); }} />}
      <label className="files-search">
        <Search aria-hidden="true" />
        <input ref={input} value={query} placeholder="파일 이름 찾기" aria-label="파일 이름 찾기" data-testid="files-find" onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape" && query) { e.preventDefault(); e.stopPropagation(); setQuery(""); }
            else if (e.key === "Enter" && !e.nativeEvent.isComposing && found?.query === q && found.paths[0]) open(found.paths[0]);
            else if (e.key === "ArrowDown") { e.preventDefault(); tree.current?.querySelector<HTMLElement>(".files-row")?.focus(); }
          }} />
        {query ? <button type="button" className="icon-button files-mini" aria-label="지우기" onClick={() => { setQuery(""); input.current?.focus(); }}><X aria-hidden="true" /></button> : <kbd aria-hidden="true">{mac ? "⌘P" : "Ctrl+P"}</kbd>}
      </label>
      {q === "" && (
        <div className="files-tools">
          {isThread && (
            <div className="files-tabs" role="group" aria-label="파일 고르기">
              <button type="button" aria-pressed={!only} onClick={() => setOnly(false)}>모두</button>
              <button type="button" aria-pressed={only} data-testid="files-changed" onClick={() => setOnly(true)}>바뀐 것{changed === null ? "" : ` ${changed}`}</button>
            </div>
          )}
          <span className="files-gap" />
          <button type="button" className="icon-button files-mini" title="모두 접기" aria-label="모두 접기" onClick={files.closeAll}><ChevronsDownUp aria-hidden="true" /></button>
          {place?.at !== "main" && (
            <button type="button" className={`icon-button files-mini${files.ignored ? " is-on" : ""}`} aria-pressed={files.ignored} title="무시된 파일 보기" aria-label="무시된 파일 보기" data-testid="files-ignored" onClick={() => files.setIgnored(!files.ignored)}>
              {files.ignored ? <Eye aria-hidden="true" /> : <EyeOff aria-hidden="true" />}
            </button>
          )}
          <button type="button" className="icon-button files-mini" title="새로 읽기" aria-label="새로 읽기" data-testid="files-reload" onClick={files.reload}><RefreshCw className={files.loading ? "is-spinning" : undefined} aria-hidden="true" /></button>
        </div>
      )}
      {files.error && <p className="banner err" role="alert">{files.error}</p>}
      <div ref={tree} className="files-tree" role="tree" aria-label="파일" tabIndex={0} onKeyDown={onTreeKey}
        onFocus={(e) => { if (e.target === e.currentTarget) (e.currentTarget.querySelector<HTMLElement>(".files-row.is-selected") ?? e.currentTarget.querySelector<HTMLElement>(".files-row"))?.focus({ preventScroll: true }); }}>
        {q !== "" ? (
          found === null || (found.query !== q && found.paths.length === 0) ? <p className="files-state" role="status">찾는 중</p>
            : found.error ? <p className="files-state is-error" role="alert">{found.error}</p>
              : found.paths.length === 0 ? <p className="files-state">맞는 파일 없음</p>
                : <>
                  {found.paths.map((path) => {
                    const cut = path.lastIndexOf("/");
                    return <Row key={path} path={path} name={path.slice(cut + 1)} hint={path.slice(0, Math.max(0, cut))} depth={0} icon={<FileGlyph name={path} />} selected={files.file === path} mark={files.marks.get(path)} onClick={() => open(path)} />;
                  })}
                  {found.truncated && <p className="files-state">처음 {found.paths.length}개만 보임</p>}
                </>
        ) : place === null ? null
          : only && isThread ? <ChangedTree files={files} onOpen={open} onDeleted={(path) => place.at === "thread" && onDeleted(place.thread, path)} />
            : <Tree files={files} dir="" depth={0} onOpen={open} />}
      </div>
    </section>
  );
}
