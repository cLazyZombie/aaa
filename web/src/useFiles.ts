// 파일 화면의 상태(t-3706): 고른 자리, 펼친 폴더, 읽은 폴더, 바뀐 파일. 펼친 폴더만 읽는다
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ApiError, call } from "./api";
import { logIgnoredFailure } from "./errorDiagnostic.ts";
import { fileTarget, insidePlace, parentDirs, parseTarget, placeKey, splitLine } from "./filePlace";
import type { BrowseListing, BrowseRepo, DiffFile, FilePlace } from "./gen/proto";

const LAST = "aaa:files-last";
const OPEN = "aaa:files-open";
/** 기억하는 자리 수 */
const PLACES = 20;

export type Folder = { listing: BrowseListing | null; error: string | null; loading: boolean };
export type Changes = { status: "none" } | { status: "loading" } | { status: "ready"; files: DiffFile[] } | { status: "failed"; message: string };
export type Mark = "M" | "A" | "U" | "D";

export const markOf = (f: DiffFile): Mark => (f.status === "added" ? "A" : f.status === "untracked" ? "U" : f.status === "deleted" ? "D" : "M");
const errorText = (e: unknown) => (e instanceof ApiError ? e.message : String(e));

function stored<T>(key: string, fallback: T): T {
  try {
    return (JSON.parse(localStorage.getItem(key) ?? "null") as T | null) ?? fallback;
  } catch (ignoredError) { logIgnoredFailure(ignoredError, "useFiles.ts:stored"); return fallback; }
}
function store(key: string, value: unknown): void {
  try { localStorage.setItem(key, JSON.stringify(value)); } catch (ignoredError) { logIgnoredFailure(ignoredError, "useFiles.ts:store"); }
}

