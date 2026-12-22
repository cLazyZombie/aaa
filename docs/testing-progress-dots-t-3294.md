# 진행 목록 한도와 상태 점 검증(t-3294)

규칙은 plan §8.572에 있다. 여기에는 무엇을 왜 시험하는지와 확인한 결과만 둔다.

## 남긴 시험

- host `summary::tests::report_progress_requires_a_real_section_and_preserves_order`: 독립된 `## 진행` 절만 읽고 설명·딸린 줄을 건너뛴다. 읽을 작업이 없거나 절이 둘이면 까닭을 낸다.
- host `report_progress_keeps_what_fits_and_says_what_it_cut`·`summary_over_a_limit_is_cut_with_a_note`: 한도를 넘어도 목록을 버리지 않고 잘린 것을 알린다.
  필요성: 말없이 버려 옛 목록이 남던 것이 이번 결함이다.
- host `carry_tells_added_and_dropped_work_from_the_first_list`: 더함·뺌·되돌아옴·괄호 상태 말·새 일. 필요성: 「처음 → 지금」 수가 틀리면 다시 믿을 수 없게 된다.
- host `old_receipts_without_added_or_dropped_are_read`: 두 칸이 없는 옛 영수증을 읽는다.
- host `orch::report_tests::reports_update_progress_…`: 실제 수집에서 처음 수·뺀 것·줄의 개수가 이어지고, 읽지 못한 보고는 앞 목록을 둔다.
- host `unreadable_progress_reaches_the_pane_once_per_report`: brief 확정 전에 받은 보고의 알림을 확정 뒤에 보내고, 같은 보고를 다시 회수해도 한 번이다.
- CLI `thread_summary`: 한도를 넘은 요약을 받아들이고 stderr로 알린다.
- 웹 유닛 `threadMark.test.mjs`: 상태마다 점의 색과 까닭, 접은 묶음의 색, 시작 후 시간. `summaryCard.test.mjs`: 퍼센트·다음 셋·숨긴 수·「처음 → 지금」.
  옛 `stateLine`·`stateTone` 시험은 그 함수와 함께 지웠다.
- 웹 E2E 158: 실제 보고 32개 목록으로 줄·머리·카드의 개수, 점, 카드로 비스듬히 옮겨 가 펼치고 굴리기, 낮은 화면(720px), WebKit 휴대폰 시트.

12·13·23·117·121·127은 없앤 상태 글·클래스 대신 점과 개수를 본다. 확인하는 계약은 그대로다.

## 확인하며 고친 결함

- 줄에서 카드로 비스듬히 가면 중간 줄의 카드로 바뀌었다. 카드가 열린 동안에는 다른 줄에 100ms 머물러야 바뀐다(158).
- 화면·hook을 읽지 못하고 진행 보고만 하는 agent가 일하는 중에도 초록이었다. host 묶음을 따른다(`threadMark.test.mjs`).
- 빠른 찾기가 머신이 끊긴 thread에도 점을 그렸고, 한도가 풀리는 때에 목록과 다른 화면의 색이 갈릴 수 있었다. App이 한 번 셈한 점을 함께 읽는다.
- 진행 목록 알림이 brief 확정 전이면 말없이 사라졌다. 까닭을 저장했다가 확정 뒤에 보낸다.
- 할 일의 thread 표시가 점과 다른 색 테두리를 가졌다. 점만 색을 갖는다.
- 「모든 thread」 점의 testid가 줄의 testid와 앞부분이 같아 줄이 두 배로 세어졌다(12·129).

## 함께 고친 시험

`cargo test -p aaa --test restart`가 마지막 정리에서 `Directory not empty`로 실패했다. 이번 변경과 무관하다. kache 2.5는 시험 안의
`cargo`에서 데몬을 스스로 띄우고, 그 데몬이 지우는 중인 `~/Library/Caches/aaa-restart-*`에 계속 쓴다. 이 시험은 새로 만든
프로그램의 책임자만 보므로 wrapper는 두고 `KACHE_DISABLED=1`로 캐시를 끈다. 기다림과 단언은 그대로다.
