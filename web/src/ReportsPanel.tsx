import { RepoFilter, useRepoFilter } from "./RepoFilter";
import { reportRepoChoices, filterReports } from "./reportRepos";
import { ListId } from "./ListId";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { RefreshCw, Trash2 } from "lucide-react";
import type { DeviceRole, FrontResponse, LibraryReport } from "./gen/proto";
import { call } from "./api";
import { runBatches, type ActionProgress } from "./bulkAction";
import { useAsyncAction } from "./useAsyncAction";
import { ConfirmDialog } from "./ConfirmDialog";
import { UploadReportDialog, useAdmin } from "./AdminPages";
import { ReportLink } from "./LibraryLink";
import { formatBytes } from "./formatBytes";

function storageSize(bytes: number): string {
  return bytes >= 1024 ** 3 ? `${Math.round(bytes / 1024 ** 3 * 10) / 10} GB` : formatBytes(bytes);
}

/**
 * 보고서를 새 창으로 연다. 사용자 동작에서 먼저 창을 연다(휴대폰 popup 차단). 만료·폐기돼도 pairing 권한으로 열린다.
 * 창이 막히면 던진다.
 */
export async function openReportWindow(r: { project: string; name: string }): Promise<void> {
  const windowRef = window.open("about:blank", "_blank");
  if (windowRef) windowRef.opener = null;
  try {
    const v = await call({ op: "library_open", project: r.project, name: r.name });
    if (v.kind === "library" && windowRef) windowRef.location.href = v.base;
    else {
      windowRef?.close();
      throw new Error("보고서를 열 창이 차단됐다. 브라우저의 팝업을 허용한다");
    }
  } catch (e) {
    windowRef?.close();
    throw e;
  }
}

/** 보고서를 낸 thread 번호(사용자 요청 10-20 「보고서에 항상 스레드 번호」): 이름 왼쪽. 근원을 모르는 보고서는 그리지 않는다 */
export function ReportThread({ id }: { id: string | undefined }) {
  return id ? <span className="report-tag report-thread" data-testid="report-thread">{id}</span> : null;
}

/** 목록 줄의 번호 표지. thread 사본처럼 보이는 이름이 곧 번호면 번호가 두 번 보이지 않게 뺀다 */
const rowThread = (r: LibraryReport) => r.from_thread === r.name && !r.title ? undefined : r.from_thread;

type Tab = "mine" | "work" | "archive";

const keyOf = (r: { project: string; name: string }) => `${r.project}/${r.name}`;
const when = (ms: number) => new Date(ms).toLocaleString("ko-KR");

/**
 * 목록·크기·링크 상태는 host 정본이다. 파일 경로나 등록 원본 경로를 웹에 싣지 않는다. 「열기」는 본문에서(`onView`), 「새 창」은 따로.
 * 「내 보고서」는 완료·사용자 확인이 필요한 보고와 사용자에게 보낸 보고다. 「작업 보고」는 나머지 사본이고 「보관함」은 자동 정리에서 제외한 특정 판이다.
 * 지우기는 확인 창 한 번 뒤 host 사본·공유 링크·목록에서 영구히 지우며, 진행 중(끝나지 않은) thread의 사본은 고를 수 없다.
 */
