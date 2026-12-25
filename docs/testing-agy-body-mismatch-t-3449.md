# agy 입력이 글을 다 읽고도 멈추는 문제 검증 (t-3449)

agy 입력창에 글을 넣은 뒤 화면의 행을 모두 읽고도 `body_mismatch`로 Enter를 보내지 않은 일이 macOS에서 세 번(44열 14행),
Windows에서 두 번 있었다. 두 OS의 까닭은 서로 다르다. agy 1.6.4를 따로 띄운 PTY에서 Enter 없이 재현했다.

## Windows: 기호가 실제로 빠져 들어갔다

ConPTY는 받은 글을 키 사건으로 바꾼다. 자식이 받은 사건을 `ReadConsoleInputW`로 적었다.

| 글자 | 고치기 전 사건 | agy 입력창 |
| --- | --- | --- |
| ASCII, 한글, `「」` | 글자가 실린 누름 | 보임 |
| `·` `…` `→` `—` `“”` `①` `×` `°` `─` `・` `✓`, 이모지 | Alt 누름(글자 없음) 뒤 Alt 뗌에 글자 | 사라짐 |

agy는 누른 키의 글자만 읽어 뒤쪽 글자가 사라진다. 보낸 바이트와 화면 해석은 글자를 지켰다. 대조가 멈춘 것은 맞는 판정이었다.

ConPTY는 시작할 때 `CSI ? 9001 h`(win32-input-mode)로 키를 `CSI Vk ; Sc ; Uc ; Kd ; Cs ; Rc _` 꼴로 달라고 한다. 이 요청을
무시해 왔다. 이제 session host가 요청을 기억하고, ASCII와 한글 음절 밖의 글자를 그 꼴로 보낸다(`aaa-vt` `Win32Input`).
사람이 웹에서 친 글도, 다른 harness와 셸의 pane도 같은 길을 지난다. 위 글자를 넣어 화면에 몇 번 나오는지 보았다.

| 프로그램(Windows 11) | 고치기 전 | 고친 뒤 |
| --- | --- | --- |
| agy 1.6.4 로그인 화면 입력칸 | 기호가 사라짐 | 모두 한 번 |
| Claude Code 2.1.358 입력창 | 모두 한 번 | 모두 한 번 |
| crossterm으로 키를 읽는 자식(누름) | 기호가 사라짐 | 모두 한 번 |
| cmd, PowerShell | 재지 않음 | 모두 한 번 |

기호의 뗌 사건은 보내지 않는다. agy는 뗌까지 받으면 이모지를 두 번 넣었고, 위 프로그램은 모두 뗌 없이 글자를 받았다. Codex는
시험한 Windows에 없어 crossterm으로 대신했다. vim과 WSL은 재지 않았다.

### 기호 뒤의 Esc

ConPTY는 이 꼴을 한 번 받으면 모든 키가 이 꼴로 온다고 보고, 쓰기 끝의 덜 끝난 열을 다음 글까지 붙든다(Windows Terminal의
`StateMachine::ProcessString`·`_EventEscape`). 기호만 바꿔 보냈을 때 실제 Claude 입력창에서 기호 뒤의 Esc가 두 번 다 듣지 않았다.
따로 누른 Esc, Alt+Esc, Alt+Backspace, Alt와 `[` `]` `O` `P` `X` `^` `_`가 여기에 든다. 쓰기 끝의 이 키들도 ConPTY가 만들던 것과
같은 누름과 뗌으로 보낸다(Alt+Esc는 Esc 두 번). 고친 뒤 Claude에서 Esc 한 번에 `esc again to clear`가 뜨고 두 번에 글이 지워졌다.

- Windows 빌드 26100(11 24H2, Server 2025)부터만 이 꼴로 보낸다. 공개 소스의 옛 conhost(1.14·1.18)는 입력을 256바이트씩 읽고 경계에
  걸린 열을 글자로 흘려 긴 글이 깨질 수 있다. 그런 Windows에서는 전처럼 보내므로 agy의 기호는 여전히 사라지고 제출이 멈춘다.
- Alt를 누른 채 친 기호(`ESC ·`)는 Alt 없이 기호만 간다. Alt와 ASCII·한글 음절은 그대로다.
- 이미 떠 있는 session host는 옛 실행 파일이다. 새로 띄우거나 재시작한 세션부터 적용된다.

## macOS: 글은 맞게 들어갔고 읽기와 대조가 틀렸다

셋 모두 44열 14행에서 재현했다. 운영에서 난 세 번이 각각 어느 것인지는 원문과 화면이 남지 않아 가릴 수 없다.

1. **커서 되돌리기를 무시했다.** agy는 다시 그릴 때 드물게 `CSI n Z`(앞 탭 자리로)를 쓴다. 들여온 vt100에 없어 뒤 글자가 밀리고
   앞 화면의 글자와 섞였다. `CSI Z`와 짝인 `CSI I`를 더했다.
2. **행을 넘친 공백을 몰랐다.** 본문 폭은 열 수에서 3을 뺀 값이다. 행에 남은 칸까지는 공백이 숨고, 넘친 공백은 다음 행 앞에
   보인다. 뒤가 개행이면 빈 행이 하나 생긴다. 40자 커밋 이름에 문장부호가 붙으면 41칸이 꽉 차 이렇게 된다. 이제 숨는 공백과
   넘친 공백을 폭으로 셈해 그 수까지 대조한다.
