# 머신 예약 해제 응답 검증

thread의 `aaa machine release`는 host에서 예약을 푼 뒤 coordinator에게 post를 보냈다. 같은 내용의 알림이 24시간 안에 있으면 post 응답이 거부되어 CLI가 종료 코드 1을 반환했다.

- `machine_reserve::tests::thread_release_replays_the_receipt_and_skips_only_the_duplicate_notice`는 실제 host DB와 post 수신 경로를 쓴다. 같은 요청 ID는 뒤에 건 예약을 건드리지 않고 저장된 성공을 돌려준다. 새 ID의 같은 글은 새 예약을 풀고 성공 영수증을 남긴다. inbox와 알림 중복 판정 원장에는 첫 알림 한 건만 남는다. 원장 삽입 오류를 SQLite trigger로 주입해 예약 삭제와 감사 기록이 함께 롤백되는지 확인한다. 예약이 없거나 주인이 다르면 거부한다.
- `machine_release_cli_succeeds_when_the_coordinator_notice_is_duplicate`는 실험실 host·agent·thread에서 CLI를 실행한다. 두 번의 예약과 해제가 모두 종료 코드 0이고 예약 없는 해제는 1인지 확인한다. coordinator가 보는 해제 알림은 한 건이다. CLI 실행을 마친 pane의 출력 사건으로 기다린다.
