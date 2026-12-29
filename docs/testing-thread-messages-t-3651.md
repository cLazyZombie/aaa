# 예약 시작과 음성 대화 조회 검증(t-3651)

## 예약 시작

웹 실험실에서 머신 한도를 하나로 정하고 그 자리를 채운 뒤, 긴 메모가 있는 대기 예약의 「바로 시작」에서 한도 무시를 확인했다.
수정 전에는 host가 예약을 이유로 거절했다. 오류가 긴 메모 밑에 있어 확인 단추를 누른 화면에서는 보이지 않았다.
수정 뒤에는 앞 할 일이 없는 경우와 앞 할 일을 표시해 확인한 경우 모두 thread가 열렸다. 창을 열고 나서 할 일 내용이 바뀌면 단추 바로 위에 오류가 보였다.

- E2E 116은 지정 계정이 있는 예약의 확인 취소와 시작을 실제 브라우저에서 확인한다. 시작한 모델·계정, 선행 ID와 조작 기기 기록을 대조한다.
- host의 `force_reserved` 시험은 두 시작을 같은 잠금 앞에 세워 자동 시작이 먼저 선점하면 ID가 하나인지, agent 준비 실패 뒤 파일과 승인 내용·순번이 그대로인지, 선행 두 개 중 하나만 확인하면 거절하는지 본다.
- 지정 계정 기동에서 응답이 끊기고 정리 쓰기도 실패한 경우와 기동 성공 뒤 계정 기록만 실패한 경우를 나눴다. host를 다시 열고 같은 pane이 돌아오면 기존 thread와 예약, 계정 연결이 하나로 복구되는지 확인한다.
- m13의 `explicit_over_limit_start_keeps_queue_waiting_and_requires_coordinator_user_request`에서 기존 강제 시작 권한과 사용자 지시 기록을 확인한다.

## 음성 원문

기존 음성 조회 실험실의 GET 경로 목록에 새 주소를 넣었다. 운영 서비스·계정·실제 대화에 연결하지 않는다.

- `every_read_is_behind_every_gate_and_only_get`과 `reads_change_nothing_and_leak_nothing`이 거절 조건과 변경 금지 범위를 다른 조회와 함께 검사한다.
- `thread_messages_preserve_scope_delivery_order_and_missing_bodies`는 같은 시각의 입력과 post를 한 건씩 읽는다. 도중 새 입력이 추가되어도 빠지거나 겹치지 않아야 한다. 정리된 post, 긴 한글 본문의 끝, 이메일·홈 경로 가림, 다른 프로젝트·thread 커서 거절과 읽음 상태를 확인한다.
- `voice_transcript_uses_only_the_threads_own_session_and_negotiated_agent`는 지원하지 않는 agent에 요청을 보내지 않고 현재 세션에만 커서를 전달하는지, 이어 읽던 기록이 사라지면 410인지 확인한다.
- `voice_transcript_preserves_long_blocks_and_skips_non_dialogue`는 합성 Claude·Codex 기록에서 긴 원문과 시각, 작성 중인 끝줄, 같은 줄의 여러 블록, 생각·도구 결과 제외를 확인한다. 표시용 대화에는 기존 길이 제한을 유지한다.

개발 중 입력을 표시용으로 줄이는 위치를 바꾸자 Claude의 알림과 사용자 글을 분리하는 시험이 실패했다. 표시용 파서를 유지하고 원문을 요청할 때만 축약을 생략했다.
목록 개수만큼만 DB에서 읽었을 때 마지막 칸이 차면 이전 쪽을 놓쳤다. 각 색인에서 한 행 더 확인한다.
모의 실행의 idle 사건으로 별도 보고 수집이 예약돼 대화 요청과 섞인 문제는 시험에서 pane을 먼저 준비해 격리했다.
