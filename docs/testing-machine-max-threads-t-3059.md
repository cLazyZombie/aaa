# 머신별 최대 동시 thread 수 설정과 프로젝트 전체 한도 제거 검증

프로젝트 전체 `max_parallel_threads` 집행을 없애고 머신별 최대 동시 Worker thread 수 설정(`FRONT_API 1.210`, 기본 3개·`0~1000`·`unlimited`)으로 전환한 계약은 아래 시험으로 검증한다.

- `aaa-proto` 계약: `typescript_bindings_are_current`가 `MachineThreadLimit`·`MachineSlotUsage`·`MachineView.worker_threads`/`max_threads`·`MachineMaxThreadsSet`·`ThreadStartPreview.machine_slots`·`UnparkOption.open`/`limit`와 생성 `web/src/gen/proto.ts` 일치를 검사한다.
- `aaa-host` 단위 시험:
  - `machine_reserve::tests::machine_max_threads_permissions_cross_project_count_and_auto_order`: 미설정 기본 3개, 사용자(웹 조작 기기·세션 밖 CLI)와 coordinator 모두 조정 가능, worker·읽기 전용 기기·일반 세션 거부, `1001` 거부, 서로 다른 프로젝트의 thread가 같은 머신 한도를 함께 점유, 자동 배정이 한도 찬 머신을 빼고 여유 머신을 선택, `unlimited` 전환 후 재진입을 확인한다.
  - `task_queue::tests::full_machine_does_not_block_queued_auto_task_on_free_machine`: 한도가 찬 머신(`mac-a`)을 지정한 앞 예약이 `자리 대기`로 머무는 동안 여유가 있는 다른 머신(`mac-b`)을 고르는 뒤 자동 예약은 막히지 않고 기동 선점에 도달한다.
  - `task_queue::tests::slot_released_during_queue_scan_does_not_bypass_the_moved_front`: 같은 머신 안에서 앞 예약이 `자리 대기`를 기록한 직후 자리가 풀려도 같은 순회의 뒤 예약이 앞 차례를 추월하지 않는다.
  - `project::tests`·`migrate::convert::e2e`: 기존 `project.toml`에 남은 `max_parallel_threads` 키를 오류 없이 무시하고, `aaa project set ... max_parallel_threads`는 `aaa machine max-threads` 안내와 함께 거부한다.
- `aaa` 통합 시험(`m13`): `thread_park`, `agy_trust`, `automation_start`, `thread_stages`, `task_dependencies`, `task_queue_runs_possible_fifo_after_resolve_without_coordinator`, `coordinator_user_request_changes_choices_without_losing_reservations`에서 머신별 한도 집행, `--over-limit` 강제 시작, 보류·이어 하기, 자동화 제외, `[병합 준비됨]`·`[착지]` 자리 계산을 확인한다.
- 웹 단위·E2E 시험:
  - `web/test/machineLimit.test.mjs`·`web/test/operateModel.test.mjs`: 미설정 기본 3·명시 숫자·무제한 표기, 한도 참 판정, 이어 하기 기본 머신(자리 남은 머신 우선)을 확인한다.
  - `web/e2e/specs/99-machine-workspaces.mjs`·`146-thread-profile-change.mjs`: 실제 host·브라우저에서 기기 정보 「자동 배정」의 동시 thread 한도 편집(`0/3 (기본)` → `0/5` → `0/무제한` → `0/3 (기본)`), 사이드바 머신 목록 `사용 중/한도` 실시간 갱신(`0/5`, `0/∞`, `0/3`), 머신 한도 1에서의 모델 변경 흐름을 확인한다.
