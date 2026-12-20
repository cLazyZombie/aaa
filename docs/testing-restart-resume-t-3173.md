# 재시작으로 이은 대화의 이어서 진행과 첫 턴 없는 세션 멈춤 알림 검증(t-3173)

## 사건과 원인

일하던 Codex thread를 `aaa thread restart <id> --profile <다른 모델> --resume --stop-running`으로 다시 띄웠더니 이은 대화가
끊긴 턴을 잇지 않고 입력을 기다렸다. 목록은 「검토 대기」였고 사람이 「계속하라」를 보낼 때까지 약 2분 동안 멈춤 알림이 없었다.
흐름 기록은 `thread_profile_changed` → `thread_restarted resume` → (사람 입력) `thread_prompt_submit` 순서였고, 재시작 직후 inbox에는
앞 `[진행 중]` 보고의 `new report` 한 건만 있었다.

- `--resume`은 brief 안내 없이 대화만 잇는다(`orch/restart.rs`). 이은 harness는 첫 입력 전까지 턴을 시작하지 않는다.
- 새 pane의 agent 상태는 비어서 시작한다: Claude는 SessionStart로 `started`, Codex 재개는 hook 없이 화면으로 `idle`이다.
  진행 보고(percent)도 새 pane에는 없다.
- 그래서 묶음 규칙 5번(`orch.rs thread_group_with`)이 확인하지 않은 앞 `[진행 중]` 보고를 새 보고로 보아 `ready_for_review`가 된다.
  전이 항목은 확인 필요·쉼만 내므로 「idle」 알림이 없다(`transitions.rs writes_item`).
- 멈춤 감시(`thread_stall.rs eligible`)는 harness가 `idle`이고 묶음이 작업 중이거나 첫 보고 전이거나 진행 보고가 있는 쉼일 때만
  봤다. `started`와 이 세션의 진행 보고 없는 검토 대기는 빠졌다.

## 고친 것

- `restart_session`이 다시 띄우기 전에 옛 pane의 상태를 본다. `--resume`이고 brief를 받은 뒤이며 옛 상태가 working·question이면
  띄운 뒤 brief를 대기로 돌리고 `brief_line`에 「이어서 진행」 한 줄을 둔다. brief 배경 task가 입력창 준비·화면 안정을 기다려
  치고, 화면에 그 줄이 보이면 받은 것으로 기록한다. 흐름 사건은 `thread_resume_prompt`다.
- 한 줄에는 끊긴 지점(옛 pane의 마지막 진행 보고와 percent)과 할 일 제목을 줄바꿈 없이 넣는다. 받았는지를 화면에서 이 줄로 보므로
  (`Look.marker`는 한 화면 줄 전제) 진행 보고는 20칸, 전체는 표시 폭 110칸(한글·CJK 2칸 어림, pane 120칸) 안으로 제목을 자른다.
- 일하던 중이어도 보고가 질문·결정·검수·완료(attention)이거나 열린 질문·병합 준비·착지, 진행 보고가 `Waiting for you`·100%이면
  보내지 않는다(턴이 끝나기 직전의 재시작이 질문 카드를 다시 띄우지 않게).
- 보류 해제(자기 줄)와 구현 결정 카드(카드 답)는 보내지 않는다. 쉬던 pane을 이으면 보내지 않는다. 재부팅 복원은 같은 함수를 타므로
  일하던 thread에 같은 줄을 보낸다.
- 세 번 보내도 받았다는 확인이 없으면 기존 brief 규칙대로 `unknown` → 확인 필요 → inbox `waiting on you`다.
- 멈춤 감시는 `started`도 보고, 보고 첫 줄이 `[진행 중]`이고 이 세션의 진행 보고가 없으면 쉼·검토 대기 묶음도 본다. 요약은
  `agent started(첫 턴 없음)이 N초 이상 지속됐다`다. 질문·결정·검수·완료 보고, 병합 준비·착지, 보류·끝냄은 그대로 뺀다.
  같은 멈춤은 기존 DB 기록으로 한 번만 알린다.

## 시험

| 시험 | 보는 것 |
| --- | --- |
| `cargo test -p aaa-host resume_line` | 긴 한글 제목·여러 줄 진행 보고에서도 줄바꿈 없이 110칸 안, `Waiting for you`는 끊긴 지점으로 쓰지 않음 |
| `cargo test -p aaa --test m13 restart_resume` | Claude·Codex 흉내(실제 harness 아님)에서 일하던 pane을 `--profile --resume --stop-running`으로 이으면 응답의 brief가 pending, 새 pane에 줄 한 번, brief delivered·agent working·묶음 working. 쉬던 pane을 이으면 brief delivered 그대로이고 입력 없음, `waiting on you`·`thread stalled` 없음. 일하던 중이라도 `[완료]` 보고면 brief delivered 그대로이고 직접 친 줄만 기록. 긴 제목의 줄은 100~110칸이고 Codex 재개는 hook 없이 화면 대조로 받음. 받은 줄을 버리는 흉내는 brief unknown → 확인 필요 → inbox `waiting on you`. 재부팅 흉내(agent·session host 종료 뒤 새 boot ID)의 자동 복원도 일하던 thread에 줄 한 번 → working |
| `cargo test -p aaa-host thread_stall` | 판정 표(새 시작 started, 이은 세션의 쉼·검토 대기, 진행 중이 아닌 보고·결정 보고·이 세션의 진행 보고 제외, 질문·착지·brief 대기 제외)와 시각 주입 host pass(두 harness 문자열에서 90초 직전 없음 → 한 번 → 같은 멈춤 반복 없음, 결정 보고·열린 질문·착지 중 180초 지나도 없음) |

자동 전송을 끈 사본에서는 세 E2E가 모두 실패했다(이은 세션이 Claude `started`·Codex 상태 없음, 묶음 `ready_for_review`로 남음).
감시의 검토 대기 조건만 뺀 사본에서는 host pass 시험이 알림 0건으로 실패했다. attention 제외를 뺀 사본에서는 두 harness 시험이
`[완료]` 뒤 재시작에서 brief pending으로 실패했다.

새 시작 뒤 첫 턴 없이 쉬는 thread는 묶음이 작업 중 → 쉼으로 바뀌며 기존 전이 항목 `idle`이 먼저 나고, 90초 뒤 멈춤 감시의
`thread stalled`가 한 번 더 난다. harness가 idle일 때의 기존 동작과 같으며 이번에 started도 같아졌다. 실제 Claude·Codex 실행은
이 시험에서 돌리지 않았다(흉내 harness).
기존 `codex_resume_delivery`(Esc로 쉬게 한 뒤 재시작)와 `thread_park`의 보류 해제는 자동 줄을 보내지 않아 그대로다.
