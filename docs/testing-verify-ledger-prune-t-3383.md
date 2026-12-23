# 검증 원장 상한과 정리 검증 (t-3383)

`aaa-workspace-runs`의 원장이 4,096개를 넘으면 `aaa verify`가 목록 단계에서 실패해 새 원장을 남기지 않았고,
수집기는 디렉터리 순서의 앞 4,096개만 보아 최신 원장을 놓칠 수 있었다. 계약은
[공통 검증 수집 계약](workspace-verification.md#원장-읽기-상한과-정리)에 있다.

```sh
nice -n 15 cargo test --profile verify --locked -p aaa-agent -p aaa-host --lib workspace_metrics::
```

| 시험 | 확인 |
| --- | --- |
| `common_verify_reuses_a_native_writer_without_a_duplicate_run` | 4,097개가 더 쌓인 상태에서 새 원장 저장, 기존 writer와 중복 없음 |
| `crowded_archive_still_reads_the_newest_run_first` | 4,098개 가운데 최신 원장 집계와 범위 메모 |
| `only_settled_old_runs_are_removed_after_they_were_reported` | host가 저장을 알리기 전과 옛 host에서는 지우지 않음, 대기·오류·쓰는 중·시각 없는 이름 보존, 멈춘 정리 잇기, 지운 뒤 집계 유지 |
| `late_landing_survives_a_lost_response_until_the_host_saved_it` | 전송 상한이 차고 응답을 잃어도 저장될 때까지 원본 유지·재전송, 저장 뒤 정리 |
| `read_budget_spent_by_other_runs_never_leaves_a_run_incomplete` | 대기 원장이 상한을 먼저 써도 온전히 읽고 회수마다 나아감 |
| `runs_too_large_to_read_keep_their_source_and_do_not_block_older_runs` | 합 또는 파일 하나가 상한을 넘으면 원본 유지, 새 실행이 이어져도 뒤 실행 진행, 일부 실행도 재전송 |
| `runs_with_an_unreadable_report_keep_their_source` | 권한 오류로 보고를 못 읽은 실행은 원본 유지 |
| `values_the_host_may_not_have_keep_their_source` | 옛 agent가 확정한 상세 보고와 보강한 실행은 유지, 옛 공통 원장은 정리 |
| `a_full_saved_list_does_not_mark_older_runs_as_unsaved` | 저장 목록이 가득 찼을 때의 경계 |
| host `report_without_repo_collects_all_registrations_on_its_machine_and_continues_after_failure` | 신원을 모르면 목록 없음, 저장 뒤 그 머신의 종료 원장 ID만 전달 |
| `expiry_uses_seven_days_then_the_newest_1024_but_never_the_last_day` | 7일·1,024개·하루·256개 경계와 시계 역행 |

실제 크기는 Git 공용 폴더가 분리된 사본에서 확인했다. 원장 4,171개(확정 2,412개, main 반영 대기 1,759개)가
회수 4번에 3,318개로 줄고 그 뒤 그대로였다. 남은 것은 대기 1,759개, 최신 확정 1,024개, 옛 agent가 확정한 상세 보고 495개,
host 목록에서 일부러 뺀 40개다. 뺀 40개는 세 번째 회수까지 모두 다시 전송됐다. 회수 한 번은 0.32~1.07초였다.
실제 원장은 읽기만 했다.

관련 시험을 돌리다 `thread_temp::artifacts`의 시험 두 개가 기준 main에서도 가끔 실패하는 것을 확인했다. 시험이 잠금 파일을
close만 하여, 다른 시험이 fork한 자식이 exec 전까지 같은 잠금을 붙잡았다. 시험에서 잠금을 명시적으로 풀게 고쳤다.
