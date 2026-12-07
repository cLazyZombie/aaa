# agy 작업 폴더 신뢰 자동화와 알림 검증

`m13::agy_trust`는 격리 host·agent와 실제 session host·PTY에서 agy의 입력과 출력을 흉내 내는 프로그램을 띄운다.

- `coordinator` 정책의 새 worktree에서 경로가 맞고 Yes가 선택되어 있으면 Enter를 한 번 받는다. 흐름 사건과 감사 원장에 같은 입력 기록이 한 건씩 남고, 사용자 질문 없이 brief가 전달된다.
- `user` 정책과 다른 경로에서는 사용자 질문이 열린다. 같은 접두사를 가진 하위 폴더와 끝에 공백이 붙은 경로도 다른 폴더다. `user` 정책에서는 thread 키 명령이 계속 거절된다.
- 일치하는 경로에서 No가 선택되어 있으면 자동 Enter를 받지 않고 사용자 질문이 열리지 않는다. 이후 직접 메뉴를 옮겨 답하면 brief가 전달된다. 외부 푸시 대상은 기존 `pushes_coordinator_user_posts_only` 시험에서 확인한다.
- 같은 구독의 다른 작업이 떠 있는 상태에서 시작하고, 작업을 다른 agent로 옮겨 이어 시작할 때도 각각의 작업 폴더에서 brief를 받는다.

macOS 실험실의 `/tmp`는 agy에 `/private/tmp`로 보인다. 실행 머신이 시작 폴더의 실제 경로를 확인하고 화면의 경로는 그대로 비교한다.
자동 입력 요청은 session host가 받은 ANSI 화면과 현재 화면을 대조한다. 이 요청을 지원하기 전의 agent나 세션에는 기존 일반 Enter로 대신 보내지 않는다.

agy 1.5.25의 도움말에 나오는 세션별 `--settings`와 `trustedWorkspaces`를 확인했다. 인증을 격리한 실제 PTY에서는 로그인 선택이 먼저 열려 세션별 설정으로 신뢰 창이 생략되는지 확인하지 못했다. Gemini CLI가 문서화한 별도 신뢰 파일과 구분했다. [Antigravity CLI 참조](https://antigravity.google/docs/cli/reference/#configuration-keys-settingsjson) · [Gemini CLI 신뢰 폴더](https://geminicli.com/docs/cli/trusted-folders/)

```sh
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa --test m13 agy_trust::
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa --test deps
aaa verify -- nice -n 15 bash scripts/ci-local.sh --only fmt,lint,public
```
