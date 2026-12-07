# 착지 창 발급과 병합 전 대조 검증

`m13/landing_window.rs`는 coordinator pane의 CLI로 착지 창을 발급하고 TLS로 연결한 원격 thread의 CLI로 대조한다.
worker는 실험실의 Git 후보와 원격 main을 읽는다. 조회가 실패하면 로컬과 원격 main이 그대로인지 확인한다.

- 창이 없거나 후보·저장소가 다른 조회는 거부된다. coordinator pane 밖에서 보낸 발급 요청도 거부된다.
- 원격 main만 앞서고 추적 ref가 그대로인 동안 이전 기준의 창으로는 병합할 수 없다.
- 바뀐 기준으로 발급한 창은 이전 창을 닫는다. 같은 범위의 발급 재요청은 같은 창을 돌려주고, 이전 ID로 닫으려 해도 새 창은 유지된다.
- 최신 창을 대조한 뒤 별도 Git origin에 병합·push한다. 원격 병합 커밋의 첫 부모는 착지 시작 main이고 둘째 부모는 승인 후보 SHA다.
  완료 뒤 창을 닫으면 같은 대조가 다시 거부된다.

DB 시험은 재열기 뒤 발급 기록을 읽고, thread를 닫았다 다시 열면 이전 창이 닫힌 상태인지 확인한다.
E2E는 착지 검증의 필수 m13 목록에 포함한다.

관련 검사는 `aaa verify`로 실행한다.

```sh
cargo test --profile verify --locked -p aaa --test m13 landing_window::
cargo test --profile verify --locked -p aaa-host --lib -- db:: guide:: thread_read::
cargo test --profile verify --locked -p aaa --test deps
bash scripts/ci-local.sh --only web
bash scripts/ci-local.sh --only lint
```

이 검증의 push 대상은 실험실의 bare Git 저장소다. 실제 통합 SHA의 전체 gate는 착지 창에서 실행한다.
