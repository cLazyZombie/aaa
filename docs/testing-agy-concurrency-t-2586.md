# 같은 agy 구독의 동시 실행 검증

초기 Gemini worker 도입에서 `agy_slots.subscription`을 기본 키로 두어 모든 머신에서 구독 하나에 실행 하나만 허용했다.
새 기본 키는 프로젝트와 thread ID를 합친 실행 이름이다. 기존 pane의 구독 귀속과 미결 실행은 host DB를 열 때 같은
트랜잭션에서 이행한다. 머신에서 OAuth 중인 agy 기동을 막는 보호와 개별 작업 폴더에서의 신뢰 확인은 기존 절차를 따른다.

- `agy_runs_survive_upgrade_and_share_a_subscription`은 기존 DB의 실행 중 행과 미결 행을 이행한다. 같은 구독으로
  여러 실행을 기록한 뒤 재개방하고, 미결 실행의 중복 기록·pane 결속·취소와 한 pane 종료의 영향 범위를 확인한다.
- `agy_pane_limits_are_independent_and_subscription_keeps_its_latest_observation`은 같은 구독의 상태줄을 서로 다른 pane에서
  수신했을 때 작업마다 받은 한도를 유지하고 구독에는 최신 관측 한 건을 남기는지 검사한다.
- `agy_shared_subscription_delivers_briefs_on_same_machine_and_after_remote_unpark`는 같은 구독으로 등록한 두 격리 agent를
  사용한다. 한 머신에서 worker 두 개가 brief를 받은 뒤 둘째를 보류하고, 첫째가 살아 있는 동안 TLS로 붙은 다른 머신에서
  둘째를 이어 brief를 받는다. 두 pane이 실행 중일 때는 세 번째 thread를 프로젝트 한도가 막는다. 신뢰 창, 본문 입력,
  파일 읽기와 brief 수신은 실제 PTY와 hook으로 확인하며 공식 agy 및 구독은 모의한다.

```sh
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa-agent -p aaa-host --lib agy
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa --test m13 --test smoke agy
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa --test deps
```
