//! 계약 버전과 hello 협상.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// host ↔ agent. 1.4: `ThreadRebrief.profile`(thread restart --profile).
/// 버전을 올리지 않은 것(plan §8.113): `ThreadCleanup.merged_head`(옛 agent는 버리고 branch를 남긴다),
/// `PrQuery::OpenOwn`(agent 기능 `pr.v2`가 있을 때만 보낸다), `MergeLand`·`Landed`를 없앰(새 host는 보내지 않는다, §8.135),
/// `ThreadCleanup.uncopied`(옛 agent는 버리지만 host가 `keep_worktree`도 켜서 worktree는 남는다, §8.135),
/// `ThreadPrepare.safety`·`ThreadRebrief.safety`(agent 기능 `launch_safety.v1`이 있을 때만 보낸다, §8.163),
/// `ScrollbackWrite`·`ScrollbackRemove`(agent 기능 `scrollback.v1`이 있을 때만 보낸다, §8.176),
/// `AgentRequest::ThreadAdopt`(agent 기능 `adopt.v1`이 있을 때만 보낸다, §8.180).
/// `AgentRequest::WorkAttachWrite`(agent 기능 `work_attach.v1`이 있을 때만 보낸다, §8.327).
/// `Post`·`PostRejected`·`PostAck`는 post.v1을 양쪽이 알렸을 때만 쓴다(§8.199).
/// 1.8 host의 N-1은 1.7이다. 1.6 이하 agent는 먼저 1.7 이상으로 갱신해야 한다.
// git_merged.v1: origin/main 조상 판정은 이 기능을 알린 agent에만 보낸다.
// git.v1: repo 머신 agent의 head/변화 조회를 이 기능을 알린 상대에만 보낸다.
// ci.v1: 조건부 GitHub CI 조회는 이 기능을 알린 agent에만 보낸다(1.5부터).
// 1.5: 특수 임무. mission.v1을 알린 상대에만 임무 세션을 만든다.
// 같은 1.5에 MachineHealth `cpu_pct`·`mem_used_bytes`·`mem_total_bytes`(선택, §8.245)를 더한다. 옛 agent는 보내지 않고 옛 host는 버린다.
// 1.6: rollout.v1을 광고한 macOS agent에만 CheckedUpdate를 보낸다.
// 1.7: deploy_stage.v1은 빌드 후보 fetch·조각 stage·staged 교체를 받는다.
// 1.8: rollout_recovery.v1의 독립 복구 감시와 SHA 고정 rollback.
// 같은 1.8에 PrAnswer.unavailable·skipped 선택 필드를 더한다(t-0492). 옛 agent는 기존 조회, 옛 host는 새 칸을 버린다.
// 1.9: account_auth.v1의 전용 인증 spawn·중앙 refresh. Chat.session으로 계정 pane 기록을 찾는다.
// 같은 1.9에 `AgentRequest::Commands`(commands.v1을 알린 agent에만, plan §8.323)와 `Chat.commands`(옛 agent는 버리고 명령 줄을
// 싣지 않는다)를 더한다.
// 1.10: work_files.v1의 일반 작업 파일 전송. 1.9 agent에는 옛 파일 태그로 보낸다.
// 같은 1.10에 hello 선택 칸 `sha256`(실행 파일 SHA-256, plan §8.372)을 더한다. 옛 agent는 보내지 않고 옛 host는 버린다.
// 1.11: install_enroll.v1의 설치 grant 기능 협상·TLS peer 결속·같은 ID 소비 결과 조회.
// 같은 1.11의 선택 기능 thread_read.v1: 인증된 세션의 명시적 읽기 요청만 host Reader로 전달한다.
// 같은 1.11의 선택 기능 imagegen.v1: 세션 peer·token 확인 뒤 자기 이미지 요청/결과만 양쪽에서 보낸다.
// 같은 1.11의 선택 기능 review.v1: 자기 thread의 검수 원장 요청·원격 일회 실행.
// 같은 1.11의 선택 기능 terminal_payload.zstd.v1: 원격 snapshot/history만 압축한다(t-0876). IPC는 원시다.
// 같은 1.11의 선택 기능 report_hash.v1: library 없이 보고 hash만 조회한다.
// 같은 1.11의 선택 기능 model_catalog.v1: host가 모델 목록을 물으면 그 머신 harness 목록 파일에서 보이는 모델만 답한다(t-1509).
// response_parts.v1: 양쪽 협상 뒤 agent의 큰 Res JSON을 ResPart로 나눈다. 구판 host에는 too_large로 답한다.
// 같은 1.11의 선택 기능 design.v1: 저장소 기획 폴더 읽기(DesignTree·DesignRead·DesignFile, t-1894). 알린 agent에만 보낸다.
// 같은 1.11의 선택 기능 design_write.v1: 기획 branch worktree 열기·저장·올리기·내리기(DesignOpen·DesignSave·DesignPush·
// DesignClose)와 읽기 요청의 `branch`(t-1894 2단계). 알린 agent에만 보낸다.
// 같은 1.11의 선택 기능 design_main.v1: 기획 쓰기를 origin 기본 branch에 바로 commit·push(DesignMainOpen·DesignMainStage·
// DesignMainWrite·DesignMainMarkIds)와 문서 이력(DesignLog, t-2002). 알린 agent에만 보낸다.
// 같은 1.11의 선택 기능 agy_worker.v1·agy_quota.v1: agy worker 기동과 구독 상태줄 표본(t-2116).
// 같은 1.11의 선택 기능 agy_usage.v1: 실행 머신의 로컬 Gemini 구독 잔량 조회(t-2576).
// 같은 1.11의 선택 기능 agy_login.v1: 실행 머신의 공식 agy OAuth를 로컬 CLI에서 조작한다(t-2578).
// agy_usage_account.v1: 같은 Gemini 구독을 쓰는 머신의 조회 결과를 한 계정으로 묶는다.
// 같은 1.11의 AgyUsage 응답 선택 칸 login_matches: 머신의 최근 등록 계정 대조 결과만 보낸다.
// 같은 1.11에 ScreenText.cursor_visible(선택, t-3140)을 더한다. 옛 agent는 보내지 않고(host는 사이드 칸이 열린 Codex
// 입력을 보류한다) 옛 host는 버린다.
// 같은 1.11의 선택 기능 thread_transcript.v1은 진행 중인 thread의 입력과 답을 시각과 함께 읽는다.
// 같은 1.11의 선택 기능 browse.v1: 파일 화면의 폴더·이름 찾기·파일 열기(BrowseDir·BrowseFind·BrowseOpen·BrowseRead, t-3706).
pub const AGENT_LINK: Version = Version { major: 1, minor: 11 };
/// front ↔ host. 1.4: CLI pane·tab·workspace(plan §8.75), 1.5: 새 탭 이름(`NewTab.label`)·cwd 따라가기(`NewTab.from`)(plan §8.76),
/// 1.6: `routine_toggle`·`ThreadView.pr`(plan §8.80), 1.7: `devices`·`device_rename`·`device_revoke`, 웹 기기의 `web_pair`(plan §8.81),
/// 1.8: `thread read`·`thread keys`(plan §8.86), 1.9: `ticker_tick`(docs/testing.md),
/// 1.10: zoom·자리 바꾸기(`LayoutChange::Zoom`·`Swap`, `Tab.zoomed`)(plan §8.91),
/// 1.11: `inbox` 응답의 `omitted_open`·`omitted_done`(plan §8.98),
/// 1.12: ThreadView `warnings`(plan §8.100), 결정 기록 요청(`decision_add`·`decisions`)과 ThreadView `decisions_rev`·`decisions_now`를 없앰(plan §8.101),
/// 1.13: thread start `kind` 생략·restart `profile`·resolve `reopen`(plan §8.104),
/// 1.14: TUI 마우스(`GridFrame.modes`, `LayoutChange::SplitRatio`·`MoveTab`)(plan §8.106),
/// 1.15: `pane_rename`과 PaneView `label`(plan §8.109),
/// 1.16: `PaneView.restore_error`(plan §8.111),
/// 1.17: 묶음 `landing`(PR 승인, plan §8.113),
/// 1.18: 파일 보기 `pane_file`(plan §8.125),
/// 1.19: `pane_run`의 `profile`(plan §8.126),
/// 1.20: `pane_chat`의 `thinking`과 ChatRole `thinking`(plan §8.129),
/// 1.21: 병합 대기열 요청(`merge_enqueue`·`merge_drop`·`merge_list`·`merge_land`)을 없앰(옛 front가 보내면 모르는 요청
/// 오류다), resolve `skip_copy`·`discard_uncopied`(plan §8.135),
/// 1.22: `ReadSource::Detection`(`pane read --source detection`)(plan §8.110),
/// 1.23: TUI 붙여넣기 `pane_paste`(plan §8.147),
/// 1.24: 폴더 보기 `pane_dir`(plan §8.148),
/// 1.25: `AgentStatus.plan`·`background`(계획 n/m·배경 작업 수, plan §8.151),
/// 1.26: TUI 휠 기록 넘기기(`PaneScroll`, `GridFrame.scroll`)(plan §8.153),
/// 1.27: TUI 고른 글을 기록까지 읽기(`PaneSelectionRead`, `TextPoint`)·copy 모드 이동·찾기(`PaneCopyMotion`·`PaneCopySearch`)(plan §8.156·§8.157),
/// 1.28: ProfileView `args`·`builtin`(기본 profile claude·codex, plan §8.163),
/// 1.29: PaneView `replaced`(새 pane이 대신한 옛 ID, 보던 화면이 따라간다, plan §8.111 QA 고침),
/// 1.30: 사건 `web`(host가 주는 웹 빌드, plan §8.166),
/// 1.31: 결과물 목록의 `LibraryFile.mime`·`kind`(앱 안 파일 보기, plan §8.168)
/// 같은 1.31 배포에 host 정본 `ProfileResolve`를 더한다(§8.170). host_profiles.v1은 AGENT_LINK 1.4의 선택 기능이다.
/// 1.32: 보고서 안 파일 링크 `thread_file`(thread worktree 기준, plan §8.171)과 질문의 화면 선택 창 `QuestionView.menu`·그 답
/// `question_answer`의 `menu`·`pick`(plan §8.172). 한 번에 착지해 minor 하나로 묶는다(1.31 front가 그대로 붙는다)
/// 같은 1.32 배포에 TUI 기록을 편집기로(`PaneEditScrollback`, plan §8.176)를 더한다(1.31 front가 그대로 붙게 minor를
/// 올리지 않는다, 그 요청을 모르는 1.32 host는 오류로 답한다).
/// 1.33: `project_create` 옵션(goal·repos·profile)·`project_set`, ProjectView `status`·`projects` `all`·`project_lifecycle`·
/// `project_delete`·`project_rename`·`project_sweep`, `thread_adopt`·ThreadKind `adopted`, `project_open`·`ProjectOpened`·ProjectView
/// `coordinator_profile`·`coordinator_profiles`(4장 G·A, plan §8.180). 한 번에 착지해 minor 하나로 묶는다(1.32 front가 그대로 붙는다)
/// 1.34: `project_files`(`doctor files [--fix]`, plan §8.184). 1.33(bdbd3f0)이 10-18 14:19에 배포돼 올린다(1.33 front가 그대로 붙는다)
/// 같은 1.34(배포 전)에 앱 안 알림 사건 `notice`(턴 끝남·새 보고, plan §8.185)를 더한다. 1.33 front는 모르는 사건을 버린다
/// 같은 1.34(배포 전)에 웹 화면 색(`TermClientMsg::Colors`, pane WebSocket 주소의 `fg`·`bg`, plan §8.187)을 더한다(옛 host는 모르는
/// 메시지·주소 칸을 버리고 옛 웹은 보내지 않는다).
/// 같은 1.34(배포 전)에 `AgentStatus.background_wait`(배경 작업을 기다리는 쉼, 차이 목록 S1, plan §8.189)와
///   상태 사건 연결의 `chat_watch`·`chat_changed`·`chat_watching`(대화 기록 변화 push, 차이 목록 C3, plan §8.191)을 더한다
/// 1.35: TUI 링크 열기(`PaneLink`→`Link`, plan §8.194). 1.34가 배포돼 새 요청은 올린다(1.34 front가 그대로 붙고, TUI는 1.35
///   이상 host에만 묻는다. 옛 host에서는 ctrl+누름이 보통 누름이다).
/// 1.36: 보고서별 링크(`library_link`·`library_links`·`library_link_revoke`, `LinkView`·`LibraryView.link`, plan §8.197).
///   1.35는 TUI 링크 열기로 이미 배포됐다. 새 host는 N-1인 1.35 front까지 받는다.
/// 같은 1.36(배포 전)에 grid frame의 보이는 OSC 8 링크 칸(`GridFrame.links`, plan §8.198)을 더한다(옛 front는 모르는 칸을 버리고,
///   옛 host는 보내지 않아 TUI가 링크 없이 그린다).
/// 1.37: Post·PostStatus·PostList·PostUnmute(§8.199). 1.36이 배포되어 다음 판으로 분리한다.
/// 1.38: library publish·import·prune·rotate·전체 목록·앱 안 열기·용량(§8.200).
/// 1.39: 임무 목록·승인·수명주기와 ThreadView.mission.
/// 1.40: 보고서 사본 보관 한도·보호 용량과 정리 dry-run.
// 1.41: ThreadView.report_attention（완료·확인 필요 표지）
// 1.42: coordinator 배포 safety·작업/확인 API
// 같은 1.42에 PaneView.coordinator_project(선택 소속)를 더한다. 옛 host는 생략하고 옛 front는 버린다.
// 1.43: live pane OSC 52를 입력권 TUI front로 전달(Clipboard 사건).
// TUI의 PaneCtrlEnter 소비자도 1.43부터 요청한다. 공통 요청 자체는 1.42 도중 추가되어 그 판에는 보내지 않는다(옛 TUI는 LF로 fallback했다).
// 같은 1.43에서 PaneCtrlEnter의 뜻만 바꾼다(wire 그대로): 줄바꿈을 넣지 않고 작업 중일 때만 steering, 쉬거나 모르면 보내지 않는다(plan §8.239 후속).
// 같은 1.43에 MachineView.health의 CPU·메모리 칸(선택, §8.245)을 더한다. 옛 host는 생략하고 옛 front는 버린다.
// 같은 1.43에 ChatMessage.pending(harness 대기열의 사람 글, plan §8.247)을 더한다. 옛 agent는 보내지 않고 옛 front는 버린다.
// 같은 1.43에 웹 터미널 `submit_cancel`·`submit_cancelled`(전달 전 막힘의 탈출구, plan §8.247)를 더한다. 웹은 그 host가 주므로
// 함께 바뀐다. 옛 host는 모르는 frame을 버리고, 새 웹은 답이 없으면 「전송 여부를 확인하지 못했습니다」로 둔다.
// 같은 1.43에 사용자 보고서(`LibraryPublish.to_user`·`title`, `LibraryReport.to_user`·`title`·`unseen`·`busy`), `LibraryDelete`,
// 웹 events의 `Reports`(안 본 수, plan §8.256)를 더한다. 옛 front는 새 칸을 버리고, 옛 host는 `to_user`를 버려 보통 publish가 되며
// `LibraryDelete`는 모르는 요청으로 거절한다. `Reports`는 웹 events 연결에만 보내 TUI(Rust 사건 해석)는 받지 않는다.
// 같은 1.43에 웹 터미널 `submit.steer`(웹 입력창 Ctrl+Enter, plan §8.239 후속)를 더한다. 옛 host는 그 칸을 버려 보통 보내기(Enter)다.
// 1.44: thread 작업 요약(`thread_summary`·`thread_summary_set`, ThreadView.summary, plan §8.259). 1.43이 배포돼 올린다(1.43 front는
// 새 칸을 버리고, 옛 host는 새 요청을 모르는 요청으로 거절한다: 웹은 그때 요약 단추에 오류를 보인다).
// 같은 1.44에 ThreadView.repo(thread 저장소 경로, 선택, plan §8.260)를 더한다. 옛 host는 생략해 웹 목록(지금 「작업」 트리)이 폴더 없이
// 그리고, 옛 front는 버린다.
// 같은 1.44에 로컬 DebugInput과 입력 진단 사건·submit trace/meta를 더한다. 웹은 host와 함께 갱신된다.
// 같은 1.44에 ThreadView.limited_until_ms(사용량 한도가 풀리는 때, 선택, plan §8.267)를 더한다. 옛 host는 생략해 웹이 한도를
// 보이지 않고, 옛 front는 버린다.
// 1.45: 웹 터미널 대기 메시지 「지금 보내기」(`steer_queued` 요청·답, `front.steer_queued`, plan §8.271). 1.44가 배포돼 올린다.
// 옛 host는 `front.steer_queued`를 보내지 않아 웹이 단추를 숨기고, 모르는 frame은 버린다. 옛 웹은 새 칸을 버린다.
// 1.46: host rollout 시작·상태. agent rollout.v1은 SHA 고정 CheckedUpdate를 받는다.
// 같은 1.46에 웹 전용 AppBadge 사건을 더한다. 옛 웹은 모르는 사건을 버린다.
// 1.47: thread 없는 감시 사건의 FlowEvent.repo(선택, 옛 기록 기본 없음).
// 1.48: 자동화 결과·최근 기록·routine_runs, 임무 blocked_reason(agent wire 변화 없음).
// 1.49: rollout source_machine과 전송 단계/bytes 진행. --from은 기존 미리 복사 경로다.
// 1.50: 프로젝트를 받는 요청의 `project`를 생략할 수 있다(비면 host가 맡은 프로젝트 하나로 채운다)와 `Instance` 보기(plan §8.288).
// 옛 host는 빈 `project`를 이름 형식 오류로 거절하므로 1.49 host에는 이름을 채워 보낸다(CLI는 계속 채운다).
// 1.51: rollout의 복구 중/복구 완료/복구 실패와 guard 영수증.
// 1.52: 자동화/임무 TOML 변환, 후보 적용 대기, 깨움 작업 시간 보기.
// 1.53: 웹 전용 rollout 조회 요약 사건과 배포 종료 앱 안 알림. 시작 권한은 그대로다.
// 1.54: 자동 시작 승인 범위·thread holds·시작 actor.
// 1.55: peer 판정/yes를 거치는 사람 터미널 rollout과 자동화의 배포 제안.
// 1.56: 보고서를 낸 thread(`LibraryPublish.from_thread`, `LibraryReport.from_thread`·`LibraryView.from_thread`, 사용자 요청 10-20).
// 옛 host는 요청 칸을 버려 경로·이름 추론도 하지 않고 답에서 생략해 웹이 번호 없이 그린다. 옛 front는 버린다.
// 1.57: pane_chat 선택 before, ChatView before/history, ChatMessage id. chat_pages.v1 agent만 앞 쪽을 읽는다.
// 1.58: 자동화 상세(RoutineView.queue, RoutineRuns.source), 변환 미리보기(AutomationConvert.dry_run·plan_sha256),
// 막힌 `do.message` 큐 풀기(AutomationUnblock), 웹 `/api/v1/me`의 front_api. 옛 host는 dry_run을 버리고 변환하므로 웹은
// me.front_api가 1.58 이상일 때만 미리보기를 보내고, 옛 host는 새 요청을 모르는 요청으로 거절한다.
// 1.59: `thread_diff`(thread worktree의 바뀐 파일·patch, plan §8.305). 그 머신 agent의 diff.v1이 읽는다. 옛 host는 모르는 요청으로
// 거절해 웹이 변경 파일 카드를 그리지 않는다.
// 1.60: 할 일 보기(`Tasks`→`TaskBoard`, TaskView `line`·`raw`·`block_sha256`·`parent`·`problems`, 사건 `tasks`). 옛 host는 새 칸을
// 생략하고 새 요청을 모르는 요청으로 거절한다. 사건 `tasks`는 1.60 이상과 합의한 CLI 연결에만 보낸다.
// 1.61: 대화 정리 표지(`AgentStatus.compacting`)와 대기 메시지 「지금 보내기」의 정리 중 거절(`SteerRefusal::Compacting`, plan §8.309),
// 정리된 자리 `ChatRole::Compact`(front가 `pane_chat.compact`로 청할 때만, 옛 front는 모르는 role로 답을 읽지 못한다).
// 옛 host는 표지를 보내지 않아 웹이 정리를 모르고 전처럼 보낸다(harness가 정리 뒤 읽는다). 옛 웹은 새 칸을 버리고, 모르는 거절에는
// 까닭 글 없는 실패 줄을 그린다(옛 `refusalText`에 기본 갈래가 없다).
// 1.62: 할 일 편집(`TaskEdit`→`TaskEdited`, `TaskLog`, `TaskLogPrune`, TaskView `suggestion`, TaskBoard `text`). 옛 host는 새 요청을
// 모르는 요청으로 거절해 웹이 편집 단추를 그리지 않고, 새 칸은 생략한다.
// 같은 버전에 MachineView.pr_tracking(선택)을 더한다(t-0492). 옛 host는 생략하고 옛 front는 버린다.
// 1.63: 할 일 thread 연결(`ThreadStart.link_task`·`task_block`, `ThreadStartPreview`, TaskOp `add.thread`, TaskView `attention`,
// plan §8.316). 옛 host는 새 칸을 버려 연결하지 않고 새 요청을 모르는 요청으로 거절해 웹이 맡기기 단추를 그리지 않는다.
// 1.64: 자동화가 띄운 thread 표지(ThreadView `automation`·`automation_title`, plan t-0475 A1). 옛 host는 생략해 웹이 막대·표지 없이
// 일반 줄로 그리고, 옛 front는 버린다.
// 1.65: 자동화 A2의 기억 사본과 끝남 예정(RoutineView.memory·closing). 옛 host는 생략한다. Agent link 변경 없음.
// 1.66: account_import/list/remove·thread_start_account·ThreadView.account(plan §8.320).
// 1.67: pane 컨텍스트 사용량(`AgentStatus.context`: used·window·percent·compaction, plan §8.321). 옛 host는 생략해 웹이 입력칸
// 게이지를 그리지 않고, 옛 front는 버린다. 입력 진단 `InputReceiptMethod::SlashCommand`(옛 host는 그 진단 줄만 버린다).
// 1.68: 입력칸 「/」 목록(`pane_commands` → `CommandList`), 대화의 harness 명령 줄(`PaneChat.commands`, `ChatRole::Command`·
// `CommandOutput`, plan §8.323). 옛 host는 `pane_commands`를 모르는 요청으로 거절해 웹이 목록 없이 보내고, 명령 줄을 싣지 않는다.
// 1.69: 특수 패널·임무·평가자 제거. 옛 요청은 한 판 동안 제거 안내(목록은 빈 목록).
// 1.70: host 로그인·기본 계정 관리, PaneView.account, coordinator 계정 실행 참조(account_auth.v2).
// 1.71: task 첨부(plan §8.327): `POST /api/v1/projects/<p>/uploads`·`GET …/uploads/<이름>`, 보고서 주소 풀기 `library_resolve`.
// 옛 host는 그 주소·요청이 없어 웹이 붙이기 단추를 그리지 않는다(첨부 줄은 메모 글이라 옛 host에서도 그 줄을 글로 보인다).
// 1.72: thread 질문 카드(ThreadView `questions`: `## Questions`의 질문·선택지·답, 요청 `ThreadAnswer`, plan §8.329). 옛 host는 생략해
//       웹이 카드·칩을 그리지 않고, 새 요청은 옛 host가 모르는 요청으로 거절한다. Agent link 변경 없음.
// 1.73: task 저장소 칸(plan §8.330): `TaskView.repo`·`TaskOp` Add/Update `repo`·`TaskBoard.repos`, 「바로 시작」 미리보기
// `repo`·`local_machine`·`machine_order`. 옛 host는 생략한다. Agent link 변경 없음.
// 1.74: host 내부 감시의 host_issue/host_recovered 앱 안 알림. 옛 CLI에는 보내지 않는다.
// 1.75: task 모델·머신 칸(plan §8.335): `TaskView.profile`·`machine`(owner `모델@머신`을 나눈 값), `TaskOp` Add/Update
// `profile`·`machine`. 표기는 그대로다. 옛 host는 새 칸을 생략·무시하므로 웹은 owner 글로 보낸다. Agent link 변경 없음.
// 1.76: 자동화 편집(관리 GUI W2, plan §8.342): `automation_read`·`automation_validate`·`automation_save`·`automation_delete`·
// `automation_restore`·`automation_run`, `Routines.trash`, 오류 코드 `conflict`, 명령 승인(`routine_approve`)의 웹 Controller 허용.
// 옛 host는 새 요청을 모르는 요청으로 거절하고 `trash`를 생략해 웹이 편집·지금 실행·지운 목록을 그리지 않는다. Agent link 변경 없음.
// 1.77: 운영 화면(관리 GUI W4, plan §8.343): `project_settings`·`project_repo_edit`·`thread_resolve_preview`·
// `library_prune_apply`, `Posts.muted`, `events.tail`, 웹 events `inbox`. 옛 host는 새 요청을 모르는 요청으로 거절해 웹이 설정·저장소
// 페이지, 끝내기 미리보기, 보고서 정리 실행, 최근 흐름 사건을 그리지 않는다. Agent link 변경 없음.
// 1.78: 「답할 것」(plan §8.345): `Asks`·`AskHandle`·`AskForget` → `Asks`, 사건 `asks`, 질문 본문(ThreadQuestion `body`·
//       QuestionChoice `body`·ThreadQuestions `files_base`). 옛 host는 생략하고 새 요청을 모르는 요청으로 거절해 웹이 확인 필요 post·
//       답한 것 없이 질문만 보인다. Agent link 변경 없음.
// 1.79: host 계정 화면(관리 GUI W5a, plan §8.351): 웹 조작 기기의 `account_login`·`account_login_status`·`account_login_cancel`·
// `account_default`, 새 `account_login_confirm`, `AccountView`의 메일·plan·인증 시각·만료·`health`, `AccountLoginView`의
// `expect_email`·`email`, 웹 events `accounts`. 옛 host는 웹 계정 요청을 거부하고 새 칸을 생략해 웹이 목록만 그린다. Agent link 변경 없음.
// 1.80: 머신 등록·웹 공개·보고서 올리기·키 교체(관리 GUI W5b, plan §8.355): 웹 조작 기기의 `enroll_open`·`enroll_pending`·
// `enroll_approve`·`machine_revoke`·`web_publish`·`web_publish_off`·`library_rotate`, 새 `enroll_close`·`library_upload_publish`(+ 웹
// 올리기 주소), `Pending.open_until_ms`, 웹 events `enroll`, 마지막 조작 기기 폐기 거부. 옛 host는 웹 요청을 거부해 웹이 그리지 않는다.
// Agent link 변경 없음.
// 1.81: profile·safety·작업 root·hook(관리 GUI W5c, plan §8.357): `safety_show`·`safety_set`(웹은 yolo·start_threads·trust_screens·
// coordinator_deploy만), `profile_admin`·`profile_plan`·`profile_apply`(claude·codex·shell만, custom 명령·env 칸 없음),
// `work_root_show`·`work_root_check`·`work_root_set`, `hook_status`·`hook_set`. host.toml 판 대조로 동시 편집은 conflict.
// Agent link: 새 기능 work_root.manage.v1·hook.manage.v1(`AgentRequest::WorkRoot`·`CodexHook`), 알리지 않은 agent에는 보내지 않는다.
// 1.82: 웹 배포·재시작(관리 GUI W6a, plan §8.361): 웹 조작 기기의 `rollout_start`(응답은 `rollout_cards`)·`rollout_status`, 새
// `rollout_plan`(빌드 머신 후보의 provenance·SHA·dry-run과 대상)·`rollouts`·`deploy_jobs`, `deploy_start`·`deploy_status`의 재시작
// (응답은 `deploy_jobs`). 웹은 실행 파일을 올리지 않는다. 옛 host는 웹 요청을 거부해 웹이 「배포」를 그리지 않는다.
// Agent link: 새 기능 deploy_candidate.v1(`AgentRequest::DeployCandidate`), 알리지 않은 agent에는 보내지 않는다.
// 1.83: 등록 계정 사용량 HTTP /api/v1/account-usage(A2, plan §8.363). Agent link account_quota.v1은 비밀 없는 원격 관측만 읽는다.
// 1.84: 질문 연결 post 자동 처리·채팅 답의 처리 표시(`post_handled` → Done), `Post.handled` 선택 칸(plan §8.366).
// 옛 host는 새 요청을 모르는 요청으로 거절하고 상태 칸을 생략한다. Agent link 변경 없음.
// 1.85: task 예약·기동 연결·완료 보관, task ID(plan §8.367). 옛 host에는 새 조작을 보내지 않는다.
/// 1.86: 작업 요약에 순서를 유지하는 큰 작업 목록(progress)과 완료·진행·대기 상태를 더한다.
/// 1.87: coordinator 구조화 질문·영속 q-ID와 부분 답, ask_answer·question_reply를 더한다. Agent link 변경 없음.
// 1.88: 머신 상세(웹 머신 추가 M0, plan §8.372): `MachineView`의 `arch`·`software`·`sha256`·`software_differs`·`features`·
// `selfcheck`. 옛 host는 생략해 웹이 OS만 보인다. Agent link: hello의 선택 칸 `sha256`(옛 agent는 보내지 않고 옛 host는 버린다).
// 1.89: task 표시 ID(d-0001)·ID 선택자·TaskLog.task(plan §8.373). ULID와 기존 제목 입력은 유지한다.
/// 1.90: install_approve의 계획/실제 범위 hash 결속. raw 승인서는 private executor가 전달한다.
// 1.91: 자동화 thread 출처 상세 ThreadView.automation_trigger(선택), plan §8.377.
// 1.92: 「직접 설치」 안내(웹 머신 추가 M1, plan §8.383): 조작 기기의 `enroll_guide` → `EnrollGuide`(host agent 연결 주소 후보·host
// 지문·판). 옛 host는 모르는 요청으로 거절해 웹이 주소 자리에 `<host 주소>`를 둔다. Agent link 변경 없음.
// 1.93: SSH 머신 추가 M2(plan §8.384): `machine_setup_start`·`machine_setup_trust`·`machine_setup_choose`·`machine_setup_cancel`
// (조작 기기·세션 밖 사람)·`machine_setup_list`(Reader도) → `MachineSetup`·`MachineSetups`, 진행은 웹 `enroll` 사건. 옛 host는 모르는
// 요청으로 거절해 웹이 「SSH로 추가」를 그리지 않는다. Agent link 변경 없음.
// 1.94: 보고 기반 병합 대기·병합 중 표지(ThreadView·TaskThread·TaskReservation.stage, plan §8.385). Agent link 변화 없음.
/// 1.95: 보고서 판마다 영속 r-ID·판 목록·보존 용량을 더한다. 기존 이름·thread 참조는 최신 판이다.
/// 1.96: 질문 안 보고 판 보기와 기본 검수 카드·답한 기록의 r 참조를 더한다.
// 1.97: task_edit.user_request(선택): 사용자 지시 근거를 남긴 모델·머신 변경과 미기동 예약 유지, plan §8.389.
// 1.98: 명시한 한도 초과 시작(thread_start.over_limit·user_request, ThreadView.over_limit).
// 1.99: 질문 문법 누락·글자 불일치 경고(ThreadQuestions.format_warning)·선택지 뒤 설명(ThreadQuestion.after). host는 해당 카드 답을 거부한다.
/// 1.100: 배포 감시의 웹 응답(관리 GUI W6c, plan §8.402): 실행 신원 `RuntimeIdentity.web`(host가 연 웹 주소)과 감시 기록
/// `DeployGuardView.pending_web` 선택 칸. 새 host 감시는 실행 신원이 맞아도 그 웹의 `/api/v1/me`가 답해야 새 판 준비다.
/// 재시작만 하는 rollout `RolloutSpec.restart`·`RolloutCard.restart`(웹은 1.100 미만 host에 재시작을 그리지 않는다).
/// Agent link는 1.11 그대로다: host가 같은 머신 agent의 Welcome 신원에만 싣고, 옛 agent·옛 감시는 모르는 칸을 버린다.
/// 1.101: 조작 기기 passkey(관리 GUI W7): 공개 주소로 연 조작 기기의 승인 필요 동작은 `passkey_required`로 거부하고
/// `/api/v1/passkey/approve`(사용자 확인 UV)로만 한다. `/api/v1/me`의 `passkey`, `DeviceView.passkey`, 등록 `/api/v1/passkey/register`
/// (짝지은 뒤 10분 안). loopback 화면과 CLI는 그대로다. 옛 웹은 오류 글을 보인다. Agent link 변경 없음.
/// 1.102: host 공통 계정 풀·프로젝트 참여·자동 배정과 내구 대기. Agent link는 그대로다.
// 1.103: SSH 머신 추가 M3(plan §8.420): `machine_setup_plan{job, settings}`(aaa 전송·확인과 원격 install 계획)·`machine_setup_apply{job,
// plan_sha256}`(host 서명 승인 → 원격 적용·grant 등록), `MachineSetupView`의 `settings`·`review`·`install`과 새 단계. 옛 host는 모르는
// 요청으로 거절해 웹이 설치 설정을 그리지 않는다. Agent link 변경 없음.
// 1.104: 보고의 진행 목록 자동 반영과 현재 활동의 시작 시각(progress_since_ms).
// 1.105: thread 보류(plan §8.426): `thread_park{now, note, user_request, cancel}`·`thread_unpark{machine, repo, dry_run}` →
// `Thread`·`UnparkPreview`, 상태 `parked`·묶음 `parked`(「보류」), `ThreadView.park`. 옛 host는 모르는 요청으로 거절해 웹이 보류
// 단추를 그리지 않는다. Agent link 변경 없음(기존 diff.v1·git watch 조회·ThreadPrepare base를 쓴다).
// 1.106: task_archive의 검색·저장소·상태·페이지, task_log의 검색·저장소·복원됨 거르기.
// 같은 1.106에 RoutineView·AutomationDoc·AutomationTrashEntry.web_read_only_reason(선택)을 더한다(t-0735).
// 옛 host는 생략, 옛 front는 무시한다. 웹 변경 거부는 host가 시행하며 Local CLI는 유지한다.
// 1.107: RoutineView.short_id의 프로젝트별 영속 자동화 번호(선택).
// 1.108: WebPublishPort(사람의 host CLI): 명시 포트 변경·저장 주소 이전·옛 푸시 구독 정리.
// 옛 host는 모르는 요청으로 거부한다. Agent link 변경 없음.
// 1.109: AgentStatus.model_observation의 마지막 실행 모델·effort·관측 시각(선택).
// 1.110: 완료 보관의 모델·머신·완료 기간 거르기와 전체 선택지. 옛 host에서는 새 필터를 숨긴다.
// 1.111: 저장소 workspace 지표 조회. agent는 workspace_metrics.v1 선택 기능으로 협상한다.
// 1.112: SSH 머신 추가 M4: Windows SCM·보호 stdin. 서비스 암호는 웹 확인 창의 일회 입력만 받으며 작업·응답에 싣지 않는다.
// 1.113: 예약의 앞 할 일(QueueOp::Reserve.after, TaskReservation.after·after_short_id). 앞 할 일이 완료 보관된 뒤 자리 대기에 든다.
// 옛 host는 모르는 칸을 버려 바로 시작하므로 웹·CLI는 1.113 미만 host에 앞 할 일을 보내지 않는다. Agent link 변경 없음.
// 같은 1.113의 웹 선택 query compression=gzip.v1과 snapshot/history compression metadata(t-0876).
// 1.114: rollout의 플랫폼별 후보·대상별 고정 SHA. 옛 host에는 artifacts를 보내지 않는다.
// 1.115: MachineHealth.info 표시 전용 시스템·harness 판. 옛 agent·host는 선택 칸을 생략·무시한다. AGENT_LINK는 유지한다.
// 1.116: 보고 판 보관함(LibraryArchive·archived)과 별도 용량(archived_size). 완료 보고는 기본으로 내 보고서에 올린다.
// 1.117: WorkspaceAccess·WorkspaceAccessSet와 시작 미리보기의 머신별 자동 배정 허용.
// 1.118: coordinator auto mode 상태·자동 답 원장·재판단 요청. harness 권한은 바꾸지 않는다.
// 1.119: LibraryMarkRead로 확인한 보고서 목록을 한 번에 읽음 처리한다.
// 1.120: 자동화 schema 2·실행 원장·입력 결과 연결. 옛 routine API는 호환 어댑터다.
// 1.121: 원격 저장소별 main 지표·workspace 공통 개수, branch 선택 제거. agent 기능 workspace_metrics.v2.
// 1.122: LibraryReport.repo — 보고서 저장소 거르기. 경로 대신 할 일과 같은 이름을 보낸다.
// 1.123: AutomationCondition.min_open_threads — 일정의 열린 일반 thread 최소 개수.
// 1.124: 하단 Claude의 등록 계정 상태줄 관측과 UsageProblem의 관측 대기·오래됨·단절·미지원·접근 거부.
// 1.125: MachineRename — 등록·pane을 유지하는 머신 이름 변경과 참조 이전.
// 1.126: 완료 보관의 정렬(TaskArchiveQuery.sort: 끝난 날짜·시작 날짜·번호, 내림차순)과 ArchivedTask.started_ms. 기본은 끝난 날짜순이다.
// 1.127: WorkspaceQuery.selected_run_id와 WorkspaceDashboard.selected_run. 필터 밖 기준 실행은 같은 workspace 원장에서 조회한다.
/// 1.128: 사람 전용 account_rename, 금고 재암호화와 계정 참조 이전.
// 1.129: harness별 계정 자동 배정. 그룹·모델·프로젝트 참여를 없애고 판단 불가 사용량도 시작한다.
// 1.130: threads의 상태 거르기·커서 페이지·목록 본문 축소. CLI·웹은 next_after를 끝까지 읽는다.
// 1.131: 완료 보고의 후속 원장과 thread_followup의 연결·사유 기록.
// 1.132: QuestionChoice.letter·ThreadQuestion.source_number — 보고의 글자·번호 보존과 답한 질문 재보고 연결. picks는 배열 위치다.
// 1.133: ThreadAnswer·AskAnswer·QuestionAnswerView.comments — 질문별 직접 답과 의견. text는 옛 공통 답을 유지한다.
// 1.134: TaskOp::AppendNotes·TaskEdited.warnings — 메모 추가와 교체 경고.
// 1.135: PR 조회·자동화 source·상태를 제거한다. branch 정리는 원격 main 포함 판정을 쓴다(t-1203).
// 1.136: 완료·보관·삭제한 할 일의 대기 예약 종료와 구판 예약 회수(t-1200). wire 형식은 그대로다.
// 1.137: 보고서 탭 줄 새로고침과 저장소 줄 버튼 배치(t-1201). wire 형식은 그대로다.
// 1.138: DiffQuery.full_context·DiffView.full_context — 파일별 전체 맥락 지연 읽기와 미지원/잘림 구별.
// 1.139: 대화·터미널에서 고른 글을 출처와 함께 입력 초안에 인용(t-1204). wire 형식은 그대로다.
// 1.140: host 작업 기록 통합 검색과 검색된 원문 판 열기(t-1205).
// 1.141: E2E12 네이티브 소켓 재연결·연결 중 취소 검증(t-1211). wire 형식은 그대로다.
// 1.142: 답보다 늦은 첫 trust 관측의 중복 질문 방지(t-1212). wire 형식은 그대로다.
// 1.143: 할 일·thread별 자동 병합 — AutoMergeSet·TaskView/ThreadView.auto_merge·TaskAction::AutoMerge(t-1214).
// 1.144: AutoDecisionForget — 자동 결정 기록 지우기·모두 지우기(t-1223). 옛 host는 모르는 요청으로 거절한다.
// 1.145: InboxItem.short_id 표시 별칭. id는 기존 저장 키이며 InboxDone은 두 ID 모두 받는다(t-1228).
// 1.146: LibraryRead·LibraryChunk로 library 파일 bytes를 조각 읽는다.
// 1.147: 아이디어 — Idea* 요청·응답과 웹 events `ideas` 사건(t-1260). 옛 host는 모르는 요청으로 거절한다.
//        「나중」 탭을 없앤다: TaskBoard.notes_files·ProjectSettingsView.task_notes를 빼고 `task_notes.add|remove` 설정을 거절한다.
// 1.148: 머신 독점 예약·자동 배정 비중 — MachineReserve·MachineRelease·MachineWeightSet, MachineView.reservation·weight,
//        ThreadStart.ignore_reservation(t-1265). 옛 host는 모르는 요청으로 거절한다.
// 1.149: 등록 Claude의 OAuth 사용량 출처(claude_oauth). agent로는 보내지 않는다.
// 1.150: 여러 선행 예약(after_all). 모두 완료 보관된 뒤에만 시작한다. 구판 단일 after는 유지한다.
// 1.151: 요청 기기 전용 원격 계정 로그인·코드 전달.
// 1.152: AgentStatus.provider_turn의 native 오류 원인·실행 세대·turn 시각(선택).
// 1.153: 아이디어 thread의 새 판·읽음·알림(t-1412).
// 1.154: UsageWindow.observed_at·problem 선택 필드: 창별 관측 상태. 구판은 계정 시각·오류를 쓴다.
// 1.155: Claude 조회용 독립 로그인과 창별 입력 미제공·조회 상태(선택). 옛 host에는 새 로그인 요청을 보내지 않는다.
// AGENT_LINK 1.11에서 QuotaSnapshot.input_missing 선택 필드: 옛 agent는 생략하고 옛 host는 버린다.
// 1.156: 계정 등록 메일과 account_email 수정. 옛 host에는 메일 입력을 보내지 않는다.
// 1.157: 계정 요금제 목록·선택, 자동 감지와 사용자 선택 분리, 5시간 창 유무.
// 1.158: provider별 모델 켜기·끄기 `model_admin`·`model_set`(t-1509). 끈 모델은 profile model 칸에서 거절한다. 옛 host는 모르는
// 요청으로 거절해 웹이 「모델」을 그리지 않는다. Agent link: 같은 1.11의 선택 기능 model_catalog.v1(`AgentRequest::ModelCatalog`).
// 1.159: ModelObservation.speed(fast·ultrafast, 선택, t-1511). 옛 agent는 생략하고 옛 front는 버린다. AGENT_LINK는 유지한다.
// 1.160: 할 일 확인 카드의 근거와 직접 처리(task_attention_answer). 옛 host에는 새 요청을 보내지 않는다.
// 1.161: asks의 가벼운 색인·원문 페이지와 ask_history 단건 조회. 구판 요청은 전체 응답을 유지한다.
// 1.162: 아이디어 그림 붙이기 `idea_attach`·`idea_attached`, IdeaNote.media·media_bytes(선택, t-1575). 옛 host에는 새 요청을 보내지 않는다.
// 1.163: 아이디어 진행 모델 `idea_model`, IdeaSummary.profile(선택, t-1581). 옛 host에는 새 요청을 보내지 않는다.
// 1.164: 예약의 지정 계정(QueueOp::Reserve.account·TaskReservation.account). 구판 예약은 자동 선택.
// 1.165: coordinator hook의 inbox 알림 조회 `inbox_hook_notice`(t-1627). 옛 host는 모르는 요청으로 거절하고 agent는 조용히 넘긴다.
// 1.166: 자동 답은 이력 대신 question_answered(id·complete)를 반환한다. 구판 CLI에는 done을 보낸다.
// 1.167: 계정 목록의 Codex 인증 만료 예정·마지막 갱신·이어진 갱신 실패(AccountView.token_expires_ms·refreshed_ms·refresh_failure,
//        선택, t-1688). 옛 웹은 버린다. AGENT_LINK·SESSION_IPC는 유지한다: AccountRefreshed.status·code 선택 필드는 옛 agent·session이
//        버리고 503을 쓴다.
// 1.168: host 전체 보고서 보존 설정 조회·저장(library_retention·library_retention_set).
// 1.169: 계정 이름 변경을 막는 이미지 작업 조회·결과 불명 기록의 사람 확인 정리.
// 1.170: 기획 트리·문서 읽기(design_tree·design_read, t-1894). 옛 host에는 새 요청을 보내지 않는다.
// 1.171: 기획 branch 열기·저장·버리기(design_branch_open·design_save·design_discard), design_read.branch,
//        DesignRepoView.branches(t-1894 2단계). 옛 host에는 새 요청을 보내지 않는다.
// 1.172: 기획 대화 `design_say`, ThreadView.design, DesignBranchView.thread·pending·chat_error, 원격 thread 세션의 기획 읽기·
//        자기 branch 저장 중계(thread_relay_allowed, t-1894 2-2). 옛 host에는 새 요청을 보내지 않는다.
// 1.173: 웹 기획 화면(t-1894 2-3): `design_apply`(main에 반영), `design_branch_open.profile`, DesignChange 줄 수,
//        DesignBranchView.base·pushed_ms·profile·apply·events·edited. 옛 host에는 새 요청을 보내지 않는다.
// 1.174: DesignDocEntry.plans·open·tasks(블록 표지 수와 넘긴 d-ID)와 DesignTree.marks(셌나, t-1894 3-1).
// 1.175: 구현 맡기기 `design_handoff`(할 일·표지 commit·예약, 구현 thread는 `origin/design/<주제>`에서, t-1894 3-2).
// 1.176: main 문서에서 바로 맡기기(`design_handoff`의 빈 branch), DesignRepoView.handoffs(t-1894 3-3).
// 1.177: 옛 아이디어 「기획으로 옮기기」(`idea_move`, IdeaSummary.moved), 아이디어 쓰기 요청(만들기·저장·말·깨우기·넘기기·첨부·모델·복사)은
//        host가 「기획으로 옮겼다」로 거절한다(t-1894 4단계).
// 1.178: 「main에 반영」이 실행 한도에 걸리면 예약한다(DesignBranchView.apply_wait, 예약 취소 `design_apply_cancel`, t-1955).
//        옛 host에는 취소를 보내지 않는다(예약은 새 host만 싣는다).
// 1.179: DesignBranchView.read(agent가 읽은 차이를 실었나: 「main에 들어감」 판정, t-1950).
// 1.180: 자동화 thread 동작의 저장소 펼치기 `AutomationThread.repos = "design"`와 AutomationExecution.repo(선택, t-1960).
//        옛 host는 모르는 칸으로 거절한다.
// 1.181: 기획서 ID(t-1957): `design_ids`(지금 트리의 k-NNNN 목록)·`design_mark_ids`(한 번에 달기), DesignDocEntry.id·id_marked·
//        id_file, DesignTree.ids, DesignDoc.id. 옛 host의 `design_ids` 거절은 웹이 무시한다(링크 없이).
// 1.182: DesignTree.repo·cached(t-1969). 웹은 host의 목록을 먼저 그리고 저장소마다 따로 읽어 실패를 격리한다.
// 1.183: 옛 아이디어를 지웠다(t-1959): Idea* 요청·응답·`ideas` 사건·ThreadView.idea·NoticeView.idea를 뺐다. `idea_links`
//        (n-ID → 옮긴 기획 문서)를 더했다. 옛 host에는 보내지 않는다.
// 1.184: 자기 기획 branch에 CLI 그림 붙이기(`design_attach`, t-1993).
// 1.185: 자기 기획 branch에서 CLI 그림 지우기(`design_detach`, t-1995).
// 1.186: 기획 main 직접 저장(t-2002): `design_save`·`design_attach`·`design_detach`가 origin main에 바로 올린다(`branch`는 사건을
// 남길 대화, 비워도 된다). `design_save.extra`(한 commit의 여러 파일)·`design_attach.name`·`design_read.at`(옛 main 판)·`design_log`
// (문서 이력)·`design_revert`(이 판으로 되돌리기). 「main에 반영」(`design_apply`·`design_apply_cancel`)은 없어졌다고 거절한다.
// 1.187: 실행 중인 thread의 번개 표지 `ThreadView.speed`(t-2011). 옛 front는 버리고 AGENT_LINK는 유지한다.
// 1.188: 메시지의 PTY 입력 단계 `MessageView.input`(선택, t-2031).
// 1.189: 기획 편집과 구현 맡기기는 일반 작업 branch에서 반영한다. 옛 직접 쓰기 요청은 거절한다.
// 1.190: 카드 답의 전달 대기·보류 표지 `QuestionAnswerView.delivery`(선택, t-2111).
// 1.191: 답한 질문 카드 정정(t-2117): `ask_correct`, AskRecord.revisions·thread·correction(AskCorrection).
// 1.192: Antigravity CLI profile, 구독 사용량 `UsageReport.agy`와 재설정 시각 미상인 `ThreadView.limited`(선택, t-2116).
// 1.193: 터미널 WS의 `state=grid.v1` 협상과 `Grid` 상태(t-2128). 요청하지 않으면 기존 `State`를 보낸다.
// 1.194: 할 일의 검수 모델·계정과 시작할 때 확정한 thread 검수 설정(t-2273).
// 1.195: 사용자 지시로 thread 모델 변경(thread_restart.user_request·stop_running, ThreadView.profile_changes).
// 1.196: 열린 thread의 검수 profile 변경과 변경 이력.
// 1.197: 자동화 배정 기본값·검수 모델·예정 시각·승인 범위 변경 사유.
// 1.198: 구현 결정 답의 모델과 그 답으로 할 일 등록.
// 1.199: 머신별 Gemini 사용량과 thread 계정 선택 줄(선택, t-2576).
// 1.200: 로컬 CLI가 선택한 실행 머신에서 agy 로그인 시작·조회·응답·취소.
// 같은 1.200에 Accounts.gemini를 선택 칸으로 더한다. 예전 계정 목록과 함께 읽는다.
// 1.201: 프로젝트 coordinator auto mode·옛 자동 병합을 없애고 할 일·thread별 auto mode(`ThreadAutoModeSet`·`ThreadAutoMode`·
//        `TaskView/ThreadView.auto_mode`·`TaskAction::AutoMode`)로 전환한다. 옛 `AutoModeGet`·`AutoModeSet`·`AutoMergeSet`은 거절한다.
// 1.202: 조작 기기의 전용 WebSocket으로도 머신별 agy 로그인을 연다.
// 1.203: 예약의 본문 자동 갱신 시각(TaskReservation.content_refreshed_ms).
// 1.204: coordinator 착지 창 발급·종료와 착지 도구의 창 대조.
// 1.205: 대기 중인 coordinator 지시를 ID로 철회(thread_message_withdraw).
// 1.206: 열린 보고 질문 철회(question_withdraw)와 별도 철회 기록.
// 1.207: 보고 판 중복 제거(library_compact)·옮긴 판 되돌리기(library_restore)와 정리 사유 「판 수」.
// 1.208: 할 일 보드 바이트 페이지와 보드 없는 편집 영수증. 옛 요청의 응답은 호환한다.
// 1.209: 대기열·context 페이지, 예약 변경 한 건 요약, 예약 미리보기 본문 생략.
// 같은 1.209에 질문 조회의 직접 답 표지(QuestionView.written_answer, 선택)를 더한다.
// 1.210: 머신별 최대 동시 Worker thread 수 설정(MachineMaxThreadsSet·MachineThreadLimit·MachineView.worker_threads·max_threads·
//        ThreadStartPreview.machine_slots·UnparkOption.open/limit)과 프로젝트 전체 max_parallel_threads 집행 제거.
// 같은 1.210에 자동 결정의 근거 참조(AutoDecision.report_id·title·review, 선택)를 더한다. 옛 host는 생략한다.
// 1.211: 머신 `.t/` 칸 목록·주인 없는 칸 삭제(MachineTemp·TempSlot)와 끝난 thread 임시 자료의 삭제 예정 시각
//        (ArtifactStatus.expires_at_ms, 선택). AGENT_LINK 1.11의 선택 기능 thread_temp_sweep.v1(ThreadTempSweep)·
//        ArtifactCheck.expired(선택 칸, 옛 agent는 버린다)를 함께 쓴다.
// 같은 1.211에 ScreenText.cursor_visible(선택, t-3140)을 더한다. 웹은 읽지 않는다.
// 같은 1.211에 할 일 보드 queue에서 목록에 없는 할 일의 끝난 예약 이력을 뺀다(t-3208, 모양은 같다).
// 1.212: 진행 목록의 개수(SummaryMark.steps·StepCount), 도중에 더한 표지(SummaryStep.added), 첫 작업 수·뺀 작업
//        (ThreadSummaryView.progress_start·dropped). 모두 선택 칸이라 옛 host·CLI와 함께 쓴다.
// 1.213: 자동화 실행 목록(AutomationExecutions·RoutineRuns.executions)은 이력 없이 크기로 나누고(RoutineRuns.executions_next),
//        실행 하나의 이력은 AutomationExecution.before·older로 나눠 읽는다. 같은 까닭의 대기는 AutomationRunEvent.repeat로 묶는다.
// 1.214: 음성 API(`/api/v1/voice/`)의 켜기·끄기 `voice`·`voice_set`과 coordinator의 답 `voice_reply`. 옛 host는 모르는 요청으로 거절한다.
// 1.215: 보고서 목록·정리 미리 보기·보관 답의 페이지(`page`). 옛 host는 칸을 무시하고 한 답으로,
// 옛 CLI는 칸 없이 묻는다. `library_archive`의 답은 모양이 그대로고 바뀐 보고서만 싣는다.
// 1.216: 멈춘 thread가 사용자를 기다리는 까닭 `ThreadView.user_wait`. AgentStatus의 진행 보고 칸(percent·progress·progress_at_ms·
//        progress_since_ms)을 뺐다. 옛 쪽은 없는 칸을 빈 값으로 읽고, 옛 agent가 보내는 진행 보고는 host가 버린다(agent link는 그대로).
// 1.217: 예약의 한도 무시 시작과 미완료 선행 확인(thread_start.confirm_after).
// 1.218: 파일 화면 `files_places`·`files_dir`·`files_find`·`files_open`(t-3706). 옛 host는 모르는 요청으로 거절한다.
// 1.219: 규칙 미리 보기 rules_check (t-3717). 옛 host는 모르는 요청으로 거절한다.
// 1.220: 접수한 카드 답의 전달 대기·보류 사유 delivery_reason. 옛 host는 생략한다.
pub const FRONT_API: Version = Version { major: 1, minor: 220 };
/// agent ↔ session host(내부). 세션이 몇 주 이어질 수 있으므로 이전 session host와 호환해야 한다.
/// 1.1: `SessionRequest::Detect`(harness 상태 감지 입력). agent는 1.0 session host에 보내지 않고 `Screen`을 쓴다.
/// 1.2: `SessionRequest::Colors`(색 질의에 답할 화면 색, plan §8.187). agent는 1.1 이하 session host에 보내지 않는다.
// 1.3: 인증 refresh 중계와 재접속 시 메모리 가림 규칙 복원.
pub const SESSION_IPC: Version = Version { major: 1, minor: 4 };
pub const SESSION_IPC_SCREEN_INPUT: u16 = 4;
pub const SCREEN_INPUT_FEATURE: &str = "screen_input.v1";
/// `SessionRequest::Detect`를 받는 첫 SESSION_IPC minor
pub const SESSION_IPC_DETECT: u16 = 1;
/// `SessionRequest::Colors`를 받는 첫 SESSION_IPC minor
pub const SESSION_IPC_COLORS: u16 = 2;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NegotiateError {
    #[error("major 버전이 다르다(host {host}, 상대 {peer})")]
    MajorMismatch { host: Version, peer: Version },
    #[error("상대 버전 {peer}이 너무 오래됐다(host {host}는 minor {min} 이상을 지원)")]
    PeerTooOld { host: Version, peer: Version, min: u16 },
    #[error("필수 기능이 없다: {0:?}")]
    MissingFeatures(Vec<String>),
}

