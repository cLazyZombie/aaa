# 개발 검사와 착지 검증

개발 중에는 바꾼 계약을 지키는 관련 owner를 확인하고, 착지 창에서 최종 통합 SHA의 gate를 한 번 실행한다.
개발 후보마다 전체 ci-local·양 OS cross·Windows production을 반복하지 않는다. 공통 backend·protocol·의존성 변경,
충돌 해소로 영향이 넓어졌으면 관련 owner를 더 확인하고 그 이유를 기록한다. 이미 발생한 실패는 원인과 수리 증거를 남긴다.

`scripts/ci-local.sh`의 인자 없는 실행은 web·fmt·build·test·e2e·public을 검사한다.
Unix에서는 [Linux musl 링크](#linux-musl-링크)도 도구가 준비된 대상마다 검사한다.
네이티브 strict Clippy는 개발의 관련 Rust owner와 GitHub OS별 명시 단계에서 실행한다. 착지 full은 macOS와 양 OS strict cross를 gate 안에서 함께 본다.
실행 자원과 시험 축소의 근거는 [t-1310 측정 기록](testing-ci-budget-t-1310.md)에 있다. 남긴 시험의 시한·단언은 유지한다.
착지 목표는 같은 worktree에서 캐시를 데운 뒤 소스가 바뀌었을 때 병합부터 gate 끝까지 180초다(push·원격 확인 제외, [t-2449 측정](testing-warm-landing-t-2449.md)).
초기 준비와 배포 시간은 따로 기록한다. Cargo unit별 시간은 `target/cargo-timings/`에 남긴다.
로컬 macOS의 `ci-local.sh`는 `CARGO_PROFILE_VERIFY_INCREMENTAL`과 `KACHE_PRESERVE_INCREMENTAL`의 기본값을 true로 둔다.
이미 지정한 값은 유지한다. GitHub Actions에서는 두 기본값을 설정하지 않는다([측정과 디스크 비용](testing-warm-landing-t-3568.md)).
`scripts/verify.py`는 변경 범위와 시험 목록을 기록하고 같은 단계 명령을 호출한다. Python 3.11 이상을 사용한다.

## 개발

```sh
# 바꾼 웹 spec 자동 선택. 웹 E2E 전수를 원하면 --all-specs를 붙인다.
nice -n 15 python3 scripts/verify.py develop --base origin/main
# 웹 타입·번들·웹 유닛 전체 + 관련 E2E + 공개 검사
nice -n 15 python3 scripts/verify.py develop --base origin/main --spec 23,109
# 관련 Rust crate와 strict clippy. 필요하면 --package를 더하거나 --spec을 함께 쓴다.
nice -n 15 python3 scripts/verify.py develop --base origin/main --package aaa-host
# 직접 좁힐 때도 실제 owner를 명시한다.
nice -n 15 cargo test --profile verify --locked -p aaa-host --lib backup::tests::
nice -n 15 bash scripts/ci-local.sh --only web,e2e,public --spec 23,109
```

`--spec`은 개발용 `--only …e2e…`에서만 받는다. 실행 binary의 별도 사본·번들 최신성 검사를 그대로 거치고,
선택한 spec의 모든 기기 조합을 실행한다. 선택은 로그의 `e2e-selection.txt`에 남긴다. 부분 통과를 전체 통과로 쓰지 않는다.
웹 전용 개발에서 선택을 생략하면 Git 변경 목록의 `web/e2e/specs/번호-이름.mjs`를 파일명으로 정확히 실행한다.
바뀐 spec이 없거나 삭제·이동 원본·인식할 수 없는 spec 경로가 하나라도 있으면 전수다. 웹 타입·번들·유닛 전체와 공개 검사도 함께 실행한다.
여러 기능을 함께 수정했다면 `--spec`으로 owner를 더 지정하거나 `--all-specs`로 전수를 선택한다.
Rust 개발은 `--package`로 지정한 crate의 포맷을 먼저 확인한 다음 시험과 strict Clippy를 실행한다.
웹도 확인하려면 `--spec` 또는 `--all-specs`를 함께 쓴다.
계획·결과 원장의 `e2e_selection`은 변경 파일 자동 선택(`changed-specs`), 명시한 목록(`explicit`), 전체 목록(`all`), 착지 목록(`landing`)을 구분한다.

### Playwright 판이 다를 때

웹 E2E는 Playwright 1.64.1만 받는다. 전역에 다른 판이 있으면 전역은 그대로 두고 이 worktree의 `target`에 패키지만 받아
`NODE_PATH`로 넘긴다. 브라우저는 사용자 공용 캐시의 것을 쓴다. 그 판의 브라우저가 캐시에 없으면 E2E가 시작하지 못한다.

```sh
npm install --prefix "$PWD/target/playwright-1.64.1" --no-save --no-audit --no-fund playwright@1.64.1
export NODE_PATH="$PWD/target/playwright-1.64.1/node_modules"
nice -n 15 bash scripts/ci-local.sh --only web,e2e,public --spec 23
```

`verify.py`의 develop과 landing도 같은 `NODE_PATH`를 물려받는다.

## Linux musl 링크

일반 Linux 작업은 glibc를 사용한다. GitHub의 `musl-x86_64`와 `musl-aarch64` 작업은 각각 해당 CPU의
Ubuntu에서 웹 자산을 빌드하고 musl-gcc로 CLI를 링크한 뒤 `--version`으로 기동을 확인한다.
일반 GitHub CI에서는 두 작업이 모두 필수다. 도구가 없거나 링크에 실패하면 해당 작업이 실패한다.

Unix 로컬 전체 검사와 full 착지는 x86_64와 arm64의 준비 상태를 따로 확인한다. 대상의 Rust 표준 라이브러리가
없거나 교차 컴파일에 필요한 Zig가 없으면 그 링크만 건너뛴다. 터미널과 `workspace-summary.tsv`에
대상과 빠진 도구, 일반 CI에서 링크를 검사한다는 안내를 남긴다. 자동 설치는 하지 않는다.
시작한 빌드의 오류는 그대로 실패로 기록한다. 웹·문서만 바뀐 착지는 두 링크 모두 생략한다.

```sh
nice -n 15 bash scripts/ci-local.sh --only musl-x86_64,musl-aarch64
```

현재 Linux CPU에 맞는 musl-gcc가 있으면 해당 대상은 Zig 없이 링크한다. 교차 컴파일에는 기본적으로 Zig(`PATH` 또는 `AAA_ZIG`)와
Rust의 LLD를 쓴다. 같은 Rust 판의 대상 표준 라이브러리를 별도로 준비했다면
`AAA_MUSL_SYSROOT`에 `lib/rustlib`을 담은 폴더를 지정할 수 있다.
`verify` 프로필의 debug assertions를 끄고 `target/<대상>/verify/aaa`를 만든다.
이 검사에서 한쪽이 실패해도 다른 쪽의 결과를 수집한다. 배포용 최적화와 실제 게시 파일의 판 확인은 release가 맡는다.

## 착지

병합 전에 착지 도구가 실제 후보의 전체 SHA와 원격 main에서 방금 확인한 전체 SHA를 발급 기록과 대조한다.

```sh
aaa landing check <thread> --repo <저장소> --candidate <후보-SHA> --base <원격-main-SHA>
```

종료 코드가 0일 때 확인한 두 SHA로 통합한다. 창이 없거나 대상이 다르거나 host 조회가 실패하면 병합을 멈춘다.
후보나 기준이 달라졌으면 coordinator에게 새 창을 요청한다. push 전에도 원격 main을 다시 읽고 확인한다.
착지 도구는 저장소 설정에서 대상 저장소를 얻고, 실제로 통합할 Git 커밋을 조회 인자에 넘긴다.

착지 시작 시점의 main SHA를 기준으로 보존한다. 후보들 통합·충돌 해소를 끝내고 커밋한 뒤 같은 기준으로 실행한다.
gate 범위를 계산할 때는 이 SHA를 쓴다. 원격 main이 움직이면 push 전에 창을 다시 확인한다.

```sh
nice -n 15 python3 scripts/verify.py landing --base <착지-시작-main-SHA> --dry-run
nice -n 15 python3 scripts/verify.py landing --base <착지-시작-main-SHA>
```

| 최종 변경 | 로컬 착지 gate | 보존하는 계약 |
| --- | --- | --- |
| `web/src/`, `web/public/`, `web/test/`, `web/e2e/specs/`와 Markdown 문서만 | `ci-local --only web,e2e,public` | 타입·번들·웹 유닛 전체, 현재 자산을 내장한 host·agent, 착지 Chromium·WebKit E2E |
| `docs/`의 Markdown만 | `ci-local --only public` | 공개 저장소 검사 |
| 그 밖, 혼합 변경, 변경 없음 | ci-local 전체와 lint | Rust workspace 사전 컴파일과 유닛·doctest, 준비된 Linux musl 대상의 CLI 링크, Python 전체, 의존 경계·설치/SSH·백업·착지 E2E, macOS·Linux·Windows strict Clippy |

`verify.py landing`은 위 로컬 gate를 실행한다. full 범위의 gate는 `lint` 단계에서 macOS strict Clippy와 Linux/Windows
strict cross를 build와 함께 실행한다. 따로 다시 돌리지 않는다. Windows 코드 변경은 실제 Windows owner를 확인한다.
배포 후보의 production/native/전달 전 검증은 아래 별도 절차로 수행한다. 웹 전용 범위에서 무관한 양 OS cross를 다시 실행하지 않는다.
gate의 public 단계가 최종 SHA의 push 전 공개 검사다. 같은 SHA에서 `check-public.sh`를 다시 돌리지 않는다.

`lint`는 OS마다 이 worktree의 `target/lint/<OS>`를 써서 build와 서로의 Cargo 잠금을 기다리지 않는다.
세 결과를 모두 기다리고 OS별 종료 코드를 남긴다. 후보는 병합 준비 전에 같은 명령으로 세 OS를 확인한다.
그러면 착지의 lint도 데운 캐시를 쓴다.

```sh
nice -n 15 bash scripts/ci-local.sh --only lint
```

Git의 기준 SHA부터 현재 작업 파일까지 직접 비교한다. rename은 삭제·추가 양쪽 경로를 보며 미추적 파일도 포함한다.
착지는 clean HEAD에서만 시작하고 실행 뒤 HEAD·작업 파일이 바뀌면 실패한다. `--spec`·`--all-specs`·`--package`·`AAA_E2E_ONLY`는 착지에서 거부한다.
실행 계획·기준/최종 SHA·변경 파일·종료 코드·경과는 `target/verification/<단계>-<시각>/`에 보존한다.

웹 전용 gate는 Rust 시험 사전 컴파일·Rust 전수·무관한 Linux/Windows cross를 반복하지 않는다. 대신 실제 내장 자산 빌드는 유지한다.
웹 package/lockfile·번들러·patch·proto·harness·공유 fixture·CI 스크립트가 바뀌면 전체로 돌아간다. full gate는 기존대로 양 OS strict cross와
Windows 변경의 실제 native owner를 확인한다. cross 성공을 Windows 실행 성공으로 기록하지 않는다.

착지에서는 `scripts/landing-tests.json`의 브라우저 파일과 이번에 추가·변경한 spec을 실행한다.
변경한 파일과 단계 선택이 없는 파일은 모든 기기와 단언을 실행한다. 단계 목록이 있는 기존 파일은 필수 단계와 그 준비를 실행한다.
삭제하거나 이름을 바꾼 필수 파일·단계는 목록도 함께 고친다.
iPhone 첫 응답 경합, history/PTY, 대량 처리와 권한 경계는 이 목록에 남긴다.
전체 범위 착지는 Rust `install`·`m13`·`e2e`의 필수 owner를 정확한 이름으로 골라 실행한다.
macOS 런처 책임 경로를 재는 별도 `restart`와 보고서 사본의 추가 경계를 보는 `report_copy`는 전수 점검에서 실행한다.
그 밖의 Rust 통합 시험은 착지에서도 전수로 실행한다.
선택한 파일이나 시험 이름이 없으면 검증이 실패한다.

새벽 전수 점검에는 `aaa verify` 또는 `aaa verify -- nice -n 15 bash scripts/ci-local.sh`를 사용한다.
작업 세션에서 착지 후보나 야간 검증을 별도 checkout으로 검사할 때는 해당 커밋을 `aaa artifact verify`에 넘긴다.

```sh
aaa artifact verify <통합-SHA> -- nice -n 15 python3 scripts/verify.py landing --base <착지-시작-main-SHA>
aaa artifact verify <확인-SHA> -- nice -n 15 bash scripts/ci-local.sh
```

실행기는 `AAA_THREAD_TMP` 아래에 detached checkout과 그 안의 target을 등록한다. 성공하면 검증 기록을
원래 checkout의 `target/aaa-verification/`에 옮기고 생성한 checkout과 빌드 출력을 회수한다.
검증 실패·중단, Git 변경 또는 열린 핸들이 있으면 자료가 남고 해당 작업의 잔량에 표시된다.
이 경로와 GitHub `ci.yml`의 OS별 시험 및 브라우저 행렬은 모든 기존 owner를 실행한다.
기본 Rust CI는 `macos-15`(Apple Silicon), `ubuntu-24.04`, `windows-2025`에서 실행한다. 웹 E2E는 세 독립 `macos-15` 러너에
spec 단위로 나누고 각 러너에서 worker 하나로 실행한다. CI에만 실패 작업의
새 실험실 재확인을 한 번 허용하며 최초 실패·재확인 결과를 모두 보존한다. 로컬 착지는 재확인 0이며
`AAA_E2E_SHARD`·0이 아닌 `AAA_E2E_RETRIES`·`AAA_CI_WINDOWS_INSTALL_RECHECK`도 거부한다.
GitHub Windows는 확인된 ConPTY 정체 서명·세 설치 owner에만 최초 원문을 보존한 1회 재확인을 허용한다. [실패 이력과 보존 범위](testing-ci-stability-t-1980.md)에 근거가 있다.

## 전체 gate의 실행 자원

2 CPU 이상에서는 읽기 전용 fmt를 web과 함께 끝내고 build를 수행한 뒤 Rust 시험과 웹 E2E를 함께 실행한다. Clippy도 명시했다면 build 뒤에 먼저 완료한다.
기본 전체 gate의 web은 웹 자산까지만 만들고, 웹 유닛 시험(`web-test`)은 build와 함께 돈다. 착지 full의 lint도 이때 함께 돈다.
셋이 모두 끝나야 실행 단계로 간다. 실행 단계의 CPU 예산은 그대로 둔다. build의 임계 경로가 늦지 않게 lint는 한 단계 낮은
우선순위(nice +5)로 남는 CPU를 쓴다.
기본 전체 gate에서 fmt가 실패하면 build·test·e2e를 건너뛴 사유를 원장에 기록하고 공개 검사까지 수행한 뒤 실패한다.
Cargo 컴파일의 병렬도는 바꾸지 않는다. 실행 단계에서는 브라우저에 CPU 수의 2/5(최소 1·최대 6)를 주고 나머지를 Rust에 준다.
10 CPU에서는 Rust 6·브라우저 4이다. 1 CPU에서는 두 단계를 직렬 실행한다. E2E 종료 뒤 Rust가 전체 CPU 예산을 돌려받는다.
착지의 Python 검증은 2 CPU 이상에서 실행기·저장소 두 묶음으로 나눠 동시에 실행하고 양쪽 결과를 기록한다.
macOS에서 두 단계를 함께 돌릴 때는 실제 SSH 서버로 머신을 추가하는 host 시험 묶음과 브라우저가 같은 시각에 실행되지 않도록 한다.
나머지 Rust 시험은 계속 병렬로 돈다. 이 실행의 로그 폴더에 둔 `.ssh-browser.lock`은 각 단계를 실행하는 부모가 쥐고, 끝나면 OS가 반환한다.
Unix Rust의 다중 owner 묶음은 기본 libtest thread 1개, 독립 통합 owner는 한 슬롯을 쓴다.
Windows의 기존 실행 환경과 명시한 worker/thread 값은 보존한다.
E2E만 실행할 때는 CPU 둘마다 worker 하나·최대 6개다. `resources.tsv`와 Rust `state.json`/`events.jsonl`에 예산·반환을 기록한다.

macOS 전체 실행은 이번 `cargo test --no-run`이 만든 verify CLI를 바이트 대조한 별도 사본으로 웹에도 쓴다.
단독 build는 기본적으로 e2e CLI를 만든다. GitHub Unix Rust job은 `--only build --verify-cli`로
독립 CLI를 먼저 링크하고 workspace 시험을 사전 컴파일한다. 두 Cargo 호출의 verify profile이 같아 호환되는 의존 산출물을 재사용한다.
브라우저 job과 Windows 설치 owner는 e2e CLI를 쓰며 Windows production은 별도 release·실기·같은 파일 전달 절차를 따른다.
독립 통합 owner와 큰 unit 모듈은 각각 작업으로 나눠 실행하며 전체 목록과 실행 수가 다르면 실패한다. doctest도 실행한다.
시간 원장은 긴 작업을 먼저 배치하는 데만 쓰며 선택·실패 판정·시한에는 쓰지 않는다.
커밋 SHA와 추적한 상대 경로 목록은 최종 CLI build script가 panic hook에 주입한다. Git 메타데이터만 바뀔 때 공통 backend 캐시는 보존한다.

## 같은 머신에서 겹친 검증

착지 gate는 CPU 수와 관계없이 어느 Mac에서도 돌릴 수 있다. 같은 머신에서 여러 검증이 겹쳐도 된다.
위 실행 자원은 한 검증이 그 머신 전체를 쓴다고 보고 나누므로, Unix의 `ci-local`은 test·e2e 단계 앞에서
같은 사용자의 머신 잠금(`/tmp/aaa-ci-<uid>.lock`, `AAA_CI_MACHINE_LOCK`로 바꿀 수 있다)을 얻는다.
다른 검증이 쥐고 있으면 누가 언제부터 쥐었는지 보이고 풀릴 때까지 기다린다. 시한은 없고, 잠금은 그 셸이 끝나면(죽어도)
OS가 푼다. web·fmt·build는 겹쳐도 된다. Windows는 기존 실행을 바꾸지 않는다.
겹친 검증에서 드러난 시험 결함과 그 측정은 [t-1592 기록](testing-landing-load-t-1592.md)에 있다.

## Windows production은 최종 SHA에서 한 번

최종 통합 SHA가 정해진 뒤 salt를 포함한 실제 release를 별도 Cargo 호출로 한 번 만든다. 전체 ci-local·시험에는 salt를 넣지 않는다.
이 빌드는 production 전용 cfg와 dev 의존성 기능이 합쳐지지 않은 실제 실행 파일을 확인하는 단계다.

```sh
nice -n 15 python3 scripts/windows-production.py build --commit <최종-SHA> \
  --artifact target/windows-production/<최종-SHA> --llvm-bin <LLVM-bin-폴더>
```

깨끗한 현재 worktree의 HEAD가 요청 SHA와 같아야 한다. 웹 자산을 빌드하고 Windows에서는 `cargo build`, 그 밖에서는 `cargo xwin build`를 쓴다.
target은 이 worktree의 `target/`만 쓴다. 출력 폴더가 이미 있으면 덮어쓰거나 다시 빌드하지 않는다. 컴파일·기호 검사 실패도 재시도하지 않는다.
검사한 `aaa.exe`, `aaa.pdb`와 상대 파일 이름만 쓴 `provenance.json`을 함께 보존한다. manifest에는 commit/tree/salt/profile,
각 파일 SHA-256, PE/PDB GUID·age, 줄 표 유무, 빌드 경과가 있다. 빌드 경로·머신 이름은 넣지 않는다.

Windows 실행 검사는 그 폴더를 시험 머신의 작업 전용 폴더로 복사한 뒤 수행한다. `native`는 Python 3.9 이상에서 동작한다.

```powershell
py -3 windows-production.py native --commit <최종-SHA> --artifact C:\aaa-test\<작업-ID>\artifact
```

exe와 PDB의 SHA를 복사 전후에 대조하고, 실제 `--version`이 salt 포함 판과 같은지와 격리한 config/state의 `config check`를 확인한다.
성공하면 같은 파일 해시에 결속한 `native-check.json`을 만든다. 서비스·사용자 설정·시스템 정책은 바꾸지 않는다. 이 짧은 실행 확인은
Windows 코드 변경에 필요한 실제 SCM/ConPTY/ACL 등의 owner를 대신하지 않는다. 작업 전용 자원은 검사 뒤 지운다.

native 영수증을 원래 산출물 폴더로 회수하고 다음 명령을 실행한다. `verify`에는 Cargo·npm·재포장·설치·전송이 없다.
Windows SSH의 ANSI pipe에서도 결과와 오류를 한국어로 남기도록 도구가 자기 stdout/stderr만 UTF-8로 설정한다.

```sh
python3 scripts/windows-production.py verify --commit <최종-SHA> \
  --artifact target/windows-production/<최종-SHA> --llvm-bin <LLVM-bin-폴더>
```

PE의 CodeView GUID/age와 실제 PDB를 대조하고 PDB debug·줄 정보, 두 파일 SHA, native 영수증의 SHA·판·성공을 모두 확인한다.
이후 공개 검사와 승인된 push를 마치고 **같은 폴더의 exe/PDB**를 전달한다. 전달 때 다시 빌드하거나 exe를 수정하지 않는다.
전달 대상에서도 같은 SHA를 대조한다. 최종 SHA가 달라지면 옛 후보를 재사용하지 않고 새 SHA의 한 번 빌드·검사를 수행한다.

## 참고한 공개 구현

- [dorny/paths-filter](https://github.com/dorny/paths-filter) ([MIT](https://github.com/dorny/paths-filter/blob/master/LICENSE)):
  변경 경로에 따라 job 범위를 나누는 접근을 참고했다. 이 저장소는 로컬 Git의 미커밋·rename 원본까지 포함하며 알 수 없는 경로는 전체로 둔다.
- [cargo-nextest archive](https://github.com/nextest-rs/nextest/blob/main/site/src/docs/ci-features/archiving.md)
  ([MIT 또는 Apache-2.0](https://github.com/nextest-rs/nextest)):
  빌드와 실행 소비를 나누고 고정 산출물을 재사용하는 접근을 참고했다. runner를 교체하거나 코드를 가져오지는 않았다.
- [Cargo test](https://doc.rust-lang.org/cargo/commands/cargo-test.html): 관련 package/target 선택과 전체 workspace 실행의 구분을 따른다.
- [util-linux flock(1)](https://github.com/util-linux/util-linux/blob/master/sys-utils/flock.c) ([GPL-2.0+](https://github.com/util-linux/util-linux/blob/master/README.licensing)):
  셸이 연 fd에 `flock`을 걸어 그 셸의 수명 동안 쥐는 꼴만 따랐다. macOS에는 이 명령이 없어 Python 표준 `fcntl.flock`으로 같은
  시스템 호출을 부르며 코드는 가져오지 않았다. Cargo도 build 디렉터리를 같은 방식의 파일 잠금으로 차례 세운다.

외부 코드·새 런타임 의존성은 추가하지 않았다. LLVM은 기존 PE/PDB 진단 도구를 호출한다.
