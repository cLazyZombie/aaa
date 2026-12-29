# 끝난 자식 거두기와 시험 프로세스 정리 검증(t-3657)

## 좀비가 쌓인 까닭

macOS 서비스 재시작은 worker가 자기 자신을 `exec`한다(plan §8.449). PID와 자식은 그대로이고 앞 image의 기다리는 thread만
사라진다. 앞 판이 띄운 자식이 그 뒤에 끝나면 아무도 거두지 않는다. 세 Mac의 agent 아래 좀비 831개(18·379·434)를
agent 로그의 교체 시각과 대조했고, 모두 교체 전에 뜬 session host이거나 교체 직전 30초 안에 뜬 배포 감시·모델 조회였다.
이것으로 설명되지 않는 좀비는 없었다.

자식을 띄우는 다른 자리는 모두 기다리거나 tokio가 거둔다. 예외 하나는 session host에 실행 입력을 넘기다 실패하는 길로,
기다리는 thread를 띄우기 전에 돌아갔다.

## 고친 것

- `restart.rs`의 `adopt_children`: macOS의 host·agent·service-run이 시작할 때, 첫 자식을 띄우기 전에 물려받은 자식을 읽는다.
  끝난 것은 바로 거두고 도는 것은 PID마다 기다린다. 신호를 보내지 않으며 `waitpid(-1)`을 쓰지 않아 다른 곳의 기다림과
  겹치지 않는다. 이미 쌓인 좀비도 새 판으로 바뀌는 순간 사라진다.
- `spawn.rs`: 기다리는 thread를 입력 전달보다 먼저 띄운다.
- 시험 실험실의 마지막 정리를 시험 밖 프로세스로 옮겼다(`lab/cleanup.py`, `session-cleanup.mjs`). 정상 종료·실패·끊김이 같은 길이다.
- 가짜 로그인 시험의 자손은 시험이 쥔 소켓이 닫히면 끝난다. 로그인 자식보다 오래 PTY를 쥐는 조건은 그대로다.

## 시험과 고치기 전 결과

| 시험 | 고치기 전 |
|---|---|
| `restart`의 `new_image_reaps_children_left_by_the_previous_image`(끝난 자식 300개와 도는 자식 하나를 둔 채 exec, host·agent) | 300개가 좀비로 남음 |
| `restart`의 `worker_exec_preserves_launcher_…`(앞 판의 pane을 교체 뒤 끝냄) | session host가 좀비로 남음 |
| `aaa-agent`의 `session_host_that_ends_before_its_input_is_reaped` | 좀비로 남음 |
| `smoke`의 `interrupted_test_leaves_no_lab_processes`(시험을 SIGKILL) | host·agent·session host·pane 프로그램 4개가 남음 |
| `m13`의 `parallel_host_logins_finish_independently_…`(자손 PID의 종료 단언) | 실행마다 4개가 남음 |
| `web/test/session-cleanup.test.mjs`의 SIGKILL 시험 | 고치기 전 구조에는 끊김을 아는 정리가 없다(아래 실제 spec으로 비교) |

실제 m13 시험(`claude_thread_states_questions_and_messages`)을 도는 중에 끊어 본 결과, SIGTERM·SIGINT·SIGKILL 모두
고치기 전에는 5개, 고친 뒤에는 0개가 남았다.
웹 E2E 13을 도는 중에 끊었을 때도 고치기 전(SIGKILL)에는 host와 agent가 남았고, 고친 뒤에는 세 신호 모두 0개다.

## 한계

- Rust 실험실의 정리 프로세스는 Unix만 있다. Windows에서 시험을 강제 종료하면 전처럼 남을 수 있다.
- 정리 프로세스가 SIGKILL되거나 머신이 꺼지면 session host와 pane 프로그램이 남을 수 있다. 시험이 정상으로 끝나는 길에서는
  정리 실패가 시험 실패로 드러난다.
- 끊긴 시험의 임시 폴더는 실패 때와 같이 남긴다.
- `cleanup.py`는 macOS에서만 돌려 봤다. Linux는 clippy로 Rust 쪽 컴파일만 확인했고, 실행은 GitHub CI의 Linux 작업이 처음이다.
