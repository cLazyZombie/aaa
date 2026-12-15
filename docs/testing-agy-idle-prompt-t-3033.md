# agy 컨텍스트 사용률이 붙은 입력창의 전송 검증

agy 1.5.31을 200열 66행 PTY에서 실행하고 세션 설정의 `usageIndicators`에 `context`를 넣었다.
응답 뒤 화면에서 빈 입력 행과 단축키 상태줄 사이에 `ctx 0%`가 붙은 가로줄이 나왔다.
이 화면을 aaa의 VT로 읽으면 기존 판독은 실패했고 수정 뒤에는 빈 입력창으로 판정했다.
당시 운영 장애 8건에는 화면이 남아 있지 않아 개별 원인은 확인할 수 없다.
[Antigravity CLI 설정](https://antigravity.google/docs/cli/reference/#configuration-keys-settingsjson)

- `agy_reads_the_context_divider_in_a_200_by_66_screen`은 같은 VT 크기로 빈 입력창, 두 줄 초안, 알 수 없는 테두리와 승인창을 대조한다.
- `agy_distinguishes_unreadable_screen_shapes`는 화면의 빈 행, 빠진 상태줄, 빠진 입력 표지, 모델 상태줄 아래 빈칸을 구분한다.
- `agy_logs_why_an_idle_screen_blocks_input_without_logging_the_screen`은 화면 판독 실패와 승인창 차단을 구분한다. PTY에 쓰지 않고 입력 사건 원장에 화면 크기와 고정된 사유만 남기는지 확인한다.
- m13의 `coordinator_withdraws_only_before_queued_pty_input_starts`는 실제 host·agent·session과 PTY에서 같은 형태의 테두리가 있는 입력창에 남겨 둔 메시지를 붙여넣고 한 번 제출한다. 철회한 메시지는 PTY에 들어가지 않는다.

```sh
aaa verify -- nice -n 15 python3 scripts/verify.py develop --base origin/main --package aaa-host
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa --test m13 agy_trust::
```
