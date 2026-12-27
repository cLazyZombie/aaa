#!/usr/bin/env bash
# CI 단계를 로컬에서 한 번에 돈다. 단계의 명령은 여기에만 있다: .github/workflows/ci.yml도 이 스크립트를
# `--only <단계>`로 부른다(OS별로 어느 단계를 도는지만 ci.yml이 정한다). 그래서 로컬과 CI의 명령이 어긋날 수 없다.
#
#   bash scripts/ci-local.sh                       전부(기본)
#   bash scripts/ci-local.sh --only test,e2e       고른 단계만
#   bash scripts/ci-local.sh --skip e2e            빼고 전부
#   bash scripts/ci-local.sh --logs DIR            로그 폴더(기본 target/ci-local/<시각>)
#   bash scripts/ci-local.sh --tee                 단계 출력을 로그와 함께 화면에도 낸다(CI가 쓴다)
#   bash scripts/ci-local.sh --only musl-x86_64,musl-aarch64   두 Linux 배포 대상에 CLI 링크
#   bash scripts/ci-local.sh --only linux-clippy   Zig로 Linux strict cross 검사(선택 단계)
#   bash scripts/ci-local.sh --only lint           착지와 같은 세 OS strict Clippy(macOS, target/lint 캐시)
#   bash scripts/ci-local.sh --only web,e2e --spec 23,109   개발 중 관련 E2E만
#
# 기본: web fmt build, Unix의 두 musl 링크, test e2e public. test·e2e가 CPU 예산을 나눠 함께 돈다.
# clippy는 개발 owner·CI가 명시해서 실행한다. 함께 고르면 준비 뒤 먼저 끝내 Cargo 잠금을 나눈다.
# 착지 전체 gate(AAA_CI_LANDING_SPECS가 있고 --only·--skip 없음)는 lint를 더해 build와 함께 돌고 둘 다 끝난 뒤 시험한다.
# 기본 전체 gate(2 CPU 이상)는 web이 웹 자산까지만 만들고 웹 유닛 시험(web-test)을 build와 함께 돈다.
# 1 CPU는 test·e2e도 직렬 실행하며 끝나면 public이다.
# 같은 머신의 다른 검증과 test·e2e 단계는 겹치지 않는다: 머신 잠금(/tmp/aaa-ci-<uid>.lock, AAA_CI_MACHINE_LOCK)을
# 얻을 때까지 기다린다(Unix, docs/verification.md 「같은 머신에서 겹친 검증」).
#   web        웹 front 빌드(npm ci·build)와 순수 규칙 유닛 시험(npm test, node --test). host 실행 파일에 들어간다
#   web-test   기본 전체 gate에서 web 뒤로 뗀 npm test(따로 고르지 않는다)
#   fmt        cargo fmt --all --check
#   build      독립 CLI·unit 사전 컴파일(Unix Rust CI는 --only build --verify-cli, Windows release cfg도 check)
#   musl-x86_64·musl-aarch64  Linux 배포 대상별 CLI 링크. 로컬 도구가 없는 대상은 이유를 남기고 일반 CI에서 검사한다.
#   clippy     cargo clippy --profile verify --workspace --all-targets --locked --keep-going -- -D warnings
#   lint       macOS clippy·Linux·Windows strict cross를 함께 돈다. OS마다 target/lint/<OS>를 써서 build와
#              서로의 Cargo 잠금을 기다리지 않는다. macOS만
#   test       Python 검사와 전체 Rust 시험을 함께 실행한다. 독립 owner 분할과 doctest도 유지한다
#   e2e        웹 E2E(web/e2e/web.e2e.mjs, Playwright Chromium·WebKit, 한글 IME 기록 재생 포함). Unix만.
#              playwright는 전역 npm 모듈로 찾는다(NODE_PATH=$(npm root -g)).
#              전체 실행은 Rust와 CPU를 나누며, E2E만 실행하면 core 둘마다 하나·최대6 worker다.
#              AAA_E2E_WORKERS=1이면 차례로.
#              병렬 단계 전에 이번 build의 실행 파일을 별도 사본으로 고정한다(test의 Cargo 링크 갱신과 겹치지 않는다).
#              아니면 스스로 빌드하고(바뀐 것이 없으면 그대로), web 없이 돌면 web/dist가 웹 소스보다 새것인지 본다.
#   public     scripts/check-public.sh(공개 저장소 검사). AAA_PUBLIC_BASE가 있으면 그 ref 이후 커밋의 메시지·author를 본다
#              (없으면 origin/main. CI는 push의 before나 PR base를 준다)
#
# 기본 전체 gate는 fmt 실패 뒤 build를 시작하지 않는다. web·build에 기대는 단계도 선행 실패 사유를 기록한다.
# 끝에 단계마다 시작·끝 시각, 걸린 시간, 결과, 실패한 단계의 로그 위치를 요약하고, 하나라도 실패하면 1로 끝난다.
# 이 스크립트는 자식 프로세스에 신호를 보내지 않는다(각 명령이 끝나기를 기다린다. 함께 띄운 단계는 모두 끝날 때까지 wait).
set -uo pipefail

