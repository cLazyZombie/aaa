# Gemini 잔량의 계정별 표시 검증 (t-2576 후속)

동일한 host에서 등록 별칭과 로그인 주소가 같은 agent는 같은 대조값을 낸다. 별칭·로그인·host 조회 키를
각각 바꿨을 때 대조값이 달라지는지 본다. 동작 중 조회가 실패하면 같은 머신의 마지막 관측을 보존하며,
같은 계정에 여러 관측이 있으면 가장 늦게 받은 관측의 수치와 머신이 한 카드에 나온다.

웹 151은 계정 하나의 관측 머신·주간·5시간과 상태줄 중복 제거를 확인한다. 같은 별칭으로 다른 로그인을
추가하면 카드가 늘고 하단에 +1이 표시되는지 데스크톱 Chromium과 휴대폰 WebKit에서 본다.
웹 124는 기존 창의 표시 시각과 실패 상태를 확인한다.

```sh
aaa verify -- cargo test --profile verify --locked -p aaa-common -p aaa-agent -p aaa-host --lib agy
aaa verify -- cargo test --profile verify --locked -p aaa --test deps
aaa verify -- bash scripts/ci-local.sh --only lint
aaa verify -- bash scripts/ci-local.sh --only web,e2e --spec 124,151
```

격리 실행에서는 서로 다른 상태 폴더를 쓰는 agent 세 개를 host에 연결한다. 두 agent의 등록 로그인을
같게 하고 세 번째 agent는 다른 등록 로그인을 쓰게 한다. 예시 `agy usage` 명령을 실행해 응답을 받은 뒤
같은 계정의 대표가 최신 머신으로 바뀌는지 확인한다. 별칭을 공유한 다른 로그인도 별도 카드로 보이는지 확인한다.
