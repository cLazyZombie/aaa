# Claude 빌드 감시 중 멈춤 알림 검증

t-2514의 점검에서 빌드 결과를 기다리던 t-2488에 멈춤 알림이 나갔다. 알림 다섯 건의 화면에 실행 중인 감시 수가 표시됐다. 기존 agent는 배경 셸의 `backgroundTaskId`를 읽었지만 `Monitor` 응답의 `taskId`는 읽지 못했다.

## 감시 신호

- Claude Code 2.1.335의 설치된 실행 파일에서 `Monitor` 성공 응답의 `taskId`, 일반 출력의 상태 없는 `<event>`, 자연 종료의 `<status>`, 시한 만료의 종료 이벤트와 `TaskStop`의 `task_id`·`task_type`을 대조했다. 해당 형식을 합성 JSONL로 재생했다. [Claude Code Monitor 도구 명세](https://code.claude.com/docs/en/tools-reference#monitor-tool)
- 감시 수는 현재 Claude 프로세스에서 성공한 응답부터 세고 종료 신호가 가리키는 ID를 뺀다. host는 기존 배경 작업 수를 멈춤 감시에 반영한다. 남아 있는 화면 문구는 감시 수에 영향을 주지 않는다.

## 회귀 시험

- `aaa-agent`의 `claude_monitors_run_until_completion_timeout_or_stop`은 기존 파서에서 첫 시작 응답 뒤 기대값 1에 실제 값 없음으로 실패했다. 수리 뒤에는 여러 감시의 시작, 일반 출력, 자연 종료, 시한 만료, 취소와 지난 프로세스 기록을 대조한다. 중복된 종료, 거부된 시작·취소, 시작 응답보다 먼저 온 중지도 검사한다.
- `aaa-host`의 `thread_stall` 실행 시험은 입력창이 쉬고 있어도 감시가 하나 이상 남으면 멈춤 알림이 없음을 확인한다. 마지막 감시가 빠지면 화면에 이전 감시 문구를 남겨 둔 상태에서 기본 90초가 찬 뒤 알림 한 건을 확인한다.
- `claude_monitor_background_follows_the_transcript` E2E는 격리된 aaa agent와 host를 실행해, 대화 기록 추가 뒤 배경 작업 수가 1로 바뀌고 종료 신호 뒤 사라지는 상태 사건을 기다린다.

## 참고 구현

- herdr는 화면 감지에서 현재 상태와 프로세스 종료를 함께 판단한다. aaa에서도 화면으로 읽은 활동과 감시 수명을 각각의 근거로 갱신한다. [herdr 감지](https://github.com/herdrdev/herdr/blob/v0.9.5/src/pane/agent_detection.rs#L314) · [Apache-2.0](https://github.com/herdrdev/herdr/blob/v0.9.5/LICENSE)
- herdr-projects는 ticker가 살아 있는 pane 상태와 진행 보고를 모아 thread 변화를 판정한다. aaa의 멈춤 시간과 중복 알림 상태도 기존 host ticker가 관리한다. [herdr-projects ticker](https://github.com/eliasstravik/herdr-projects/blob/v0.2.35/src/ticker.rs#L575) · [MIT](https://github.com/eliasstravik/herdr-projects/blob/v0.2.35/LICENSE)
- herdr-web-ui의 도구 응답·종료 알림 추적과 배경 대기 방식을 따른다. Monitor가 새로 쓰는 응답 키와 알림 형식은 aaa의 기존 파서에 추가했다. [대화 기록 처리](https://github.com/devswha/herdr-web-ui/blob/aa624cb56f550f9a7dd8bf4d59ed99ffc3921741/server/claude-subagents.ts#L158) · [배경 대기](https://github.com/devswha/herdr-web-ui/blob/aa624cb56f550f9a7dd8bf4d59ed99ffc3921741/server/background-wait.ts) · [MIT](https://github.com/devswha/herdr-web-ui/blob/aa624cb56f550f9a7dd8bf4d59ed99ffc3921741/LICENSE)
