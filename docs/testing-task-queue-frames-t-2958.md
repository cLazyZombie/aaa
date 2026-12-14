# 큰 예약 대기열과 프로젝트 요약 검증

예약을 저장한 뒤 대기열 전체를 응답에 넣어 1 MiB 상한을 넘으면 CLI는 실패로 끝났다. 예약·취소·순번 변경은 요청한 항목 한 건에서 메모를 뺀 결과를 반환한다. 선행 조건 같은 나머지 자료도 응답 예산을 넘으면 ID·상태·차례를 담은 요약으로 답한다. 저장된 승인판과 메모는 `aaa task queue --json`에서 전부 읽을 수 있다.

## 함께 확인한 응답

- `task queue`와 `context`는 가린 JSON을 같은 판의 여러 프레임으로 읽는다. CLI는 모든 조각을 이은 뒤 기존 형태로 한 번 출력한다. `context`는 마지막 페이지에서 inbox를 읽음으로 기록하며 `--peek`과 thread pane의 읽기 전용 동작을 유지한다.
- 예약용 `thread_start_preview`는 이미 읽은 메모를 다시 보내지 않는다. 일반 시작 미리보기의 본문 계약은 동일하다.
- `task list`와 웹 할 일 보드는 [기존 페이지 방식](testing-task-board-pages-t-2939.md)을 쓴다. `task_archive`와 `task_log`는 기존 바이트 제한과 커서를 쓴다.
- Front API 1.209의 새 CLI는 이전 호스트의 단일 응답도 읽는다. 구판 CLI의 페이지 없는 `queue`·`context` 조회에는 기존 프레임 상한이 적용된다. 새 호스트와 CLI를 함께 갱신하면 큰 조회를 페이지로 읽는다. host 설정, SQLite 예약 형식, TASKS.md 형식, host·agent 사이 프로토콜은 동일하다.

작은 변경 결과와 별도 조회를 쓰는 저장소의 기존 보드 방식과, 컨텍스트를 한 번에 출력하는 shepherdr의 CLI 사용법을 따랐다. [보드 페이지 설계](testing-task-board-pages-t-2939.md) · [shepherdr 구현](https://github.com/eliasstravik/shepherdr/blob/v0.2.35/src/threads.rs#L3350)

## 회귀 시험

- `task_queue_and_context_read_across_front_frames`는 실제 CLI에서 1 MiB를 넘는 메모로 예약한 뒤 작은 예약도 등록한다. 순번·취소 결과는 한 건이며, 대기열·요약·보드를 읽으면 메모와 승인판이 보존된다.
- `queue_pages_reject_a_changed_revision_and_mutation_receipt_fits`는 예전 단일 프레임의 크기 오류, 메모 외 필드가 큰 경우의 변경 영수증, 상태 변경 뒤 이전 페이지 커서 거절을 확인한다.
- `reading_from_a_thread_pane_keeps_the_coordinator_nudge`는 요약을 읽는 중 알림이 읽음 처리되지 않고 마지막 페이지에서만 기록되는지 확인한다.

웹 E2E 116·136·145는 다중 선행 예약, 기획 편집 요청 예약, 큰 보드의 CLI·웹 조회를 Chromium과 WebKit에서 확인했다.
