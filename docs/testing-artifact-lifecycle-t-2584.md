# 새 작업 산출물 수명 검증

모든 회수는 격리한 시험 폴더에서 확인했다. 승인된 정책은 미배포 후보 생성 후 14일, 종료된 격리 홈의 재생성 캐시 30일·홈당 1 GiB다. 보존 근거가 없는 이전 자료를 새로 분류하거나 자동 정리에 등록하지 않는다. 이 마지막 원칙은 t-3119에서 바뀌었다: 끝난 작업의 미확인 임시 자료와 주인 없는 칸은 3일 뒤 지운다([검증](testing-thread-temp-expiry-t-3119.md)).

## 계약과 검증 범위

- Chromium E2E 152는 실제 CLI·host·agent로 촬영과 검증을 실행한다. 바이트가 일치한 불변 사본으로 원본을 회수하고, 사본 상한을 넘긴 파일과 링크가 섞인 원본을 보류한다. Git 작업 목록에서 성공한 별도 checkout의 회수를 확인하고 실패 기록 보존, 작업 화면의 크기·사유·시도 시각, 빌드 후보 우선 표시를 대조한다.
- Agent의 배포 후보 시험은 14일 경계, 실행 판·롤백 해시, 수동 보존, 보존 목록 미확인, 시한 만료, 등록 뒤 dSYM에 추가한 자료를 확인한다. Python 배포 빌드 시험은 별도 Git 원본과 가짜 도구로 생성 ID, 실행 파일 SHA, dSYM 목록, 빌드 실패 시 등록 여부를 확인한다.
- 격리 홈 시험은 30일과 1 GiB 경계에서 오래된 캐시만 회수하고, 등록 전 홈과 세션 기록, 사용자 마켓, 경로 별칭을 쓰는 Claude 활성판 참조를 보존한다.
- Host 시험은 같은 이름의 최신 파일만 있을 때에는 원본을 남기고 실제 불변 판의 바이트가 확인되면 이후 호출에서 회수 근거를 다시 만들 수 있는지 확인한다. 기존 사본 실패·회복, resolve, rollout·구판 호환 owner도 함께 실행한다.

## 발견과 수리

독립 1라운드에서 구판 agent의 슬롯 일괄 삭제와 보관 판 생성 실패 뒤 사본 오판을 찾았다. 구판도 보존하는 슬롯 직계 표지를 두고 실제 보관 판 해시를 요청마다 대조한다. 배포 기록은 실행 파일·provenance·dSYM의 파일 목록과 해시를 검증한다.

2라운드에서 정리 요청이 늦어지면 신규 전송과 겹칠 수 있는 경계, 오프라인 보존 목록에서 빠지는 개별 배포, Python 바이트코드로 성공 checkout이 남는 문제를 찾았다. agent 전송과 회수에 같은 잠금을 쓰고 기간이 끝난 정리의 삭제를 거부한다. 오프라인 목록은 이후 개별 배포 요청까지 확인한다. 검증 실행은 checkout에 Python 바이트코드가 쌓이지 않게 한다.

첫 E2E에서는 worktree의 전체 크기와 촬영 원본 잔량이 같은 반올림 크기로 표시됐다. 배포와 검증 결과는 이미 관찰된 상태였다. 바이트 표시 검사를 해당 촬영 원본 행으로 좁혔다.

## 참고 구현

- GitLab의 기간 만료와 보호판 유지는 수명과 보존 사유를 별도로 판단하는 근거로 삼았다. 공식 문서의 라이선스는 CC BY-SA 4.0, 커뮤니티 코드의 기본 라이선스는 MIT다. [GitLab 아티팩트 정책](https://docs.gitlab.com/ci/jobs/job_artifacts/), [라이선스](https://github.com/gitlabhq/gitlabhq/blob/master/LICENSE)
- GitHub Actions의 캐시 보존과 용량 초과 시 오래된 것부터 정리하는 정책을 대조했다. Actions Cache 구현은 MIT다. [캐시 정책](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching), [라이선스](https://raw.githubusercontent.com/actions/cache/main/LICENSE)
- Codex의 플러그인 캐시와 사용자 데이터 경계를 대조했다. 소스는 Apache-2.0이다. Claude는 설치 색인의 활성 경로를 보존한다. 소스나 의존성을 가져오지 않았다. [Codex 저장소 구현](https://github.com/openai/codex/blob/main/codex-rs/core-plugins/src/store.rs), [라이선스](https://github.com/openai/codex/blob/main/LICENSE), [Claude 플러그인 문서](https://code.claude.com/docs/en/plugins/manifest-reference)
