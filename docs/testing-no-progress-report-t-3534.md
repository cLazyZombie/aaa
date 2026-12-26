# 진행 보고 없애기와 host가 정하는 기다림 검증(t-3534)

규칙은 plan §8.578과 [사용법](usage.md#사용자를-기다리는-thread)에 있다. 여기에는 무엇을 왜 시험하는지만 둔다.

- host 유닛 `user_wait_follows_cards_reports_and_prompts`: 확인창 30초, 답하지 않은 카드, 카드 없는 확인 필요 보고가 기다림이 되고, 답·일하는 중·확인 뒤의 입력으로 끝난다.
  필요성: 답한 뒤에도 빨강이 남거나, 사용자가 할 일이 남았는데 꺼지는 회귀를 잡는다.
- host 유닛 `background_wait_keeps_interim_reports_working`: 배경 작업을 기다리는 중간 보고는 작업 중, 끝난 보고 뒤에 남은 배경 작업은 검토 대기다.
  필요성: 백분율 없이 작업 중을 정하는 하나뿐인 근거다.
- host 유닛 `asking_reports_notify_once_and_interim_reports_are_coalesced`: 실제 `thread_pass`로 중간 보고를 잇달아 고쳐 쓴다. 5분 안의 둘째는 미루고 항목 시각을 옮겨 5분이 지나면 알리며,
  열린 카드와 확인 필요 보고는 미루지 않으며 `waiting on you`를 더하지 않는다.
  Claude의 배경 작업 알림은 몇 번 와도 다시 알리지 않고 확인 필요도 끄지 않으며, 직접 친 말은 한 번 알리고 끈다.
- agent 유닛 `hooks_only_link_sessions_and_never_set_state`의 배경 알림 부분: Claude 2.1.358이 실제로 보낸 꼴, 곧 알림 덩어리뿐인 입력만 `background_notice`가 된다. 다른 글이 섞이거나 `<pasted_content>`로 싸인 알림은 새 말이다. 사람이 덩어리만 그대로 치면 가를 수 없다.
- host 유닛 `codex_message_and_next_end_the_wait_of_an_acked_report`: 실제 메시지·Next 전송 길로 답이 들어가면 기다림이 끝나고, 새 보고의 기다림은 다시 보인다.
- 섞인 판: host 유닛 `old_agent_progress_events_are_dropped`(옛 agent의 사건은 상태를 만들지도 바꾸지도 않는다), CLI 유닛
  `removed_report_command_accepts_every_old_form_and_stays_hidden`, 통합 `codex_hook_cli_reaches_host_and_returns_guidance`(실제 `aaa report`가 조용히 성공한다).
- agent 유닛 `session_start_carries_the_ask_rule_and_the_automation_reentry`: SessionStart에만 넣고 다른 사건·하위 agent·coordinator에는 넣지 않는다.
- 웹 유닛 `threadMark.test.mjs`는 까닭마다의 색을, E2E 159는 실제 host의 카드·답·보고로 PC와 휴대폰의 색과 풍선 글을 본다.
- 진행 보고를 「여기까지 처리됐다」는 신호로만 쓰던 시험(e2e의 Codex 중첩·재시작 복원, m13의 늦은 Notification·재시작, 웹 121·127·158)은 화면 출력이나
  실제 상태로 바꿨다. hook은 agent가 host에 보낸 뒤에 답하므로 그 뒤에 찍은 글이 보이면 앞 사건도 처리됐다.
