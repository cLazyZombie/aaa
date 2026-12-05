# 실행 머신의 agy 로그인 중계 검증

`agy_login_and_new_worker_share_the_remote_agents_native_sign_in`은 독립 PTY에서 실제 aaa CLI를 실행한다.
실험실 host에 TLS로 붙은 agent의 임시 홈과 모의 `agy`를 사용한다. 일반 터미널에서 취소, 다른 Google 계정
대조 실패, 올바른 로그인과 새 Gemini worker의 동일 홈 재사용을 확인한다. 비대화형 실행 거부, host 금고 미등록,
로그인 링크와 코드의 host·agent 로그 미기록도 단언한다.

agent 유닛 시험은 Google 인증 주소의 호스트와 콜백, 중복 콜백, 일회용 코드의 줄 경계, CLI 성공 문장의
계정 이름을 확인한다. 설치된 agy 1.5.24의 도움말과 실행 파일에 들어 있는 출력 형식도 대조했다.
실제 Google OAuth, 실제 키체인, 공급자 토큰 갱신은 이 시험 범위 밖이다.

```sh
aaa verify -- cargo test --profile verify --locked -p aaa --test smoke --test deps
aaa verify -- cargo test --profile verify --locked -p aaa-agent -p aaa-host --lib agy
aaa verify -- cargo test --profile verify --locked -p aaa-host --lib account_login
aaa verify -- cargo test --profile verify --locked -p aaa-proto --lib
aaa verify -- npm --prefix web run typecheck
aaa verify -- npm --prefix web test
aaa verify -- nice -n 15 bash scripts/ci-local.sh --only lint
```
