# 선행 착지 대기와 멈춤 감시 재개 검증

선행 작업의 착지를 기다리던 thread에서 멈춤 알림이 반복됐다. 호스트는 최신 진행 보고가 명시한 t-ID와 `main` 착지 조건을
선행 작업의 상태 및 Git 감시 기록과 대조한다.

| 시험 | 확인하는 동작 |
| --- | --- |
| `report_mark::tests::landing_dependency_requires_one_standalone_paragraph_in_a_progress_report` | 독립 문단 하나를 읽는다. 일반 문장, 인용, 목록, 코드 예제, 잘못된 ID 및 여러 선언은 무효다. |
| `orch::report_tests::landing_dependency_main_push_restarts_stall_watch_for_its_waiter` | 보고 회수와 호스트 ticker를 거친다. 다른 thread·저장소·브랜치의 사건과 같은 대기에 대한 진행 보고는 보류를 유지한다. 해당 main push가 오면 90초 뒤 같은 idle에 한 번 알린다. |
| `orch::report_tests::stale_landing_dependency_cannot_hide_a_stall` | 원본 소실·조회 실패, 사본 불일치, 선행 머신 연결 끊김, 새 입력 수락, 착지 창 종료, 완료 보고, 순환 참조가 보류를 끝낸다. 전송 대기 중인 메시지와 착지 창 교체는 보류를 유지한다. |
| `orch::report_tests::unverifiable_landing_dependencies_never_defer_stall` | 자유 문장, 자기 자신, 존재하지 않는 thread로는 보류할 수 없다. |

가짜 agent는 보고 전송에 응답한다. 시험은 실제 호스트 DB, 보고 회수, Git 감시 사건 발행, inbox를 사용하며
ticker에 시각을 넘겨 89,999ms와 90,000ms 경계를 확인한다.
창의 닫힌 기록만 확인하는 판에서는 새 창으로 교체한 직후에도 알림 한 건이 나와 실패했다.

```sh
aaa verify -- nice -n 15 python3 scripts/verify.py develop --base <개발-시작-SHA> --package aaa-host
```