ALL="web fmt build musl-x86_64 musl-aarch64 test e2e public"
KNOWN="$ALL clippy linux-clippy lint"
cd "$(dirname "$0")/.." || exit 2
ROOT=$(pwd)
# 고정 binary 입력 경로와 Cargo 출력을 맞춰 외부 target의 낡은 파일을 쓰지 않는다.
export CARGO_TARGET_DIR="$ROOT/target"

ONLY=""
SKIP=""
LOGS=""
TEE=""
E2E_SPEC=""
CLI_PROFILE=e2e
LANDING_SPECS=${AAA_CI_LANDING_SPECS:-}
LANDING_STEPS=${AAA_CI_LANDING_STEPS:-}
unset AAA_CI_LANDING_SPECS AAA_CI_LANDING_STEPS
usage() { sed -n '2,30p' "$0" | sed 's/^# \{0,1\}//'; }
while [ $# -gt 0 ]; do
  case "$1" in
    --only) ONLY=$(echo "${2:-}" | tr ',' ' '); shift 2 ;;
    --only=*) ONLY=$(echo "${1#*=}" | tr ',' ' '); shift ;;
    --skip) SKIP=$(echo "${2:-}" | tr ',' ' '); shift 2 ;;
    --skip=*) SKIP=$(echo "${1#*=}" | tr ',' ' '); shift ;;
    --logs) LOGS="${2:-}"; shift 2 ;;
    --logs=*) LOGS="${1#*=}"; shift ;;
    --tee) TEE=1; shift ;;
    --verify-cli) CLI_PROFILE=verify; shift ;;
    --spec) E2E_SPEC="${2:-}"; [ -n "$E2E_SPEC" ] || { echo '--spec 뒤에 번호가 필요하다' >&2; exit 2; }; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "모르는 인자: $1" >&2; usage >&2; exit 2 ;;
  esac
done
# CI 전용 분할·재확인이 로컬 전체 gate에 섞이지 않게 한다.
if [ -n "${AAA_E2E_SHARD:-}" ] || [ "${AAA_E2E_RETRIES:-0}" != 0 ]; then
  [ "${GITHUB_ACTIONS:-}" = true ] || { echo 'E2E 분할·재확인은 GitHub CI에서만 쓴다' >&2; exit 2; }
fi
if [ "${AAA_CI_WINDOWS_INSTALL_RECHECK:-0}" != 0 ]; then
  [ "${AAA_CI_WINDOWS_INSTALL_RECHECK:-}" = 1 ] && [ "${GITHUB_ACTIONS:-}" = true ] || { echo 'Windows 설치 재확인은 명시한 GitHub CI에서만 쓴다' >&2; exit 2; }
fi
if [ -n "$E2E_SPEC" ]; then
  case " $ONLY " in *" e2e "*) ;; *) echo '--spec은 --only e2e를 명시한 개발 검사에서만 쓴다' >&2; exit 2 ;; esac
  echo "개발 관련 검사: E2E $E2E_SPEC (전체 gate 아님)"
fi
if [ -n "$LANDING_SPECS" ]; then
  if [ -n "${E2E_SPEC}${AAA_E2E_ONLY:-}${AAA_E2E_SHARD:-}" ] || [ "${AAA_E2E_RETRIES:-0}" != 0 ]; then
    echo '착지 E2E는 개발 선택·분할·재확인과 함께 실행할 수 없다' >&2
    exit 2
  fi
  echo "착지 E2E: $LANDING_SPECS"
fi
for s in $ONLY $SKIP; do
  case " $KNOWN " in *" $s "*) ;; *) echo "모르는 단계: $s (단계: $KNOWN)" >&2; exit 2 ;; esac
done
# cross 도구·target이 없는 기본 CI에는 추가하지 않는다. 명시한 실행만 기존 집계에 넣는다.
case " $ONLY " in *" linux-clippy "*) ALL="$ALL linux-clippy" ;; esac
case " $ONLY " in *" clippy "*) ALL="$ALL clippy" ;; esac
case " $ONLY " in *" lint "*) ALL="$ALL lint" ;; esac
# 착지 전체 gate는 push 전 세 OS strict Clippy까지 한 번에 확인한다(docs/verification.md 「착지」).
if [ -n "$LANDING_SPECS" ] && [ -z "$ONLY$SKIP" ]; then ALL="$ALL lint"; fi
[ -n "$LOGS" ] || LOGS="target/ci-local/$(date +%Y%m%d-%H%M%S)"
mkdir -p "$LOGS" || exit 2
LOGS=$(cd "$LOGS" && pwd)

