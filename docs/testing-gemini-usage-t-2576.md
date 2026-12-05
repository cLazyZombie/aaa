# 머신별 Gemini 잔량 검증 (t-2576)

`agy usage`의 탭 출력에서 Gemini Models의 주간·5시간 창을 읽는다. Windows 줄 끝, 실제 소진량, 초기화 시각
1970, 중복·범위 밖 잔량, Claude·GPT 행을 파서 시험에서 확인한다. 같은 구독 별칭을 알린 두 agent의 잔량을
각 머신에 연결하고, 다음 조회에 로그인 오류가 생겨도 해당 머신의 마지막 잔량과 관측 시각을 함께 보존한다.
옛 agent에는 Gemini 잔량 요청을 보내지 않는다.

웹 151은 데스크톱 Chromium과 휴대폰 WebKit에서 기존 세 칩 옆의 Gemini 아이콘·수치·막대와
머신별 주간·5시간 한도를 확인한다. 웹 124는 마지막 관측과 초기화 전후의 기존 사용량 표시를 확인한다.

```sh
aaa verify -- cargo test --profile verify --locked -p aaa-agent -p aaa-host --lib agy_usage::
aaa verify -- cargo test --profile verify --locked -p aaa --test deps
aaa verify -- bash scripts/ci-local.sh --only lint
aaa verify -- bash scripts/ci-local.sh --only web,e2e --spec 124,151
```

macOS 실기에서는 별도 설정·상태로 host와 agent를 열고, 현재 사용자로 로그인한 `agy usage`의 주간·5시간
창이 브라우저의 구독 사용량 응답과 Gemini 카드에 도착하는지 확인한다. Linux·Windows는 strict cross
Clippy로 조회·응답 경로를 검사한다.
