# macOS thread 임시 폴더의 디스크 판정

## 원인

같은 통합 SHA `cd8dce40`에서 착지는 `23-aaa_agent-36.log`의 `work_root` 유닛 시험 7건이 통과했다. GitHub `macos-15`는 `55-aaa_agent-36.log`에서 같은 묶음 7건 중 1건이 실패했다. CI의 `list-aaa_agent.log`에 실패한 시험이 있고, 양쪽에 공통인 실행기는 `aaa_agent`의 `work_root` 모듈 전체를 실행한다. 착지 필터는 지정한 통합 시험에만 적용된다. [GitHub CI](https://github.com/cLazyZombie/aaa/actions/runs/47285968831/job/144882597648)

| 단계 | CI 실패 문구로 확인한 것 |
| --- | --- |
| 작업 경로와 부팅 경로의 마운트 조회 | 두 조회 모두 성공했고 마운트 지점이 달랐다. |
| 볼륨에서 전체 디스크까지 조회 | 실패한 쪽의 `ParentWholeDisk`가 있었고, 그 장치의 `diskutil info -plist` 조회와 JSON 변환이 끝났다. |
| 전체 디스크 분류 | `Physical`과 기존 Apple Fabric 예외 모두에 해당하지 않았다. 두 볼륨의 전체 디스크 식별자를 대조하기 전에 반환했다. |

원본 job 로그와 Rust 시험 artifact에는 러너의 마운트·장치 매핑이나 `VirtualOrPhysical` 원값이 없다. 어느 쪽 장치에서 반환했는지는 확인할 수 없다. GitHub는 해당 러너를 VM으로 제공하며, macOS VM은 호스트의 디스크 이미지를 게스트 블록 장치로 볼 수 있다. [GitHub 호스팅 러너](https://docs.github.com/en/actions/reference/runners/github-hosted-runners) [Apple의 macOS VM 구성](https://developer.apple.com/documentation/virtualization/running-macos-in-a-virtual-machine-on-apple-silicon)

## 수리와 검증

macOS에서는 APFS 저장 장치의 전체 디스크 식별자를 모으고, 작업·시스템 간 공유 장치를 먼저 찾는다. 식별자가 모두 달라도 양쪽 장치가 물리 장치로 확인되어야 분리를 인정한다. 분리 여부를 확인할 수 없는 경우에도 thread는 등록된 작업 루트에 전용 임시 폴더를 만든다. 확인된 별도 디스크의 Claude 경로 길이 검사도 적용된다.

가상 부팅·데이터 볼륨의 공유 디스크, 여러 APFS 저장 장치 중 하나를 공유하는 경우, 별도 물리 디스크, 서로 다른 식별자에 물리 근거가 없는 경우를 고정 장치 자료로 실행한다. 로컬의 실제 APFS 부팅 스냅샷과 Data 볼륨은 동일한 저장 파티션을 가리켰다. 기존 agent 시험에서 실제 작업 루트에 전용 임시 폴더를 만들고 사용 중에는 보존하는 것도 확인한다.