case "$(uname -s)" in
  Darwin) OS=macos ;;
  Linux) OS=linux ;;
  MINGW*|MSYS*|CYGWIN*) OS=windows ;;
  *) OS=other ;;
esac
# 같은 작업 폴더에서 후보와 통합판을 연달아 짓는다. 로컬 Mac은 host와 두 musl 대상의 중간 결과를 재사용한다.
if [ "$OS" = macos ] && [ "${GITHUB_ACTIONS:-}" != true ]; then
  export CARGO_PROFILE_VERIFY_INCREMENTAL=${CARGO_PROFILE_VERIFY_INCREMENTAL:-true}
  # kache가 소스 변경을 본 뒤에야 증분 상태를 만들면 첫 통합에는 쓸 수 없다.
  export KACHE_PRESERVE_INCREMENTAL=${KACHE_PRESERVE_INCREMENTAL:-true}
fi
if [ "$CLI_PROFILE" = verify ] && { [ "$ONLY" != build ] || [ -n "$SKIP" ] || [ "$OS" = windows ]; }; then
  echo '--verify-cli는 Unix의 --only build에서만 쓴다' >&2
  exit 2
fi

# 격리한 시험 CLI·host·agent마다 머신 전체 코어 수의 runtime을 만들지 않는다.
# Windows native owner의 기존 환경은 유지한다.
if [ "$OS" != windows ]; then export TOKIO_WORKER_THREADS=${TOKIO_WORKER_THREADS:-2}; fi

wanted() {
  local s=$1
  case " $ALL " in *" $s "*) ;; *) return 1 ;; esac
  if [ -n "$ONLY" ]; then case " $ONLY " in *" $s "*) ;; *) return 1 ;; esac; fi
  case " $SKIP " in *" $s "*) return 1 ;; esac
  return 0
}

# Cargo 빌드의 병렬도는 바꾸지 않는다. 실행 단계만 같은 CPU를 중복 예약하지 않게 나눈다.
CI_CPUS=1
if wanted test || wanted e2e || { wanted web && wanted fmt; }; then
  ci_rust=0; wanted test && ci_rust=1
  ci_web=0; wanted e2e && [ "$OS" != windows ] && ci_web=1
  python3 scripts/ci_resources.py "$ci_rust" "$ci_web" >"$LOGS/resources.tsv" || exit 2
  IFS='|' read -r CI_CPUS ci_rust_slots ci_web_workers <"$LOGS/resources.tsv"
  if [ "$ci_rust" -eq 1 ]; then
    export AAA_RUST_TEST_CPU_BUDGET=${AAA_RUST_TEST_CPU_BUDGET:-$ci_rust_slots}
    export AAA_RUST_TEST_WORKERS=${AAA_RUST_TEST_WORKERS:-$CI_CPUS}
    if [ "$OS" != windows ]; then export RUST_TEST_THREADS=${RUST_TEST_THREADS:-1}; fi
  fi
  if [ "$ci_web" -eq 1 ]; then export AAA_E2E_WORKERS=${AAA_E2E_WORKERS:-$ci_web_workers}; fi
fi
# Rust 빌드는 웹 자산(web/dist)만 기다린다. 웹 유닛 시험은 build와 함께 돌고 같은 결과 요약에 남는다.
WEB_TEST_APART=""
if [ "$CI_CPUS" -gt 1 ] && [ -z "$ONLY$SKIP" ]; then WEB_TEST_APART=1; ALL="$ALL web-test"; fi

# ── 단계 명령(여기가 유일한 정의다) ──
step_web() {
  python3 scripts/check_fixture_secrets.py && (cd web && npm ci --no-audit --no-fund && npm run build &&
    if [ -z "$WEB_TEST_APART" ]; then npm test; fi)
}
step_web_test() { (cd web && npm test); }
step_fmt() { cargo fmt --all --check; }
# Windows release 전용 cfg는 check로 확인하고 내부 실행 파일은 verify로 빌드한다.
# 실제 배포 최적화·PDB 검증은 release workflow가 담당한다.
step_build() {
  if [ "$OS" = windows ]; then
    cargo check --profile release --locked -p aaa --bin aaa --target x86_64-pc-windows-msvc || return $?
  fi
  # macOS 전체 실행은 integration test의 CLI를 공유한다. 단독 build와 다른 OS의
  # SSH/native owner가 요구하는 기존 e2e 산출물은 같은 명령으로 만든다.
  if [ "$OS" != macos ] || ! wanted test || ! wanted e2e; then
    cargo build --profile "$CLI_PROFILE" --locked -p aaa --bin aaa || return $?
  fi
  # integration test가 쓰는 실제 verify/aaa를 웹에도 고정 복사한다. 같은 CLI를 두 profile로 만들지 않는다.
  # cold unit codegen을 headless와 겹치지 않는다. test의 no-run은 산출물 목록만 다시 모은다.
  # 병합 뒤 재빌드 비용을 Cargo unit별로 남긴다. 캐시 판정과 실행 범위는 Cargo가 그대로 정한다.
  cargo test --profile verify --workspace --locked --no-fail-fast --no-run --timings
}
native_musl() {
  [ "$OS" = linux ] && [ "$(uname -m)" = "$1" ] && command -v musl-gcc >/dev/null
}