3. **붙여넣은 글이 접혔다.** 한 번에 붙인 줄이 화면 높이의 절반(최대 15줄)을 넘으면 `[Pasted text #1 +8 lines]`로 접힌다. 14행은
   8줄부터인데 조각 상한이 8줄이었다. 조각 줄 수를 화면 높이에 맞춘다. 요약이 두 행으로 감기면 알아보지 못하던 것도 고쳤다.

보이는 글자나 화면에 드러난 공백의 수가 다르면 전처럼 Enter를 보내지 않는다. 화면만으로 가릴 수 없는 것이 있다. 꽉 찬 행 뒤의
` 뒤`와 `\n 뒤`는 같은 행으로 그려지므로 둘 다 맞는 것으로 본다. 행 끝에서 낱말이 넘어간 것과 개행도 전부터 구별하지 않는다.
원문이 `[Pasted text #1 +8 lines]` 같은 문구를 담고 있으면 접힌 것으로 미리 멈추지 않고 행 전체를 대조한다.

같은 본문 생성기로 잰 결과(붙여넣기 → 모든 행 읽기 → 대조):

| 화면 | 본문 | 고치기 전 | 고친 뒤 |
| --- | --- | --- | --- |
| 44×14 | 줄바꿈 많음 | 13/67 | 67/67 |
| 44×14 | 줄바꿈 적음 | 52/72 | 76/76 |
| 60×12, 83×24 | 섞음 | 재지 않음 | 176/176 |
| 44×14 | 행을 꽉 채우는 경우를 모은 것 | 44/55 | 55/55 |

host의 제출 함수(`submit_traced`)에도 실제 agy를 물려 보았다. Enter는 agy에 넘기지 않고 세기만 했다. 44열 14행에서 65~462자 글
여섯 가지가 모두 원문 대조를 지나 Enter 한 번으로 끝났다. 요약 문구를 인용한 글도 들어 있다.

## 남긴 기록

`agy_draft_wait`의 `body_mismatch`에 첫 차이의 행(0부터)과 종류를 `diff_row=18 diff=char`처럼 남긴다. 종류는 `newline`·`space`·
`char`·`extra`(행이 더 있음)·`missing`(원문이 남음)이다. 본문은 남기지 않는다. 접힌 요약이면 `collapsed_preview`다.
원문이 요약 문구를 인용했으면 둘이 바뀌어 적힐 수 있다. Enter 판정은 같다.

## 남은 것

- agy는 탭을 공백 네 칸으로, U+00A0과 U+3000을 보통 공백으로 바꿔 넣는다. 글이 실제로 달라지므로 전처럼 멈춘다(`diff=space`).
- `CSI ? 7 l`(자동 줄바꿈 끄기)은 여전히 무시한다. 이번 측정에서는 차이를 만들지 않았다.
- Windows에서는 로그인 정보를 읽을 수 없는 세션이라 agy의 로그인 화면 입력칸에서 확인했다. 대화 입력창은 확인하지 못했다.

- 44열에서는 막 띄운 agy의 안내 글이 `Auto mode: edits & safe commands auto-...`로 잘린다. 빈 입력창이 아니라 초안으로 읽혀 글을
  넣기 전에 멈춘다(`agy_prompt_blocked result=draft`). `body_mismatch`와는 다른 문제라 고치지 않았다.
- Windows의 실제 Codex에서는 재지 않았다.

## 시험

- `aaa-vt`: `tab_stops_move_the_cursor_both_ways`, `text_width_counts_cells_like_the_screen`, `win32_input_*`.
- `aaa-session`(Windows): `host::windows_input::typed_symbols_reach_a_program_that_reads_pressed_keys`는 실제 session host와
  ConPTY를 띄워 자식이 받은 누름을 적는다. 기호 뒤에 따로 쓴 Esc, Alt+ASCII
  96자(Backspace 포함), Alt+Esc와 기호 240개의 글도 본다. 인코딩을 끄면 기호가 빠져,
  Esc를 날것으로 보내면 Esc가 오지 않아 실패하는 것을 Windows 11 실기에서 확인했다.
- `aaa-host`: `agy_counts_spaces_that_overflow_a_full_row`, `agy_paste_segments_stay_below_the_fold_limit_of_the_screen`,
  `agy_distinguishes_paste_summaries_from_other_text`, `agy_reads_the_middle_rows_of_a_long_draft_before_one_enter`.

## 참고

- 입력 형식: [Windows Terminal의 명세](https://github.com/microsoft/terminal/blob/main/doc/specs/%234999%20-%20Improved%20keyboard%20handling%20in%20Conpty.md)(MIT).
- 같은 꼴로 키를 보내는 구현: [wezterm](https://github.com/wezterm/wezterm/blob/main/wezterm-input-types/src/lib.rs)(MIT).
- [Alacritty](https://github.com/alacritty/alacritty/blob/master/alacritty/src/input/keyboard.rs)(Apache-2.0)의 키 입력 코드에는 이 꼴이 없다.
