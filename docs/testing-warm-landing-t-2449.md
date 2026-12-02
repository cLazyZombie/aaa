# 병합부터 세 OS Clippy까지 warm 착지 180초

[t-2391](testing-warm-landing-t-2391.md)은 `verify.py landing` 한 명령을 171초로 줄였다. 착지는 그 뒤에 macOS·Linux·Windows strict Clippy와
공개 검사를 한 번씩 더 돌았다. 그래서 병합부터 push 직전까지 220.2초와 232.3초가 걸렸다. 세 OS Clippy를 gate의 `lint` 단계로 옮겨 build와 함께 돌렸다.
웹 유닛 시험도 build와 겹쳤다. 같은 조건의 두 착지가 163.5초와 162.2초에 끝났다.

## 측정 방법

10 CPU Apple Silicon Mac 한 대를 예약했다. 같은 worktree의 target과 kache를 썼다. Rust는 1.100.0이다.
Playwright 1.64.1 npm 패키지를 작업 폴더에 두고 기기 공용 Chromium·WebKit 캐시를 썼다.
착지 하나는 다음 순서를 흉내 냈다. origin은 건드리지 않았다.

1. 후보 커밋은 기준 main 위에서 host 소스 한 곳에 동작이 같은 고유 식을 넣는다. 그 뒤 후보 검증 상태를 만든다.
   - 변경 전: 웹 빌드, verify 시험 사전 컴파일, `target/`의 세 OS Clippy
   - 변경 후: 웹 빌드, verify 시험 사전 컴파일, `ci-local --only lint`
2. 다른 착지를 흉내 낸 main 커밋은 같은 기준 위에서 host의 다른 파일에 고유 식을 넣는다.
3. 그 main을 checkout하고 후보를 `--no-ff`로 병합한다. 시간은 여기서부터 잰다.
4. `aaa verify -- nice -n 15 python3 scripts/verify.py landing --base <main>`을 실행한다.
   - 변경 전은 이어서 macOS Clippy, `ci-linux-clippy.sh`, `cargo xwin clippy`, `check-public.sh`를 차례로 돈다.

고유 식은 회차마다 다르게 넣었다. kache가 이전 결과를 꺼내 쓰지 않고 실제로 다시 컴파일하게 하려는 것이다. 계측 커밋은 이력에 남기지 않았다.
push와 원격 확인은 재지 않았다. aaa 착지에는 굽기·기획서 촬영 단계가 없다. Windows production 빌드는 배포 절차라 이 시간에서 뺀다.
같은 머신의 다른 작업이 빌드·시험을 돌린 회차는 버렸다. 판정에는 5초마다 표본을 떴다.
표본은 이 측정의 자손이 아닌 rustc·cargo·clippy-driver·ld나 다른 작업 폴더 실행 파일 중 CPU 20% 이상인 것이다.
각 회차는 1분 부하 6 미만과 다른 빌드 없음이 60초 이어진 뒤 시작했다.

| 회차 | 전체 초 | 병합 | web | fmt | build | lint | web-test | Rust·Python | E2E | public | Clippy macOS·Linux·Windows | 별도 공개 검사 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- | ---: |
| 변경 전 b4 | **220.2** | 0.1 | 10 | 3 | 55 | - | - | 85 | 69 | 3 | 21.0·20.9·20.7 | 2.4 |
| 변경 전 b5 | **232.3** | 0.1 | 9 | 2 | 56 | - | - | 88 | 70 | 3 | 24.1·23.4·23.4 | 2.6 |
| 변경 후 a2 | **163.5** | 0.1 | 5 | 2 | 67 | 35 | 7 | 86 | 70 | 2 | lint 안 | - |
| 변경 후 a3 | **162.2** | 0.1 | 5 | 2 | 66 | 35 | 7 | 87 | 69 | 2 | lint 안 | - |