# 로컬에 설치되지 않은 대상만 건너뛴다. 컴파일·링크 오류와 GitHub의 도구 누락은 실패로 남긴다.
musl_skip_reason() {
  local arch=$1 target="$1-unknown-linux-musl" libdir cc="CC_${1}_unknown_linux_musl" ar="AR_${1}_unknown_linux_musl"
  [ "${GITHUB_ACTIONS:-}" != true ] || return 0
  if [ -n "${AAA_MUSL_SYSROOT:-}" ]; then
    libdir="$AAA_MUSL_SYSROOT/lib/rustlib/$target/lib"
  else
    libdir=$(rustc --target "$target" --print target-libdir) || return 0
  fi
  if ! compgen -G "$libdir/libstd-*.rlib" >/dev/null; then
    echo "$target Rust 표준 라이브러리 없음. 일반 CI에서 링크 검사"
  elif ! native_musl "$arch" && { [ -z "${!cc:-}" ] || [ -z "${!ar:-}" ]; } &&
       ! command -v "${AAA_ZIG:-zig}" >/dev/null; then
    echo "$target 교차 컴파일용 Zig 없음. 일반 CI에서 링크 검사"
  fi
}

# release의 cfg와 musl 심벌을 실제 CLI에서 확인한다. 배포용 최적화·기호 생성은 release가 맡는다.
step_musl() (
  local arch=$1 target="$1-unknown-linux-musl" cc="CC_${1}_unknown_linux_musl" linker
  local ar="AR_${1}_unknown_linux_musl"
  linker="CARGO_TARGET_$(echo "$arch" | tr '[:lower:]' '[:upper:]')_UNKNOWN_LINUX_MUSL_LINKER"
  export CARGO_PROFILE_VERIFY_DEBUG_ASSERTIONS=false
  if native_musl "$arch"; then
    export "$cc=${!cc:-musl-gcc}" "$linker=${!linker:-musl-gcc}"
  else
    # C 의존성만 Zig로 교차 컴파일하고, Rust와 함께 배포되는 musl과 LLD로 링크한다.
    # macOS 기본 ar는 Linux ELF 멤버를 버리고 빈 아카이브를 만들 수 있다.
    export "$cc=${!cc:-$ROOT/scripts/cross/zig-musl-cc}" "$ar=${!ar:-$ROOT/scripts/cross/zig-musl-ar}"
    if [ -z "${!linker:-}" ]; then
      export "$linker=rust-lld"
      # cc 드라이버를 거치지 않으므로 .cargo/config.toml의 -Wl, 접두사를 뺀다.
      export RUSTFLAGS="${RUSTFLAGS:-} -C linker-flavor=ld.lld -C link-arg=--compress-debug-sections=zlib"
    fi
  fi
  # 전역 toolchain을 바꾸지 않고 같은 Rust의 대상 표준 라이브러리를 따로 둔 경우.
  if [ -n "${AAA_MUSL_SYSROOT:-}" ]; then
    export RUSTFLAGS="${RUSTFLAGS:-} --sysroot=$AAA_MUSL_SYSROOT"
  fi
  cargo build --profile verify --locked -p aaa --bin aaa --target "$target"
)
step_musl_x86_64() { step_musl x86_64; }
step_musl_aarch64() { step_musl aarch64; }
# 한 crate가 실패해도 나머지를 모두 본다: 아니면 cargo가 새 unit을 띄우지 않아 뒤 crate의 오류가 로그에 없다(10-18 windows: process.rs
# unused import가 9eeced3 뒤 main CI에서 clip.rs dead code를 가렸다)
step_clippy() { cargo clippy --profile verify --workspace --all-targets --locked --keep-going -- -D warnings; }
step_linux_clippy() { bash scripts/ci-linux-clippy.sh; }
lint_os() {
  # 고정한 CARGO_TARGET_DIR를 OS별 폴더로 바꾼다. 같은 worktree의 target 아래만 쓴다.
  # 함께 도는 build가 시험 단계의 시작을 정하므로 lint는 한 단계 낮은 우선순위로 남는 CPU를 쓴다.
  export CARGO_TARGET_DIR="$ROOT/target/lint/$1"
  case "$1" in
    macos) nice -n 5 cargo clippy --profile verify --workspace --all-targets --locked --keep-going -- -D warnings ;;
    linux) nice -n 5 bash scripts/ci-linux-clippy.sh ;;
    windows) nice -n 5 cargo xwin clippy --profile verify --workspace --all-targets --locked --keep-going \
      --target x86_64-pc-windows-msvc -- -D warnings ;;
  esac
}
# 한 OS가 실패해도 나머지를 끝까지 보고 OS별 종료 코드를 남긴다.
step_lint() {
  local os pid entries="" entry code status=0 codes=""
  for os in macos linux windows; do
    (lint_os "$os") >"$LOGS/lint-$os.log" 2>&1 &
    entries="$entries $os:$!"
  done
  for entry in $entries; do
    os=${entry%%:*}
    code=0
    wait "${entry#*:}" || code=$?
    echo "── lint $os(종료 코드 $code)"
    cat "$LOGS/lint-$os.log" || status=1
    codes="$codes $os=$code"
    [ "$code" -eq 0 ] || status=1
  done
  echo "세 OS Clippy 종료 코드:$codes"
  return $status
}
python_tests() {
  local runner=(scripts.test_rust_tests scripts.test_build_watch scripts.test_ci_local scripts.test_ci_resources
    scripts.test_workspace_metrics scripts.test_workspace_record scripts.test_linux_cross scripts.test_case_phases scripts.test_verify)
  local repo=(scripts.test_fixture_secrets scripts.test_deploy_build scripts.test_check_public scripts.test_release
    scripts.test_install_site scripts.test_short_ids scripts.test_windows_production scripts.test_windows_install_recheck)
  if [ -z "$LANDING_SPECS" ] || [ "$CI_CPUS" -eq 1 ]; then
    python3 -m unittest "${runner[@]}" "${repo[@]}"
    return $?
  fi
  # 두 묶음은 격리된 fixture를 쓴다. 한쪽이 실패해도 양쪽 결과를 보존한다.
  local runner_pid runner_code=0 repo_code=0
  python3 -m unittest "${runner[@]}" >"$LOGS/python-runner.log" 2>&1 &
  runner_pid=$!
  python3 -m unittest "${repo[@]}" >"$LOGS/python-repo.log" 2>&1 || repo_code=$?
  wait "$runner_pid" || runner_code=$?
  cat "$LOGS/python-runner.log" "$LOGS/python-repo.log" || return 1
  printf 'Python 묶음 종료 코드: 실행기 %s · 저장소 %s\n' "$runner_code" "$repo_code"
  [ "$runner_code" -eq 0 ] && [ "$repo_code" -eq 0 ]
}
# 한 binary가 실패해도 나머지를 모두 돈다: fail-fast면 앞 binary 실패가 뒤 crate 유닛 시험을 돌지 않게 해, main이 빨간 동안 그 결과가 어느 run에도 없다
step_test() {
  python3 scripts/check_fixture_secrets.py || return $?
  if [ "$OS" = windows ]; then
    pwsh -NoProfile -File scripts/test-windows-sshd-command.ps1 || return $?
    if [ "${AAA_CI_WINDOWS_INSTALL_RECHECK:-0}" = 1 ]; then
      python3 scripts/windows_install_recheck.py --logs "$LOGS/windows-install"; return $?
    fi
    cargo test --profile verify --workspace --locked --no-fail-fast; return $?
  fi
  local python_pid python_code=0 rust_code=0
  # 서로 산출물을 쓰지 않는 검사다. 어느 쪽이 실패해도 둘 다 끝까지 확인한다.
  python_tests >"$LOGS/python.log" 2>&1 &
  python_pid=$!
  AAA_RUST_TEST_LANDING="${LANDING_SPECS:+1}" python3 scripts/rust_tests.py --logs "$LOGS/rust" || rust_code=$?
  wait "$python_pid" || python_code=$?
  # 실패를 흉내 낸 fixture도 출력한다. 바깥 suite의 실제 종료 코드를 각 줄에 붙여
  # 실패 수집기와 annotation 재출력에서도 성공한 Python 시험의 자식 출력을 구분한다.
  awk -v code="$python_code" '{ print "[python exit=" code "] " $0 }' "$LOGS/python.log"
  # 긴 다른 쪽의 출력 뒤에도 실패한 검사를 CI annotation에서 찾을 수 있게 남긴다.
  if [ "$python_code" -ne 0 ]; then echo "FAIL python: exit=$python_code, 로그 $LOGS/python.log"; fi
  if [ "$rust_code" -ne 0 ]; then echo "FAIL test: exit=$rust_code, 로그 $LOGS/rust"; fi
  [ "$python_code" -eq 0 ] && [ "$rust_code" -eq 0 ]
}
E2E_BIN_DIR=""
E2E_BIN=""
E2E_PREP_FAILED=""
cleanup_e2e_bin() {
  if [ -n "$E2E_BIN_DIR" ]; then
    rm -f "$E2E_BIN_DIR/aaa"
    rmdir "$E2E_BIN_DIR"
  fi
}
trap cleanup_e2e_bin EXIT
prepare_e2e_bin() {
  local source="$ROOT/target/e2e/aaa"
  if [ "$OS" = macos ] && [ "$(result_of build)" = ok ] && wanted test; then source="$ROOT/target/verify/aaa"; fi
  # 병렬 검증의 작업 파일과 분리해 이번 E2E가 실행할 바이트를 고정한다.
  if [ "$(result_of build)" != ok ]; then
    cargo build --locked --profile e2e -p aaa --bin aaa || return 1
    source="$ROOT/target/e2e/aaa"
  fi
  E2E_BIN_DIR=$(mktemp -d "$ROOT/target/aaa-ci-e2e.XXXXXX") || return 1
  E2E_BIN="$E2E_BIN_DIR/aaa"
  cp "$source" "$E2E_BIN" || return 1
  cmp "$source" "$E2E_BIN" || return 1
  echo "이번 빌드의 웹 E2E 실행 사본: $E2E_BIN"
}
step_e2e() (
  local root newer built selection="${LANDING_SPECS:-$E2E_SPEC}"
  set --
  if [ -n "$selection" ]; then set -- --spec "$selection"; fi
  if [ -n "$E2E_PREP_FAILED" ]; then cat "$LOGS/e2e-binary.log"; return 1; fi
  # 옛 번들·옛 binary로 시험하지 않는다(--only e2e처럼 web·build 없이 돌 때). host 실행 파일은 web/dist를 넣어 빌드된다
  if [ -z "$(result_of web)" ]; then
    [ -f web/dist/index.html ] || { echo "web/dist가 없다: web 단계를 함께 돈다(--only web,e2e)"; return 1; }
    built=web/node_modules/.cache/aaa-web-build.stamp
    [ -f "$built" ] || built=web/dist/index.html
    newer=$(find web/src web/public web/patches web/scripts web/index.html web/package.json web/package-lock.json web/vite.config.ts \
      web/tsconfig.json web/xterm-source.mjs -newer "$built" -print 2>/dev/null | head -1)
    [ -z "$newer" ] || { echo "web/dist가 ${newer}보다 오래됐다: web 단계를 함께 돈다(--only web,e2e)"; return 1; }
  fi
  root=${NODE_PATH:-$(npm root -g)} || return 1
  if ! NODE_PATH="$root" node -e 'const v = require("playwright/package.json").version; console.log(`Playwright ${v}`); process.exit(v === "1.64.1" ? 0 : 1)' 2>/dev/null; then
    echo "Playwright 1.64.1이 필요하다: npm install -g playwright@1.64.1 && npx playwright@1.64.1 install chromium webkit"
    return 1
  fi
  if [ -n "${AAA_CI_SSH_BROWSER_LOCK:-}" ]; then
    exec 8<>"$AAA_CI_SSH_BROWSER_LOCK" || return 1
    python3 scripts/ci_machine_lock.py --resource-fd 8 || return 1
  fi
  AAA_BIN="$E2E_BIN" AAA_E2E_ARTIFACTS="$LOGS/e2e-failures" NODE_PATH="$root" \
    AAA_CI_LANDING_STEPS="$LANDING_STEPS" node web/e2e/web.e2e.mjs "$@" 8>&-
)
step_public() { bash scripts/check-public.sh ${AAA_PUBLIC_BASE:+"$AAA_PUBLIC_BASE"}; }

