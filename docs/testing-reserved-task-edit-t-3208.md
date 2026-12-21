# 예약한 할 일 고치기 측정·검증(t-3208)

[plan](plan.md) §8.571의 측정과 시험이다.

## 측정 방법

- 운영 host의 DB·TASKS.md를 읽기 전용으로 사본을 떠 thread 임시 폴더에서만 썼다. 저장소·문서에는 사본의 제목·머신 이름을 넣지 않았다.
- 실험실(E2E 하네스)에 사본의 예약·완료 보관·thread 기록을 넣고, 같은 사본에서 바꾸기 전(main a3e62cc9)과 뒤의 release 실행 파일을 번갈아 돌렸다.
- 예약은 끝나지 않은 앞 할 일 뒤에 걸어 시작하지 않게 했다. 웹 요청마다 걸린 시간을 브라우저에서 쟀다.
- 「보임」은 모델을 고른 때부터 상세에 「예약됨」과 새 모델이 함께 보일 때까지, 「끝」은 그 뒤 웹 요청이 모두 끝날 때까지다.
- 옛 흐름은 두 방식으로 쟀다. 가) 저장 응답이 오자마자 「예약 갱신」→「이 내용으로 예약」을 눌러 「보임」을 쟀다.
  나) 저장 뒤 웹 요청이 다 끝나기를 기다렸다가 눌러 「끝」을 쟀다(앞선 실행, 「보임」 기록 없음).
- 데스크톱은 chromium 1280px, 폰은 webkit 390px이다. 측정 spec은 임시로만 두고 저장소에 넣지 않았다.

## 결과(실제 자료 사본, release)

| | 옛 흐름 | 새 흐름 |
|---|---|---|
| 모델·머신 바꾸기 동작 | 상세 열기 → 모델 고르기 → 「예약 갱신」 → 「이 내용으로 예약」(4) | 상세 열기 → 모델 고르기(2) |
| 데스크톱 | 가) 보임 22.0~35.8초(3회) · 나) 끝 16.7~24.3초(3회) | 보임 0.35~0.45초, 끝 0.45~0.65초(3회) |
| 폰 | 나) 끝 19.2~20.3초(3회). 가)는 예약 확인 창이 60초 안에 열리지 않아 측정 실패(원인 미확인) | 보임 0.36~0.89초, 끝 0.46~0.99초(3회) |
| 바꾸기 한 번의 보드 읽기 | 20회 넘게 0.5~2.8초씩 | 1~2회 0.06~0.3초 |
| `ticker tick` 한 번 | 10.3~20.0초 | 1.8~2.5초 |
| 보드 JSON | 1.3MB(예약 기록 453건) | 222KB(14건) |
| 계정·앞 할 일 바꾸기 | 「예약 갱신」→「이 내용으로 예약」 | 같은 흐름. 새 실행 파일에서는 재지 않았다 |

- 상세 열기는 양쪽 다 0.06~0.3초로 같다.
- 작은 실험실 자료(할 일 세 개)에서는 옛 흐름도 0.2초 안팎이다. 느림은 끝난 예약 이력·thread 기록이 쌓인 만큼 커졌다.
- 옛 흐름의 시간 대부분은 저장 뒤 겹친 보드 다시 읽기였다. 페이지마다 보드 전체를 다시 계산했다. 「이 내용으로 예약」 요청도 할 일 목록 전체를 다시 계산하고, tick이 돌면 그 예약 문을 기다려 4~10초였다.
- 같은 사본에서 옛·새 실행 파일의 `aaa task list --json`은 `queue`만 달랐다. 새 `queue`는 옛 `queue` 가운데 끝나지 않은 예약과 목록에 있는 할 일의 예약이며, 그 집합과 정확히 같았다.

## 시험

- host 유닛(`aaa-host` `task_queue::tests`):
  - `user_choice_edits_update_waiting_reservation_in_place` — 머신만 바꾸기, 자동 계정 예약의 모델 바꾸기, 지정 계정과 harness가 다른 모델.
  - `choice_edit_does_not_approve_stale_or_non_user_reservations` — 파일 직접 수정 뒤의 모델 바꾸기, coordinator 편집 거절.
  - `raw_or_person_owner_edits_still_need_reapproval` — 원문 저장, 사람 담당.
  - `only_user_owner_model_machine_field_edits_refresh_reservations` — 검수·저장소 칸·원문 저장이 끼면 바로 반영하지 않는다.
  - `unfinished_threads_match_unresolved_threads` — SQL로 거른 열린 thread가 전체를 풀어 거른 것과 같다.
  - `board_queue_omits_finished_history_of_tasks_not_on_the_board`.
  - `raw_selection_rewrite_cannot_be_reapproved_by_coordinator_but_user_edit_applies` — 예전의 「사용자 편집 뒤 확인 필요」 단언을 바로 반영으로 바꿨다.
- 웹 유닛 `web/test/coalescedRead.test.mjs` — 읽는 동안 온 요청은 끝난 뒤 한 읽기로 모이고, 실패한 읽기 뒤에도 다시 읽는다.
- E2E `157-task-reserved-model-edit` — chromium·webkit × 1280·390에서 확인한다.
  - 상세에서 모델을 고르면 「예약됨」에 새 모델이 보이고, 차례·생성 시각·계정·앞 할 일·머신이 그대로다.
  - tick 뒤에도 자리 대기이고, harness가 다른 모델은 「확인 필요」다.

## 남은 위험

- 운영 host의 `task_queue_log`는 예약 기록이 바뀔 때마다 대기열 전체의 전후를 남긴다. 줄마다 약 1.7MB, 3212줄로 host.db가 4.2GB다. 모양은 바꾸지 않았고 후속으로 둔다.
