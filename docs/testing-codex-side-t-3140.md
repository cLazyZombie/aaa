# Codex 사이드 대화 초점 검증(t-3140)

Codex 0.179의 사이드 대화(⌃/)가 초점을 가진 동안 `aaa thread message`가 사이드 입력칸에 쓰지 않는지 본다(12-18 t-3118 사고).

## 화면

- 시험 화면은 Codex 0.179 시험 snapshot(`single_side_chat`·`hide_and_reopen_side_conversation`·`keyboard_pane_widths`·
  `sidebar_new_chat`)의 배치를 손으로 옮겨 aaa-vt에 그린 것이다. 실제 pane 촬영이 아니다. snapshot에는 색과 커서가 없다. 분할선은
  Codex처럼 흐리게 그리고 커서는 시험마다 놓는다. 커서 자리 근거는 Codex 시험의 단언(본 작업 초점 x < 62, 사이드 초점 x = 78)이다.
- 화면은 aaa-vt가 만든 `ScreenText`다. 빈 칸을 `CSI n C`로 줄인 `ansi`와 DECTCEM 커서 보임(`cursor_visible`)이 운영과 같다.

## 시험

| 시험 | 보는 것 |
| --- | --- |
| `aaa-host codex_focus::tests::` | 넓은 화면의 커서 칸 판정, 숨긴 커서·옛 agent(보임 모름)·입력 줄 밖 커서의 보류, 빈 탭 줄(새 사이드 목록) |
| | 한글이 있는 줄에서도 분할선 칸이 맞는지, Command Center처럼 모르는 나눔·분할선 둘의 보류 |
| | 좁은 화면의 전체 화면 사이드(탭 줄·「Side from … to switch」·빈 사이드 안내 글)와 숨은 사이드·대화 속 표의 통과 |
| | 사고 화면: 사이드에 coordinator 글이 남아도 본 작업 입력칸은 빈 칸으로 읽는다 |
| `aaa-host harness::tests::codex_side_conversation_holds_input_until_the_main_composer_has_focus` | 사이드 초점(넓은·좁은 화면): `side_conversation:` 거부, PTY 쓰기 0, 메시지 기록 없음 |
| | 본 작업 초점과 사이드에 남은 글, 좁은 화면의 숨은 사이드: 글과 Enter 한 번씩 써 수락 |
| | 붙여넣은 뒤 초점이 사이드로 옮겨 감: Enter를 쓰지 않고 「본문 입력됨 · Enter 미전송」 |
| `aaa-vt screen_grid_puts_cells_back_where_the_screen_drew_them` | 넓은 글자·줄인 빈 칸 뒤 칸 자리, 흐림, 커서 보임 |

## 고치기 전 실패 확인

- `codex_focus::focus`가 늘 본 작업이라고 답하게 바꾸면 사이드 초점 메시지가 `Accepted`·`Submitted`가 된다(사고 재현).
- Enter 직전 확인만 빼면 초점이 옮겨 간 경우가 `Accepted`·`Submitted`가 된다.
- Codex 입력칸을 예전처럼 줄 전체로 읽으면 본 작업 초점 경우가 `draft_in_box`로 거부된다. 사고 화면 판정은 `Typed`가 된다.