# 이번 실행에서 그 단계가 실패했거나 앞 단계 실패로 건너뛰었다
broken() { case "$(result_of "$1")" in FAIL | 건너뜀:*) return 0 ;; esac; return 1; }

# 건너뛸 이유(없으면 빈 글)
skip_reason() {
  case "$1" in
    build)
      if [ -z "$ONLY$SKIP" ] && broken fmt; then echo "앞 단계 실패(fmt)"
      elif broken web; then echo "앞 단계 실패(web)"
      fi ;;
    musl-*)
      if [ "$OS" = windows ]; then echo "Unix만(musl 링크)"
      elif broken build || broken web; then echo "앞 단계 실패(web·build)"
      else musl_skip_reason "${1#musl-}"
      fi ;;
    clippy|test) broken build && echo "앞 단계 실패(build)" ;;
    web-test) broken web && echo "앞 단계 실패(web)" ;;
    lint)
      if [ "$OS" != macos ]; then echo "macOS만(세 OS Clippy)"
      elif [ -z "$ONLY$SKIP" ] && broken fmt; then echo "앞 단계 실패(fmt)"
      elif broken web; then echo "앞 단계 실패(web)"
      fi ;;
    e2e)
      if [ "$OS" = windows ]; then echo "Unix만(웹 E2E)"
      elif broken web || broken build; then echo "앞 단계 실패(web·build)"
      fi ;;
  esac
}

