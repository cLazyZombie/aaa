# 자동화 thread의 짧은 끝내기 검증(t-3392)

규칙은 plan §8.574와 [자동화 보기](automations.md)에 있다. 여기에는 무엇을 왜 시험하는지만 둔다.

- `automation_thread::tests::close_requires_…`: 표지·보고/입력 시각·활동·입력을 엇갈린 판정표. 닫는 표지는 `[완료]` 하나다.
- `automation::start_tests::close_idle_waits_for_people_and_input_but_not_for_the_next_occurrence`: 실제 host·DB에서 근거를 하나씩 넣고 뺀다.
  - 일반 규칙과 저장소 펼치기에 `close_idle`을 더해도 승인 hash가 같고 승인된 채다.
  - 다른 표지, 완료 보고 안의 `## Questions`, 미답 카드, 카드를 빠뜨려 거부된 완료 보고는 열어 둔다.
  - 전달하지 못한 말, 보고 뒤에 보낸 말, coordinator에게 보낸 끝나지 않은 요청은 열어 둔다.
  - 동시 상한에 걸린 다음 차례는 막지 않는다. 표지 없는 옛 기록은 예전처럼 막는다.
  - 입력창에 쓰던 글이 있으면 끝내기를 시작하지 않는다.
  - 마지막 사본에서 처음 본 `[알림]`이면 끝내지 않고 정리도 시작하지 않는다.
- m13 `automation_close_idle_closes_each_spread_thread_and_keeps_unmerged_work`: 실제 host·agent·git worktree 네 저장소.
  시간이 지나기 전에는 닫지 않고, 지나면 저장소마다 닫힌 뒤 다음 차례가 그 저장소에서 뜬다.
  깨끗한 worktree·branch는 지우고, 커밋하지 않은 파일은 worktree째, main에 없는 커밋은 branch로 남긴다. 보고가 없는 thread는 열어 둔다.
  판정 시계 파일만 움직이며 자지 않는다.
- 웹 유닛 `automationChoices`와 E2E 149: 새 thread 규칙에서도 「조용하면 끝내기」를 적고 저장하며 요약에 보인다.

결함 되심기: 새 thread 규칙에서도 규칙 큐를 보면 위의 host 시험(「다음 차례」)과 m13(닫힘 대기)이 실패한다.
입력창 확인을 빼면 host 시험의 「쓰던 글」이 실패한다.
마지막 사본 뒤의 재확인을 빼면 host 시험의 마지막 단언이 실패한다.
