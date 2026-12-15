# agy 긴 초안의 줄 수 변경 검증

t-3020이 확인한 두 착지 안내는 같은 열 수에서 17→21행, 22→36행으로 바뀌었다. host가 앞부분을 읽을 때
처음 읽은 끝부분과 행 수가 달라 제출 시한까지 `range_changed`로 남았다.

열 수나 전체 행 수가 달라지면 끝부분을 다시 읽고 Ctrl+Home으로 앞부분을 확인한다. 끝부분이 화면에 없으면
Ctrl+End를 한 번 보낸 뒤 끝부분이 보일 때까지 기다린다. 두 화면의 겹치는 행과 이어 붙인 원문 전체가 일치할 때
기존 경로로 Enter를 한 번 보낸다. 두 이동 키와 Enter에 같은 입력 감시를 적용한다.

`cargo test --profile verify --locked -p aaa-host --lib agy`의
`agy_waits_for_the_complete_draft_and_sends_at_most_one_enter`는 host가 보내는 실제 agent 요청을 받는다.

- 새 앞부분의 총 행 수가 바뀌고 끝으로 이동한 직후에도 이전 화면이 한 번 더 오는 경우를 재현한다.
  붙여넣기 한 번, Ctrl+Home, Ctrl+End, Ctrl+Home, Enter 한 번의 순서를 확인한다. 수정 전에는 `joined_match`에 도달하지 못했다.
- 새 양끝이 겹쳐도 끝부분의 글이 다르면 Enter를 보내지 않는다. 새 끝부분을 읽기 전에 확인창이 뜨면 중단한다.
- 새 앞부분 조회가 끝나기 전에 직접 입력 요청을 완료시킨다. 원문과 일치하는 화면이 뒤늦게 도착해도 자동 Enter는 보내지 않는다.

붙여넣기와 Enter의 분리, 결과를 확인하지 못한 초안의 보존은 기존 구현을 따른다. 키 동작은 공식 키 바인딩을 확인했다.
[herdr 입력 구현과 Apache-2.0 라이선스](https://github.com/herdrdev/herdr/tree/v0.9.5) ·
[shepherdr 메시지 전달과 MIT 라이선스](https://github.com/eliasstravik/shepherdr/tree/v0.2.35) ·
[Antigravity CLI 키 바인딩](https://antigravity.google/docs/cli/using/#keybindings)
