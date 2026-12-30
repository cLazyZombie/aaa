// 파일 화면의 상태(t-3706): 고른 자리, 펼친 폴더, 읽은 폴더, 바뀐 파일. 펼친 폴더만 읽는다
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ApiError, call } from "./api";
import { logIgnoredFailure } from "./errorDiagnostic.ts";
import { fileTarget, parentDirs, parseTarget, placeKey, splitLine } from "./filePlace";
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
  const inFlight = useRef(new Set<string>());
  const load = useCallback((place: FilePlace, scope: string, dir: string, ignored: boolean) => {
    const id = scope + dir;
    if (inFlight.current.has(id)) return;
    inFlight.current.add(id);
    const put = (next: Partial<Folder>) => setFolders((old) => new Map(old).set(id, { listing: null, error: null, loading: false, ...old.get(id), ...next }));
    put({ loading: true });
    call({ op: "files_dir", place, path: dir, ignored })
      .then((r) => { if (r.kind === "files_dir") put({ listing: r.listing, error: null, loading: false }); })
      .catch((e: unknown) => put({ error: errorText(e), loading: false }))
      .finally(() => inFlight.current.delete(id));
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
  const { marks, touched } = useMemo(() => {
    const marks = new Map<string, Mark>(), touched = new Set<string>();
    if (changes.status === "ready") for (const f of changes.files) {
      marks.set(f.path, markOf(f));
      for (const d of parentDirs(f.path)) touched.add(d);
    }
    return { marks, touched };
  }, [changes]);

  /** 읽은 폴더를 모두 버리지 않고 다시 읽는다(보던 트리는 답이 올 때까지 그대로) */
  const reload = useCallback(() => {
    setRev((n) => n + 1);
    if (place === null) return;
    setFolders((old) => new Map([...old].filter(([id]) => id.startsWith(scope))));
    for (const id of folders.keys()) if (id.startsWith(scope)) load(place, scope, id.slice(scope.length), ignored);
  }, [place, scope, folders, load, ignored]);
  const loading = [...folders].some(([id, f]) => id.startsWith(scope) && f.loading);
  const root = folder("")?.listing;
  return {
    repos, project, error, current, place, file, key, opened, toggle, closeAll, folder, chain, ignored, setIgnored, changes, marks, touched, reload, loading, rev,
    commit: root?.commit ?? null, committedMs: root?.committed_ms ?? null,
  };
}
export type Files = ReturnType<typeof useFiles>;
