# 검증 원장 상한과 정리 검증 (t-3383)

`aaa-workspace-runs`의 원장이 4,096개를 넘으면 `aaa verify`가 목록 단계에서 실패해 새 원장을 남기지 않았고,
수집기는 디렉터리 순서의 앞 4,096개만 보아 최신 원장을 놓칠 수 있었다. 계약은
[공통 검증 수집 계약](workspace-verification.md#원장-읽기-상한과-정리)에 있다.

```sh
nice -n 15 cargo test --profile verify --locked -p aaa-agent --lib workspace_metrics::
```

| 시험 | 확인 |
| --- | --- |
| `common_verify_reuses_a_native_writer_without_a_duplicate_run` | 4,097개가 더 쌓인 상태에서 새 원장 저장, 기존 writer와 중복 없음 |
| `crowded_archive_still_reads_the_newest_run_first` | 4,098개 가운데 최신 원장 집계와 범위 메모 |
| `only_settled_old_runs_are_removed_after_they_were_reported` | 첫 회수에서는 지우지 않음, 대기·오류·쓰는 중·시각 없는 이름 보존, 멈춘 정리 잇기, 지운 뒤 집계 유지 |
| `late_landing_is_sent_even_when_newer_runs_fill_the_limit` | 늦게 착지한 옛 실행도 한 번 전송 |
| `expiry_uses_seven_days_then_the_newest_1024_but_never_the_last_day` | 7일·1,024개·하루·256개 경계와 시계 역행 |

실제 크기는 Git 공용 폴더가 분리된 사본에서 확인했다. 원장 4,171개(확정 2,412개, main 반영 대기 1,759개)가
회수 6번에 2,783개(확정 1,024개, 대기 1,759개)로 줄었다. 회수 한 번은 0.28~0.99초였고 전송한 요약은 매번 256개였다.
실제 원장은 읽기만 했다.