RESULTS=""   # 줄마다: 단계|결과|시작|끝|초|로그
result_of() { printf '%s\n' "$RESULTS" | awk -F'|' -v s="$1" '$1==s{print $2}'; }
failed=""

# 단계 하나를 돌고 결과 줄을 $LOGS/.<단계>.result에 남긴다(함께 띄운 단계는 부모 셸의 RESULTS를 바꿀 수 없다)
run_step() {
  local s=$1 log="$LOGS/$1.log" now end t0 t1 code r
  rm -f "$LOGS/.$s.result"
  now=$(date +%H:%M:%S)
  echo "── $s 시작 $now(로그 $log)"
  t0=$(date +%s)
  if [ -n "$TEE" ]; then
    "step_${s//-/_}" 2>&1 | tee "$log"
    code=$?
  else
    "step_${s//-/_}" >"$log" 2>&1
    code=$?
  fi
  t1=$(date +%s)
  end=$(date +%H:%M:%S)
  if [ $code -eq 0 ]; then r=ok; else r=FAIL; fi
  echo "── $s $r $end($((t1 - t0))초)"
  printf '%s|%s|%s|%s|%s|%s\n' "$s" "$r" "$now" "$end" "$((t1 - t0))" "$log" >"$LOGS/.$s.result"
}