export function ReportsPanel({ role, rev, viewing, onView }: {
  role: DeviceRole;
  rev: number;
  /** 지금 이 목록을 보고 있다(다른 화면·연 보고서·설정에 가리지 않았다). 용량은 이때만 묻는다 */
  viewing: boolean;
  onView: (r: LibraryReport) => void;
}) {
  const [reports, setReports] = useState<LibraryReport[] | null>(null);
  const [usage, setUsage] = useState<Extract<FrontResponse, { kind: "library_usage" }> | null>(null);
  const [problem, setProblem] = useState("");
  const [usageProblem, setUsageProblem] = useState("");
  const [tab, setTab] = useState<Tab>("mine");
  const archiving = useAsyncAction();
  const saving = archiving.pending;
  const [versions, setVersions] = useState<Record<string, string>>({});
  const [opening, setOpening] = useState<string | null>(null);
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [reading, setReading] = useState<{ tab: Tab; rows: LibraryReport[] } | null>(null);
  const [doomed, setDoomed] = useState<LibraryReport[] | null>(null);
  const [linkOpen, setLinkOpen] = useState<string | null>(null);
  // 「올리기」 창의 프로젝트(host는 프로젝트 하나다, 관리 GUI W5b)
  const [uploading, setUploading] = useState<string | null>(null);
  const admin = useAdmin();
  const loadId = useRef(0);
  const [visible, setVisible] = useState({ mine: 50, work: 50, archive: 50 });
  const load = useCallback(async () => {
    const id = ++loadId.current;
    setProblem("");
    // 새 조회 뒤에 온 옛 답은 버린다.
    try {
      const r = await call({ op: "library_reports", project: null });
      if (id !== loadId.current || r.kind !== "library_reports") return;
      setReports(r.reports);
      const can = new Set(r.reports.filter((x) => !x.busy).map(keyOf));
      setPicked((p) => (([...p].every((k) => can.has(k))) ? p : new Set([...p].filter((k) => can.has(k)))));
    } catch (e) { if (id === loadId.current) setProblem(String(e)); }
  }, []);
  // 용량은 보고서가 올라올 때마다 묻지 않는다(t-3499): 목록을 보기 시작할 때, 새로고침, 올리기·보관·지우기 뒤에만 묻는다.
  // 설정의 「보고서 정리」 뒤에는 설정을 닫고 돌아오며 다시 보기 시작한다.
  const usageId = useRef(0);
  const loadUsage = useCallback(async () => {
    const id = ++usageId.current;
    try {
      const u = await call({ op: "library_usage" });
      if (id !== usageId.current || u.kind !== "library_usage") return;
      setUsage(u);
      setUsageProblem("");
    } catch (e) { if (id === usageId.current) setUsageProblem(String(e)); }
  }, []);
  const reload = useCallback(() => { void load(); void loadUsage(); }, [load, loadUsage]);
  useEffect(() => { void load(); return () => { ++loadId.current; }; }, [load, rev]);
  useEffect(() => {
    if (!viewing) return;
    void loadUsage();
    return () => { ++usageId.current; };
  }, [loadUsage, viewing]);
  const open = async (r: LibraryReport) => {
    setOpening(keyOf(r));
    try { await openReportWindow(r); }
    catch (e) { setProblem(e instanceof Error ? e.message : String(e)); }
    finally { setOpening(null); }
  };
  const titleLink = (r: LibraryReport, className?: string) => <span className="list-id-line report-id-title">{r.report_id && <ListId id={r.report_id} />}<a className={className} href={`#report=${encodeURIComponent(keyOf(r))}`} onClick={(e) => {
    // 보조 키·가운데 단추는 브라우저의 새 탭 동작을 지킨다. 보통 클릭은 목록의 굴린 자리도 보존한다.
    if (e.button === 0 && !e.metaKey && !e.ctrlKey && !e.shiftKey && !e.altKey) {
      e.preventDefault();
      onView(r);
    }
  }}>{r.title ?? keyOf(r)}</a></span>;
  const remove = async (rows: LibraryReport[], progress: ActionProgress) => {
    try {
      await runBatches(rows, async (batch) => {
        const r = await call({ op: "library_delete", reports: batch.map((x) => ({ project: x.project, name: x.name })) });
        if (r.kind !== "library_pruned") throw new Error("host가 지우기에 다른 답을 했다");
        ++loadId.current;
        const gone = new Set(r.removed);
        setReports((all) => all?.filter((x) => !gone.has(keyOf(x))) ?? null);
        setPicked((p) => new Set([...p].filter((k) => !gone.has(k))));
        // 일부 묶음 실패 뒤 다시 누르면 이미 지운 대상을 보내지 않는다.
        setDoomed((all) => all?.filter((x) => !gone.has(keyOf(x))) ?? null);
      }, progress);
    } finally { reload(); }
  };
  const canEdit = role !== "reader";
  const startUpload = () => {
    setProblem("");
    call({ op: "instance" }).then(
      (r) => (r.kind === "instance" && r.project ? setUploading(r.project.name) : setProblem("이 host에 프로젝트가 없어 올릴 곳이 없다")),
      (e: unknown) => setProblem(e instanceof Error ? e.message : String(e)),
    );
  };
  // host는 프로젝트 하나라(plan §8.291) 프로젝트로 거르지 않는다
  const project = reports?.[0]?.project ?? "";
  const [repo, setRepo] = useRepoFilter("reports", project);
  const choices = reportRepoChoices(reports ?? []);
  const repoOn = repo !== null && choices.some((c) => c.key === repo) ? repo : null;
  const shown = filterReports(reports ?? [], repoOn);
  const changeRepo = (value: string | null) => {
    setRepo(value);
    setPicked(new Set());
    setVisible({ mine: 50, work: 50, archive: 50 });
  };
  const archive = shown.filter((r) => r.archived);
  const mine = shown.filter((r) => r.to_user && !r.archived);
  const work = shown.filter((r) => !r.to_user && !r.archived);
  const cards = tab === "archive" ? archive : mine;
  const unseen = shown.filter((r) => r.unseen).length;
  const unreadRows = (tab === "work" ? work : cards).filter((r) => r.unseen);
  const pickedRows = work.filter((r) => picked.has(keyOf(r)));
  const setLink = (r: LibraryReport, link: LibraryReport["link"]) =>
    setReports((rows) => rows?.map((row) => row.project === r.project && row.name === r.name ? { ...row, link } : row) ?? null);
  const archiveReports = (rows: LibraryReport[], archived: boolean) => archiving.run(async (progress) => {
    try {
      await runBatches(rows, async (batch) => {
        const asked = batch.map((r) => ({ project: r.project, name: versions[keyOf(r)] ?? r.report_id ?? r.name }));
        const r = await call({ op: "library_archive", reports: asked, archived });
        if (r.kind !== "library_reports") throw new Error("host가 보관 처리에 다른 답을 했다");
        ++loadId.current;
        // host는 바뀐 보고서만 답한다(t-3504, 옛 host는 전체). 물은 이름이 답에 없으면 보관을 풀어 없어진 행이다.
        const now = new Map(r.reports.map((x) => [keyOf(x), x]));
        const gone = new Set(asked.map((x) => `${x.project}/${x.name}`).filter((k) => !now.has(k)));
        setReports((old) => {
          const kept = (old ?? []).filter((x) => !gone.has(keyOf(x))).map((x) => now.get(keyOf(x)) ?? x);
          const have = new Set(kept.map(keyOf));
          return [...kept, ...r.reports.filter((x) => !have.has(keyOf(x)))];
        });
        const saved = new Set(batch.map(keyOf));
        setPicked(p => new Set([...p].filter(k => !saved.has(k))));
      }, progress);
    } finally { reload(); }
  });
  const archiveAction = (r: LibraryReport) => canEdit && <>
    {!r.archived && r.versions.length > 1 && <select aria-label={`${keyOf(r)} 보관할 판`} value={versions[keyOf(r)] ?? r.report_id ?? r.name}
      onChange={(e) => setVersions((v) => ({ ...v, [keyOf(r)]: e.target.value }))}>
      {r.versions.map((id) => <option value={id} key={id}>{id}{id === r.report_id ? " 최신" : ""}</option>)}
    </select>}
    <button className="ghost small" data-testid="report-archive" disabled={saving || !r.report_id}
      onClick={() => void archiveReports([r], !r.archived)}>{r.archived ? "보관함에서 빼기" : "보관함에 넣기"}</button>
  </>;
  const tabButton = (t: Tab, label: string, badge: ReactNode) => (
    <button type="button" role="tab" id={`reports-tab-${t}`} aria-selected={tab === t} aria-controls="reports-tabpanel"
      className={`reports-tab${tab === t ? " is-on" : ""}`} data-testid={`reports-tab-${t}`} onClick={() => setTab(t)}>
      {label}{badge}
    </button>
  );
  return <div className="reports-panel" data-testid="reports-panel" data-status={reports === null ? "loading" : "ready"} data-tab={tab}>
    <div className="reports-header">
      <div className="reports-tabs" role="tablist" aria-label="보고서 종류">
        {tabButton("mine", "내 보고서", unseen > 0 && <span className="reports-count is-new" data-testid="reports-unseen" aria-label={`안 본 보고서 ${unseen}`}>{unseen > 99 ? "99+" : unseen}</span>)}
        {tabButton("work", "작업 보고", reports !== null && <span className="reports-count">{work.length}</span>)}
        {tabButton("archive", "보관함", reports !== null && <span className="reports-count">{archive.length}</span>)}
      </div>
      <button type="button" className="icon-button" aria-label="새로고침" title="새로고침" data-testid="reports-refresh" onClick={reload}>
        <RefreshCw aria-hidden="true" />
      </button>
    </div>
    <div className="reports-toolbar">
      <RepoFilter value={repoOn} choices={choices} total={reports?.length ?? 0} onChange={changeRepo} testId="reports-repo" />
      <span className="reports-toolbar-actions">
        {canEdit && admin && <button className="ghost small" onClick={startUpload} data-testid="reports-upload">보고서 올리기</button>}
        {canEdit && <button className="ghost small" data-testid="reports-mark-read" disabled={saving || reports === null || unreadRows.length === 0}
          onClick={() => setReading({ tab, rows: unreadRows })}>모두 읽음</button>}
      </span>
    </div>
    {uploading && <UploadReportDialog project={uploading} onClose={() => setUploading(null)} onDone={reload} />}
    {usage && <p className="muted" data-testid="reports-usage">합계 {storageSize(usage.size)} / {usage.max_size ? storageSize(usage.max_size) : "상한 꺼짐"}, 기한 {usage.max_days ? `${usage.max_days}일` : "꺼짐"} · 보관함 {storageSize(usage.archived_size)} (상한 제외)</p>}
    {usage && usage.max_size > 0 && usage.protected_size > usage.max_size && <p role="alert">보호 사본만으로 상한을 넘었다. 보호 밖 사본을 오래된 것부터 정리한다</p>}
    {saving && <p role="status" data-testid="action-progress">{archiving.progress ?? "보관 상태를 바꾸는 중…"}</p>}
    {archiving.error && <p role="alert">{archiving.error}</p>}
    {problem && <p role="alert">{problem}</p>}
    {usageProblem && <p role="alert">{usageProblem}</p>}
    <div id="reports-tabpanel" role="tabpanel" aria-labelledby={`reports-tab-${tab}`}>
    {reports === null ? <p>보고서를 읽고 있다…</p> : repoOn !== null && (tab === "work" ? work : cards).length === 0 ? <p className="muted">이 저장소의 보고서가 없다</p> : tab !== "work" ? (
      cards.length === 0 ? <p className="muted">{tab === "archive" ? "보관함이 비었다" : "아직 내 보고서가 없다"}</p> : cards.slice(0, visible[tab]).map((r) => {
        const key = keyOf(r);
        return <article className={`report-card report-mine${r.unseen ? " is-unseen" : ""}`} key={key} data-testid={`report-${r.project}-${r.name}`} data-unseen={r.unseen ? "true" : "false"}>
          <div className="report-heading">
            <strong>{r.unseen && <span className="report-new-dot" role="img" aria-label="안 봄" />}<ReportThread id={r.from_thread} />{titleLink(r)}</strong>
            <span>{formatBytes(r.size)}{r.live ? " · 실시간" : ""}</span>
          </div>
          <p className="muted">{r.title ? `${key} · ` : ""}보냄 {when(r.updated_at_ms)}</p>
          {r.problem && <p role="alert">{r.problem}</p>}
          <div className="report-actions">
            <button className="small" data-testid="report-open" onClick={() => onView(r)}>열기</button>
            <button className="ghost small" disabled={opening !== null} onClick={() => void open(r)}>새 창</button>
            {archiveAction(r)}
            {canEdit && <button disabled={r.busy} className="ghost small report-delete" data-testid="report-delete" onClick={() => setDoomed([r])}><Trash2 className="i" aria-hidden="true" />지우기</button>}
          </div>
          {canEdit && <ReportLink project={r.project} name={r.name} link={r.link} onChange={(link) => setLink(r, link)} />}
        </article>;
      })
    ) : (
      <>
        {canEdit && <div className="reports-work-tools">
          <span data-testid="reports-picked"><strong>{pickedRows.length}개 선택</strong>{pickedRows.length > 0 && <span className="muted"> · {formatBytes(pickedRows.reduce((n, r) => n + r.size, 0))}</span>}</span>
          <span className="spacer" />
          <button className="ghost small" data-testid="reports-pick-done" disabled={!work.some((r) => !r.busy)}
            onClick={() => setPicked(new Set(work.filter((r) => !r.busy).map(keyOf)))}>끝난 것 모두 고르기</button>
          <button className="ghost small" disabled={saving || pickedRows.length === 0} onClick={() => void archiveReports(pickedRows, true)}>보관함에 넣기</button>
          <button className="small danger" data-testid="reports-delete" disabled={saving || pickedRows.length === 0} onClick={() => setDoomed(pickedRows)}>
            <Trash2 className="i" aria-hidden="true" />지우기
          </button>
        </div>}
        {work.length === 0 ? <p className="muted">작업 보고가 없다</p> : work.slice(0, visible.work).map((r) => {
          const key = keyOf(r);
          const on = picked.has(key);
          return <div className={`report-row${on ? " is-picked" : ""}`} key={key} data-testid={`report-${r.project}-${r.name}`} data-busy={r.busy ? "true" : "false"}>
            <div className="report-row-main">
              {canEdit && <input type="checkbox" className="report-pick" aria-label={`${key} 고르기`} checked={on} disabled={r.busy}
                title={r.busy ? "진행 중 thread 또는 완료 보관이 참조하는 보고는 지울 수 없다" : undefined}
                onChange={(e) => setPicked((p) => {
                  const next = new Set(p);
                  if (e.target.checked) next.add(key); else next.delete(key);
                  return next;
                })} />}
              <ReportThread id={rowThread(r)} />
              {titleLink(r, "report-row-name")}
              {r.busy && <span className="report-tag is-busy">진행 중·보관 보호</span>}
              <span className="muted report-row-meta">{formatBytes(r.size)}{r.live ? " · 실시간" : ""} · {when(r.updated_at_ms)}</span>
              <span className="report-row-actions">
                <button className="ghost small" data-testid="report-open" onClick={() => onView(r)}>열기</button>
                <button className="ghost small" disabled={opening !== null} onClick={() => void open(r)}>새 창</button>
                {archiveAction(r)}
                {canEdit && <button className="ghost small" aria-expanded={linkOpen === key} onClick={() => setLinkOpen((k) => k === key ? null : key)}>공유 링크</button>}
              </span>
            </div>
            {r.problem && <p role="alert">{r.problem}</p>}
            {canEdit && linkOpen === key && <ReportLink project={r.project} name={r.name} link={r.link} onChange={(link) => setLink(r, link)} />}
          </div>;
        })}
      </>
    )}
    {reports !== null && (tab === "work" ? work.length : cards.length) > visible[tab] && <button
      type="button" className="ghost small" data-testid="reports-more"
      onClick={() => setVisible((v) => ({ ...v, [tab]: v[tab] + 50 }))}>보고서 더 보기</button>}
    </div>
    {reading && <ConfirmDialog
      title="보고서를 모두 읽음으로 바꿀까?"
      body={`${reading.tab === "mine" ? "내 보고서" : reading.tab === "work" ? "작업 보고" : "보관함"}의 안 본 보고서 ${reading.rows.length}개를 읽음으로 바꾼다.`}
      confirmLabel="모두 읽음"
      onConfirm={async () => {
        const r = await call({ op: "library_mark_read", reports: reading.rows.map((row) => ({ project: row.project, name: row.report_id ?? row.name })) });
        if (r.kind !== "library_reports") throw new Error("host가 읽음 처리에 다른 답을 했다");
        ++loadId.current;
        setReports(r.reports);
      }}
      onClose={() => setReading(null)}
    />}
    {doomed && <ConfirmDialog
      title={doomed.length === 1 ? "보고서를 지울까?" : `보고서 ${doomed.length}개를 지울까?`}
      body={`${doomed.length === 1 ? keyOf(doomed[0]) : `${doomed.slice(0, 3).map(keyOf).join(", ")}${doomed.length > 3 ? ` 외 ${doomed.length - 3}개` : ""}`}를 모든 보고 판의 host 사본·공유 링크·목록에서 영구히 지운다.${doomed.some((r) => r.name.startsWith("t-")) ? " thread 사본은 회수한 보고 글도 함께 지운다." : ""} 되돌릴 수 없다.`}
      confirmLabel="영구히 지우기"
      onConfirm={(progress) => remove(doomed, progress)}
      onClose={() => setDoomed(null)}
    />}
  </div>;
}
