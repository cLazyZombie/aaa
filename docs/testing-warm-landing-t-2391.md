# Warm 착지 검증의 180초 예산

같은 10 CPU Mac의 두 warm 착지 실행이 171.419초와 170.619초에 통과했다. 변경 전 두 실행은 347.848초와 349.155초였다.

## 측정 방법

10 CPU Apple Silicon Mac 한 대를 예약했다. 같은 worktree의 target과 kache를 사용했다. Playwright 1.64.1과 기존 Chromium·WebKit 캐시를 사용했다.
각 warm 실행 직전에 같은 host 함수에서 문자열을 복제하는 식 한 줄을 동작이 같은 다른 식으로 바꾸고 임시 커밋했다.
이 입력은 Cargo가 실제로 소스를 다시 빌드하게 한다. 계측용 소스는 후보 이력에서 제외한다.
`aaa verify -- nice -n 15 python3 scripts/verify.py landing --base <기준-SHA>`의 결과 원장으로 잰다.
단계는 정수 초이며 web·fmt와 Rust·Python·브라우저는 각각 겹쳐 돈다. 초기 준비, 별도 OS 교차 검사와 배포는 이 표의 warm 예산에서 분리한다.

| 실행 | 전체 초 | web | fmt | build | Rust·Python | E2E | public |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 캐시 준비 | 387.025 | 12 | 3 | 97 | 274 | 268 | 2 |
| 변경 전 1 | 347.848 | 11 | 2 | 62 | 271 | 264 | 2 |
| 변경 전 2 | 349.155 | 12 | 2 | 62 | 271 | 265 | 2 |
| 파일 선별만 적용 | 195.263 | 12 | 3 | 62 | 118 | 106 | 2 |
| 대화·첨부 단계 선별도 적용 | 186.783 | 12 | 3 | 61 | 110 | 75 | 2 |
| Rust 통합 범위도 조정 | 181.686 | 12 | 2 | 61 | 105 | 80 | 2 |
| Python 두 묶음 병렬 적용 | 180.574 | 12 | 2 | 64 | 99 | 80 | 3 |
| 최종 범위 1 | **171.419** | 11 | 2 | 62 | 93 | 70 | 3 |
| 최종 범위 2 | **170.619** | 11 | 3 | 63 | 93 | 70 | 2 |

## 범위와 보존 계약

전수 점검은 `aaa verify`와 기존 GitHub OS별 CI에서 실행한다. 착지에서 지킬 Rust 통합·웹 E2E의 정확한 범위는
[`scripts/landing-tests.json`](../scripts/landing-tests.json)에 있다. 규칙은 [개발 검사와 착지 검증](verification.md)에 있다.

| 낮 착지에서 덜어낸 범위 | 이유 | 착지에서 계속 보는 계약 |
| --- | --- | --- |
| 웹 51파일 중 기본 목록 밖의 40파일 | 시나리오별 실험실과 기기 반복을 전수 점검으로 모은다 | 기기 페어링·폐기, 저장·전송, IME, 첫 프레임·연결·history/PTY, 대량 처리와 질문 답 복구를 보는 브라우저 11파일. 바뀐 spec은 추가 실행 |
| 대화·첨부 E23의 나머지 단계 | 전체 파일이 첫 후보에서 87.5초를 차지해 브라우저와 SSH 시험의 종료를 늦췄다 | iPhone 첫 목록 응답과 실제 전송, Chromium 전송, 첨부 권한, WebKit 문서 교체·복귀의 5개 단계와 공용 준비 |
| Rust `m13` 109개 중 91개 | 여러 머신·프로필의 반복과 브라우저 E114도 보는 대량 inbox를 전수 점검으로 모은다 | 서비스 배포와 재시작, 완료 일괄 기록·의존 순서·비밀값·소유·저장 복구의 통합 18개, 승인과 저장 영수증의 host 유닛 |
| Rust `install` 37개 중 28개 | 실행 계획의 입력·표시 조합과 실제 작업자·설치 복구의 추가 왕복을 전수 점검으로 모은다 | TLS·비공개 승인·디스크 부족·쓰기 금지를 보는 통합 9개, 승인 사용 기록과 복구를 보는 설치 유닛 전체 |
| Rust `e2e`의 업데이트 교체·되돌림과 launchctl 래퍼, macOS `restart` | 실제 파일 교체와 네이티브 런처 경로를 보는 긴 시험을 전수 점검으로 모은다 | 실제 호스트·로컬·원격 재시작 중 PTY 보존, 재접속·기존 pane 보존, coordinator 배포와 업데이트 유닛 |
| Rust `report_copy` | 보고서 사본의 실행 경계를 전수 점검으로 모은다 | 보고 상태 저장과 완료 통지 순서, 파일 백업과 복원, 보고서 보존의 Rust 유닛 |

Rust 시험 binary는 workspace 전체를 사전 컴파일한다. Python·Rust 유닛과 doctest·웹 유닛·나머지 Rust 통합 시험도 전수다.
마지막 조정 전 실행에서 Python 107개가 직렬로 102.431초 걸렸다. 독립된 실행기·저장소 시험을 둘로 나눠 병렬 실행한다.
두 묶음의 실패 코드와 로그를 모두 보존한다. 최종 두 실행에서 두 Python 묶음은 합계 108개를 검사했다(기존 건너뜀 2개).
최종 착지는 Rust 시험 1,683개 통과와 기존 ignored 6개, 브라우저 11파일·18작업 통과와 재확인 0회였다.
변경 전은 Rust 시험 1,807개 통과와 기존 ignored 8개, 브라우저 51파일·62작업 통과였다.
착지 목록은 정확한 이름으로 검증한다. 이름이 사라졌거나 겹치면 실패한다. 선택한 기존 시험의 기기 조합·단언·시한을 유지한다.
시간 원장은 긴 작업의 배치 순서에 쓴다. 변경된 spec·큰 Rust 재빌드·머신 부하는 경과에 영향을 준다.

## 참고

Cargo의 기존 profile과 산출물 생성을 유지했다. nextest의 정확한 시험 집합, Playwright의 기기 조합을 보존하는 시험 그룹을 참고했다.
외부 코드·의존성 추가 없이 기존 실행기로 구현했다. [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) · [nextest filtersets](https://nexte.st/docs/filtersets/) · [Playwright projects](https://playwright.dev/docs/test-projects)

참고한 프로젝트의 라이선스는 Cargo와 nextest가 MIT 또는 Apache-2.0이며 Playwright는 Apache-2.0이다. [Cargo](https://github.com/rust-lang/cargo/blob/master/LICENSE-MIT) · [nextest](https://github.com/nextest-rs/nextest/blob/main/LICENSE-MIT) · [Playwright](https://github.com/microsoft/playwright/blob/main/LICENSE)