# 끝난 단계의 결과를 RESULTS에 더한다. 실패면 로그 끝을 보이고 GitHub Actions에서는 annotation을 남긴다
collect() {
  local s=$1 log="$LOGS/$1.log"
  if [ -f "$LOGS/.$s.result" ]; then
    RESULTS="$RESULTS$(cat "$LOGS/.$s.result")
"
    rm -f "$LOGS/.$s.result"
  else
    # 결과를 남기기 전에 끝났다(함께 띄운 셸이 죽는 등): 요약에서 빠진 채 통과로 치지 않는다
    echo "── $s: 결과를 남기지 못하고 끝났다"
    RESULTS="$RESULTS$s|FAIL|-|$(date +%H:%M:%S)|0|$log
"
  fi
  [ "$(result_of "$s")" = FAIL ] || return 0
  failed="$failed $s"
  if [ -z "$TEE" ]; then
    echo "── $s 로그 끝:"
    tail -20 "$log" | sed 's/^/   │ /'
  fi
  # job 로그는 로그인해야 받지만 annotation은 누구나 읽는다.
  if [ "${GITHUB_ACTIONS:-}" = true ]; then
    python3 scripts/ci_failure_excerpt.py "$log" |
      awk 'BEGIN { ORS = "%0A" } { gsub(/%/, "%25"); gsub(/\r/, "%0D"); print }' |
      sed "s/^/::error title=ci-local $s::/"
    echo
  fi
}

# 고른 단계면 건너뛸 이유를 RESULTS에 적고 0, 돌 단계면 1로 끝난다(고르지 않은 단계는 0, 아무것도 적지 않는다)
skipped() {
  local s=$1 why now
  wanted "$s" || return 0
  why=$(skip_reason "$s")
  [ -n "$why" ] || return 1
  now=$(date +%H:%M:%S)
  echo "── $s: 건너뜀($why)"
  RESULTS="$RESULTS$s|건너뜀: $why|$now|$now|0|
"
}

# clippy가 끝난 뒤 실행만 겹친다. Rust 준비·doctest가 Cargo 잠금을 다투지 않는다.
TOGETHER="test e2e"

# 고른 단계를 함께 띄우고 모두 끝날 때까지 기다린다. 명령의 stdout/stderr는 로컬 로그에만 쓴다.
# 화면의 속도·종료가 검증 프로세스에 영향을 주지 않게 --tee면 reader가 단계 이름을 붙여 보인다.
run_together() {
  local s stream_done="$LOGS/.stream-done" stream_pid="" step_pids="" step_pid
  echo "── 함께: $*"
  # 이전 실행의 로그·완료 표지를 reader가 읽지 않게 먼저 초기화한다.
  rm -f "$stream_done"
  for s in "$@"; do : >"$LOGS/$s.log"; done
  if [ -n "$TEE" ]; then
    python3 scripts/ci_stream.py "$LOGS" "$stream_done" "$@" 9>&- &
    stream_pid=$!
  fi
  for s in "$@"; do
    TEE="" run_step "$s" 9>&- &
    step_pids="$step_pids $!"
  done
  for step_pid in $step_pids; do wait "$step_pid"; done
  : >"$stream_done"
  if [ -n "$stream_pid" ]; then
    wait "$stream_pid" || failed="$failed 출력"
  fi
  rm -f "$stream_done"
  for s in "$@"; do collect "$s"; done
}

