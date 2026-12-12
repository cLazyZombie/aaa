# 강제 시작 기록 보존과 표시 제거(t-2857)

시작 전 승인과 시작 후 기록은 유지하면서 웹과 CLI에만 표시가 사라지는지 확인한다.

- 기존 m13 `explicit_over_limit_start_keeps_queue_waiting_and_requires_coordinator_user_request`에서 실제 강제 시작 뒤 `thread show`·`thread list`·`events`의 일반 출력에 작업 번호와 제목이 남고 표지와 지시 근거가 빠지는지 확인한다. JSON 시작 사건에는 요청자와 지시 근거가 있어야 한다. 기존 승인 거부·예약 대기·재시작 뒤 기록 보존 검사도 유지한다.
- 기존 웹 E2E 129에서 이전 작업 하나에 강제 시작 기록을 넣고 모든 thread 목록과 복원한 상세를 Chromium과 WebKit으로 확인한다. 별도 기동이나 대기 시간을 추가하지 않는다.
