# 막 띄운 agy의 안내 글을 빈 입력창으로 읽기 검증 (t-3455)

agy는 빈 입력창에 실행 모드 안내(`Auto mode: edits & safe commands auto-approved (shift+tab to cycle)` 등)를 그린다. 폭이 모자라면
끝을 `...`로 자른다. aaa는 자르지 않은 글만 알아 이것을 사람이 쓰던 글로 읽고 첫 글을 넣지 않았다. agy 1.6.4를 따로 띄운
PTY(macOS)에서 화면을 떠 확인했다.

## 안내 글을 따로 읽던 곳 셋

| 읽는 곳 | 쓰는 때 | 고치기 전 |
| --- | --- | --- |
| `aaa-host` `AgyDraft` | 제출 직전, 대기 메시지 | 잘린 안내를 초안으로 읽음 |
| `aaa-host` `prompt_box::check`·`box_text` | 첫 글(brief) 배달, 다시 띄운 thread의 대기 메시지 | 80열의 온전한 안내도 초안이나 모름으로 읽음 |
| `aaa-agent` `agy.toml`의 `idle_prompt` | 쉼 상태 판정 | 잘린 안내면 상태를 모름 |

둘째는 색 있는 글(`ScreenText.ansi`)이 빈 칸을 커서 이동으로 줄여 쓰는데 그 칸을 버리고 읽은 탓도 있다. 이제 칸을 되살려 읽고,
host의 두 판정이 `agy_mode_hint` 하나를 쓴다.

## 무엇으로 가르나

두 가지가 함께 맞아야 빈 입력창의 안내다. 하나라도 다르면 전처럼 멈춘다.

1. 맨 아래에 `? for shortcuts`가 있다. 글을 한 자라도, 공백만이라도 치면 사라진다.
2. 글이 아는 안내 세 가지를 폭에 맞춰 그린 모양과 정확히 같다. 본문 폭은 열 수에서 3을 뺀 값이고, 안내가 더 길면 앞에서
   `본문 폭 - 3`자를 남기고 `...`를 붙인다.

2의 식은 24가지 크기(9~120열, 8~40행)에서 뜬 세 안내 모두와 같았다. 편집기 윗 테두리의 길이도 늘 열 수와 같았다.

색과 커서도 보았지만 판정에 쓰지 않는다.

| 표지 | 안내 글 | 친 글 | 쓰지 않은 까닭 |
| --- | --- | --- | --- |
| 색 | 상태줄의 `? for shortcuts`와 같은 색(색 구성 다섯 가지) | 기본색 | `NO_COLOR`면 색이 없다. 명령 인자 안내도 같은 색이다 |
| 커서 | 입력 줄 맨 앞 | 글 끝 | 초안에서 Home을 누르면 같은 자리다. 다시 그리는 동안에는 다른 행에 있다 |

다시 그리는 도중의 화면 54개에서 친 글과 `? for shortcuts`가 함께 보인 것은 없었다.

## 실물 제출

막 띄운 agy를 host의 제출 함수(`submit_traced`)에 물렸다. Enter는 agy에 넘기지 않고 세기만 했다.

| 화면 | 입력창 | 결과 |
| --- | --- | --- |
| 44×14, 44×30, 60×24, 80×24 | 안내 글 | 글을 넣고 Enter 한 번 |
| 44×14 | 쓰던 글 | 쓰지 않고 멈춤(`result=draft`) |
| 44×14 | 잘린 안내와 똑같이 친 글 | 쓰지 않고 멈춤(`result=draft`) |

## 남은 것

- 실행 파일에는 `Best-of-N mode: …` 안내도 있다. 화면에서 보지 못해 넣지 않았다. 이 안내나 새 판의 다른 글이 뜨면 멈춘다.
- 상태 판정(`agy.toml`)은 20열 이상의 화면에서 잘린 안내를 알아본다. 9~19열은 다루지 않는다.
- Windows에서는 재지 않았다.

## 시험

- 화면 자료: `crates/aaa-host/tests/fixtures/prompt_box/agy-screens.json`. 실제 화면 25개이고 편집기 위의 배너만 지어낸 글로 바꿨다.
- `aaa-host`: `agy_tells_the_mode_hint_of_every_size_from_a_draft`, `agy_first_try_types_over_the_mode_hint_but_not_over_a_draft`.
- `aaa-agent`: `agy_mode_hint_of_every_size_is_a_visible_idle_prompt`.
