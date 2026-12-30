import { ThreadFollowups } from "./ThreadFollowups";
import { ThreadArtifacts } from "./ThreadArtifacts";
import { ignoredFailure } from "./errorDiagnostic.ts";
import { ResponsibilityBadge } from "./ResponsibilityBadge";
import { ThreadAutoModeBadge, ThreadAutoModeHeadSwitch, useThreadAutoModeSwitchable } from "./ThreadAutoMode";
import { ThreadStageBadge } from "./ThreadStageBadge";
import { lazy, Suspense, useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { DeviceRole, DiffView, LibraryView, ThreadView } from "./gen/proto";
import { ApiError, call } from "./api";
import { Icon } from "./icons";
import { OpenFileContext } from "./herdr/filePaths.ts";
import { DrawerToggle, HeadMore, HeadNote } from "./drawer";
import { LIBRARY_SANDBOX } from "./FileViewer";
import { LibraryLink } from "./LibraryLink";
import { LibraryCopyNotice } from "./LibraryCopyNotice";
import { ReportMarkdown, TaskAddButton, isDoc } from "./ReportsView";
import { useFrameImages, useLightbox } from "./Lightbox";
import { SummaryButton } from "./ThreadSummary";
import { ResponsibilityBanner, ParkBanner, ThreadActions } from "./ThreadActions";
import { ChangedFilesCard } from "./ChangedFiles";
import { useDiffPanel } from "./useDiffPanel";
import { useMediaQuery } from "./herdr/useMediaQuery";
import { useNowSecond } from "./nowClock";
import { GROUP_WORD, threadKey } from "./sidebarModel";
import { StateDot, ThreadProgress, useThreadState } from "./ThreadState";
import { ReviewNotesCard, useReportReveal, useReviewNotes } from "./ReviewNotes";
import { requestReveal, subscribeHandoff, takeReveal, type QuoteReveal } from "./quoteHandoff.ts";
import { resolveAnchor, revealRange } from "./textAnchor.ts";
import type { ReviewNote } from "./reviewNoteStore.ts";
import type { DiffFocus } from "./DiffPanel";

// `@pierre/diffs`는 diff를 열 때만 받는다(파일 보기의 VirtualSource와 같다)
const DiffPanel = lazy(() => import("./DiffPanel"));

const fmtSize = (n: number) =>
  n >= 1 << 20 ? `${(n / (1 << 20)).toFixed(1)}MB` : n >= 1024 ? `${(n / 1024).toFixed(1)}KB` : `${n}B`;

const encodePath = (p: string) => p.split("/").map(encodeURIComponent).join("/");

/** thread 보고서와 결과물. 결과물 HTML은 sandbox iframe(opaque origin)으로 보여 이 화면의 권한에 닿지 못한다.
 *  결과물 파일은 앱 안 파일 보기로 연다(차이 목록 R1, herdr-projects popup의 파일 줄 ↵): 같은 보기 경로로 읽는다. */
export function ThreadPanel({
  t,
  role,
  onBack,
  backTo,
  onOpenPane,
  onOpenFile,
  onOpenReportFile,
  onAddDoc,
  reportsRev = 0,
  sendNotes,
  onOpenReport,
}: {
  t: ThreadView;
  /** host reports 사건 수: 링크 발급·폐기(다른 화면의 「낸 링크」 포함)·열람 뒤 결과물 칸을 다시 읽는다 */
  reportsRev?: number;
  role: DeviceRole;
  onBack: () => void;
  /** 돌아갈 화면 이름(모든 thread 화면에서 열었으면): 그때 「뒤로」는 넓은 화면에도 보인다 */
  backTo?: string;
  /** 그 thread의 agent pane이 돌고 있으면 터미널로(목록의 thread 줄과 같은 곳) */
  onOpenPane?: () => void;
  /** 결과물 파일을 앱 안 파일 보기로(차이 목록 R1, 결과물 안 상대 경로) */
  onOpenFile: (path: string) => void;
  /** 보고서 안 파일 경로·링크를 그 thread의 머신·작업 폴더 기준으로 연다(plan §8.171). 보기 권한 기기는 없다(열 수 없다) */
  onOpenReportFile?: (path: string) => void;
  /** 「할 일에 추가」: 결과물 md·html 문서를 링크한 task(조작 권한만, plan §8.327) */
  onAddDoc?: (path: string) => void;
  /** 의견 모음을 그 thread pane 입력 초안에 넣는다(t-1222). 돌고 있는 pane이 없으면 없다 */
  sendNotes?: (text: string, done: (ok: boolean) => void) => void;
  /** 다른 보고 판을 보고서 화면에서 연다(의견의 「위치」) */
  onOpenReport?: (project: string, report: string) => void;
}) {
  const state = useThreadState(threadKey(t));
  const now = useNowSecond();
  // 끝남·보류는 점이 없다: 그때만 말로 적는다
  const closed = !t.cleanup_pending && (t.group === "resolved" || t.group === "parked") ? GROUP_WORD[t.group] : null;
  // 할 일·thread별 auto mode: 사람이 맡긴 열린 Worker의 값. 도는 pane이 있으면 그 pane 머리줄에만 두고 보고 화면에는 없다.
  const switchable = useThreadAutoModeSwitchable(t, role);
  const inPane = !!onOpenPane;
  const modeSwitch = switchable && !inPane;
  const [lib, setLib] = useState<LibraryView | null>(null);
  const [msg, setMsg] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    setMsg(null);
    call({ op: "thread_library", project: t.project, thread: t.id })
      .then((r) => {
        if (live && r.kind === "library") setLib(r);
      })
      .catch((e: unknown) => live && setMsg(e instanceof ApiError ? e.message : String(e)));
    return () => {
      live = false;
    };
  }, [t.project, t.id, t.report_hash, t.copy, reportsRev]);

  // 변경 파일 카드(plan §8.305): 소스를 보이므로 조작 기기만, git 저장소 thread만. 못 읽으면 카드를 그리지 않는다(t3code와 같다)
  const [diff, setDiff] = useState<DiffView | null>(null);
  const canDiff = role !== "reader" && !!t.repo;
  useEffect(() => {
    let live = true;
    if (!canDiff) {
      setDiff(null);
      return;
    }
    call({ op: "thread_diff", project: t.project, thread: t.id, query: { scope: "branch" } })
      .then((r) => live && r.kind === "thread_diff" && setDiff(r.diff))
      .catch(ignoredFailure("ThreadPanel.tsx:96", () => live && setDiff(null)));
    return () => {
      live = false;
    };
  }, [canDiff, t.project, t.id, t.report_hash, t.group, t.status]);
  const diffPanel = useDiffPanel(t.project, t.id);
  // 의견 모음(t-1222): 보고 글에서 고른 글·diff에서 고른 줄에 단 의견. 조작 기기만
  const canNote = role !== "reader";
  const notes = useReviewNotes(t.project, t.id);
  const reportRoot = useRef<HTMLElement>(null);
  const reportAnchors = useMemo(() => notes.notes.flatMap((n) => (n.source.kind === "report" && n.source.report === t.report_id ? [n.source.anchor] : [])), [notes.notes, t.report_id]);
  useReportReveal(t.project, t.report_id, reportRoot, !!lib?.report);
  const [diffFocus, setDiffFocus] = useState<DiffFocus | null>(null);
  // 닫은 diff 칸을 다시 열 때 옛 자리로 가지 않는다
  const diffOpen = diffPanel.target !== null;
  useEffect(() => { if (!diffOpen) setDiffFocus(null); }, [diffOpen]);
  const openDiff = diffPanel.open;
  const focusDiff = useCallback((target: Omit<Extract<QuoteReveal, { kind: "diff" }>, "kind" | "project" | "thread">) => {
    openDiff(null);
    setDiffFocus({ scope: target.scope, path: target.path, range: target.range, text: target.text, seq: Date.now() });
  }, [openDiff]);
  useEffect(() => {
    if (!canDiff) return;
    const run = () => {
      const target = takeReveal((x) => x.kind === "diff" && x.project === t.project && x.thread === t.id);
      if (target?.kind === "diff") focusDiff(target);
      const file = takeReveal((x) => x.kind === "diff-file" && x.project === t.project && x.thread === t.id);
      if (file?.kind === "diff-file") openDiff(file.path);
    };
    run();
    return subscribeHandoff(run);
  }, [canDiff, t.project, t.id, focusDiff, openDiff]);
  const revealNote = (note: ReviewNote) => {
    const s = note.source;
    if (s.kind === "diff") {
      focusDiff({ scope: s.scope, path: s.path, range: s.range, text: s.rows.map((r) => r.text).join("\n") });
    } else if (s.report === t.report_id) {
      const el = reportRoot.current?.querySelector(".report-markdown");
      const range = el ? resolveAnchor(el, s.anchor) : null;
      if (range) revealRange(range);
    } else if (onOpenReport) {
      requestReveal({ kind: "report", project: t.project, report: s.report, anchor: s.anchor });
      onOpenReport(t.project, s.report);
    }
  };
  // t3code `rightPanelLayout.ts`: 980px 위는 thread 옆 칸, 밑은 덮는 sheet
  const sheet = useMediaQuery("(max-width: 980px)");
  // 휴대폰 머리줄(style.css 700px 규칙: 상태 표시를 숨긴다)은 자동 병합을 아이콘 단추로 줄인다(t-1495 D안)
  const compactHead = useMediaQuery("(max-width: 700px)");

  const ack = async () => {
    setMsg(null);
    try {
      await call({ op: "thread_ack", project: t.project, thread: t.id });
    } catch (e) {
      setMsg(e instanceof ApiError ? e.message : String(e));
    }
  };
  const index = lib?.files.find((f) => f.path === "index.html" && !f.on_agent);
  // 보고 글·결과물 index.html 그림을 누르면 크게(plan §8.353)
  const lightbox = useLightbox();
  const frame = useRef<HTMLIFrameElement>(null);
  const page = lib && index ? lib.base + "index.html" : null;
  useFrameImages(frame, page, lightbox.open);
  return (
    <div className="thread-view" data-testid="thread-view">
      <header className="term-head">
        <DrawerToggle />
        <HeadNote />
        <button className={`back ghost icon${backTo ? " is-shown" : ""}`} onClick={onBack} aria-label={backTo ? `${backTo}로` : "목록으로"} data-testid="thread-back">
          <Icon name="back" />
        </button>
        <div className="term-title">
          <strong>
            {t.project}/{t.id}
          </strong>
          <span className="muted">
            {t.profile}@{t.machine}
            {t.role === "worker" && <span data-testid="thread-review-profile"> · 검수 모델 {t.review?.profile ?? t.profile}</span>}
          </span>
        </div>
        {modeSwitch && <ThreadAutoModeHeadSwitch project={t.project} target={t.id} on={!!t.auto_mode} compact={compactHead} onError={setMsg} />}
        <span className="head-progress head-chip" data-testid="thread-head-state">
          <ThreadProgress t={t} />
          {closed ? <span className={`chip ${t.group}`}>{closed}</span> : <StateDot mark={state?.mark} />}
        </span>
        <SummaryButton t={t} />
        {onOpenPane && (
          <button className="ghost small" data-testid="open-terminal" aria-label="터미널" onClick={onOpenPane}>
            <Icon name="shell" />
            {/* 좁은 머리줄은 아이콘만(터미널 머리의 「보고」와 같다): 자동 병합 단추와 「확인(ack)」이 함께 있어도 넘치지 않는다(t-1495) */}
            <span className="head-button-label">터미널</span>
          </button>
        )}
        {role !== "reader" && t.group === "ready_for_review" && (
          <button className="primary" onClick={ack}>
            <Icon name="check" />
            확인(ack)
          </button>
        )}
        {role !== "reader" && <ThreadActions t={t} running={!!onOpenPane} />}
        <HeadMore />
      </header>
      {msg && <div className="banner err">{msg}</div>}
      <ThreadFollowups key={t.id} t={t} canAct={role !== "reader"} />
      <ResponsibilityBanner t={t} canAct={role !== "reader"} running={!!onOpenPane} />
      <ParkBanner t={t} canAct={role !== "reader"} running={!!onOpenPane} />
      {t.copy === "failed" && <div className="banner" data-testid="report-copy-failed">보고·결과물 사본을 다시 받는 중이다. 마지막으로 받은 내용과 작업 상태를 유지한다.</div>}
      <div className={`thread-split${diffPanel.target && !sheet ? " with-diff" : ""}`}>
      <div className="thread-body">
        <div className="thread-col">
          {t.copy === "partial" && <div className="banner" data-testid="report-copy-partial">보고·결과물 사본에 빠진 파일이 있다.</div>}
          {lib && <LibraryCopyNotice files={lib.files} />}
          <div className="t-hero">
            <h1><ResponsibilityBadge value={t.responsibility} /><ThreadStageBadge stage={t.stage} />{!modeSwitch && !inPane && <ThreadAutoModeBadge on={t.auto_mode} />}{t.title}</h1>
            <div className="t-meta">
              {t.account && <span data-testid="thread-account">계정 {t.account}</span>}
              <span className="head-progress" data-testid="thread-meta-state">
                <ThreadProgress t={t} now={now} />
                <span className="meta-chip">{closed ? <span className={`chip ${t.group}`}>{closed}</span> : <StateDot mark={state?.mark} />}</span>
              </span>
              <span className="mono">
                {t.project}/{t.id}
              </span>
              <span>
                {t.profile}@{t.machine}
              </span>
              {t.branch && <span className="mono">{t.branch}</span>}
            </div>
            {t.account_selection && <p className="muted" data-testid="thread-account-selection">{t.account_selection.reason} · 한도 그룹 {t.account_selection.group} · 예상 예약 {({ small: 5, medium: 15, large: 30 })[t.account_selection.size]}%p</p>}
            {t.agy_account_selection && <p className="muted" data-testid="thread-account-selection">{t.agy_account_selection}</p>}
            {t.profile_changes?.map((change, index) => {
              const other = change.from_thread === t.id ? change.to_thread : change.from_thread;
              return <p className="muted" data-testid="thread-profile-change" key={index}>
                모델 변경 {change.before} → {change.after} · {change.actor} · {new Date(change.at_ms).toLocaleString()}
                {change.user_request && <> · 사용자 지시 {change.user_request}</>}
                {other !== t.id && <> · <a href={`#thread=${encodeURIComponent(`${t.project}/${other}`)}`}>{other}</a></>}
              </p>;
            })}
          </div>
          {role !== "reader" && !!t.artifacts?.length && <ThreadArtifacts items={t.artifacts} />}
          {t.automation && <section className="card" data-testid="thread-automation-origin">
            <h2>자동화 thread</h2>
            <p>자동화: {t.automation_title ?? t.automation} ({t.automation})</p>
            <p>무엇이 띄웠는지: {t.automation_trigger ?? "기동 사건 기록 없음(이전 판에서 시작)"}</p>
          </section>}
          <section className="card report" data-testid="report" ref={reportRoot}>
            <h2>보고 {t.report_id && <a href={`#report=${encodeURIComponent(`${t.project}/${t.report_id}`)}`}><code>{t.report_id}</code></a>}</h2>
            {lib?.report ? (
              <OpenFileContext.Provider value={onOpenReportFile ?? null}>
                <ReportMarkdown base={lib.base} text={lib.report} onImages={lightbox.open}
                  notes={canNote && t.report_id ? { anchors: reportAnchors, onAdd: (anchor, comment) => notes.add({ kind: "report", report: t.report_id!, anchor }, comment) } : undefined} />
              </OpenFileContext.Provider>
            ) : (
              <p className="muted">아직 회수한 보고가 없다</p>
            )}
          </section>
          {canNote && <ReviewNotesCard thread={t.id} api={notes} onReveal={revealNote} sendNotes={sendNotes} />}
          {diff?.files && diff.files.length > 0 && (
            <ChangedFilesCard key={`${t.project}/${t.id}`} project={t.project} thread={t.id} base={diff.base} files={diff.files} onOpen={(path) => diffPanel.open(path ?? null)} />
          )}
          {lib && (lib.files.length > 0 || lib.link !== null) && (
            <section className="card files" data-testid="files">
              <h2>
                결과물 <span className="muted">{lib.files.length}</span>
              </h2>
              {role !== "reader" && <LibraryLink key={`${t.project}/${t.id}`} library={lib} onChange={setLib} />}
              {index && (
                <iframe
                  ref={frame}
                  className="library-frame"
                  data-testid="library-frame"
                  title="결과물 index.html"
                  sandbox={LIBRARY_SANDBOX}
                  src={page ?? undefined}
                />
              )}
              <ul>
                {lib.files.map((f) => (
                  <li key={f.path}>
                    <Icon name="file" />
                    {/* 그냥 누르면 앱 안 파일 보기, 보조 키·가운데 단추는 브라우저대로 새 탭 */}
                    <a
                      href={lib.base + encodePath(f.path)}
                      target="_blank"
                      rel="noopener noreferrer"
                      data-testid="library-file"
                      onClick={(e) => {
                        if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
                        e.preventDefault();
                        onOpenFile(f.path);
                      }}
                    >
                      {f.path}
                    </a>
                    {f.on_agent && <span className="tag">사본에 없음 · agent에서 읽음</span>}
                    <span className="size">{fmtSize(f.size)}</span>
                    {onAddDoc && isDoc(t.id, f) && <TaskAddButton path={f.path} onAdd={onAddDoc} />}
                  </li>
                ))}
              </ul>
            </section>
          )}
        </div>
      </div>
      {diffPanel.target && canDiff && (
        <Suspense fallback={null}>
          <DiffPanel
            project={t.project}
            thread={t.id}
            path={diffPanel.target.path}
            reveal={diffPanel.target.reveal}
            reportHash={t.report_hash}
            sheet={sheet}
            onClose={diffPanel.close}
            onOpenFile={onOpenReportFile}
            notes={canNote ? notes : undefined}
            focus={diffFocus}
          />
        </Suspense>
      )}
      </div>
      {lightbox.node}
    </div>
  );
}
