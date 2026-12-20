# 작업 세션의 등록 산출물 목록과 정리 검증 (t-3169)

열린 작업이 등록 산출물 256개 상한에 걸리면 `aaa artifact capture`·`verify`가 시작 전에 멈췄다. 상한은 작업 칸
`$AAA_THREAD_TMP/.aaa-artifacts/` 아래 폴더 수를 센다. 보고 사본의 불변 판에 같은 바이트의 결과가 있으면 host가 보고마다
회수하지만, 실패한 촬영·보고 전에 library에서 지우거나 바꾼 결과·실패한 검증 checkout은 열린 동안 회수 근거가 없다
(끝낸 뒤 3일 기한 삭제만 있었다). 작업 세션의 CLI는 host 조작이 막혀 있어 스스로 줄일 길이 없었다.

## 바꾼 것

- `aaa artifact list`(`ls`, `--json`): host 없이 자기 칸의 기록과 작업 library만 본다. 상태는 실행 중·보고 대기·결과 없음·
  library 결과 없음·바뀜·검증 실패·검증 성공·회수 막힘·기록 없음이다. 실행 중·보고 대기·기록 없음 밖은 정리 후보다.
- `aaa artifact discard <ID>…` / `--stale`: 기한 삭제와 같은 길로 원본·전달 사본·검증 checkout을 지운다. library 파일과
  host 보고 판은 건드리지 않는다. 실행 중인 것은 남기고 종료 코드 1이다.
- 실행기는 등록 때 기록보다 먼저 `run.lock`을 잡고 끝나면 지운다. host 회수와 작업 세션 정리는 이 잠금을 얻어야 지운다.
  갑자기 죽어 남은 잠금 파일은 회수가 함께 지운다. 그사이 작업 세션이 지운 산출물은 회수 점검이 오류로 남기지 않는다.
- 상한 오류 문구와 thread brief에 다음 행동(`list`, report.md 갱신, `discard --stale`)을 적었다.

## 시험

- agent 유닛 `thread_lists_and_discards_its_artifacts_but_keeps_running_ones_and_library`: 상태 분류, 실행 중 거부, 없는 ID
  거부, `--stale` 범위, library 파일 보존, 끝난 실행의 잠금 파일 정리.
- agent 유닛 `host_reclaim_skips_locked_artifacts_and_removes_stale_locks`: 잠긴 산출물은 회수하지 않고(「실행 중」 행),
  잠금이 풀린 뒤 남은 잠금 파일까지 지운다.
- Chromium E2E 152: 실제 CLI·host·agent로 실패 촬영을 `--json artifact list`에서 골라 `discard`하고, 보고 대기 촬영과
  실패 검증 checkout이 그대로 남아 기존 회수·보존 단언을 통과한다.
- 실제 바이너리로 작업 세션에서 확인(macOS): 실패·보고 대기·library에서 지운 결과·8초짜리 실행 중 촬영을 두고 `list`가
  넷을 구분했다. `discard --stale`은 실패와 지운 결과만 지웠고 실행 중 ID 지정은 「실행 중이다」로 남겼다. 실행이 끝나자
  잠금 파일이 사라졌다. 실패 촬영 254개로 256/256을 채우자 새 촬영이 안내 문구와 함께 거부됐고, `discard --stale` 뒤
  2/256에서 같은 촬영이 성공했다. 보고를 갱신하자 보고 대기 촬영은 몇 초 안에 host가 회수했다.
