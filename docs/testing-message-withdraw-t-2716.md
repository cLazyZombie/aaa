# coordinator 대기 지시 철회 검증

- `aaa verify -- cargo test --profile verify --locked -p aaa-host --lib withdrawal_and_delivery_exclude_each_other`는
  같은 대기 행의 철회와 전송 시작을 동시 실행한다. 한 쪽만 대기 상태를 벗어나며, 다른 프로젝트에서 조회한 지시·자동
  메시지·카드 답은 철회 대상에서 빠진다.
- `aaa verify -- cargo test --profile verify --locked -p aaa --test m13 coordinator_withdraws_only_before_queued_pty_input_starts`는
  실제 CLI·host·agent·PTY를 연결한다. 확인된 coordinator가 보낸 두 지시 중 첫 지시만 먼저 철회한다. 다시 철회하면
  충돌이 보고되고 기존 알림은 「메시지 철회됨」이 된다. 가짜 agy가 받은 첫 붙여넣기가 둘째 지시인지 확인한다.
  첫 붙여넣기 뒤 본문을 입력창에 그리기 전 시험 연결로 멈춰 전송 시작 상태에서 철회가 거부되는지 확인하고,
  본문을 그린 뒤 원래 지시가 수락되는 것까지 본다.

`schema_upgrade_commits_once_and_rolls_back_on_failure`는 옛 스키마의 대기 행을 가진 DB를 연다. 이행 뒤에도 그 지시는
발신 출처의 검증 기록이 없어 원래 전달 절차를 따른다.
