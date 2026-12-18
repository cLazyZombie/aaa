# 끝난 thread 임시 공간의 기한 정리와 주인 없는 칸 검증 (t-3119)

끝난 thread의 `.t/<칸>`이 세 Mac에 수백 GB 쌓였다. host DB의 「남은 산출물」 기록으로 원인을 나누고 각 원인을 고쳤다.
사용자 결정(12-18): 사본을 확인하지 못한 자료는 끝낸 뒤 3일이 지나면 자동으로 지운다(q-7992 1A). 주인 없는 칸은
하루 점검의 자동 삭제와 보기·삭제 명령을 함께 둔다(q-7993 2C).

## 원인

- 링크: Claude Code 하위 agent의 `tasks/<id>.output`은 격리 홈의 대화 기록을 가리키는 symlink다. 칸 검사(`check_tree`)는
  링크를 하나라도 보면 칸 전체를 거부했다(111칸, 210 GB).
- 칸 묶임: 등록 산출물 하나라도 확인되지 않으면 칸 전체를 남겼다(99칸, 352 GB 중 미확인 산출물 자체는 약 96 GB).
- 끝없는 보류: thread가 library에서 지우거나 경로를 바꾼 시안 촬영은 어느 보고 판에도 없어 사본 확인이 영원히 안 된다.
  실패한 검증 checkout, 사본이 partial이거나 없이 끝낸 thread의 칸, 기록 없는 옛 이름 폴더는 어떤 경로도 지우지 않았다.

## 바꾼 것

- agent `check_tree`는 링크를 따라가지 않고 건너뛴다. 삭제(`remove_dir_all`)는 링크 자체만 지운다. 다른 볼륨 검사는 그대로다.
  macOS `lsof +D`는 칸 안 링크의 대상을 연 프로세스를 칸 사용으로 보지 않는다(직접 확인).
- resolve가 칸을 지울 때 미확인 산출물이 있으면 `.aaa-artifacts`만 두고 나머지 자료를 지운다(`trim_slot`).
- host는 끝낸 시각 `task_clean.resolved_ms`를 기록한다. 옛 기록은 meta `thread-temp-expiry-start`(처음 센 때)부터 센다.
  기한(3일)이 지나면 하루 점검이 `ArtifactCheck.expired`로 그 칸을 지우게 한다. 이때 사본 여부·데려온 폴더 여부와 관계없이
  aaa가 만든 칸을 지우며, 실패한 검증 checkout은 `git worktree remove --force --force`(저장소가 없으면 폴더와 그 worktree
  기록만)로 지운다. 기한 전 행에는 `expires_at_ms`가 붙어 웹 「남은 산출물」과 CLI에 삭제 예정 시각이 보인다.
- 하루 점검은 먼저 `ThreadTempSweep`(agent 선택 기능 `thread_temp_sweep.v1`)으로 `.t/` 칸을 agent 기록과 host 작업 목록에
  대조한다. host가 모르는 칸은 3일 동안 바뀌지 않았을 때만 지운다. 끝나지 않은 thread, 실행 중 세션, 열린 파일이 있는 칸,
  다른 볼륨은 지우지 않는다. host가 thread 기록 하나라도 읽지 못하면 판정을 멈춘다. `aaa machine temp <머신> [--apply]`
  (FRONT_API 1.211)는 목록을 보이고 주인 없는 칸 중 최근 1시간 안에 바뀌지 않은 것을 지운다.

## 시험

- `thread_temp::artifacts::tests::resolved_slot_drops_links_and_unregistered_data_and_expiry_drops_unconfirmed_artifacts`:
  칸 밖 파일·폴더를 가리키는 링크, 일반 자료, 미확인 촬영, 바뀐 소스가 있는 실패 검증 checkout을 둔다. 기한 전 resolve는
  산출물 폴더만 남기고 링크 대상은 보존한다. 기한 뒤에는 칸이 사라지고 저장소 worktree 목록이 본 checkout 하나로 돌아온다.
- `thread_temp::sweep::tests::sweep_removes_only_unowned_idle_slots_and_keeps_open_and_ended_threads`: 열린·끝난·host가
  모르는 thread의 칸, 기록 없는 옛 이름 폴더(링크 포함), 빈 폴더를 둔다. 목록만 볼 때와 최근 변경 하한에서는 지우지 않고,
  주인 없는 칸만 지우며 그 칸의 agent 기록도 뺀다. 같은 thread가 다시 시작하면 새 칸을 받는다.
- host `expired_temp_is_visited_without_copy_but_never_for_open_or_resolving_threads`·
  `temp_deadline_is_three_days_after_resolve_or_after_the_first_policy_run`(259,200,000 ms)·
  `temp_runs_stop_when_any_thread_record_is_unreadable`.
- 웹 E2E 152: 칸 밖 파일을 가리키는 링크는 링크만 회수되고 대상은 남는다. 「정리 시도」는 pane이 연 원본으로 확인한다.
  끝낸 뒤 미확인 행에만 3일 뒤 삭제 예정 시각이 붙고 웹 카드에 보인다. `aaa machine temp`는 끝난 thread 칸과 주인 없는
  칸을 가른다. `--apply`는 2시간 전 옛 이름 폴더만 지우고 방금 만든 칸과 끝난 thread 칸, 링크 대상은 남긴다.
- Windows(pc-main, 격리 TEMP·TMP) `thread_temp_windows_removes_junctions_without_touching_their_targets`: 칸 밖 폴더를
  가리키는 junction이 든 칸을 trim·삭제해도 대상 폴더의 파일이 남는다. 같은 실행에서 기존 Windows 임시 칸 시험 5개도 통과했다.
- RED: agent의 링크 건너뛰기를 옛 거부로 되돌리면 macOS agent 시험 둘과 Windows junction 시험이 실패한다.

## 독립 리뷰 1라운드

- 칸 대조 요청이 기본 15초 시한에 걸려 큰 머신에서 기한 삭제가 돌지 않을 수 있었다: 정리 요청과 같은 정리 시한을 쓴다.
- 완료 기록 뒤 허용 밖 무시 파일로 회수가 막힌 검증 checkout은 기한 뒤에도 남았다: 기한이 지나면 완료 여부와 관계없이 지운다.
- 칸 대조가 작업 root의 mount·소유 표지를 보지 않았다: 다른 agent가 소유한 root나 바뀐 mount는 건너뛴다.
- agent 기록은 있지만 host가 모르는 칸(이름을 바꾼 프로젝트의 끝난 thread 등)은 명령으로 지울 때도 3일 동안 둔다.
- socket·FIFO·Windows 폴더 링크를 폴더로 지우려다 실패했다: 실제 폴더만 아래까지 지우고 나머지는 그 항목만 지운다.
- 칸 대조를 모르는 옛 agent의 행에는 삭제 예정 시각을 붙이지 않는다(그 agent에서는 기한 삭제가 일어나지 않는다).
- 위 수리마다 agent 시험에 경우를 더했다(FIFO, 완료 기록 checkout, 다른 소유 root, 3일 경계 259,100,000/259,300,000 ms).

## 참고 구현

- macOS `periodic` daily의 `/tmp` 정리(`daily_clean_tmps_days="3"`)와 systemd-tmpfiles의 나이(Age) 기준 정리를 기간 기준으로
  대조했다. 둘 다 링크를 따라가 대상을 지우지 않는다. 코드는 가져오지 않았다(FreeBSD periodic BSD-2-Clause,
  systemd LGPL-2.1-or-later).
- 기간 만료와 보존 사유를 따로 보는 방식은 t-2584가 근거로 삼은 GitLab 아티팩트 만료와 같다.
