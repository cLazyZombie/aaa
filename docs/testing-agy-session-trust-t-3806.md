# agy의 세션별 작업 폴더 신뢰 검증

macOS에서 agy 1.6.7을 별도 PTY로 띄우고 화면 입력 없이 신뢰 창과 입력창을 구분했다.
기존 로그인으로 실행한 새 폴더에서는 상태줄 설정만 주면 신뢰 창이 떴다.
`--settings`의 `trustedWorkspaces`에 실제 작업 경로 하나를 넣으면 입력창으로 바로 갔다.
다른 폴더와 경로 별칭만 넣은 경우에는 신뢰 창이 떴다. 별칭을 실제 경로로 풀어 주면 입력창이 열렸다.

기존 목록에 있던 폴더도 세션 목록에서 빠지면 다시 물었다. 세션 목록은 그 실행에서만 기존 목록을 대체한다.
실행 전후 사용자 설정 파일 내용은 같았다. 임시 홈에서는 로그인 선택 화면의 색과 대체 화면 사용 여부로
다른 설정 두 가지가 세션 목록을 줘도 그대로 적용되는지 확인했다.

`m13::agy_trust`는 실제 host·agent·session과 가짜 agy로 실행 인자, 대화 ID, brief 접수, 질문과 자동 입력 기록을 검사한다.
신뢰 창을 생략하면 자동 Enter 기록도 없어야 한다. 이어 하기 전에 정책을 `user`로 바꾸면 신뢰 창을 남겨야 한다.
도움말에 `--settings`가 없는 구판은 인자 없이 실행하고 기존 화면 대조와 자동 응답을 검사한다.

```sh
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa-agent -p aaa-host --lib agy
aaa verify -- nice -n 15 cargo test --profile verify --locked -p aaa --test m13 agy_trust::
```
