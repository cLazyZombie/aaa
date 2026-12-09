# agy 작업 줄과 카드 답 전달 검증

- `agy_keeps_draft_rows_and_excludes_background_tasks`는 운영 기록의 작업 명령·타이머 줄을 재구성한다. 작업 패널이 테두리 또는 상태줄 앞뒤에 있을 때 빈 입력창을 찾고 같은 문구를 편집기에 입력하면 초안으로 남긴다. 슬래시 메뉴가 열린 화면에서는 빈 입력창을 판정하지 않는다.
- `agy_defers_unwritten_input_until_the_same_empty_pane`은 host에 idle이 남아 있을 때 생성 화면을 읽고 메시지와 카드 답을 대기시킨다. 입력 직전 생성 화면으로 바뀐 경우도 포함한다. 작업 줄만 남은 빈 입력창으로 돌아오면 본문 한 번과 Enter 한 번을 쓴다. 사용자가 이미 입력한 초안은 그대로 두고 카드 답을 거절한다.
- m13의 `coordinator_withdraws_only_before_queued_pty_input_starts`는 실제 PTY에서 타이머 줄이 남은 빈 입력창에 대기 메시지를 넣고, 같은 작업 줄과 나란히 그린 붙여넣기 본문을 확인한 뒤 Enter를 한 번 쓴다.
- 웹 E2E142는 coordinator 연결 알림과 thread 카드가 q-ID를 공유할 때 그 주소로 thread 카드를 연다. 답 전달 대기 중에는 알림이 열려 있고, 전달이 끝나면 같은 알림이 닫힌다. 웹 유닛 시험은 답 기록을 읽은 상태에서 예전 알림 응답이 남아 있어도 q-ID가 답 기록으로 이어지는지 본다.
