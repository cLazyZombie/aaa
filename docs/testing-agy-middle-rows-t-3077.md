# agy 긴 초안의 가운데 행 대조와 지워진 입력창 회복 검증

## 운영에서 본 두 사례

- 12-16 t-3051: 68열에서 38행 착지 안내를 붙인 뒤 끝부분 20..38행과 앞부분 0..18행만 읽었다. 18·19행을 확인하지 못해
  `no_overlap`으로 Enter를 보내지 않았다.
- 12-16 t-3059: 199열 71행에서 착지 안내 3건이 입력 전 `missing_bottom_border`로 멈췄다. coordinator가 그때 읽은 화면에는
  응답 끝 문단이 한 행씩 밀려 여러 번 겹쳐 있었고, 편집기 상자 자리는 빈 줄이었으며 맨 아래에 `? for shortcuts`만 남았다.
  host 감사 기록상 둘째 실패 3초 전에 Esc 한 번이 들어갔고, 셋째 실패는 agy가 쉬는 상태가 된 지 0.37초 뒤였다.
  같은 pane의 15:47·15:49 짧은 메시지는 정상으로 읽혀 전달됐다. 겹쳐 그려진 원인(agy 부분 다시 그리기의 행 계산)은 재현하지 못했다.

## 실제 agy 1.5.32에서 확인한 동작(격리 PTY, aaa-vt 화면)

- Ctrl+Home·Ctrl+End는 초안 양끝으로 간다. Down은 화면 행(감긴 행 포함) 하나씩 내려가고, 커서가 보이는 마지막 행을 넘을
  때만 창이 따라 내려간다. PageUp·PageDown은 한 행만 움직였다. 마지막 행의 Down과 첫 행의 Up은 이전 입력이 없는 세션에서만
  초안을 바꾸지 않음을 확인했다. 그래서 Up은 쓰지 않고 Down은 마지막 행을 넘지 않게 센다.
  Ctrl+U는 행을 지운다.
- 68열 36행에서 38행 초안은 운영과 같이 끝부분 20..38행, 앞부분 0..18행으로 보였다.
- 쉬는 편집기에서 Esc 한 번은 아래 테두리와 단축키 안내 사이에 `press esc again to rewind`를 남긴다(21초 넘게 유지).
  이 화면은 `missing_bottom_border`로 읽힌다. 이 상태에서 붙여넣기는 편집기에 그대로 들어갔다.
- Ctrl+L은 화면 전체를 다시 그렸다. 대화와 편집기는 그대로였고 Esc 안내 줄은 사라졌다.
- 그리는 동안 읽은 화면은 테두리와 상태줄이 섞여 `missing_bottom_border`가 될 수 있다(배경 작업 두 개 실행 중 1회).
- 9가지 넓은 글자·조합 글자·한국어 로캘 긴 응답에서는 겹쳐 그리기를 재현하지 못했다.

## 고친 동작

- 붙여넣은 초안의 행을 화면마다 절대 행 번호로 모은다. 앞부분이 없으면 Ctrl+Home, 끝부분이 없으면 Ctrl+End를 보낸다.
  가운데가 비면 확인하지 못한 첫 행 앞 두 행부터 보이도록 Down을 한 번의 쓰기로 보낸다. Up은 쓰지 않는다.
- 이동 뒤에는 커서가 목표 행에 온 화면만 쓴다. 이전 화면이 한 번 더 와도 키를 다시 보내지 않는다.
- 모든 행이 있고 이웃한 두 행을 한 화면에서 함께 본 경우에만 이어 붙인 전체를 원문과 대조한다. 겹친 행이 다르면 앞서 읽은
  행을 버린다. 열 수나 전체 행 수가 바뀌면 처음부터 다시 읽는다. 커서 위치를 모르면 움직이지 않고 Enter도 보내지 않는다.
- 쓰기 전 편집기를 읽지 못했고 agy가 쉬는 상태이며 확인창·사용량 한도 화면·생성 표지가 없으면 받음 시한(기본 10초) 동안
  화면 변화마다 다시 읽는다. 맨 아래가 `? for shortcuts`일 때만 Ctrl+L을 한 번 보낸다. 빈 편집기를 다시 읽은 뒤에만 쓴다.
- 이동 키와 Ctrl+L은 Enter와 같은 직접 입력 감시를 받는다. 진단에는 행 범위·읽은 행 수·커서 행·이동만 남기고 본문은 남기지 않는다.

## 자동 검증

`cargo test --profile verify --locked -p aaa-host --lib agy`

- `agy_reads_the_middle_rows_of_a_long_draft_before_one_enter`: 실제 agy의 이동 규칙대로 움직이는 편집기로 38행·보이는 18행을
  재현한다. 붙여넣기, Ctrl+Home, Down 33번 한 번의 쓰기, Enter 한 번의 순서를 확인한다. 이전 화면이 한 번 더 와도 Down을
  더 보내지 않는다. 양끝은 같고 19번째 행만 다른 초안, 이동 중 직접 입력, 이동 뒤 확인창에는 Enter를 보내지 않는다.
  수정 전 코드에서는 실패했다.
- `agy_redraws_an_unreadable_idle_editor_once_before_typing`: 상자가 지워진 t-3059 모양과 Esc 안내 줄은 Ctrl+L 한 번 뒤 전달한다.
  그리는 중 화면은 Ctrl+L 없이 다음 화면에서 전달한다. 다시 그린 뒤에도 읽지 못하면 쓰지 않는다.
  사람이 쓰던 초안과 rewind 선택 목록에는 Ctrl+L도 입력도 보내지 않는다. 수정 전 코드에서는 실패했다.
- 기존 `agy_waits_for_the_complete_draft_and_sends_at_most_one_enter`의 `NoOverlap`은 커서 위치를 알 수 없어 가운데를 끝내
  읽지 못하는 경우로 남겨 Enter 0회를 유지한다. 행 배치가 바뀌는 경우의 순서는 붙여넣기, Ctrl+Home, Ctrl+End, Enter다.
  새 끝부분이 앞부분과 겹쳐 전체가 맞으면 앞부분을 다시 읽지 않는다.

## 실제 agy 전달 확인

host의 `submit_traced`를 그대로 실행하고 agent 응답만 실제 agy PTY 화면과 입력으로 바꿨다(임시 시험, 커밋하지 않음).

- 68열 36행, 38행 본문: 끝부분 20..38 → Ctrl+Home 앞부분 0..18 → Down 33번 → 16..34행, 38/38행 일치 → Enter 한 번, 수락.
- 199열 71행, 한 턴 뒤 Esc 안내 줄: `missing_bottom_border` → Ctrl+L → 빈 편집기 → 붙여넣기 → 일치 → Enter 한 번, 수락(1.4초).

키 동작은 [Antigravity CLI 키 바인딩](https://antigravity.google/docs/cli/using/#keybindings)을 실제 화면으로 확인했다.
붙여넣기와 Enter 분리는 [herdr](https://github.com/herdrdev/herdr/tree/v0.9.5)(Apache-2.0), 확인할 수 없는 초안 보류는
[shepherdr](https://github.com/eliasstravik/shepherdr/tree/v0.2.35)(MIT)의 기존 방식을 따른다.