단계는 정수 초다. web·fmt, build·lint·web-test, Rust·Python·E2E는 각각 겹쳐 돈다.
lint를 build와 같은 우선순위로 돌린 회차는 177.8초였다. build 74초, lint 40초였다. lint를 한 단계 낮춘 뒤 build는 66~67초가 됐다.
다른 작업과 겹친 b1·b2와 Clippy 단계가 겹친 b3는 표에서 뺐다. b3의 verify 부분은 다른 빌드 없이 174.9초였다.
조용한 회차 사이에도 verify가 155~175초로 흔들렸다. 변경 후 두 회차의 여유는 16~18초다.

## 줄인 것과 남는 안전망

시험·단언·시한은 지우거나 바꾸지 않았다. 같은 검사를 겹쳐 돌거나 중복을 뺐다.

| 바꾼 것 | 이유 | 그래도 회귀를 잡는 곳 |
| --- | --- | --- |
| 착지 뒤 순차로 돌던 세 OS strict Clippy(약 63초) | 같은 세 명령을 gate의 `lint` 단계에서 build와 함께 돈다. OS마다 `target/lint/<OS>`를 써서 Cargo 잠금을 기다리지 않는다 | `lint`의 macOS Clippy, Linux·Windows strict cross(`--all-targets`, `-D warnings`). 한 OS가 실패해도 셋 다 끝까지 보고 gate가 실패한다 |
| 같은 최종 SHA에서 `check-public.sh`를 한 번 더 돌던 것(2~3초) | gate의 public 단계와 같은 검사다 | gate의 public 단계 |
| web 단계 안에서 build 앞에 돌던 `npm test`(4~8초) | Rust 빌드는 `web/dist`만 기다린다 | 기본 전체 gate의 `web-test` 단계(같은 웹 유닛 전체). 부분 실행(`--only web` 등)은 지금처럼 web 안에서 돈다 |

lint는 build보다 한 단계 낮은 우선순위(nice +5)로 돈다. aaa-host 단위 시험 binary 컴파일이 build의 임계 경로이기 때문이다.
lint가 처음 40초 동안 CPU를 나눠 쓰면 그 컴파일이 57초에서 72초까지 늘었다.
실행 단계(Rust·Python·E2E)의 CPU 예산은 그대로이고, lint·build·web-test가 모두 끝난 뒤 시작한다.
GitHub `ci.yml`은 단계마다 `--only`로 부른다. 그래서 lint와 web-test 분리는 CI 경로를 바꾸지 않는다.
새벽 전수 점검(인자 없는 ci-local)에는 web-test 분리만 적용된다.

## 남는 위험

- 측정은 host만 바꾼 흔한 착지다. proto·common을 바꾸면 agent·session까지 다시 빌드·검사한다. 그러면 build와 lint가 길어진다.
- 후보가 `ci-local --only lint`를 돌지 않은 worktree는 착지 lint의 캐시가 비어 있다. 이 Mac에서 kache를 쓴 빈 캐시 lint는 64초였다.
  build 안에 들지만 build를 더 늦출 수 있다. `target/lint`는 OS마다 0.5~0.75GB를 쓴다.
- 시험 단계는 작업량에 묶여 있다. Rust 작업 합계는 약 540초이고 Python 실행기 묶음도 Rust와 비슷한 시각에 끝난다.
  더 줄여야 하면 바뀐 경로에 따라 CI 스크립트 Python 시험을 고르는 것을 다음 수단으로 본다.
  verify profile에서 aaa-host만 incremental로 바꾸는 방법도 있다. 이것은 사용자 profile 결정([build-profiles](build-profiles.md))을 바꾸는 일이라 따로 정한다.

## 참고

Cargo는 같은 build 폴더의 두 호출을 차례로 세운다. 교차 검사도 host 폴더 잠금을 기다린다(`Blocking waiting for file lock on build directory`).
그래서 OS마다 target 폴더를 나눴다. 세 target을 한 Cargo 호출로 묶어 보기도 했다. 이때는 cargo-xwin이 전역 `AR`을 `llvm-lib`로 바꿔
Linux C 의존성(ring 등)의 archive 단계가 깨졌다. [Cargo build cache](https://doc.rust-lang.org/cargo/reference/build-cache.html) ·
[cargo-xwin](https://github.com/rust-cross/cargo-xwin)(0.23.1, MIT). 외부 코드·의존성은 더하지 않았다.
