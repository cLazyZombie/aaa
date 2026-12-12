# Linux 저장소 복제와 배포판 링크 검증

## 두 Linux 실행 파일이 링크되지 않은 이유

[일반 CI](https://github.com/cLazyZombie/aaa/actions/runs/48914902906)와 [두 번째 CI](https://github.com/cLazyZombie/aaa/actions/runs/48914904555)는
glibc 환경에서 Linux 실행 파일을 만들었다. 릴리스는 같은 소스를 musl 대상으로 빌드한다.
[arm64](https://github.com/cLazyZombie/aaa/actions/runs/48919210863/job/150453910056)와
[x86_64](https://github.com/cLazyZombie/aaa/actions/runs/48919210863/job/150453910092) 모두
`repo_clone::publish`에서 `undefined reference to renameat2`로 끝났다.

Rust 1.100.0의 두 musl 대상에 포함된 `libc.a`를 `llvm-nm`으로 확인했다. `renameat`과 `syscall`은 있으나
`renameat2` 래퍼는 없다. 복제한 checkout을 옮기는 단계에서 `renameat`을 쓰면 그사이 만들어진 빈 폴더를 덮어쓸 수 있다.

Linux는 `libc::SYS_renameat2`와 `RENAME_NOREPLACE`를 써서 커널에 한 번 요청한다. 대상이 있으면
`AlreadyExists`를 받고 커널이나 파일 시스템이 지원하지 않으면 그 오류를 반환한다.
기존 시험에서 Linux의 오류 종류를 추가로 확인한다. 대상 폴더와 준비한 파일의 보존, 대상이 없을 때 이동 성공도 계속 검사한다.

[libc](https://github.com/rust-lang/libc)와 [rustix의 Linux 파일 시스템 호출](https://github.com/bytecodealliance/rustix/blob/main/src/backend/libc/fs/syscalls.rs)을 대조했다.
두 라이브러리 모두 MIT를 선택할 수 있다. 기존 libc 의존성으로 시스템 호출 번호를 가져온다.

## 검증 경계

[로컬 검사](verification.md#linux-musl-링크)는 두 대상에 실제 CLI를 링크한다. 첫 교차 빌드에서 stable Rust가 거부한
링커 표기를 `ld.lld`로 고쳤다. 이어서 macOS의 ar가 Linux ELF 멤버를 버려 SQLite·ring·zstd 아카이브가 각각
96바이트만 남았다. C 컴파일러와 아카이브 도구를 함께 Zig로 지정한다.
Zig가 만든 C 오브젝트가 별도 UBSan 런타임도 요구했다. 작은 배열 접근을 컴파일해
`-fsanitize-trap=undefined`에서 외부 호출 없이 위반을 중단하는지 대조했다.
기존 ar로 만든 ring의 빈 아카이브가 남아 두 대상의 빌드 폴더를 옮기고 새로 빌드했다.
일반 GitHub CI는 각 CPU의 Linux 러너에서 musl-gcc를 사용하고 빌드한 파일을 실행한다.

## 개발 결과

- macOS에서 두 대상의 실제 CLI가 링크됐다. x86_64 62초, arm64 88초다. 두 ELF에
  `aaa_agent::repo_clone::publish`와 `syscall`이 있으며 미해결 `renameat2` 참조와 필요한 공유 라이브러리는 없다.
  실행은 각 Linux 러너에서 확인한다.
- macOS에서 복제 시험 2개, CI·교차 컴파일·검증 도구 시험 35개, fmt와 세 OS strict Clippy가 통과했다.
  셸 계약은 한 대상의 링크 실패가 전체 실패로 남고 다른 대상의 결과도 수집되는지, 축소 착지가 두 링크를 생략하는지 확인한다.

## 로컬 도구가 없을 때

기본 Rust에 두 대상이 없는 상태와, 별도 표준 라이브러리를 지정하고 Zig만 없는 경로를 지정한 상태를 확인했다.
두 경우 모두 Cargo 호출 없이 종료했고 터미널과 `workspace-summary.tsv`에 대상별 누락 사유와 일반 CI 안내가 남았다.

모의 착지에서는 arm64 표준 라이브러리만 뺐다. x86_64 링크와 lint·test·e2e·public 단계가 모두 실행됐다.
Linux에서 Zig 없이도 같은 CPU용 musl-gcc를 쓰는 경로를 별도로 검사했다. GitHub Actions 환경에서는
표준 라이브러리와 Zig가 없어도 링크 단계를 호출하고, 그 명령의 실패를 전체 실패로 보고했다.
