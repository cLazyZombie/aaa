# agy 예약 작업의 폴더 신뢰 회귀 검증

agy 1.5.25는 신뢰 창의 질문과 선택지 사이에 권한 설명을 그린다. 단축키 아래에는 모델과 effort를 오른쪽에 그린다.
기존 host는 설명 줄이 없는 모양에서만 경로와 선택을 읽었고, agent는 단축키 줄이 화면의 마지막 내용일 때만 신뢰 창으로 감지했다.
격리한 실제 agy PTY에서 두 줄을 확인하고, 실제 host·agent·session의 시험 화면에 각각 재현했다.

- 선행 할 일이 완료될 때까지 예약이 기다린 뒤 새 worktree를 시작한다. 기존 코드에서는 첫 처리 사건이 `question_shown`이다.
  수정 뒤에는 `agy_workspace_trusted`가 먼저 오고, Enter 한 번으로 brief를 받아 흐름과 감사 원장에 승인 기록이 한 건씩 남는다.
- 같은 화면에서 직접 시작, 다른 머신에서 이어 시작, `trust_screens=user`, No 선택, 다른 경로와 경로 끝 공백을 확인한다.
  경로는 기록된 작업 폴더 또는 실행 머신이 확인한 실제 경로와 대조한다. 최종 입력은 session host에서 같은 ANSI 화면을 다시 확인한 뒤 보낸다.

```sh
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa --test m13 agy_trust::
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa-agent --lib detect::tests::
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa-host --lib trust_screen::tests::
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa --test deps
```
