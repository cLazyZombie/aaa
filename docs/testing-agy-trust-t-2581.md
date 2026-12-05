# agy 폴더 신뢰 뒤 brief 전달 검증

- `agy_trust_history_and_banner_leave_a_visible_idle_prompt`는 신뢰 창 문구와 시작 배너가 위에 남아도
  테두리와 단축키 안내가 있는 빈 입력창을 대기로 읽는지 확인한다. 로그인 진행, 슬래시 메뉴, 초안에는 같은 판정을 내리지 않는다.
- `agy_visible_prompt_recovers_only_a_verified_and_ready_status`는 상태줄과 화면 사건이 어느 순서로 와도
  로그인과 sandbox가 확인된 경우에만 입력 대기로 전환하는지 확인한다. 등록과 다른 로그인이나 꺼진 sandbox는 계속 오류다.
- m13은 독립 host·agent에서 yolo worktree를 열어 `trust_screens`의 두 값을 검증한다. 승인 전 brief는 pending이다.
  `user`에서는 thread 키 명령이 거절되고, 사용자의 pane 입력으로 신뢰 창에 답한다. 각 정책에서 답한 뒤 정확한 안내 줄을
  받은 `PreInvocation` 사건이 brief를 delivered로 바꾸고, 같은 brief를 다시 보내려 하면 거절된다.
- macOS에서 agy 1.5.24와 Gemini 4 Neon High를 별도 host·agent에 연결했다. 새 worktree의 신뢰 창에 답한 뒤
  실제 brief 접수와 도구 승인 입력 없이 쉘 명령 하나가 실행되는 것을 확인했다.

```sh
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa-agent -p aaa-host --lib agy
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa --test m13 agy
aaa verify -- nice -n 15 bash scripts/ci-local.sh --only lint
```