/// host가 상대(agent)의 버전을 받아 쓸 버전을 정한다.
///
/// 규칙(기획서 §4.3, §11): 같은 major 안에서 host는 상대 minor N-1까지 지원한다.
/// 상대가 더 새 minor면 host의 minor로 내려 쓴다.
pub fn negotiate(host: Version, peer: Version) -> Result<Version, NegotiateError> {
    if host.major != peer.major {
        return Err(NegotiateError::MajorMismatch { host, peer });
    }
    let min = host.minor.saturating_sub(1);
    if peer.minor < min {
        return Err(NegotiateError::PeerTooOld { host, peer, min });
    }
    Ok(Version { major: host.major, minor: host.minor.min(peer.minor) })
}

/// 필수 기능이 상대 목록에 모두 있는지 본다. 모르는 기능은 무시한다.
pub fn require_features(required: &[&str], offered: &[String]) -> Result<(), NegotiateError> {
    let missing: Vec<String> =
        required.iter().filter(|r| !offered.iter().any(|o| o == *r)).map(|s| s.to_string()).collect();
    if missing.is_empty() { Ok(()) } else { Err(NegotiateError::MissingFeatures(missing)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    const fn v(major: u16, minor: u16) -> Version {
        Version { major, minor }
    }

    #[test]
    fn same_major_window() {
        assert_eq!(negotiate(v(1, 3), v(1, 3)), Ok(v(1, 3)));
        // 이전 agent(N-1)는 받아들이고 그 minor로 내려 쓴다.
        assert_eq!(negotiate(v(1, 3), v(1, 2)), Ok(v(1, 2)));
        // 더 새 agent는 host minor로 내려 쓴다(갱신 직후 롤링 중 정상 상태).
        assert_eq!(negotiate(v(1, 3), v(1, 7)), Ok(v(1, 3)));
        assert!(matches!(negotiate(v(1, 3), v(1, 1)), Err(NegotiateError::PeerTooOld { min: 2, .. })));
        assert_eq!(negotiate(v(1, 0), v(1, 0)), Ok(v(1, 0)));
    }

    #[test]
    fn major_mismatch_is_explicit() {
        assert!(matches!(negotiate(v(2, 0), v(1, 9)), Err(NegotiateError::MajorMismatch { .. })));
        assert!(matches!(negotiate(v(1, 0), v(2, 0)), Err(NegotiateError::MajorMismatch { .. })));
    }

    #[test]
    fn features() {
        let offered = vec!["terminal.v1".to_string(), "future.thing".to_string()];
        assert!(require_features(&["terminal.v1"], &offered).is_ok());
        assert_eq!(
            require_features(&["terminal.v1", "attach.v1"], &offered),
            Err(NegotiateError::MissingFeatures(vec!["attach.v1".into()]))
        );
    }
}