started=$(date +%s)
python3 scripts/workspace_metrics.py start "$LOGS" || true
echo "ci-local: $OS, 로그 $LOGS"
printf '%s\n' "${LANDING_SPECS:-$E2E_SPEC}" >"$LOGS/e2e-selection.txt"
# 포맷은 읽기 전용이며 npm의 출력과 독립이다. 1 CPU에서는 기존처럼 직렬 실행한다.
if [ "$CI_CPUS" -gt 1 ] && wanted web && wanted fmt; then
  run_step fmt &
  fmt_pid=$!
  run_step web; collect web
  wait "$fmt_pid"
  collect fmt
else
  for s in web fmt; do skipped "$s" || { run_step "$s"; collect "$s"; }; done
fi
# build와 lint는 서로 다른 target 폴더를 쓴다. 웹 자산이 준비된 뒤 웹 유닛 시험과 함께 돌고 모두 끝나야 실행 단계로 간다.
prep=""
for s in build lint web-test; do skipped "$s" || prep="$prep $s"; done
if [ "$CI_CPUS" -gt 1 ] && [ "$(echo $prep | wc -w)" -ge 2 ]; then
  run_together $prep
else
  for s in $prep; do run_step "$s"; collect "$s"; done
fi
for s in musl-x86_64 musl-aarch64 clippy; do
  skipped "$s" || { run_step "$s"; collect "$s"; }
done
go=""
for s in $TOGETHER; do skipped "$s" || go="$go $s"; done
unset AAA_RUST_TEST_RELEASE_FILE AAA_CI_SSH_BROWSER_LOCK
case " $go " in
  *" test e2e "*)
    export AAA_RUST_TEST_RELEASE_FILE="$LOGS/.e2e.result"
    if [ "$OS" = macos ] && [ "$CI_CPUS" -gt 1 ]; then
      export AAA_CI_SSH_BROWSER_LOCK="$LOGS/.ssh-browser.lock"
    fi ;;
esac
# 같은 로그 폴더를 다시 써도 이전 완료를 자원 반환으로 보지 않는다.
for s in $go; do rm -f "$LOGS/.$s.result"; done
case " $go " in
  *" e2e "*) prepare_e2e_bin >"$LOGS/e2e-binary.log" 2>&1 || E2E_PREP_FAILED=1 ;;
esac
# 같은 머신의 다른 검증과 실행 단계(Rust 시험·웹 E2E)를 겹치지 않는다. 단계마다 CPU 예산을 이 머신 전체로 잡으므로
# 둘이 겹치면 10 CPU에서 load 150이 되어 시험의 사건 대기가 상한을 넘었다(t-1592, docs/verification.md). 빌드는 겹쳐도
# 된다. 잠금은 이 셸의 fd 9에 걸리고 셸이 끝나면(죽어도) 풀린다. 자식은 fd 9를 물려받지 않는다.
machine_lock=""
if [ -n "$go" ] && [ "$OS" != windows ]; then
  machine_lock=${AAA_CI_MACHINE_LOCK:-/tmp/aaa-ci-$(id -u).lock}
  { exec 9<>"$machine_lock" && python3 scripts/ci_machine_lock.py 9 "$LOGS"; } || exit 2
fi
if [ "$CI_CPUS" -eq 1 ] || [ "$(echo $go | wc -w)" -lt 2 ]; then
  for s in $ALL; do
    case " $go " in *" $s "*) run_step "$s" 9>&-; collect "$s" ;; esac
  done
else
  run_together $go
fi
[ -z "$machine_lock" ] || exec 9>&-
for s in linux-clippy public; do
  skipped "$s" || { run_step "$s"; collect "$s"; }
done

echo
finished=$(date +%s)
echo "ci-local 요약($OS, 모두 $(( finished - started ))초, 로그 $LOGS)"
# 이미 메모리에 있는 종료 결과만 보존한다. 수집·전송·추가 명령은 검증 완료 조건이 아니다.
metric_outcome=succeeded
[ -z "$failed" ] || metric_outcome=failed
{ printf 'v1|%s|%s|%s\n' "$started" "$((finished - started))" "$metric_outcome"; printf '%s' "$RESULTS"; } > "$LOGS/workspace-summary.tsv" || true
python3 scripts/workspace_metrics.py finish "$LOGS" || true
for s in $ALL; do
  printf '%s' "$RESULTS" | awk -F'|' -v s="$s" '$1==s { printf "  %-9s %-8s %s~%s %5s초  %s\n", $1, ($2=="ok"||$2=="FAIL")?$2:"-", $3, $4, $5, ($2=="ok")?"":($2=="FAIL")?$6:$2 }'
done
if [ -n "$failed" ]; then
  echo "실패:$failed"
  exit 1
fi
echo "모두 통과(건너뛴 단계는 위에 이유가 있다)"