export function useFiles({ up, wanted, target }: { up: boolean; wanted: boolean; /** 주소가 고른 것(다른 화면이면 null) */ target: string | null }) {
  const [asked, setAsked] = useState(false);
  useEffect(() => { if (wanted) setAsked(true); }, [wanted]);
  const on = up && asked;
  const [repos, setRepos] = useState<BrowseRepo[] | null>(null);
  const [project, setProject] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [rev, setRev] = useState(0);
  useEffect(() => {
    if (!on) return;
    let live = true;
    call({ op: "files_places" }).then(
      (r) => { if (live && r.kind === "files_places") { setRepos(r.repos); setProject(r.project); setError(null); } },
      (e: unknown) => { if (live) setError(errorText(e)); },
    );
    return () => { live = false; };
  }, [on, rev]);

  // 마지막에 본 것. 처음에는 첫 저장소의 main이다
  const [last, setLast] = useState<string | null>(() => stored<string | null>(LAST, null));
  useEffect(() => {
    if (target === null || parseTarget(target) === null) return;
    setLast(target);
    store(LAST, target);
  }, [target]);
  const first = repos?.[0] ? fileTarget({ at: "main", repo: repos[0].repo }) : repos ? "project" : null;
  const current = (target !== null && parseTarget(target) ? target : null) ?? (last !== null && parseTarget(last) ? last : null) ?? first;
  const at = useMemo(() => (current === null ? null : parseTarget(current)), [current]);
  const place = at?.place ?? null;
  const key = place ? placeKey(place) : "";
  const file = at ? splitLine(at.path).path : "";

  const [open, setOpen] = useState<Record<string, string[]>>(() => stored(OPEN, {}));
  const opened = useMemo(() => new Set(open[key] ?? []), [open, key]);
  const change = useCallback((place: string, edit: (dirs: Set<string>) => void) => {
    setOpen((old) => {
      const dirs = new Set(old[place] ?? []);
      edit(dirs);
      const { [place]: _, ...rest } = old;
      const next: Record<string, string[]> = Object.fromEntries([...Object.entries(rest), [place, [...dirs]] as [string, string[]]].slice(-PLACES));
      store(OPEN, next);
      return next;
    });
  }, []);
  const toggle = (dir: string) => change(key, (dirs) => { if (!dirs.delete(dir)) dirs.add(dir); });
  const closeAll = () => change(key, (dirs) => dirs.clear());
  // 연 파일이 보이게 그 위 폴더를 펼친다. 사람이 다시 접으면 접힌 대로 둔다
  useEffect(() => {
    if (key && file) change(key, (dirs) => { for (const d of parentDirs(file)) dirs.add(d); });
  }, [key, file, change]);

  const [ignored, setIgnored] = useState(false);
  const [folders, setFolders] = useState<Map<string, Folder>>(() => new Map());
  const scope = `${key}\n${ignored ? 1 : 0}\n`;
  // 폴더마다 마지막 요청만 받는다. `again`이면 가는 중인 요청을 버리고 새로 묻는다
  const inFlight = useRef(new Map<string, number>());
  const asks = useRef(0);
  const load = useCallback((place: FilePlace, scope: string, dir: string, ignored: boolean, again = false) => {
    const id = scope + dir;
    if (inFlight.current.has(id) && !again) return;
    const ask = ++asks.current;
    inFlight.current.set(id, ask);
    const mine = () => inFlight.current.get(id) === ask;
    const put = (next: Partial<Folder>) => setFolders((old) => new Map(old).set(id, { listing: null, error: null, loading: false, ...old.get(id), ...next }));
    put({ loading: true });
    call({ op: "files_dir", place, path: dir, ignored })
      .then((r) => {
        if (r.kind !== "files_dir" || !mine()) return;
        put({ listing: r.listing, error: null, loading: false });
        if (dir !== "" && r.listing.commit) sawRef.current(r.listing.commit);
      })
      .catch((e: unknown) => { if (mine()) put({ error: errorText(e), loading: false }); })
      .finally(() => { if (mine()) inFlight.current.delete(id); });
  }, []);
  const folder = (dir: string): Folder | undefined => folders.get(scope + dir);
  /** 폴더 하나만 든 폴더는 한 줄로 잇는다: 이어지는 마지막 폴더까지 */
  const chain = (dir: string): string => {
    let at = dir;
    for (;;) {
      const only = folder(at)?.listing?.entries;
      if (only?.length !== 1 || !only[0]!.dir) return at;
      at = `${at}/${only[0]!.name}`;
    }
  };
  // main의 트리와 본문은 맨 위 폴더가 읽은 commit과 같은 판이어야 한다. origin은 맨 위 폴더를 읽을 때와 다른 작업이 받을 때 움직인다
  const root = folder("");
  const commit = root?.listing?.commit ?? null;
  // 맨 위 폴더가 새 판이면 다른 판으로 읽은 폴더를 다시 읽는다(본문은 FileViewer가 commit을 견준다)
  useEffect(() => {
    if (commit === null || place === null) return;
    for (const [id, f] of folders) {
      const dir = id.slice(scope.length);
      if (id.startsWith(scope) && dir !== "" && (f.loading || f.listing?.commit !== commit)) load(place, scope, dir, ignored, true);
    }
  }, [scope, commit]); // eslint-disable-line react-hooks/exhaustive-deps
  // 폴더나 파일이 다른 판으로 읽혔으면 맨 위 폴더부터 다시 읽는다. 같은 판으로는 한 번만 한다
  const chased = useRef("");
  const sawCommit = (seen: string) => {
    if (place === null || commit === null || root?.loading || seen === commit || chased.current === scope + seen) return;
    chased.current = scope + seen;
    load(place, scope, "", ignored);
  };
  const sawRef = useRef(sawCommit);
  useLayoutEffect(() => { sawRef.current = sawCommit; });
  const onCommit = useCallback((seen: string) => sawRef.current(seen), []);
  // 끊긴 동안 읽지 못한 폴더는 다시 이어지면 새로 읽는다
  useEffect(() => {
    if (on) setFolders((old) => ([...old.values()].some((f) => f.error !== null) ? new Map([...old].filter(([, f]) => f.error === null)) : old));
  }, [on]);
  // 보이는 폴더 가운데 아직 읽지 않은 것을 읽는다
  useEffect(() => {
    if (!on || place === null) return;
    const need = (dir: string) => { if (folder(dir) === undefined) load(place, scope, dir, ignored); };
    need("");
    const visit = (dir: string) => {
      for (const e of folder(dir)?.listing?.entries ?? []) {
        const path = dir ? `${dir}/${e.name}` : e.name;
        if (!e.dir || !opened.has(path)) continue;
        need(path);
        const end = chain(path);
        need(end);
        visit(end);
      }
    };
    visit("");
  }); // 읽은 것이 있으면 하는 일이 없다

  const [changes, setChanges] = useState<Changes>({ status: "none" });
  const thread = place?.at === "thread" ? place.thread : null;
  useEffect(() => {
    if (!on || thread === null) { setChanges({ status: "none" }); return; }
    let live = true;
    setChanges((old) => (old.status === "ready" ? old : { status: "loading" }));
    call({ op: "thread_diff", thread, query: { scope: "branch" } }).then(
      (r) => {
        if (!live || r.kind !== "thread_diff") return;
        setChanges(r.diff.files ? { status: "ready", files: r.diff.files } : { status: "failed", message: "바뀐 파일이 너무 많다" });
      },
      // git 저장소에서 일하지 않는 thread에는 바뀐 파일이 없다
      (e: unknown) => { if (live) setChanges(e instanceof ApiError && e.body.code === "not_found" ? { status: "none" } : { status: "failed", message: errorText(e) }); },
    );
    return () => { live = false; };
  }, [on, thread, rev]);
  useEffect(() => { setChanges({ status: thread === null ? "none" : "loading" }); }, [thread]);
  // thread가 저장소의 아래 폴더에서 일하면 diff의 경로(저장소 기준)와 트리의 경로(그 폴더 기준)가 다르다
  const prefix = root?.listing?.prefix ?? "";
  const { marks, touched } = useMemo(() => {
    const marks = new Map<string, Mark>(), touched = new Set<string>();
    if (changes.status === "ready") for (const f of changes.files) {
      const path = insidePlace(f.path, prefix);
      if (path === null) continue;
      marks.set(path, markOf(f));
      for (const d of parentDirs(path)) touched.add(d);
    }
    return { marks, touched };
  }, [changes, prefix]);

  /** 읽은 폴더를 모두 버리지 않고 다시 읽는다(보던 트리는 답이 올 때까지 그대로) */
  const reload = useCallback(() => {
    setRev((n) => n + 1);
    if (place === null) return;
    setFolders((old) => new Map([...old].filter(([id]) => id.startsWith(scope))));
    for (const id of folders.keys()) if (id.startsWith(scope)) load(place, scope, id.slice(scope.length), ignored);
  }, [place, scope, folders, load, ignored]);
  const loading = [...folders].some(([id, f]) => id.startsWith(scope) && f.loading);
  return {
    repos, project, error, current, place, file, key, opened, toggle, closeAll, folder, chain, ignored, setIgnored, changes, marks, touched, reload, loading, rev,
    prefix, onCommit, commit, committedMs: root?.listing?.committed_ms ?? null,
  };
}
export type Files = ReturnType<typeof useFiles>;
