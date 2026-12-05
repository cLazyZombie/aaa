# Windows 자동 답의 스택 넘침 수리(t-2595)

## 원 실행과 재현

Windows CI 원 실행은
main `c06642e0`의 `auto_mode::tests::automatic_reply_keeps_the_source_letter_on_reordered_choices`에서
`aaa-host --lib`가 `0xc00000fd (STATUS_STACK_OVERFLOW)`로 종료된 것을 보여 준다.
전체 실행 로그와 Windows 시험 산출물의 `test.log` 및 후속 진단을 대조했다.
첫 예외의 호출 스택이나 덤프는 원 실행 자료에 없다.
[Windows CI 원 실행](https://github.com/cLazyZombie/aaa/actions/runs/47484730493/job/145563620582).

현행 기준 `b02af13f`를 Rust 1.100.0의 `x86_64-pc-windows-msvc`와 `verify` 프로필로
교차 빌드하고 Windows 11 x86-64에서 실행해 같은 종료 코드를 재현했다.
CI는 Rust 1.100.1과 Windows Server 2025를 썼다. 두 실행의 `RUST_TEST_THREADS`와
`TOKIO_WORKER_THREADS`는 2이고 `RUST_MIN_STACK`을 지정하지 않았다.
실기에서 확인한 libtest 스레드의 예약 스택은 2,097,152바이트였다.
[Rust 스레드의 기본 스택](https://doc.rust-lang.org/std/thread/index.html#stack-size).

## 호출 경계와 수리

CLI의 자동 답 요청은 host의 `front::serve_conn`에서 Tokio 작업으로 시작한다. 그 작업의
`Host::call_from`부터 `dispatch → auto_answer → reply_by_id_inner → thread_answer`가
시험과 같다. 시험용 host와 연결 정보를 써서 같은 방식으로 요청을 생성한 조사 코드에서도
수리 전 기본 스택의 `tokio-rt-worker`가 넘쳤다.

소스에 임시 진입 표지와 `size_of_val`을 두었다. 두 실행에서 요청 가림이 끝나고
`auto_answer` future가 생성된 뒤 첫 poll 본문의 표지 앞에서 종료됐다.
`FrontRequest`는 272바이트, `ThreadRec`은 2,272바이트였다. 큰 상태는 답을 실제로
전달하는 하위 future를 여러 호출자가 인라인으로 품는 데서 쌓였다.
아래 수치는 Rust future 상태의 저장 크기다. OS 호출 프레임의 사용량은 따로 산정하지 않았다.

| future | 수리 전 | 수리 후 |
| --- | ---: | ---: |
| `dispatch` | 309,152 B | 43,456 B |
| `auto_answer` | 153,320 B | 20,472 B |

`reply_by_id_inner`에서 `thread_answer`를 직접 `Box::pin`한 중간 후보는
`dispatch`를 162,464바이트로 줄였지만 전달 함수 안에서 여전히 스택 한도에 걸렸다.
최종 수리는 `thread_answer`가 동기 함수에서 `thread_answer_with_model`을
`Box::pin`한 future를 반환하도록 한다. 호출자가 저장하는 전달 상태는 8바이트고,
`reply_by_id_inner` future는 중간 후보의 37,936바이트에서 8,184바이트로 줄었다.
같은 계측으로 기존 시험과 Tokio 워커가 모두 기본 스택에서 끝났다.

자동 답과 일반 질문 ID 답이 이 경계를 함께 쓴다.
큰 future를 힙으로 분리하는 방식은 기존 host 요청 경계와 Tokio 런타임 구현을 따랐다.
[Rust 힙 고정 API](https://doc.rust-lang.org/std/boxed/struct.Box.html#method.pin) ·
[Tokio 런타임 구현(MIT)](https://github.com/tokio-rs/tokio/blob/master/tokio/src/runtime/runtime.rs).

기존 페어링 실패는 공용 dispatch 내부의 요청 가림에서
발생했다. 이번 실패에서는 요청 가림을 통과했다. 두 건에서 공용 dispatch의 큰 상태가
관여하지만 이전 실패가 이번 thread 답 전달 경계와 같은 원인인지는 확인되지 않았다.
[기존 페어링 실패 기록](testing-pairing-stack-t-2283.md).

## 회귀 시험

기존 시험의 가짜 pane은 Enter 뒤에도 같은 화면을 내보내 수락 확인 시한을 모두
기다렸다. 붙여넣기와 Enter를 받아 화면을 갱신하므로 실제 코드가 수락을 관측한다.
원래의 선택지 위치·문자·원장 결과에 더해, 수락된 메시지의 첫 줄이
`보고의 질문에 대한 사용자 답(1B)`인지 확인한다.

- Windows 교차 빌드 산출물을 실기에서 단독 실행해 0.59초에 통과했다. 이 산출물로 전체를
  돌렸을 때 fixture를 읽는 33개가 빌드 머신의 소스 경로를 찾지 못했다.
- Windows에서 같은 수리 커밋을 직접 빌드해 host 유닛 992개가 통과했다. 기존 3개는
  제외됐다. 자동 답, 일반 답 전달, 이전 페어링 회귀 시험을 포함한다.
- macOS host 유닛 1,023개와 doctest가 통과했다. 기존 2개는 제외됐다. crate 의존 경계
  2개와 관련 m13 통합 시험 1개, fmt, macOS·Linux·Windows strict Clippy도 통과했다.

최종 통합 gate는 착지 창에서 실행한다. [개발 검사와 착지 검증](verification.md).
