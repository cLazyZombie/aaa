# 사용법

웹 화면과 CLI를 쓰는 법이다. 설치는 [host 설치](host-setup.md)와 [머신 설치](install.md)에 있다.

host DB의 정기 암호화 백업·보관 회전·새 파일 복원은 [host DB 백업](host-db-backup.md)을 따른다.

host·agent 파일의 보관 설정과 회전 뒤 검색은 [운영 로그](operational-logs.md)를 따른다.

## 작업을 맡기고 확인하기

- **결정 범위**는 [할 일·thread별 auto mode](#thread-auto-mode)에서 정한다. 검수까지 따로 맡기려면 [검수 모델](review.md)을 고른다.
- **답 전달**은 [질문 카드](questions.md#구현-결정에서-모델-고르기)에서 확인한다. 구현 모델을 바꾼 답은 현재 응답이 끝나고 새 실행의 기록이 준비될 때까지 「전달 대기」로 표시된다.
- **그림 만들기**는 [이미지 생성·편집](images.md)에서 다룬다. `aaa image generate`에 Codex 프로필을 주면 Codex, agy 프로필을 주면 [Nano Banana](images.md#nano-banana-생성편집)를 쓴다.
- **반복 작업**은 [자동화](automation-v2.md)에서 일정과 사건 조건, 배정할 머신과 모델을 고른다.

## 검증 자동 수집

저장소 폴더에서 `aaa verify`를 실행하면 기존 검증 스크립트를 찾아 실행하고 작업공간 대시보드용 종료 원장을 남긴다.
저장소마다 수집 스크립트를 복사할 필요가 없다. 다른 명령·옵션을 쓸 때는 `aaa verify -- bash scripts/verify.sh --coverage`처럼 지정한다.
탐색 순서는 `scripts/verify.sh`, `scripts/verify_engine.sh`, `scripts/ci-local.sh`, `verify.sh`다. 하위 폴더에서 실행해도
Git 저장소 루트에서 명령을 실행한다. 자동 탐색에는 Bash가 필요하며, 다른 실행기는 `--` 뒤에 명시한다.

stdout·stderr는 그대로 전달하고 원장에는 종료 결과·전체 경과·Rust 종료 요약의 테스트 수만 남긴다. Cargo `Finished` 줄이 있으면
그 줄의 컴파일 경과 합계도 기록한다(clippy 포함, 병렬 실행은 작업 시간 합계). 실제 출력에 여러 Cargo profile이 섞이면
하나로 추정하지 않고 기록에 목록을 남긴다. 이번 실행에서 만든 기존 형식의 테스트·E2E 상세 보고가 있으면 함께 읽으며,
출력에 없는 개별 시간이나 headless 실행의 시나리오 수는 추정하지 않는다. 보고 형식은 [공통 검증 수집 계약](workspace-verification.md)에 있다.
`--json`이면 자식 출력은 stderr로 보내고 stdout에는 검증의 `success`·`code`만 JSON 한 줄로 출력한다.

원장은 실행 전후 commit·tree·origin 신원과 변경 여부가 같고 깨끗할 때만 보관한다. 검증은 미커밋 상태에서도 실행되지만
그 결과를 main 지표에 넣지 않는다. 검증 실패의 종료 코드는 수집 실패로 덮지 않는다. 원문 출력·명령·origin 주소는 원장에 저장하지 않는다.
기존 스크립트가 같은 실행 구간에 자체 원장을 남기면 그 기록을 사용한다. 같은 checkout의 검증을 동시에 실행하지 않는다.

집계는 push된 main 첫 부모 또는 같은 tree의 착지 병합으로 확인된 뒤 보고 회수 때 수행한다. 스크립트 직접 실행과
과거에 남기지 않은 결과는 새 명령으로 소급 수집되지 않는다. 관련 owner 선택·검증 gate·병합 승인 절차는 저장소 규칙을 따른다.

## 웹

- **목록**: 왼쪽 활동 막대(VS Code처럼)의 단추가 사이드바에 패널 하나를 보입니다. 같은 단추를 다시 누르면 사이드바가 접히고(`⌘⇧B`, Windows·Linux `Ctrl+Shift+B`), 고른 패널과 접힘은 기기마다 기억합니다. 휴대폰에서는 화면 머리의 「목록 열기」로 여는 drawer입니다. 첫 조회가 늦게 끝나 초기 화면을 자동 선택해도 사용자가 연 목록은 유지하며, 목록 항목을 직접 고르면 닫습니다.
  작업 폴더의 숫자는 coordinator를 제외한 「작업 중」 thread 수입니다. 머신 모니터의 숫자는 연결되어 있고 새 세션을 막는 점검 이상이 없는 머신 수입니다. 해당 수가 없으면 0을, 100 이상이면 아이콘에 `99+`를 표시합니다.
  - **작업**: 맨 위 coordinator, 그 아래 작업 공간(thread가 일하는 저장소 이름) 폴더마다 thread(모든 머신의 thread를 한 폴더에, 둘째 줄에 진행 막대·끝난 개수·시작한 뒤 지난 시간과 머신 이름, 첫 줄 끝에 배경 작업 수, 오른쪽 끝에 상태 점), 저장소 없는 thread의 「작업 폴더」, thread에 딸리지 않은 pane의 「기타」 묶음. thread 줄도 ⋯ 메뉴로 맨 위에 고정합니다. 설정 → 모양 「폴더 안 정렬」에서 활동순(질문 먼저, 그다음 최근 바뀐 것)으로 바꿀 수 있습니다.
    상태는 줄 오른쪽 점 하나로 보입니다. 빨강은 멈췄고 사용자가 나서야 함(답 기다림·확인창·실패·pane 닫힘·검수할 보고), 파랑은 진행 중, 초록은 쉬는 중(배경 작업·coordinator 확인·착지 차례 기다림 포함)입니다. coordinator는 사용자에게 올린 질문·확인 요청이 열려 있거나 확인창·문제가 있을 때만 빨강이고, 답하면 바로 바뀝니다. 까닭은 점에 마우스를 올리거나 화면 낭독기로 읽으면 나옵니다. 머신이 끊기면 점이 없고 「끊김」만 보입니다. 접은 폴더는 숨긴 수(「+3」)와 안에서 가장 급한 점을 보이고, 펼친 폴더에는 빨간 점만 붙습니다. 설정 → 모양 「상태 표시」는 점과 기호 중 모양만 고릅니다.
    진행 막대는 thread 보고의 `## 진행` 목록에서 끝난 개수 ÷ 전체 개수입니다. 줄에 마우스를 올리면 진행 중인 작업과 다음 세 개가 뜨고, 누르면 목록 전체가 펼쳐집니다. 도중에 늘거나 줄면 「처음 5개 → 지금 15개 · 더함 11 · 뺌 1」을 보입니다. 목록은 60줄, 한 줄 80자까지 받고 넘치면 잘라 받은 뒤 thread에 알립니다.
  - **머신**: 머신마다 연결·끊김과 그 머신의 pane, 새 pane `+`.
  - **특수**: 임무와 사후 평가자(임무 thread는 여기에만 보입니다).
  - 그 아래 **보고서** 단추는 본문을 보고서 목록으로 바꾸고(다시 누르면 앞 화면), 맨 아래 톱니는 설정입니다.
  - 질문은 터미널 아래 카드로 답합니다.
- **새 pane**: 머신 패널의 머신 이름 옆 `+`나 `⌘⇧O`(Windows·Linux `Ctrl+Shift+O`)로 창을 엽니다. 셸이나 그 머신에서 쓸 수 있는 profile, 폴더(절대 경로나 `~/…`, 최근 폴더), 이름을 고르고 「시작」합니다. yolo가 켜져 있으면 Codex는 권한을 묻지 않는 상태로 뜹니다. profile에 `--sandbox`나 승인 인자를 적어 두었으면 그 값을 따릅니다.
- **최근 화면**: 설치한 PWA에서 Ctrl+Tab으로 방문한 화면을 최근 순서로 고르고, Ctrl+Shift+Tab으로 거꾸로 고릅니다. 자동화·답할 것은 오른쪽에 연 규칙·개별 카드만 기록하며, 왼쪽 목록과 예전에 저장된 목록 방문 기록은 전환 후보에 넣지 않습니다. Ctrl을 놓으면 이동하고 Esc로 취소합니다.
- **터미널**: pane을 누르면 터미널이 열립니다. 직접 쳐도 되고, 아래 **입력 막대(composer)** 를 써도 됩니다.
  - Enter는 보내기, Shift+Enter는 줄바꿈입니다. 휴대폰에서는 Enter가 줄바꿈이고 보내기는 단추입니다.
  - Ctrl+Enter는 줄바꿈 없이 harness steering입니다. 입력 막대나 대화 입력창에 글이 있으면 그 글을 보냅니다. agent가 작업 중이면 지금 턴에 넣고(Claude는 글 뒤 Ctrl+X Ctrl+S, Codex는 글 뒤 Enter), 쉬는 중이면 보내기와 같습니다. 보내기처럼 반영될 때까지 입력창이 잠깁니다. 글이 없으면 작업 중일 때만 대기 메시지를 지금 보내고(Claude Ctrl+X Ctrl+S, Codex 대기 steer는 Esc), 쉬는 중이거나 입력 상자를 알아보지 못하면 아무것도 보내지 않습니다.
  - 키 줄은 Esc·Tab·Ctrl·Alt·방향키 등입니다. 그림은 붙여 넣거나 끌어 놓습니다.
- **크기와 입력(가져오기 없음)**: 보기 권한이 아니면 언제나 입력됩니다. PTY 크기는 「지금 쓰는 화면」이 정합니다. 입력하거나 터미널을 누르거나 창 focus를 얻은 화면이 자기 크기로 다시 겁니다. 탭이 1초 넘게 가려지면 놓습니다. 「화면에 맞추기」로 직접 맞출 수도 있습니다.
- **대화**: Claude·Codex pane은 「대화」로 기록을 읽기 전용으로 봅니다. 휴대폰은 agent pane을 처음부터 대화로 엽니다(설정 → 채팅 「패널 기본 화면」). 「생각 표시」를 켜면 agent의 생각도 접힌 줄로 보입니다. 스레드 대화창에서는 먼저 **입력 잠금 풀기**를 누르세요. 같은 브라우저에서는 다른 화면을 보거나 새로고침해도 그 세션이 끝날 때까지 계속 입력할 수 있습니다. coordinator 대화창과 터미널은 바로 입력할 수 있습니다. 질문 카드의 답은 대화 입력 잠금과 별도로 보냅니다. 「대기 메시지 자동 전송」을 끄면 작업 중에 쓴 글은 「지금 보내기」까지 붙잡아 둡니다. 빠른 답장 칩도 켤 수 있습니다. 대화의 질문 링크 칩(「q-NNNN 질문 · 답할 것」)에는 질문 글과 선택지 단추가 붙어, 누르면 그 자리에서 답합니다(「답할 것」 카드로 답한 것과 같고, 칩은 「답함 · 1A」로 바뀝니다).
  - 같은 탭에서 대화에 보이는 보고서 그림이나 내가 올린 그림을 입력칸으로 끌면 첨부됩니다. 나란히 있는 그림은 한 장씩 끌 수 있습니다. 크게 보기에서도 그림을 끌면 입력칸이 드러납니다. 더 확대한 상태에서 끌면 그림이 움직입니다. 질문 답 칸과 할 일 첨부도 그림을 받습니다. PNG·JPEG·GIF·WebP 한 장당 16 MiB까지이며 외부 그림 주소는 받지 않습니다.
  - 설정 → 채팅의 **inbox 안내·명령·도구 표시**는 기본값이 켜짐입니다. 끄면 모든 대화창에서 도구 실행 줄과 묶음, 명령과 그 결과를 숨깁니다. coordinator 대화창의 inbox 안내도 본문과 「대화에서 찾기」에서 빠집니다. 사용자 메시지와 답변은 계속 보이며 inbox 알림은 계속 전달됩니다. 기존 inbox 스위치 값이 이 설정에 이어집니다. 같은 브라우저에서는 새로고침 뒤에도 설정이 남으며, 다시 켜면 이전 기록도 보입니다.
- **영상 올리기(t-3539)**: 대화, 터미널, 질문의 답 칸, 할 일 첨부에서 MP4·MOV·WebM을 고르거나 끌어 놓거나 붙여 넣습니다. 올리는 중에는 %가 보이고 ×로 취소합니다. 망이 끊기면 「연결 대기」로 바뀌었다가 받은 곳부터 이어집니다. 10분 동안 나아가지 못하면 실패로 끝나고, 대화에서는 「다시」를 누르면 받은 곳부터 잇습니다. 다 받은 뒤 대상 머신과 끊기면 옮기기만 다시 합니다.
  - 한 개 256 MiB까지입니다. 아이폰 Safari는 HEVC 영상을 H.264로 바꿔 올리므로 원본보다 커질 수 있습니다(잰 1분 크기는 1080p 약 110MB, 4K 약 180MB).
  - 보낸 영상은 작은 화면으로 보이고, 누르면 재생합니다. 브라우저가 풀지 못하는 형식이면 이름·크기와 내려받기가 보입니다.
  - 프로젝트 `uploads/`의 영상은 30일이 지난 뒤 새 영상을 올릴 때 지웁니다. 끝나지 않은 할 일이 가리키는 영상, 직접 넣은 다른 이름의 파일, 링크, 그림은 남깁니다. 보내지 않은 초안, 읽지 않은 답, 완료 보관에서 되살린 할 일의 영상도 30일이 지나면 지워질 수 있습니다. 파일 백업에는 영상이 들지 않습니다.
  - 영상은 그 머신의 aaa가 영상을 받는 판이어야 갑니다. 아니면 갱신하라고 알리고 보내지 않습니다.
  - 한도·기간·백업 여부는 `crates/aaa-proto/src/lib.rs`의 `VIDEO_MAX_BYTES`·`VIDEO_KEEP_DAYS`·`VIDEO_IN_BACKUP`에서만 바꿉니다.
- **대화 그림을 할 일로 넘기기**: 프로젝트 대화창과 할 일 첨부는 저장한 파일 내용으로 이름을 정합니다. 메모의 `![그림](uploads/…)`는 thread 시작 때 작업 폴더로 복사됩니다. 예전 대화창이 무작위 이름으로 저장한 그림은 「이름과 내용 해시가 다르다」로 거부될 수 있습니다. 원본을 확인한 뒤 할 일에 다시 첨부하고 메모의 옛 링크를 새 링크로 바꾸세요. 원본 파일은 지우거나 이름을 바꾸지 않습니다.
- **머신 등록**: 설정 → 머신에서 「등록 창 열기」 뒤 새 머신에서 `aaa agent enroll <host 주소> --name <이름>`을 실행합니다. 대기 목록의 「승인…」에 새 머신 화면의 6자리 코드를 넣고 이름을 맞춰 봅니다(세 번 틀리면 그 요청을 버립니다). 등록된 머신은 같은 곳에서 폐기합니다. host 머신은 폐기하지 않습니다.
- **웹 공개**: 설정 → 폰 및 기기의 「tailnet에 공개」·「공개 끄기」(tailscale serve). 공개 주소로 연 화면에서 끄면 그 화면이 끊길 수 있어, 끈 뒤 들어올 다른 경로를 보이고 「다른 경로를 확인했다」를 켜야 끕니다.
- **안전·profile**: 설정 → 안전에서 safety 값과 출처를 보고 yolo·start_threads·trust_screens·coordinator_deploy를 바꿉니다(yolo 켜기는 한 번 더 확인). 설정 → profile에서 claude·codex·agy·shell profile을 더하고 고치고 지우며, 허용 목록·기본 profile을 바꿉니다. 모두 「적용할까요?」 창에서 실제 실행 인자를 본 뒤 씁니다. custom profile(실행 명령)과 `thread_agent_args`·`coordinator_agent_args`·`routine_commands`는 host의 aaa 세션 밖 터미널에서만 바꿉니다. 그사이 host.toml이 바뀌었으면 쓰지 않고 다시 읽습니다.
- **모델**: 설정 → 모델에서 공급자(Claude·Codex·Gemini)마다 모델을 켜고 끄거나 「모두 끄기」·「모두 켜기」를 합니다. Codex 목록은 연결된 머신이 자기 Codex 모델 목록 파일(`$CODEX_HOME|~/.codex/models_cache.json`의 `/model`에 보이는 모델)에서 알리고, 끊긴 머신이 전에 알린 모델·끈 모델·profile이 쓰는 model도 남습니다. Claude는 별칭 fable·opus·sonnet·haiku입니다. Gemini는 등록 프로필이 쓰는 모델을 정확한 모델 ID로 표시하고 비교합니다. 설정은 host 한 곳(host.toml `[models.<harness>] disabled`)에 두어 모든 머신에 같습니다. 끈 모델은 profile을 더하거나 model을 바꿀 때만 막습니다(웹·`aaa profile` 모두). 이미 그 모델을 쓰는 profile은 그대로 실행하고 끌 때 경고합니다. 각 머신 harness 안 `/model` 선택과 이미 뜬 pane은 바뀌지 않습니다. 맞추기는 Codex는 slug 그대로, Claude는 `[1m]` 같은 꼬리를 떼고 비교하며 별칭(`opus`)을 끄면 그 계열 ID(`claude-opus-5-5`)도 막습니다. 터미널에서는 `aaa model list`·`aaa model on|off <claude|codex|agy> <모델…>`(바꾸기는 사람만)입니다.
- **작업 폴더·hook**: 설정 → 머신 아래 「작업 폴더·hook」에서 머신을 고르고, 절대 경로를 「점검…」(검사 파일을 쓰고 읽고 지움) 한 뒤 「전환…」합니다. 다음 agent 시작부터 쓰고 지금 도는 thread는 그대로입니다. Codex 전역 hook은 같은 곳에서 설치·제거합니다(Claude는 실행마다 넣어 설치할 것이 없습니다).
- **질문 답 초안**: 「답할 것」 카드에서 고른 선택·직접 쓴 답은 이 브라우저에 저장합니다. 목록 갱신·다른 카드 왕복·새로고침 뒤에도 남고, 같은 thread가 질문 내용·선택지·판단 자료를 그대로 다시 게시하면 질문 번호와 서버에 보낸 일부 답을 유지합니다. 순서가 바뀌어도 서버의 일부 답은 해당 질문을 따릅니다. 그림을 같은 경로의 다른 파일로 바꾸거나 판단 자료를 회수하지 못하면 해당 질문은 새 번호로 열고 옛 답을 붙이지 않습니다. 질문 번호·질문·선택지·검수 규칙이 달라지면 이전 브라우저 초안을 옮기지 않습니다. 서버에서 새로 받은 일부 답을 반영하면서 다른 칸은 보존하며, 답 전송이 성공하면 보낸 초안을 지웁니다. 실패하면 남깁니다. 초안은 다른 브라우저·기기로 동기화하지 않고, 브라우저 저장소를 사용할 수 없으면 열린 페이지 안에서만 보존합니다.
- **앱 안 알림**: 왼쪽 탭과 같은 아이콘으로 질문·보고·작업 완료·할 일 등을 구별합니다. 토스트에는 종류와 짧은 내용 한 줄이 나오고 누르면 해당 화면으로 갑니다. 긴 제목·질문은 해당 화면에서, 알림 목록의 긴 요약·본문은 「자세히」에서 확인합니다.
- **알림 켜기**: 설정 → 알림에서 켜고 「테스트 알림」으로 확인합니다. 기기 알림(Web Push)은 coordinator가 보낸 「확인 필요」·「전체 완료」 post만 받습니다. thread 질문·보고는 앱 안 알림으로 확인합니다. iPhone은 홈 화면 앱(Safari 공유 → 홈 화면에 추가)에서만 켤 수 있습니다.

일반 thread→coordinator post는 출처마다 최근 60초 30건·1시간 200건·24시간 2,000건이 기본입니다. 짧은 측정 핑퐁과 장시간 작업을 허용하고, 한 시간 안 한도 초과 거부 20회에 자동 음소거합니다. `host.toml`의 `[post]`에서 `burst = 30`, `burst_secs = 60`, `hourly = 200`, `daily = 2000`, `mute_after = 20`을 바꿀 수 있습니다([설정 예시](../crates/aaa-config/examples/host.toml)). `pair_hourly = 100`은 목적지 쌍별 한도의 예약값이며 현재 thread→coordinator 경로에는 적용하지 않습니다. 설정에서 생략한 값에 새 기본값을 쓰며, 이미 명시한 값과 기존 음소거는 그대로 유지합니다. 같은 글은 24시간 동안 중복 거부하며, 이 거부는 한도 초과·자동 음소거 횟수에 넣지 않습니다.

보고서 발행(`library publish --to-user`)의 「새 보고서」 알림은 post 한도를 쓰지 않습니다. host가 확인한 프로젝트 coordinator의 「확인 필요」(`user-action`)·「전체 완료」(`task-complete`)는 합쳐서 분당 30·시간당 60·하루 300건이며 자동 음소거되지 않습니다(24시간 같은 글 중복은 거부). 일반 post 음소거는 다음 coordinator CLI 출력·`aaa context` 맨 위와 웹 앱 안 알림에 표시됩니다. 원인을 확인한 뒤 조작 권한으로 `aaa post unmute <출처>`를 실행합니다.

## 삭제된 기능: TUI

2026-10-19부터 TUI 코드·의존성·전용 시험을 삭제했습니다. 화면은 웹 UI를 씁니다. host에서 `aaa web status`로 주소를 확인합니다. 옛 `aaa attach`와 TUI front 접속도 삭제 안내로 거절합니다.

삭제 직전 main은 annotated tag `tui-last`로 보존합니다. 이유·삭제 커밋·복구 방법·삭제 목록은 [삭제 기록](removed-tui.md)에 있습니다.

## 기기·머신 신뢰와 웹 공개 권한

pairing 코드 발급, 머신 등록 창 열기·승인·폐기, 기기 폐기, 웹 공개 켜기·끄기는 aaa pane 안에서 실행할 수 없다. coordinator도 포함한다. host는 `local:…@…`·worker·evaluator·detached actor를 요청 실행 전에 거부하며, 사람이 aaa 밖 터미널이나 웹에서 하도록 안내한다. aaa 밖 Local은 기존처럼 사용할 수 있다. 웹 Controller는 pairing·기기 폐기와 함께 머신 등록 창·승인·폐기, 웹 공개 켜기·끄기, 보고서 올리기·공유 링크 키 교체를 한다(FRONT_API 1.80). 웹은 마지막 조작 기기와 host 머신을 폐기하지 않는다: 마지막 조작 기기는 다른 조작 기기를 먼저 페어링하거나 host 터미널의 `aaa web revoke`로, host 머신은 폐기 대상이 아니다. Reader는 목록만 본다.

설치(프로젝트 만들기와 첫 기기 짝짓기) 뒤의 운영은 웹으로 한다. CLI 몇 가지의 웹 자리: `aaa pane kill`은 pane 줄 메뉴 「세션 끝내기」(자리는 남고 「다시 열기」), `aaa project open --new`는 coordinator 메뉴 「하나 더 띄우기」, `aaa library list`·`revoke`는 설정 「이 aaa」 → 공유 링크의 「낸 링크」, `aaa library link --days`는 보고 링크 줄의 수명 고르기다. host 터미널에 남는 것은 임의 명령·경로를 여는 safety(`routine_commands`·agent 인자)와 custom profile, 보기 전용 짝짓기 코드(`aaa web pair --reader`), coordinator 내부 알림(`inbox`·`events`·`post`), 할 일 목록 머리 편집, `library import`·기한 지정 정리, release 받기·`update rollback`이다(plan §8.417).

공개 주소(HTTPS)로 연 조작 기기는 위 승인 필요 동작마다 그 기기 passkey로 사용자 확인(Face ID·지문·암호)을 한 번 한다(관리 GUI W7, FRONT_API 1.101). passkey는 짝지은 뒤 10분 안에만 등록한다: 짝지은 직후 본문 위 「passkey 등록」이나 설정 → 폰 및 기기 「이 기기 passkey」. passkey가 없는 기기는 승인할 수 없고, 짝지은 뒤 10분이 지나면 등록도 할 수 없다(등록한 passkey는 그 뒤에도 쓴다). host Mac 화면·passkey가 있는 기기·aaa 밖 터미널(`aaa web pair`)에서 짝짓기 코드를 받아 그 브라우저를 다시 짝지은 뒤 10분 안에 등록한다. 공개 주소(이름)가 바뀌어도 다시 짝짓는다. host Mac에서 연 `http://127.0.0.1:<port>` 화면과 aaa 밖 터미널은 passkey 없이 지금처럼 승인한다.

coordinator의 상태 조회·post·일반 thread 관리·허용된 배포 경로는 이 제한의 대상이 아니다. 같은 OS 사용자 권한의 agent가 pane 밖 터미널을 흉내 내거나 host.toml을 직접 고치는 한계는 남는다. 이 제한은 OS 사용자 격리를 제공하지 않는다.

## 원격 thread의 host 자료 읽기

host가 아닌 머신의 aaa 세션에서도 `thread list`·`thread show`·`thread summary`·`thread library`,
`library show`·`library list`(`ls`)·`library cat`, `search`·`record`를 쓸 수 있다.
로컬 host socket이 없거나 연결을 거부하면 그 세션의 agent 연결을 통해 host로 전달한다.
출력과 JSON은 host에서 같은 명령을 실행했을 때와 같다. `thread show`는 상태·보고 ID·Next를,
`library show <r-ID>`의 JSON은 회수한 보고 본문과 파일 목록을 준다.

```sh
aaa thread show t-0001
aaa --json library show r-0001
aaa library cat r-0001 plans/design.md
aaa search '설계 결정'
aaa record <프로젝트> <검색 결과 key>
```

원격 읽기는 `thread_read.v1`을 지원하는 host·agent가 필요하다. 구버전 agent·host나 연결 끊김은
명령 오류로 알린다. 세션 밖 원격 셸에는 이 경로를 열지 않는다. agent가 세션 token과 실제 요청
프로세스를 확인하고 host가 그 머신의 실행 중 세션인지 확인한다. 전달 경로는 읽기 허용 목록과
Reader 권한을 함께 적용한다. 쓰기·승인·병합 명령의 권한은 그대로다.

## 새 저장소를 작업 머신에 자동으로 받기

`host.toml` 또는 `host.local.toml`에 자동 복제할 머신과 기준 폴더를 한 번 적고 host를 다시 띄운다. 머신 ID를 키로 쓰면 머신 이름을 바꾼 뒤에도 같은 설정을 쓴다. 기준 폴더는 해당 머신에 미리 만든 절대 경로나 `~/…`이며, `~`는 받는 agent의 홈이다. 시험 머신은 표에서 뺀다.

```toml
[projects.repo_clone_roots]
mac-a = "/Volumes/<disk>/work"
mac-b = "~/work"
```

원본 checkout은 웹 설정의 「저장소」에서 더하기, `aaa project set <프로젝트> repos.add <경로[@머신]>`, 또는 프로젝트 설정 파일의 저장소 항목으로 등록한다. host는 설정을 켰을 때 이미 있던 저장소를 기준으로 삼고, 이후 새로 등록한 이름을 각 지정 머신의 `<기준 폴더>/<이름>`에 받는다. 등록된 원본이 여러 개라 처음에 하나를 정할 수 없으면 기다린다. 원본과 받는 머신 모두 복제를 지원하는 agent가 필요하다.

`origin`은 자격 증명이 주소에 들어 있지 않은 SSH·HTTPS·HTTP·Git 원격을 쓴다. 접근 인증은 받는 머신의 Git 설정과 자격 증명으로 한다. 대상에 이미 등록된 저장소가 있으면 건너뛴다. 지정 경로에 같은 origin의 checkout이 있으면 파일을 그대로 두고 등록한다. 다른 파일이나 checkout이 그 경로를 차지하면 충돌을 알린다. 복제에 성공한 뒤 원본 항목의 `design`, `design_media` 등 저장소 설정을 함께 등록한다.

연결 대기, 복제 중, 완료와 실패는 웹 알림함이나 `aaa inbox list`에서 확인한다. 실패 원인을 고치면 다음 복제 시도에서 이어진다. 복제한 머신을 직접 지정해 할 일을 시작할 수 있다. 새 저장소를 자동 배정하려면 기기 정보에서 [workspace 자동 배정 허용](workspace-access.md)을 켠다. 저장소별 자동화가 새 머신을 실행 후보로 쓰게 되면 [자동화 시작 범위](automations.md#저장소마다-펼치기repos--design)를 다시 승인한다.

더하기는 원본이나 지정 기준 폴더 밖의 경로를 수동으로 등록할 때 쓴다. 웹의 빼기 또는 `aaa project set <프로젝트> repos.remove <경로[@머신]>`는 디스크의 checkout을 보존하면서 그 경로를 프로젝트에서 제외한다. 복제 기능은 같은 저장소의 이미 등록했던 머신을 자동으로 다시 등록하지 않는다.

## 자주 쓰는 CLI

host는 프로젝트 하나만 맡으므로 명령의 프로젝트 인자는 생략한다(§8.285). 옛 꼴(`aaa thread show <p> <id>`처럼 앞에 프로젝트)도 한 판 동안 받는다: 이 host의 프로젝트와 같은 이름이면 표준 오류에 경고 한 줄을 남기고 그대로 하고, 다른 이름이면 거부한다. `post`(coordinator·사람의 셸 pane은 Front로, thread pane은 hook으로)·`safety`·`profile list --project`도 생략한다(§8.288). `project pause|resume|sweep|archive|delete`도 이름 없이 쓰고, `project rename <새 이름>`은 새 이름만 준다(S5). 보관한 프로젝트나 여럿이 남은 옛 상태의 이름은 옛 꼴로 지정할 수 있다. 보관을 풀 때는 `project unarchive <이름>`을 쓴다. 프로젝트 설정은 홈의 `aaa.toml`(`[[workspaces]]`)이 있으면 그것을, 없으면 `project.toml`(`[[repos]]`)을 읽고 쓴다. aaa는 aaa.toml을 만들지 않는다.

| 명령 | 하는 일 |
|---|---|
| `aaa --instance <이름> <명령>` · `aaa --instance <이름> init` | 같은 Mac의 둘째 aaa를 쓰기(env `AAA_INSTANCE`도 같다, pane 안에서는 물려받는다) · 만들기(폴더·겹치지 않는 포트·홈, 사람이 터미널에서). 이름이 없으면 지금 aaa다([절차](install-runbook.md#12-같은-mac의-둘째-aaa8294)) |
| `aaa machine list` | 머신 연결·디스크·이상 |
| `aaa machine temp <머신> [--apply]` | 작업 root의 thread 임시 칸(`.t/`) 목록·크기·상태(열린 thread·끝난 thread와 삭제 예정·주인 없음). `--apply`는 주인 없는 칸을 지운다(사용자·coordinator) |
| `aaa machine rename <옛 이름> <새 이름>` · 설정 → 머신 → 이름 바꾸기 | 등록·열린 대화를 유지하며 이름과 참조를 함께 옮긴다. host 자신은 제외, 세션 밖 CLI·웹 조작 기기만 가능 |
| 웹 → 머신 → 배포 카드 | 최신 배포의 전송·단계·실패·복구를 Reader도 봅니다. 단절이면 마지막 수신 상태이며 재연결 뒤 최신 기록을 받습니다. 검증 정보에서 전체 ID/SHA를 봅니다. 카드에서는 배포를 시작하지 않습니다. |
| `aaa service restart\|stop\|start --role host\|agent` | 감독자(launchd)로 다시 띄우기(업그레이드 뒤) · 멈추기 · 띄우기. 사람이 터미널에서(`yes`). restart는 아래 coordinator 배포 허용도 가능 |
| `aaa deploy start --file <머신>:<후보폴더>/aaa --sha256 <SHA> [--commit <40자리>] [--machines all 또는 쉼표 목록]` · `aaa deploy status <ID> --wait` | coordinator safety 아래 빌드 후보를 Agent link로 전송하고 여러 Mac을 host부터 배포합니다. source/모든 대상에 deploy_stage.v1, 모든 대상에 rollout_recovery.v1이 필요합니다. 전체 전송·SHA/self-check 뒤 첫 교체를 하며 같은 ID로 재개합니다. 기존 미리 복사 경로는 --from입니다. 실패 머신만 배포 전 SHA로 자동 복구하며 recovering 뒤 stopped_rolled_back 또는 recovery_failed를 남깁니다. 앞 머신은 유지합니다. |
| `aaa update --from <파일> [--dry-run]` · `aaa update rollback [이름]` · `aaa update list` | 지금 실행 파일을 주어진 빌드로 바꾸기(self-check·`[update] version` 고정 검사 뒤 rename, 옛것은 옆 `.aaa-old/`에 `[update] keep`개) · 보관한 것으로 되돌리기 · 보관 목록. 바꾸기·되돌리기는 사람이 터미널에서(`yes`), 도는 host·agent는 `aaa service restart`로 다시 띄웁니다. 사람이 `aaa safety set coordinator_deploy on`을 켠 뒤 사용자 채팅 지시를 받은 coordinator는 `--machine`으로 update·rollback·restart를 직접 실행하고 `aaa update status <ID> --wait`로 확인합니다(restart는 재시작만 하는 rollout이라 `aaa deploy status <ID> --wait`, 독립 감시가 새 프로세스를 확인합니다)([절차](install-runbook.md#coordinator가-요청받은-배포를-실행하기10-19)) |
| `aaa pane list` · `aaa pane read <pane>` | pane 목록 · 최근 출력 글(`--source visible`이면 지금 화면) |
| `aaa tab create --machine mac-b -- <명령>` | 새 탭에 새 pane |
| `aaa pane run <pane> "…"` | 명령 실행(글 + Enter, 사람의 attach에 막히지 않음) |
| `aaa pane send-text <pane> "…"` · `aaa pane send-keys <pane> enter` | 글만 · 키만 보내기 |
| `aaa pane wait-output <pane> --match "…" --timeout 30000` | 출력에 글이 나올 때까지 기다리기 |
| `aaa question list` · `aaa question answer <id> yes` | 확인창 질문 보기·답하기 |
| `aaa question check <파일>` | 보고서·post 본문의 Questions 형식을 발행 전에 검사 |
| `aaa project create <p> --goal "…" --repo <경로>[@머신] --thread-profile codex` · `aaa context` | 프로젝트 만들기 · coordinator 요약(할 일·열린 thread·inbox). host는 보관하지 않은 프로젝트 하나만 맡는다: 둘째 만들기는 거부하고(§8.285), 둘 이상이면 다시 띄울 때 시작하지 않고 줄일 목록을 말한다(§8.283). 인스턴스에서는 이름을 생략하면 인스턴스 이름이다(§8.294) |
| `aaa set <key> <값>` | 설정 값 하나 바꾸기(aaa.toml, 없으면 project.toml: goal·thread_profile·coordinator_profile·auto_resolve_days·repos.add·repos.remove, workspaces.add·remove도 같다) |
| `aaa task list` | 할 일 목록(TASKS.md) 읽기: 목록별 task ID(`d-0001`)·제목, 형식 어긋남, task 없는 열린 thread. 웹은 활동 막대 「할 일」(§8.306) |
| `aaa plan preview <경로> --base <commit> --output <폴더>` | 현재 worktree의 HEAD와 기준 판에서 검토용 문서와 그림을 새 폴더에 만든다. |
| `aaa task add "<제목>" [--list 목록] [--profile 모델] [--machine 머신] [--owner me\|이름] [--repo 저장소]` · `aaa task edit <task ID\|제목> [--title …] [--profile …] [--machine …] [--user-request 근거] [--owner …] [--repo …] [--thread t-NNNN]` · `aaa task move\|rm <task ID\|제목>` · `aaa task restore <task ID\|기록 id>` · `aaa task log [task ID\|제목]` | 할 일 고치기: 바뀐 task 줄만 다시 쓰고 나머지 줄은 그대로 둔다. `--block <sha256>`이면 그 판의 블록으로 고정하고, 그사이 바뀌었으면 쓰지 않는다(충돌). 지운 task는 기록에서 되살린다. `--repo`는 저장소 칸(project.toml repos 경로나 그 마지막 이름, 또는 `작업 폴더`, §8.330)이고 `--from-task`가 그 저장소로 띄운다. `--profile`·`--machine`은 agent에게 맡길 모델·머신 칸이고(§8.335, 줄에는 `(모델@머신)`으로 적는다) 칸마다 따로 고친다(빈 글이면 그 칸만 비운다). 사람의 할 일은 `--owner me`(사람 이름은 `--person`)이다. 목록은 `aaa task list-add\|list-rename\|list-merge\|list-rm\|list-move`. aaa 세션 안에서는 그 프로젝트 coordinator만 고친다. 웹은 할 일 화면의 폼·⋯ 메뉴·「기록」 탭(§8.311) |
| `aaa coordinator open [--profile 이름] [--new]` | coordinator 열기: 돌고 있으면 그 pane을 알리고, 없으면 host 머신에서 프로젝트 폴더로 띄워 workspace `<p>`의 탭 coordinator에 둠(profile 기본: project.toml → `aaa profile default coordinator` → claude) |
| `aaa project pause\|resume\|archive` · `aaa project unarchive <p>` | 멈추기(ticker·thread start 멈춤) · 보관(목록에서 숨기고 pane을 닫음). 보관 해제는 다른 활성·멈춤 프로젝트가 없을 때만 가능 |
| `aaa project rename <새 이름>` · `aaa project delete` · `aaa project sweep` | 이름 바꾸기 · 휴지통으로(worktree·branch는 그대로) · 끝난 thread가 남긴 worktree·병합된 branch 치우기 |
| `aaa doctor files [--fix]` | 모든 프로젝트의 coordinator 안내(AGENTS.md)·uploads/ 보기·폐지된 자동화 원본 보존 · 낡은 안내를 지금 aaa 것으로 다시 쓰기(사람이 쓴 파일은 `.before-aaa`로 옮겨 둠) |
| `aaa guide [주제]` · `aaa guide --all` | coordinator·thread가 그 일을 할 때 읽는 세부 안내(질문 post 문법·보고서·thread 한도·작업 요약·확인창·TASKS.md 형식·기획서 편집 맡기기·CI·배포 절차·자동화·auto mode·웹 보고서 sandbox). host에 묻지 않고 이 실행 파일의 글을 보인다. 주제 없이 부르면 목록. AGENTS.md는 매 턴 규칙만 두고 이 주제를 가리킨다(§8.491) |
| `aaa guide input-reports` | coordinator 입력 누락·재전송 신고를 받았을 때 대화의 접수 횟수와 작업 시작 기록을 대조하는 절차 |
| `aaa task add "…" --profile codex --machine mac-b --repo '작업 폴더'` → `aaa thread start --from-task d-0001 --link-task` | 새 작업은 할 일을 먼저 기록하고 thread로 시작한다. `--from-task`는 연결 옵션을 생략해도 자동 연결한다. 옛 `--title … --task-file …` 직접 시작도 host가 할 일을 먼저 만든다. 자동화 do.start는 예외다 |
| `aaa thread adopt --pane <ID> --title "…"` | 이미 띄운 Claude·Codex pane(셸에서 친 것은 감지된 뒤)을 thread로 데려오기(pane은 그대로, 다시 시작·resolve가 pane을 끝내지 않음) |
| `aaa thread list` · `aaa thread show <id>` | thread 목록 · 보고·Next 보기 |
| `aaa thread message-withdraw <메시지 ID>` | 같은 프로젝트 coordinator가 아직 pane 입력을 시작하지 않은 일반 지시를 철회합니다(FRONT_API 1.205). |
| `aaa thread ack <id>` · `aaa thread resolve <id>` | 보고 확인 · 끝내기(worktree 정리) |
| `aaa thread park <id> [--now] [--note "…"]` · `aaa thread unpark <id> [--machine M] [--dry-run]` | 보류: 자리·pane을 돌려주고 worktree·대화·보고는 남긴다(기본은 thread가 커밋·push·`## Handoff`를 쓴 `[보류 준비됨]` 뒤 닫는다, `--now`는 바로, `--cancel`은 거두기). 이어 하기: 같은 머신은 같은 대화, 다른 머신은 push된 branch로 새 worktree와 요약 brief의 새 대화(§8.426). 웹은 thread 화면 「관리 → 보류·이어 하기」 |
| `aaa inbox list` · `aaa inbox done <id>` | 보고·질문·끊김 같은 놓치면 안 되는 항목 |
| `aaa routine list` · `aaa routine runs <이름>` · `aaa routine toggle <이름> --off` | 일정·thread·CI·Git 사건 자동화 |

모든 명령은 `--json`으로 기계가 읽는 출력을 줍니다. `pane`·`tab`·`workspace`는 늘 JSON 한 줄이고, 실패하면 stderr에 `{"error":…}`를 쓰고 종료 코드 1입니다(herdr와 같다). 셸 완성은 `aaa completion zsh`(bash·fish·elvish·powershell)입니다. 자세한 것은 `aaa <명령> --help`입니다.

`aaa task list`와 웹 할 일 화면은 큰 보드도 같은 판의 페이지를 모아 읽습니다. CLI 목록 JSON은 이전과 같은 `task_board` 한 건입니다. Front API 1.208의 편집 JSON에는 저장 여부·파일 해시·변경 대상인 `receipt`, 기록 번호인 `log_ids`, 메모 교체 경고인 `warnings`가 들어갑니다. 전체 목록은 `aaa task list`에서, 상세 변경 원문은 `aaa task log`에서 읽습니다.

coordinator가 `aaa thread message`로 보낸 일반 지시가 전달 대기 또는 입력 전 보류 상태이면 응답에 나온 `m-` ID로 거둘 수 있습니다. 성공하면 기존 알림이 「메시지 철회됨」으로 바뀝니다. pane 입력을 위한 전송이 시작됐으면 명령이 실패하고 현재 전달 상태를 알려 줍니다. 질문 카드 답과 host 자동 메시지는 계속 기존 전달 절차를 따릅니다. 이 기능보다 앞선 버전에서 쌓인 지시는 발신 출처가 검증된 기록이 없어 철회 대상에서 빠집니다.
### 로컬 CLI 시간 초과

로컬 host와 통신하다 시간이 초과되면 오류에 연결 준비·첫 응답·요청 전송·요청 처리 중 해당 단계와 경과 시간을 표시한다.
「이번 요청 미전송」은 그 요청이 CLI의 전송 대기열에 들어가기 전에 실패했다는 뜻이다.
전체 명령이 여러 요청을 순서대로 보냈다면 앞 요청의 결과도 확인한다.

변경 요청이 전송 대기열에 들어간 뒤 응답이 끊기거나 host가 처리 시간 초과로 답하면 「결과 미확정」이다.
다시 보내기 전에 해당 상태를 먼저 확인한다. 예를 들어 thread 메시지는 `aaa debug input --thread t-0001 --since 10m`으로
전송·수락 여부를 확인한다. 결과를 알 수 없으면 중복 입력을 피하기 위해 재전송을 보류한다.

## 머신 배정

머신은 host가 workspace 허용 → 독점 예약 → 착지 중 → 열린 thread÷비중(기본 CPU 수) 차례로 고른다. 머신을 비워 두려면
웹 기기 정보 「자동 배정」이나 `aaa machine reserve <머신> --holder <d-…|t-…>`로 독점 예약을 건다. 자동화 `machines`를
비우면 같은 차례로 자동 선택한다. 자세한 규칙: [머신 배정](machine-assignment.md).

## 머신별 작업 디스크

각 머신의 `agent.toml` 또는 `agent.local.toml`에서 `[agent] work_root`를 정한다. 비우면 기존 `~/aaa-work`를
사용한다. 절대 경로와 `~/…`만 받으며 상대 경로·상위 탈출·디스크 최상위는 거부한다.

```toml
[agent]
work_root = "/Volumes/<disk>/aaa-work"
work_mount = "/Volumes/<disk>"
```

`work_mount`는 실제 마운트 지점이어야 한다. macOS `/Volumes/<볼륨>/…`는 이 값을 생략해도 검사한다.
동명의 일반 폴더만 남아 있거나 볼륨이 없으면 agent 시작을 거부하고 내장 경로로 대체하지 않는다. 실행 중에도
새 작업·기본 routine 폴더 생성·재실행·정리 전에 대상 볼륨을 확인한다. 폴더가 없다는 이유로 다른 디스크의
여유 용량을 정상 보고하지 않는다. 설정 변경은 agent 재시작 때 적용된다.

준비 기록은 `<AAA_STATE_DIR>/agent/thread-preparations/`에, root 이력은 같은 agent 상태 폴더의
`work-roots.json`에 보관한다. 새 agent가 기존 root의 `.preparations/`를 원본 보존 상태로 한 번 가져온다.
기존 thread의 cwd와 파일은 옮기지 않으며, 응답을 잃은 준비의 restart·resolve와 sweep도 생성 당시 root를 따른다.
이전 볼륨을 읽을 수 없으면 없는 자리로 확정하거나 정리를 완료로 기록하지 않는다.

aaa가 띄운 thread에는 시작·재시작 때 작업 디스크에 전용 임시 폴더를 만들고 `AAA_THREAD_TMP`와 도구별 임시 환경
변수를 전달한다. 영상 프레임·인코딩 중간 파일·프로파일링 원본은 이 폴더를 출력 경로로 지정한다. 별도 디스크가
없는 머신도 현재 등록된 작업 루트의 전용 폴더를 쓰며 같은 시점에 정리한다. 별도 디스크가 있으면 Claude 자식
프로세스도 그 디스크를 쓰도록 경로 길이를 확인한다.

`aaa artifact capture preview.mp4 -- <촬영·인코딩 명령>`은 전용 임시 폴더에 작업을 등록한다. 명령에서
`AAA_ARTIFACT_RAW`에 프레임·추적 원본을 쓰고, `AAA_ARTIFACT_OUTPUT`에 최종 파일 하나를 쓴다.
성공하면 실행기가 같은 이름으로 작업 library에 게시한다. 게시 뒤 report.md를 갱신하면 host가 결과물을 회수한다.
보관된 보고 판의 파일 해시가 일치하면 원본이 회수된다. 사본 상한으로 빠진 자료, 실패한 촬영, 사용 중이거나 소유를
확인할 수 없는 경로는 남긴다.

한 작업 칸에는 등록 산출물을 256개까지 둔다. 넘으면 `capture`·`verify`가 시작 전에 멈춘다. 작업 세션은 host에 묻지 않고
`aaa artifact list`(`--json`)로 자기 칸을 본다. 줄마다 ID·종류·상태·대상·크기·만든 때이고 `*`는 정리 후보다.

| 상태 | 뜻 | 할 것 |
| --- | --- | --- |
| 실행 중 | 실행기가 아직 잠금을 쥐고 있다 | 기다린다(지우지 않는다) |
| 보고 대기 | library 결과가 기록과 같다 | report.md를 갱신하면 host가 회수한다 |
| 결과 없음 | 촬영 명령이 실패했거나 결과를 내지 않았다 | 정리 후보 |
| library 결과 없음·바뀜 | 게시한 파일을 보고 전에 지우거나 바꿨다 | 정리 후보 |
| 검증 실패·검증 성공·회수 막힘 | 별도 checkout이 남았다 | 필요한 로그를 옮긴 뒤 정리 후보 |

`aaa artifact discard --stale`은 정리 후보를 모두, `aaa artifact discard <ID>…`는 고른 것(보고 대기 포함)을 지운다.
원본·전달 사본·검증 checkout만 지우고 작업 library 파일과 host에 보관된 보고 판은 건드리지 않는다. 실행 중인 것은
ID로 골라도 남기고 종료 코드 1로 알린다. 보고를 갱신해도 「보고 대기」가 줄지 않으면 보고 사본이 일부 빠졌는지
(library 사본 상한) 본다. 이 판보다 먼저 시작해 아직 도는 촬영·검증은 잠금이 없어 정리 후보로 보이니 끝난 뒤
`--stale`을 쓴다. 작업 세션의 `thread show`에는 「남은 산출물」이 보이지 않는다(보기 권한): 자기 칸은 `list`로 본다.

`thread resolve`는 마지막 보고·library 사본과 pane 종료가 확인된 뒤 그 머신의 전용 임시 폴더를 정리한다.
칸 안의 링크(Claude 하위 agent 출력 등)는 따라가지 않고 링크만 지운다. 사본을 확인하지 못한 산출물이 남으면 그
산출물 폴더만 두고 나머지 자료는 지운다. 끝낸 뒤 3일이 지나면 사본을 확인하지 못한 촬영·실패한 검증 checkout·사본이
부족하거나 없이 끝낸 작업의 칸도 지운다(그때까지 「남은 산출물」에 삭제 예정 시각이 보인다). 끝낸 시각이 없는 옛 작업은
이 기한을 처음 센 때부터 3일이다. 열린 작업, 파일을 연 프로세스가 있는 칸, 다른 볼륨이 마운트된 칸은 지우지 않는다.

하루 점검은 작업 root의 `.t/` 칸을 agent 기록·host의 작업 목록과 대조한다. 어느 작업 기록에도 없는 칸(옛 이름 폴더,
기록을 잃은 칸, host가 모르는 작업의 칸)은 3일 동안 바뀌지 않았으면 지운다. host가 작업 기록 하나라도 읽지 못하면 그
점검을 하지 않는다. `aaa machine temp <머신>`이 지금 칸을 보이고, `--apply`는 주인 없는 칸 중 최근 1시간 안에 바뀌지
않은 것을 바로 지운다.

agent 연결 뒤 첫 점검과 이후 하루 한 번, 종료된 작업의 남은 전용 임시 폴더와 예전 Claude 프레임을 살핀다. 예전
공유 임시 영역에서는 작업 자리·세션 기록과 성공한 FFmpeg 출력 경로·파일 생성 시각을 대조한 PPM만 자동 정리한다.
열린 작업이나 사본이 누락된 작업, 소유가 확인되지 않은 옛 파일과 공유 영역의 Instruments 원본은 보존한다.

작업 보고 화면의 「남은 산출물」과 `aaa thread show`에서 보존 사유, 크기, 마지막 정리 시도, 삭제 예정 시각을 확인한다.
사본이 부족한 worktree에서는 분리할 수 있는 빌드 산출물부터 보이며 `aaa project sweep --dry-run`에도 표시된다.
`project sweep`은 보존된 worktree와 빌드 후보의 자료를 남긴다.

새 격리 Codex·Claude 홈의 재생성 가능한 플러그인 캐시는 종료된 뒤 하루 한 번 점검한다. 30일 지난 항목과
홈당 1 GiB를 넘긴 항목을 오래된 순서로 회수한다. Codex의 공급자 원격 캐시와 Claude 설치 목록에서 참조하지 않는
버전이 대상이다. 세션 재개 파일, 설정, 기록, 사용자 플러그인·데이터는 보존한다. kache는 자체 정리를 사용한다.

외장 worktree는 Git 잠금으로 자동 prune을 막는다. 정리는 aaa 소유 잠금만 풀고 대상 worktree 하나만 제거한다.
변경 파일·복사 누락·사람의 잠금이 있으면 남기며, 정리 중단 뒤에는 먼저 자기 잠금을 복구한다.
다른 agent 상태 폴더가 같은 root를 쓰려 하면 소유 표지로 거부한다. 기본 파일 허용 폴더에는 이전 root도 포함한다
(명시한 `file_roots`는 그대로 적용한다). 로컬 전환은 다음 명령으로 준비한다. 디스크를 강제로 분리하면 실행 중인 프로그램의 열린 파일까지 복구해 주지는 않는다.


```sh
aaa work-root show
aaa work-root check --path '/Volumes/<disk>/aaa-work' --mount '/Volumes/<disk>'
aaa work-root set '/Volumes/<disk>/aaa-work' --mount '/Volumes/<disk>'
```

`show`는 다음 시작의 설정값·마지막 agent 시작 기록·이전 root와 재시작 필요 여부를 보여 준다.
마지막 시작 기록은 지금 host와 연결됐다는 증명이 아니므로 연결도 따로 확인한다.
`check`는 설정을 바꾸지 않고 실제 mount와 쓰기·읽기·삭제를 점검하며, 없는 작업 root는 만든다.
`set`은 기존 root의 준비 기록을 먼저 가져오고 이전 root·소유권·외장 Git 잠금을 보존한 뒤
`agent.local.toml`의 두 key만 원자적으로 저장한다. 주석·다른 설정은 유지한다.
같은 명령을 다시 실행할 수 있고, 등록 완료 뒤 저장 전에 중단되어도 기존 설정과 원본 작업을 보존한다.
읽기 전용·symlink·hardlink·잘못된 설정은 덮지 않으며, 준비 도중 다른 편집자가 바꾼 설정도 덮지 않는다.

이 명령들은 이 머신의 `--config-dir`·`--state-dir`(또는 해당 환경 변수)을 사용하고 서비스를 재시작하지 않는다.
새 요청을 잠깐 멈추고 진행 중 준비·정리의 종료를 확인한 뒤 `check` → `set` → `config check`를 실행한다.
그 뒤 운영 담당자가 agent를 한 대씩 재시작하고 host의 연결과 새 thread의 실제 cwd를 확인한다.
기존 pane·cwd·파일은 이동하지 않으며, 새 thread부터 변경한 경로를 사용한다.
분리 중 실패한 resolve는 볼륨을 연결한 뒤 같은 `thread resolve`로 이어 간다. `project sweep`은 끝낸 thread가 남긴 자리용이다.

웹 활동 막대 「자동화」의 조건·동작·실행 기록·토글은 [자동화 운영 확인](automations.md)을 본다.

사람은 aaa 밖 host 터미널에서 `aaa deploy start --file mac-b:~/aaa-candidate/aaa --sha256 <SHA> --commit <40자리커밋>`의 후보/대상을 읽고 정확히 `yes`를 입력한다(FRONT1.55 이상). coordinator_deploy 설정은 바꾸지 않는다. 같은 `aaa deploy status <ID> --wait`로 재시작을 넘는다. TOML `do="deploy"`는 배포 제안과 빌드 안내만 만든다([자동화](automations.md#배포는-제안까지만l5)). 웹 조작 기기는 설정 「배포」에서 빌드 머신의 후보를 「점검」(provenance·SHA 대조와 dry-run)한 뒤 확인 창 하나로 시작하고, 같은 rollout ID를 「배포 기록」에서 다시 보며, 머신마다 agent·host를 다시 띄운다(FRONT_API 1.82, [설치 안내](install-runbook.md#웹에서-배포재시작관리-gui-w6a-front_api-182)). host 설정이 깨지면 host는 같은 웹 주소에 안전 모드 화면만 열어 오류 줄과 가린 원문을 보이고, 조작 기기에서 「마지막 정상 설정으로 되돌리기」(지금 파일은 `.broken-<시각>`으로 남김)나 「다시 읽기」로 정상 host로 돌아온다([설치 안내](install-runbook.md#설정이-깨졌을-때-안전-모드관리-gui-w6b)).

할 일은 웹 목록·`aaa task list`·`aaa context`에 보이는 `d-0001` 같은 ID로 가리킨다.
제목 변경·이동·삭제·복원에도 같은 번호이며, 지운 번호는 재사용하지 않는다. 제목 입력도 계속 받는다.
이주·보관·복원의 자세한 규칙은 [할 일 ID](task-ids.md)에 있다.

할 일을 자리 나면 시작하려면 설명·완료 범위 메모와 저장소(또는 `작업 폴더`)를 저장한 뒤
`aaa task reserve d-0001`로 그 내용의 실행을 승인한다. 기본 모델도 예약 시점에 고정한다.
`aaa task reserve d-0001 --account example-account` 또는 웹 예약의 계정 칸으로 계정을 지정할 수 있다.
지정 계정은 host 재시작 뒤에도 유지하며 `--after`와 함께 쓸 수 있다. 한도 도달·인증 끊김·인증 잠김이면
예약 상태에 이유를 보이고 같은 계정을 기다린다. 계정을 생략하면 시작 시 기존 자동 선택을 쓴다.
예약 갱신 때도 같은 계정을 쓸 경우 `--account`를 다시 주며, 웹은 기존 선택을 채운다.
`aaa task queue`는 차례·모델/effort·머신·대기 사유·실제 thread를 읽는다.
`aaa task queue --json`은 큰 대기열도 여러 페이지로 읽어 기존 JSON 한 건으로 출력한다.
예약·취소·순서 변경의 결과에는 요청한 예약 한 건의 요약이 들어간다. 승인판과 메모는 대기열 조회에서 확인한다.
목록만 보려고 `reserve`를 다시 부르지 않는다. `reserve`는 지금 내용으로 실행 승인을 갱신하는 변경이다.
`aaa task unreserve <task ID>`는 예약을 취소하며 실행 중인 thread는 그대로 둔다.
웹 활동 막대 「할 일」 단추의 수 배지(보고서 배지와 같은 모양·색)는 아직 시작하지 않은 예약(자리 대기·확인 필요) 수이며 예약·시작·취소 사건으로 바로 바뀐다.
웹 할 일 목록은 맨 위에 작업 중인 할 일(열린 thread와 이어졌거나 예약에서 시작한 일)을, 그 밑에 예약을 예약 차례대로, 점선 아래에 나머지를 둔다. 작업 중·예약한 상위의 하위는 상위 밑에 함께 올라가고, 상위 thread가 함께 맡은 하위 줄에는 흐린 ◉와 「t-NNNN · 상위에서 작업 중」 칩이 붙는다. 하위에 따로 이은 thread가 있으면 그 thread가 보인다.
단추 왼쪽 아래 빨간 점은 살펴볼 할 일(형식 어긋남·확인 필요·이 기기가 할 일 화면에서 아직 보지 않은 새 me 할 일)이 있다는 표시다.
`aaa task queue-move <task ID> <순번>`으로 차례를 바꾼다(1부터, 0은 맨 앞).
사용자와 coordinator가 할 일 편집으로 대기 중인 제목이나 메모를 고치면 예약과 계정 배정 대기가 새 내용을 따른다.
예약은 차례·앞 할 일·지정 계정을 유지하고 상세에 「내용 바뀜 (자동 갱신)」을 표시한다.
상세에서 모델·머신을 고쳐도 예약은 차례·앞 할 일·지정 계정을 그대로 두고 새 모델·머신으로 자리를 기다린다. 다시 예약하지 않는다.
지정 계정과 harness가 다른 모델로 바꾸면 「확인 필요」가 되고 「예약 갱신」에서 계정을 고른다. 계정·앞 할 일·auto mode는 「예약 갱신」에서 고친다.
원문·파일 직접 편집으로 승인판과 달라졌거나 검수·저장소 칸을 바꿨다면 내용을 확인하고 `reserve`로 승인판을 갱신한다.
앞 할 일이 끝난 뒤에 시작할 일은 `aaa task reserve d-0003 --after d-0001 d-0002`로 예약한다.
`--after d-0001 --after d-0002`처럼 반복해도 된다. 제목도 받지만 예약할 때 고정 ID로 바꾸며 중복 ID는 한 번만 저장한다.
웹은 예약 확인의 「앞 할 일」에서 여러 항목을 체크한다. 여러 선행 예약은 Front API 1.150 이상 host가 필요하다.
모두 완료 보관되면 자리 차례에 들고, 그 전에는 아직 끝나지 않은 ID를 「앞 할 일 d-0001, d-0002 완료 대기」로 보여 준다.
대기 중에는 thread·agent 세션을 미리 만들지 않으며, 뒤의 독립 예약은 시작할 수 있다. 모든 선행이 끝나도 실행 한도가 차 있으면 자리 대기를 유지한다.
완료 체크·보고 `[완료]`·병합 후 실제 완료 보관된 것이 기준이다. 실패·보류·중단·예약 취소만으로는 선행이 끝난 것이 아니다.
시안 승인처럼 사람이 정하는 일은 승인한 뒤 앞 할 일을 완료로 표시하면 된다. 완료 보관에서 복원한 선행은 다시 완료 보관될 때까지 기다린다.
앞 할 일이 완료 없이 지워지면 다른 선행의 진행 여부와 관계없이 「확인 필요」가 된다. 그 할 일을 되살리면 예약은 저절로 다시 기다리고, 아니면 조건을 고쳐 예약을 갱신한다.
그냥 두면 시작하지 못하는 예약(맨 앞 할 일이 예약되지 않음·내 일·확인 필요·보류·지워짐, 서로 기다림)은 웹 목록에서 앞 표시가 세모로 바뀌고 오른쪽에 막은 할 일의 번호 칩이 붙는다. 칩을 누르면 그 할 일로 간다. 막은 할 일이 둘 이상이면 `d-0012 +1`로 적는다.
까닭 하나는 그것을 바로 기다리는 첫 예약만 알리고, 그 뒤에 줄줄이 멈춘 예약은 점선 동그라미로 보인다. 앞 할 일이 진행 중이거나 예약돼 있으면 표시는 그대로다.
할 일 창에는 까닭, 맨 처음 막힌 할 일부터 이 할 일까지의 차례, 풀 단추(앞 할 일 예약·끝냈음·확인하러 가기·이어 하기·그만 기다리기)가 있고, 막은 할 일의 창에는 뒤에 멈춘 예약이 보인다. aaa가 앞 할 일을 저절로 예약하거나 알림을 보내지는 않는다.
예약 확인은 앞 할 일마다 지금 상태를 보이고, 예약되지 않은 앞 할 일을 고르면 같이 예약할지 묻는다(처음에는 꺼짐).
뒤에 기다리는 예약이 있는 할 일을 지우면 「끝냈음」(완료 보관하고 뒤 예약이 차례에 든다)과 「끝내지 않고 지우기」(뒤 예약은 시작 못 함으로 남는다) 가운데 고른다. 예약을 풀면 뒤에 멈춘 예약 수와 「되돌리기」가 보인다. 「확인 필요」이던 예약은 내용을 다시 승인해야 하므로 되돌리기가 없다.
서로 기다리는 순환과 자기 참조는 예약·갱신 때 거부한다. 재시작과 중복 완료 통지에도 저장된 기동 의도로 같은 예약을 대조한다.
예약을 갱신할 때도 모든 `--after`를 다시 준다. 생략하면 조건을 해제한다. 구판 클라이언트로 다중 조건을 덮어쓰는 갱신은 거부한다.

보고 첫 줄 `[병합 준비됨]`은 「병합 대기」(초록), `[착지]`는 「병합 중」(주황)으로 웹 할 일·thread와 CLI에 보인다.
병합 대기와 착지 한 자리는 실행 한도·예약 자리에서 뺀다. 착지 검증 실패를 수리하는 동안은 `[착지]`를 유지하고,
착지를 그만두거나 다음 단계 구현을 시작하면 `[진행 중]`으로 돌린다. `[완료]`만으로는 자리 제외가 아니다.
표지는 첫 줄에 하나만 쓰며, 옛 표지 없는 보고·겹친 표지는 작업으로 센다. 새로 셀 때 한도를 넘으면 새 시작만 막는다.

작업 목록에서 답하지 않은 보고 질문이나 실행 중인 pane의 확인창이 있으면 모델 아이콘 오른쪽 아래에 작은 `?`가 보인다.
일부만 답하면 유지되고, 남은 질문과 확인창이 모두 해소되면 사라진다. 질문이 없는 실패·정리 확인 상태에는 붙이지 않는다.

### thread auto mode

할 일·thread마다 「auto mode」를 켜고 끈다(기본 off, 프로젝트 기본값 없음). on이면 thread가 일반 결정은 근거로 스스로 정해 `## Decisions`에 남기며 진행하고, 혹시 올린 일반 질문은 coordinator가 `--auto`로 대신 답하며, `[병합 준비됨]`으로 보고하면 사용자에게 묻지 않고 착지 차례대로 착지 창을 준다. 착지는 그대로 한 번에 하나다. off면 일반 질문과 병합 승인을 모두 사용자에게 받는다.

coordinator는 승인 뒤 차례가 오면 `aaa landing grant <thread> --repo <저장소> --candidate <전체 SHA> --base <전체 SHA>`로
착지 창을 기록하고 thread에 보낸다. 같은 조합을 다시 발급하면 열린 창을 그대로 돌려준다. 후보나 기준을 바꿔 발급하면 앞 창이 닫힌다.
thread의 착지 도구는 병합 직전에 `aaa landing check`를 같은 인자 형식으로 호출한다. 창이 없거나 대상이 틀리면 종료 코드가 0이 아니다.
`--json` 성공 응답의 `window`가 창 ID이며, 완료하거나 취소하면 coordinator가 `aaa landing close <thread> --window <ID>`로 닫는다.
할 일에 이어진 thread는 할 일의 값을 공유하므로 다시 시작·이어 하기도 같은 값이다(할 일 없는 일반 worker thread는 단독으로 켜고 끌 수 있다). 착지 중에 꺼도 이미 시작한 착지는 되돌리지 않는다. 사용자 전용 예외(비밀값·로그인·확인창·되돌릴 수 없는 삭제·force push·safety·profile·권한·외부 공개·배포·`[사람]` 등)는 켜져 있어도 늘 사용자에게 묻는다.

- 웹: 할 일 상세의 「auto mode」 스위치, 새 할 일 폼·「바로 시작」·예약 확인의 칸, thread 터미널 화면 맨 윗줄(제목·위치 줄) 상태 표시 왼쪽의 스위치로 바꾼다.
  보고 화면에는 스위치가 없다. 터미널 pane이 없는 thread만 보고 화면 맨 윗줄에 둔다. 머리줄이 좁으면(휴대폰, 목록이 옆에 붙은 좁은 창) 아이콘 단추가 되고 상태 표시가
  막대를 빼고 끝난 개수와 점만 보인다(예: 「11/15」와 점, 진행 목록이 없으면 점만). 머리줄이 520px 이하면(320·390px 휴대폰, 목록이 붙은 769px 창) auto mode·「보고」·「작업 요약」은
  머리줄에서 빠지고 맨 끝 「⋯」 메뉴 맨 위 항목이 된다. auto mode가 켜져 있으면 그 항목에 ✓가 붙는다(머리줄에는 표시 없음, 목록 줄의 표지는 그대로). 작업 요약에 반영 안 된 지시가 있으면
  「⋯」 단추에 요약 단추와 같은 색 점이 붙고 메뉴의 「작업 요약」 아래에 「반영 안 된 지시 있음」이 보인다.
  할 일 줄·「모든 thread」 목록(스위치가 없는 화면은 thread 제목·머리줄)에 「auto mode」 표지가, 「작업」 목록 thread 줄에는 auto mode 아이콘이 보인다.
  「작업」 목록 줄의 첫 줄은 「번호 · 제목」만 두고, 표지(병합 대기·병합 중·auto mode 아이콘 등)는 둘째 줄 진행 막대 앞에 둔다(한 줄 모드는 이름 뒤).
- CLI: `aaa task add|edit|reserve … --auto-mode on|off`, `aaa thread start --auto-mode on|off`,
  `aaa thread auto-mode <thread> [on|off]`(생략하면 thread show).
- 바꾼 사람·시각·off→on은 `aaa task log`의 `auto_mode` 기록에 남는다. 사용자가 바꾸면 coordinator inbox에 `auto-mode on/off`가 남는다.
- coordinator는 사용자가 채팅에서 말했을 때만 `--user-request '<사용자 지시>'`와 함께 바꾼다. thread 세션은 바꾸지 못한다.
  값은 host DB에 있어 TASKS.md를 직접 고쳐 켜지 않는다.

host는 머신마다 설정한 최대 동시 Worker thread 수(`aaa machine max-threads <머신> <N|default|unlimited>`, 미설정은 기본 3개, 프로젝트 전체 한도는 없음)를 실제 한도로 집행한다.
자동화 thread(`automations/*.toml`의 `do.start`)는 이 수와 예약 자리에서 빼고 규칙별 동시 상한(기본 1개)으로 제한한다.
웹·`aaa context`·`aaa thread list`의 표지는 「자동화 thread」이며 사건·일정 출처는 상세에 보인다. 검토·답 대기·Idle·보고 [완료]에도 자리를 보유하며
resolve 정리를 마쳐야 반환한다. 대상 머신의 한도가 차면 새 기동을 보내지 않는다. 앞 예약의 고정 머신이 끊겼거나 한도가 찼더라도 여유 자리가 있는 다른 머신을 쓰는 뒤 예약은 먼저 시작한다.
coordinator와 웹이 닫혀도 host가 시작하며, 알려지지 않은 모델·없어진 저장소·첨부 문제·시작 실패는 확인 필요로 남긴다.
한도가 찬 상태에서 사용자가 직접 시작하려면 웹 「thread로 바로 시작」의 「한도 무시하고 시작」을 누르고 다시 확인한다.
CLI는 `aaa thread start --from-task d-0001 --link-task --over-limit`로 시작한다. 자리 대기 중이면 예약을 그대로 사용한다. 모델·계정·머신 설정과 선행 조건을 유지하며 host가 먼저 시작했으면 같은 thread를 돌려준다.
끝나지 않은 앞 할 일이 있으면 웹에서 목록을 보고 먼저 시작할지 확인한다. CLI에서는 사용자가 해당 순서 변경까지 확인한 뒤에만
`--confirm-after d-0002,d-0003`처럼 남은 앞 할 일을 모두 지정한다. 기동이 실패하면 원래 차례로 돌아간다.
기동 응답이 끊겨 결과를 모르면 같은 기동을 다시 보내지 않고 예약에서 결과를 확인한다.
강제 시작도 해당 머신의 열린 thread 수에 포함하므로 한도 아래로 자리가 날 때까지 예약은 기다린다.
웹과 CLI 일반 출력에는 강제 시작 여부를 표시하지 않는다. 요청자·시각·지시 근거는 host 재시작 뒤에도 보존하며 `aaa --json thread show`의 `over_limit`에서 확인할 수 있다.
coordinator는 사용자가 채팅에서 해당 task를 강제 시작하라고 명시한 경우에만 다음처럼 근거를 남긴다.

```sh
aaa thread start --from-task d-0001 --link-task --over-limit --user-request '사용자가 d-0001을 한도 무시하고 시작하라고 지시'
```

근거는 비지 않은 한 줄·2000바이트 이하이다. 일반 시작 승인이나 자동 시작에는 이 옵션을 쓰지 않는다.

사용자가 채팅으로 모델·머신 변경을 지시하면 coordinator도 다음처럼 바꾼다.

```sh
aaa task edit d-0001 --profile codex --machine mac-a --user-request '사용자가 채팅에서 codex와 mac-a로 변경 지시'
```

바꿀 칸만 준다. 빈 글은 해당 칸을 비운다. `--user-request`는 근거 한 줄을 요구하며 모델·머신 외의 칸이나 여러 task를 함께 고치지 않는다.
할 일 기록에는 「coordinator가 사용자 지시로 변경」과 근거, 변경 전후 값이 남고 감사에도 같은 근거를 남긴다.
미기동 예약은 취소 없이 순서·생성 시각을 유지하고 새 값으로 시작한다. 취소된 예약은 변경해도 취소 상태를 유지한다.
이미 기동한 예약이나 다른 내용이 먼저 바뀐 예약은 거부한다. 상태·내용을 확인해 별도로 처리한다.

### 시작한 thread의 모델 변경

사용자가 채팅으로 변경을 지시하면 coordinator는 직접 받은 지시를 한 줄로 인용한다.

```sh
aaa thread restart t-0001 --profile sol-max --stop-running --resume --user-request '사용자가 t-0001의 모델을 sol-max로 변경 지시'
```

`--stop-running`은 실행 중인 응답을 중단하므로 응답이 끝나고 작업이 저장됐는지 먼저 확인한다. host가 pane의 종료를 확인한 뒤 다시
띄운다. 세션이 이미 끝났으면 이 옵션을 생략할 수 있다. 같은 harness에서는 `--resume`으로 대화를 잇거나 생략해서 새 대화로 시작한다.
다른 harness는 `--resume`을 빼고 실행한다. 새 thread가 이전 branch의 커밋부터 이어 작업하고, 미커밋 변경과 파일은 이전 작업
폴더에 남는다. 연결된 할 일의 모델도 갱신된다. 요청자·근거·변경 전후 모델은 thread 상세와 할 일 기록에서 볼 수 있다.

`--resume`으로 이을 때 멈춘 pane이 일하던 중(확인창 포함)이었으면 이은 대화는 끊긴 턴을 스스로 잇지 않는다. host는 새
세션에 다음과 같은 한 줄을 brief와 같은 길로 한 번 보낸다. 작업은 thread 제목이다.
받았는지를 화면에서 이 줄로 보므로 pane 한 줄(표시 폭 110칸) 안에 들게 잘라 쓴다.

```text
aaa: t-0001 재시작, 앞 턴이 작업 중에 끊겼다. 「로그인 화면」을 이어서 진행하라.
```

보내는 동안 thread는 brief 대기이며 다른 메시지는 받은 뒤에 보낸다. 세 번 보내도 받았다는 확인이 없으면 thread는 확인
필요가 되고 coordinator inbox에 `waiting on you`가 남는다. 그때는 `aaa thread read <id>`로 입력창을 보고 `aaa thread brief <id>`로
한 번 더 보낸다(그전까지 `thread message`는 거부된다). 받은 뒤에도 첫 턴 없이 쉬면 아래 멈춤 감시가 알린다. 쉬던 pane을
이으면(예: Esc로 멈춘 뒤) 보내지 않고 멈춤 감시만 알린다. 일하던 중이어도 보고가 이미 질문·결정·검수·완료이거나 착지 중이면
보내지 않는다. 보류 해제(`thread unpark`)와 구현 결정 카드는 각자 보낼 줄·답이 있어 이 줄을 보내지 않는다.
재부팅 뒤 자동 복원도 같은 재시작 길이라 일하던 thread에 같은 줄을 보낸다.

### 할 일의 검수 모델과 계정

웹 할 일 편집에서 모델·머신 아래의 「검수 모델」과 「검수 계정」을 고른다. 기본값은 「구현 모델과 같음」과 「자동」이다.
검수에는 `aaa assignable`에 표시되는 profile 중 모델을 명시한 Codex·Claude profile과 같은 harness의 등록 계정을 쓸 수 있다.

```sh
aaa task add '알림 설정 확인' --review-profile review-a
aaa task edit d-0001 --review-account review-account
aaa task edit d-0001 --review-profile '' --review-account ''
```

편집에서 생략한 옵션은 기존 값을 유지하고 빈 값은 해당 칸을 기본값으로 돌린다. `TASKS.md`의 할 일 줄은 지정값을 ID 앞 주석에 보존한다.
검수 설정 변경에는 모델·머신과 같은 보호를 적용하며, coordinator는 사용자 지시로 보호된 값을 바꿀 때 `--user-request`에 근거를 적는다.
시작할 때 할 일의 선택이 thread 정보와 brief에 담긴다. 이전 할 일과 자동화는 생략한 설정을 기본값으로 읽는다.

열린 thread의 검수 모델을 바꾸라는 채팅 지시는 coordinator가 한 줄로 인용한다. aaa 밖 CLI의 직접 변경도 가능하다.

```sh
aaa thread review-profile t-0001 review-b --user-request '사용자가 t-0001의 검수 모델을 review-b로 변경 지시'
```

다음 `aaa review start --base <sha>` 요청에서 새 모델을 읽는다. 이미 접수된 검수는 해당 ID에 기록한 모델과 계정을 사용한다.
빈 profile(`''`)은 지금의 구현 profile을 따른다. 호환되는 기존 검수 계정을 계속 쓰며 자동 배정을 지정하려면 `--auto-account`를 붙인다.
현재 값은 thread 상세와 이어진 할 일의 웹 상세에서 볼 수 있다. `aaa --json thread show`에는 변경 전후 값과 변경자·시각·지시 근거가 남는다.
할 일의 검수 칸은 그 할 일을 다음에 배정할 때 쓴다.

첫 독립 리뷰의 실행과 결과 확인은 [다른 모델 검수](review.md)를 따른다.
사용자 지시 없는 변경·하향, 원문 편집 우회, 시작·재시작 옵션으로 다른 모델·머신을 쓰는 동작은 계속 거부한다.
웹이나 aaa 밖 CLI의 일반 편집은 기존처럼 가능하며, 기다리는 예약의 모델·머신을 칸 편집으로 바꾸면 예약도 바로 따른다.

웹 「답할 것」의 「할 일 확인 필요」 카드는 마지막 보고 첫 줄·착지 줄·thread 상태와 할 일 저장소를 보여 준다.
「완료」는 사용자 완료 확인으로 결과를 완료 보관하고, 「다시 맡기기」는 현재 모델·머신·저장소 설정으로 실행을 예약한다.
「연결만 풀기」는 활성 할 일과 메모를 남기고 끝난 thread와의 연결을 푼다. 세 처리 모두 답한 것에 근거와 선택을 남긴다.
카드를 연 뒤 보고나 할 일이 바뀌었거나 thread가 다시 열리면 새 상태를 확인해야 처리할 수 있다.
하위 할 일은 먼저 처리하며, 완료 보고의 미처리 후속은 기존 후속 연결·정리 절차를 따른다.
온전히 끝난 할 일을 `aaa task edit d-0001 --done`으로 체크하면 완료 보관 전에도 확인 카드가 닫힌다.
답을 받아 후속을 별도 할 일로 등록했고 원래 할 일이 끝났다면, 원래 할 일을 먼저 완료 체크한 뒤 thread를 끝낸다.

보고 본문이 있지만 첫 줄에 표지가 없으면 「보고는 있지만 첫 줄에 표지가 없다」로 표시한다.
아직 받은 보고가 없을 때의 「보고가 없다」와 받은 판의 사본을 검증할 수 없을 때의 「보고 사본을 확인할 수 없다」를 구분한다.
「착지: … · push함」은 판단 근거로 표시한다. 자동 완료에는 기존 thread 저장소의 실제 원격 main 포함 검증을 유지한다.
다른 저장소의 착지 문구·SHA만으로 원래 할 일의 완료 범위까지 자동 확정하지 않는다. 그 경우 카드에서 완료를 정한다.

원격 main 포함·보고 [완료]의 좁은 완료 판정을 유지하면서 결과는 `aaa task archive`에 보관한다.
`aaa task archive --restore <task ID>`는 같은 ID·내용·첨부를 활성 목록에 돌리고 실행 연결은 푼다. 자동 재예약·재기동은 하지 않는다.
옛 삭제 기록의 `aaa task restore <기록 ID>`는 별도다. 보관 저장에 실패하면 활성 task를 지우지 않는다.
완료 보관의 메모·이력에 첨부한 보고서 사본은 기한·용량 정리와 보고서 삭제에서 보호한다. 같은 ID로 복원해도 첨부 참조는 남는다.
연결만 된 작업의 사본은 일반 보존 규칙을 따르며, 자동 정리 뒤에도 완료 기록과 작업 보고 본문은 남는다.
웹 할 일 상세에서 예약 내용을 확인·예약·갱신·취소·위/아래/맨 앞으로를 조작하고, 「완료 보관」에서 결과를 보고 복원한다.
웹 할 일 상세는 제목·예약 상태·속성(저장소·담당·모델·머신·상위)·메모 차례이고, 맡기기·바로 시작·예약·예약 풀기는 상세 아래 고정 줄에 있다.
예약 확인(앞 할 일 고르기)도 그 줄 자리에서 열린다. 속성은 고르면 바로 저장하고, 제목·메모·사람 이름은 「저장」으로 쓴다. 예약 차례 옮기기와 지우기는 그 줄의 ⋯에 있다.
웹 할 일은 한 목록이다(§8.393). 예약은 맨 위에 예약 차례대로 보라 표지로 보이고(확인 필요는 노랑), 그 밑에 일반 할 일이 파일 차례로 있다.
행을 예약 영역에 끌어 놓으면 내용 확인 뒤 그 자리에 예약하고, 예약 행을 아래로 끌면 예약을 풀어 원래 자리로 돌아간다.
상위를 예약하면 하위가 함께 올라가고, 머신 연결 대기 같은 특별한 까닭과 풀면 돌아갈 자리는 상세에만 보인다.
거르기 칩 「예약」과 「저장소」 고르기(이 기기에 기억)는 함께 걸리며, 거른 채 옮겨도 숨은 할 일의 차례는 그대로다.
휴대폰은 끌기 대신 ⋯ 시트와 「순서」의 ▲▼를 쓴다. 파일의 옛 `## 목록` 머리는 그대로 읽고 쓰며 웹에서는 나누어 보이지 않는다.
여러 고정 ID가 모두 완료되기를 기다리는 예약(위 `--after`)을 제공한다. 저장소별 착지 gate·자동 병합 정책은 이 선행 조건에 포함하지 않는다.

### 머신 이름 바꾸기

`aaa machine rename mac-b mac-c` 또는 설정 → 머신의 「이름 바꾸기」를 쓴다. 재등록·승인·서비스 재설치·재시작은 필요 없다. 열린 pane·thread·세션 ID와 장치 키는 그대로다. 다른 머신·등록 대기 이름·host 이름과 겹치거나 이름 규칙(영문·숫자·`._-`, 1~64자)을 벗어나면 거부한다. host 자신의 이름은 로컬 agent 실행 설정과 묶여 있어 이 기능으로 바꾸지 않는다. aaa 세션 안의 agent(coordinator·thread)는 요청할 수 없다.

프로젝트 설정의 repos/workspaces, TASKS.md의 모델@머신, 예약의 승인판·선택 고정, 완료 보관의 복원 블록, 자동화와 예전 routine/mission의 머신 칸, workspace 허용·배포·thread 기록의 표시도 따라 바뀐다. 예약 기동·자동화 실행·workspace 지표 회수 중이면 충돌을 알린다. 끝난 뒤 다시 요청한다. 당시 증거인 감사 로그·명령 출력·설치 계획/영수증·보고서·brief·사용자가 쓴 메모·경로·OS/Tailscale 이름은 바꾸지 않는다. 예전 이름으로 만든 외부 셸 스크립트나 따로 보관한 설정은 사용자가 고친다.

host의 등록 ID가 이름의 정본이다. `machine_label.v1` agent는 변경 이름을 상태 폴더의 `machine-label`에 저장하고 즉시 적용한다. 이 값은 실행 옵션·agent.toml의 초기 이름보다 우선하며 세션과 독립적이다. 끊긴 agent는 다음 연결에서 동기화한다. 구판 agent는 자기 초기 이름을 계속 보고해도 host가 TLS 장치 ID로 현재 이름을 고르므로 옛 이름이 부활하거나 다른 머신과 충돌하지 않는다. 동기화 실패는 경로·하위 오류와 함께 로그에 남긴다.

변경은 파일별 잠금·원문 대조와 SQLite 트랜잭션으로 처리한다. 파일과 DB 사이에서 host가 종료돼도 시작할 때 journal을 복구한다. 복구 중 직접 편집을 발견하면 그 글을 덮지 않고 경로를 알리며 멈춘다.

할 일 메모를 보태려면 `aaa task edit <ID> --add-note "한 줄"`을 여러 번 쓴다. `--note`는 전체 교체, `--clear-notes`는 전체 삭제다. 세 방식은 함께 쓸 수 없다. 기존 메모 줄이 빠지거나 바뀌면 저장 결과에 「메모 N줄→M줄」과 기록 번호가 나온다. `aaa --json task log`의 해당 기록 `before`에서 이전 원문을 찾는다. 웹 상세의 「메모 추가」는 손대지 않은 일에 바로 저장하고, 고치는 중이거나 새 일이면 초안에 더해 「저장」 때 함께 쓴다. 잘못된 제목은 CLI·웹 저장에서 거부하며 thread 번호는 연결 칸, 상태·긴 글은 메모로 옮긴다.

### 파일 화면

활동 막대 「파일」은 저장소 main, thread 작업 폴더, project 폴더의 파일을 트리로 본다. 보기 전용이고 조작 권한 기기에만 있다(t-3706).

- **고르는 자리**: 사이드바 위 단추에서 고른다. 저장소는 그 머신 agent가 origin 기본 branch의 git 객체에서 읽어 커밋된 파일만 나오고, 작업 파일·index·branch는 바꾸지 않는다. origin은 맨 위를 읽을 때 1분에 한 번 받는다. 못 받으면 가진 판을 보인다. thread와 project는 디스크의 폴더다.
- **트리**: 펼친 폴더만 읽는다. 폴더 하나만 든 폴더는 한 줄로 잇는다. 펼친 폴더는 자리마다 이 브라우저에 기억한다. thread는 바뀐 파일에 M(고침)·A(더함)·U(git에 없음)·D(지움)를 달고, 「바뀐 것」은 그 파일만 보인다. 한 폴더에 보이는 항목과 찾은 이름에는 상한이 있고 넘으면 그렇다고 알린다.
- **무시된 파일**: `.gitignore`에 걸린 이름은 감추고 눈 단추로 켠다. `.git` 안은 언제나 보이지 않는다.
- **비밀 파일**: `.env`·`.env.*`(`.env.example`은 뺀다)·`*.pem`·`*.key`·`*.p12`·`*.pfx`·`id_rsa`·`id_ed25519`·`credentials*`·`.netrc`·`.npmrc`는 이름만 보이고 내용을 열지 않는다. 터미널·대화·thread의 파일 보기도 같다. 이름으로만 가리므로 보통 이름의 파일에 적은 비밀값과, git이 무시하지 않는 비밀 파일의 diff는 가리지 못한다.
- **링크**: 폴더 안을 가리키는 링크는 따라가고, 밖을 가리키면 이름만 보인다. 경로는 agent가 실제 경로로 다시 확인한다.
- **보기 권한**: 이 권한의 기기에는 파일 화면이 없다. 글 속 옛 번호(`k-NNNN`·`n-NNNN`)도 링크가 아니고, 파일 화면의 주소로 들어오면 처음 화면이 나온다.
- **찾기**: 이름 칸(⌘P·Ctrl+P)에 경로의 일부를 빈칸으로 나눠 적는다. Enter가 첫 결과를 연다. 내용은 찾지 않는다.
- **새 판**: main의 트리와 본문은 늘 같은 commit이다. 저장소의 origin이 새 판을 받으면 다음에 폴더나 파일을 열 때 보이던 것까지 함께 바뀐다.
- **문서 안 링크**: 문서의 폴더에서 먼저 찾고, 없으면 저장소 맨 위에서 찾는다.
- **주소와 넘기기**: 주소는 `#files=main/<저장소>/<경로>`·`#files=thread/<번호>/<경로>`·`#files=project/<경로>`이고 끝에 `:줄`이 붙을 수 있다. 줄 번호를 누르면 그 줄을 고른다. 「넘기기」는 경로를 대화 입력창에 넣기만 하고 보내지 않는다.
- **색**: 확장자로 언어를 고른다. n2(`.n2`, 코드 칸 이름 `n2`)는 파일 화면, 파일 보기, diff, 대화와 보고의 코드 칸에서 같은 색이다. 문법은 `web/src/herdr/n2Highlight.ts` 하나이고, n2에 예약어가 늘면 이 파일의 낱말을 함께 고친다.
- **옛 기획서 주소**: `#design=<저장소>/<경로>`와 `#design=k-NNNN`은 저장소 main의 그 문서로 바뀐다. 글 속 `k-NNNN`은 host 원장에 있는 번호만 링크다. 번호는 더 만들거나 고치지 않으므로, 문서를 옮기면 옛 번호는 옛 경로를 가리켜 파일이 없다고 나온다.

### 기획

기획 문서는 저장소의 파일이다. 읽기는 파일 화면에서, 편집은 일반 작업 branch에서 하고, 사용자가 웹 수정본을 승인한 뒤 착지한다. 이력과 옛 판은 git으로 본다.

- **설정**: 프로젝트 설정의 저장소 항목(`aaa.toml [[workspaces]]`, 없으면 project.toml `[[repos]]`)에 `design = "docs"`처럼 저장소 기준 폴더를 단다. 절대 경로·`..`·`\`가 든 값은 없는 것이다. 새벽 문서 최신화 자동화(`repos = "design"`)와 thread brief의 문서 검사 안내, 옛 아이디어 링크가 이 값을 쓴다. 저장소를 더하고·빼고·고쳐도(`aaa set repos.add` 등, 웹 「저장소」) 그 항목의 `design`은 남는다.
- **수정본 보기**. 작업 thread는 자기 worktree에서 문서와 그림을 커밋한다. 저장소 루트에서 `aaa plan preview <문서 경로> --base <기준 commit> --output <library 아래 새 폴더>`를 실행하고 보고에서 index.html로 연결한다. 본문·전후 그림은 해당 판의 Git 객체에서 가져온다. 추가 수정은 같은 thread에 맡긴다.
- **착지**. 사용자가 수정본을 승인하면 일반 착지 창에서 착지 시작 main과 최종 통합 SHA를 비교한다. 문서 검사와 저장소 검증은 같은 최종 통합 SHA에서 실행한다. 병합·push 후 배포는 별도로 승인받는다.
  - **기획 문서·그림만 변경**. `aaa verify -- aaa plan check <문서 경로> --base <착지 시작 main SHA> --head <최종 통합 SHA> --command-json <검사 인자 배열>`에 brief에 표시된 host.toml의 `[projects.design_check]` JSON 배열을 인자 하나로 넘긴다. `design_media`가 있으면 `--media <설정값>`도 준다. 문서 전용 검사기는 `.json`처럼 저장소가 허용한 문서·그림 범위 밖의 파일이 들어오면 중단한다.
  - **코드와 기획 문서를 함께 변경**. 저장소 안내에 따라 손으로 고친 문서·그림을 골라 `aaa verify -- <저장소 문서 검사 명령과 인자>`로 직접 검사한다. 상대 링크가 가리키는 자료를 확인하고, `design_media`가 있으면 새 그림이 문서 폴더 아래 지정된 위치에 있는지도 확인한다. 생성물은 저장소 절차로 검증한 뒤 저장소 전체 검증을 실행한다.

### 옛 아이디어 링크

옛 아이디어 노트(`n-NNNN`)는 지웠다(t-1959): 웹 아이디어 화면·기획 트리 「옛 아이디어」 묶음·「기획으로 옮기기」·`aaa idea`·노트 저장과 그 번호 원장이 없다. host는 프로젝트 폴더에 남은 `ideas/`를 읽지 않는다. 옮긴 아이디어의 기획 문서는 저장소에 있다.

- **링크 표**: 프로젝트 폴더 `idea-links.toml`이 n-ID를 옮긴 기획 문서로 잇는다. 한 줄에 `"n-0010" = "<저장소>/<경로>.md"`이고, 기획 폴더가 있는 프로젝트 저장소의 그 폴더 안 문서만 쓰인다(열 수 없는 문서는 뺀다). 꼴이 틀리면 host 로그에 경고를 남기고 표를 비운다.
- **웹**: 보고·대화·기획 문서 글의 `n-NNNN`은 표에 있으면 파일 화면의 그 문서로 가는 링크이고, 없으면 글자다. 옛 할 일 메모의 `[아이디어 n-0001](ideas/n-0001)`도 같다. 옛 주소 `#idea=n-NNNN`(옛 알림·방문 기록)은 그 문서로, 표에 없으면 처음 화면으로 바꾼다.
- **thread 시작**: 옛 할 일 메모의 아이디어 링크는 작업 폴더로 넘기지 않는다(넘길 노트가 없다).
- **파일 백업**: [첨부 파일 백업](file-backup.md)은 `uploads/`만 묶고, 옛 백업의 아이디어 항목은 복원하지 않는다.

예전 할 일 화면의 「나중」 탭과 `task_notes` 설정은 없어졌다. project.toml에 남은 `task_notes` 줄은 읽지 않는다.

### 끝난 thread의 후속

착지 뒤에는 마지막 보고를 쓰고 worktree·branch 정리를 `aaa thread resolve`에 맡긴다. 호스트가 회수할 때까지 작업 폴더와 그 안의 `.aaa`를 보존한다. resolve는 기록 소유권이 확인된 `.aaa`만 남은 폴더도 정리한다.

작업 폴더가 먼저 사라지면 호스트는 마지막으로 받은 본문의 해시와 첨부 목록·내용을 같은 r-ID 보관 판과 대조한다. 회수가 완료됐고 사본이 일치하면 정상 종료와 할 일 자동 완료의 기존 조건을 적용한다. 사본이 불완전하거나 호스트가 새 보고 판을 알았지만 아직 받지 못했으면 오류로 종료를 멈춘다. 원본을 복구해 회수하거나, 자료 손실을 받아들이고 `--skip-copy`로 끝낼 수 있다.

보고의 코드 울타리 안에 넣은 이전 보고·안내 예시의 `## Next`는 후속으로 읽지 않는다. 실제 `## Next` 절에서도 코드 울타리 안의 예시 줄은 제외한다.

CLI `aaa thread resolve <id>`는 정리 전용 외 미처리 후속이 있으면 오류로 멈춘다. 남은 후속 hash·문구와 연결·사유 기록 명령을 보이며 thread 상태·pane·worktree·할 일을 바꾸지 않는다. 마지막 사본에서 새 후속을 발견해도 종료 전에 멈춘다(보고 사본과 원장은 최신으로 수집한다). `--skip-copy`도 후속 검사를 우회하지 않는다. CLI 우회 옵션은 없으며, 사람이 웹에서 직접 끝내면 기존처럼 「후속 남음」 카드로 남긴다. Next가 비었거나 보고 없는 시작 실패는 미처리 후속이 없으면 막지 않는다. `--reopen`·`--dry-run`은 종료 검사를 적용하지 않는다.

후속 연결의 `--task`는 같은 프로젝트의 d-ID와 긴 할 일 ID를 모두 받는다. 원장에는 d-ID로 저장한다.

끝난 thread를 resolve하기 전에 보고·요약의 Next를 확인한다. 후속이 남으면 후속 할 일을 만들고 `aaa thread followup <thread> --id <후속 ID> --task <d-ID>`로 잇거나, 일부러 버리는 사유를 `--reason-file <파일>`로 기록한다. 후속 ID는 `aaa thread show <thread>`가 보인다. 정리 전용 판정은 앞뒤 공백·`정리:` 뒤 공백·끝 문장부호(`.`·`。`·`!`)만 무시하며 CLI 종료 차단과 자동 완료가 같은 판정을 쓴다. 다른 대상·행동을 덧붙인 문구는 면제하지 않는다. 미처리 Next가 `정리: worktree와 branch를 지운다`뿐이면 resolve가 worktree·branch 삭제에 모두 성공했을 때 host가 삭제 대상과 main 포함 SHA를 「정리 완료」 사유로 자동 기록한다. 정리 중에는 확인 필요 알림을 만들지 않는다. 다른 후속이 섞였거나 worktree·branch·앞 자리가 남으면 자동 기록하지 않으며, 정리를 마친 사실을 직접 사유로 기록한다. 다른 정리 문구도 직접 기록한다. 일반 inbox 종료·완료 체크·연결 해제로는 후속이 닫히지 않는다. 자동화가 시작한 thread의 Next는 그 자동화의 다음 실행이 맡으므로 후속 원장에서 뺀다. 시작 출처로만 판정하며 이름·문구로 빼지 않는다.

### 프로젝트 memory

시작 안내에는 안전·승인·보고의 최소 규칙, PROJECT.md, 현재 단계의 절차와 할 일이 들어간다. MEMORY.md는 coordinator용 색인이다. 작업마다 허용된 memory 본문과 자세한 절차를 작업 폴더 `rules/<판>/`에 따로 받는다. 다음 단계·경로로 넘어가기 전에 읽는다.

```sh
aaa rules                      # 받은 목록
aaa rules ask                  # 질문 형식과 예시
aaa rules --path src/model.rs  # 경로별 추가 규칙
aaa rules resume               # 압축 뒤 현재 범위와 복귀 순서
```

coordinator는 memory를 저장한 뒤 호스트의 현재 파일을 검사할 수 있다. 검사만으로 작업을 시작하거나 사본·알림을 남기지 않는다.

```sh
aaa rules check
aaa rules check --task d-0001
aaa rules check --json
```

- 저장소마다 단계별로 처음에 싣는 파일과 본문 글자 수, 목록에만 남는 파일, 중복과 넘침을 보여 준다. 저장소 없는 작업은 ‘작업 폴더’에 나온다. ‘단계가 없어 처음에 안 실림’은 단계·경로·필수 지정이 없는 참고 자료다. 전환 전에 항상 필요한 자료가 섞였는지 확인한다.
- `--task`는 현재 할 일의 제목·메모·저장소로 첫 단계를 고른 이유와 경로 일치까지 반영한 결과를 먼저 보여 준다. 기존 대화의 요약이나 시작할 때 따로 줄 지시는 포함하지 않는다.
- `--json`의 `cap`은 본문 상한, `rows`는 저장소·단계별 결과, `why`와 `preview`는 지정한 할 일의 판정이다. 각 행의 `chars`는 처음 싣는 본문 합계다. `selected`와 `overflow`는 파일별 글자 수이고 `no_phase`는 `reference` 중 단계 지정 등이 없는 파일이다. 선택 자료 넘침만 있으면 성공한다. 머리말이나 필수 규칙 오류는 `errors`에 담아 표준 출력으로 보내고 실패로 끝난다. 범위를 알 수 없으면 선별 표를 내지 않는다.

도구를 못 쓰는 세션은 brief.md에 적힌 폴더의 index.md와 해당 이름의 md를 직접 읽는다. 같은 대화를 이으면 기존 판을 쓰고, 새 대화로 다시 시작하면 최신 자료로 새 판을 만든다. 단계를 명시하려면 할 일에 `aaa-phase: research` 한 줄을 둔다. 생략하면 최근 후속 지시·요약·과제 첫 줄에서 판단하고 모르면 build를 쓴다. 단계는 ask, report, land, tools, build, visual, research, design, review다. 단계 선택은 권한이나 착지 승인을 바꾸지 않는다.

프로젝트의 `memory/*.md`는 머리말로 범위를 정한다. 아래 예시는 lib 저장소에서 빌드할 때 또는 src 아래를 다룰 때 읽는다.

```md
---
repos: lib
phase: build
paths: src/
required: true
description: 빌드 전 확인
---
```

- `audience: coordinator`는 작업 폴더에도 복사하지 않는다. `repos`는 저장소 경로 끝 이름 목록이다. 저장소 없는 작업은 repos 지정 파일을 받지 않는다.
- `phase`와 `paths`는 쉼표로 나눈 목록이다. 경로는 파일 하나 또는 폴더 접두사(`src/`, `src/**`)다. `phase: always`는 항상 넣는다. 단계·경로가 없는 일반 자료는 목록에서 찾아 읽는다.
- `required: true`는 해당 범위에서 필수다. 조건이 없으면 항상 넣는다. 파일 자체의 누락까지 막으려면 PROJECT.md에 `aaa-required: safety.md`처럼 모든 작업에 필요한 파일을 지정한다. 첫 도구 호출 전에 알아야 하는 제약은 여기에 둔다.
- 머리말은 첫 줄에서 시작해 다음 20줄 안에 닫는다. 대상 표시만 본문에 있거나 키·값이 틀리면 시작을 중단하고 알린다. 기존 자료는 전환 전에 공통 필수·단계별·참고용으로 구분한다.
- host.toml의 `[projects] brief_memory_chars`는 첫 안내에 넣는 memory 본문 예산이다(기본 32,000자). 호스트는 필수 본문부터 배정한다. 선택 자료가 넘치면 이름과 크기를 알리고 목록에서 읽게 한다. 필수 자료가 비거나 넘치면 시작하지 않는다. 전송 전체가 한 프레임을 넘으면 자료를 나누거나 줄여야 한다.

호스트는 상태 폴더의 `host/briefs/<프로젝트>/<작업 ID>/<판>/`에 비공개로 시작 기록을 남긴다. 매일 점검할 때 시작·재시작 기록과 manifest.json의 판·단계·선택·경고·크기를 대조한다. estimated_tokens는 글자 수의 절반을 올림한 근삿값이다. verified는 에이전트가 쓴 brief.md와 호스트 사본의 SHA-256 일치를 뜻한다. delivered는 안내를 받았다는 별도 표지다. 본문을 읽었는지는 알 수 없다. 비밀 조각이 감지되면 quarantined로 표시하고 본문을 보관하지 않는다. 이전 agent는 기존 안내로 시작하며 legacy-unverified로 표시한다. 사본은 작업 폴더를 정리해도 유지한다.

## 웹 화면 이동 단축키

| 기본 키 | 이동할 화면 |
|---|---|
| Option(Alt)+O | coordinator 대화 |
| Option(Alt)+Q | 답할 것(질문) |
| Option(Alt)+T | 모든 thread |
| Option(Alt)+D | 할 일 |

설정 → 단축키에서 조합을 기록하거나 끄고 기본값으로 되돌린다. 입력 중에도 이동하며 쓰던 초안은 남는다. 같은 키를 다시 눌러도 그 화면에 머문다. 한글 등 IME 조합 중에는 이동하지 않는다. macOS Option이 특수 문자나 dead key를 만들어도 `KeyboardEvent.code`의 물리 키로 판단한다. 기존에 저장한 조합이 새 기본값과 같으면 저장한 조합이 우선한다. coordinator가 없으면 기존 coordinator 단추처럼 기본 profile로 연다. 보기 전용 기기는 실행 중인 coordinator만 열 수 있다. OS·브라우저가 먼저 가져가는 조합은 웹에서 받을 수 없으므로 설치한 PWA에서 쓰거나 설정에서 바꾼다.

설치한 PWA의 대화 입력창에서는 Ctrl+W로 커서 앞 공백과 그 앞 한 단어를 함께 지운다. 단어는 공백(줄바꿈·탭 포함)으로 구분하므로 `hello 한글/문장!`의 끝에서 누르면 `hello `가 남는다. 선택한 글이 있으면 선택만 지우고, 커서 뒤 글은 보존한다. 브라우저 편집 기록으로 되돌릴 수 있다. 조합 중이나 Ctrl에 다른 보조키를 더 누른 경우는 가로채지 않는다. 일반 브라우저 탭·터미널·다른 입력칸에는 이 동작을 적용하지 않는다.

단어 경계는 [GNU Readline의 unix-word-rubout](https://tiswww.case.edu/php/chet/readline/rluserman.html#Killing-Commands)을 따른다. 문장부호·경로 구분자까지 나누는 [fish의 Ctrl+W](https://fishshell.com/docs/current/interactive.html#shared-bindings)와 비교해 한글·영문을 똑같이 다루는 공백 경계를 택했다. 라이브러리 코드는 가져오지 않았다. 브라우저 예약 키는 [Chrome 공식 단축키](https://support.google.com/chrome/answer/157179)를 참고한다.

## 공급자 오류 원인

Claude·Codex가 완료된 turn의 native 기록에 오류를 남기면 대화·터미널과 작업 요약에 원인, native 코드,
완료 시각, 실행 시작 시각을 표시한다. 목록의 경고에서도 같은 근거를 볼 수 있다.

- `공급자 과부하`: native 과부하 코드 또는 HTTP 529.
- `로그인 필요`: 인증 실패 코드 또는 HTTP 401. 로그인 만료 여부를 본문 단어로 추측하지 않는다.
- `구독·결제 한도`: Codex `usage_limit_exceeded`, Claude `billing_error`.
- `모델 오류`: `model_not_found`(선택한 모델이 없거나 사용할 수 없음).
- `요청 한도`: native 요청 제한 코드 또는 HTTP 429. 구독 고갈과 구별한다.
- `공급자 오류 · 원인 미확인`: 완료 오류는 있지만 알려진 구조화된 근거가 없는 경우.

새 turn 시작·정상 완료·새 실행·입력 제출은 지난 오류 표시를 걷는다. 다른 머신·세션·실행 세대나 지난 turn의
늦은 완료는 현재 표시를 바꾸지 않는다. 재시도 중 오류·도구 오류·하위 agent 오류·본문의 오류 단어는 근거로 쓰지 않는다.
읽은 오류는 활동·질문·승인 상태를 바꾸지 않으며 자동 이어하기나 모델 변경을 하지 않는다.
기존 구독 사용량 표지는 별개이며, native 원인을 알 수 없을 때 그 수치로 원인을 채우지 않는다.

원문 오류 글·기록 경로·요청 내용은 이 표시를 위해 전송하지 않는다. 지원하지 않는 기록 형식이나 구판 agent는
native 표시가 없고 기존 화면 감지를 유지한다. 현재 Codex는 완료/중단 사건의 `error`, Claude는 메인 응답의
`isApiErrorMessage`·`error`와 turn 경계를 읽는다. native 기록에 완료 오류가 없으면 화면만으로 분류하지 않는다.

## Gemini worker

각 실행 머신에서 agent를 돌리는 OS 사용자에게 Google의 공식 Antigravity CLI가 필요하다.
같은 구독으로 묶을 머신에는 같은 계정으로 로그인한다. CLI의 기본 실행 모드와 request-review 또는 strict 도구 승인 모드를 쓰고
Use AI Credits를 끈다. 계정에 AI Credit Overages가 있으면 Never로 둔다. [CLI 설치와 로그인](https://antigravity.google/docs/getting-started?tab=cli) · [AI 크레딧](https://antigravity.google/docs/cli/credits)

각 실행 머신에서 agent를 돌리는 OS 사용자로 로그인하고, aaa 세션 밖 터미널에서 다음 순서로 실행한다.
같은 Google 구독으로 묶을 머신에는 같은 별칭을 쓴다. 실행 파일이 다른 위치에 있으면 그 절대 경로를 준다.

```sh
aaa config agy --command "$HOME/.local/bin/agy" --subscription gemini-personal
aaa integration install agy
aaa config check
aaa service restart --role agent
```

`config agy`는 로그인 주소를 숨김 입력으로 받아 양쪽 공백을 제거하고 ASCII 소문자로 바꾼 뒤 SHA-256을 계산한다.
`agent.toml`의 `[harnesses.agy] command`와 `[agy] subscription`·`login_sha256`을 저장한다.
기존 값이 있으면 실행 경로·구독 별칭·해시 등록 여부를 먼저 보여 주고 바꿀지 묻는다.
`agent.local.toml`에 같은 값을 덮는 항목이 있으면 그 항목을 먼저 확인한다.
계정 대조는 머신 안에서 끝난다. `integration install agy`는 다른 hook 그룹과 함께 쓸 수 있고,
aaa hook을 제거할 때는 `aaa integration uninstall agy`를 실행한다. 서비스로 실행하지 않는 agent는 실행한 방식으로 다시 시작한다.

조작 기기는 웹 설정의 **계정 → Gemini**에서 실행 머신 행의 **다시 로그인**을 누른다.
**Google 로그인 열기**로 새 탭을 열고 등록한 Google 계정으로 로그인한 뒤, 완료 화면의 일회용 코드를 aaa의 계정 화면에 붙여 넣는다.
**취소**를 누르거나 계정 화면을 닫으면 진행 중인 로그인이 끝난다. 작업 결과가 오면 선택한 머신의 계정 대조와 남은 사용량을 다시 읽는다.

host의 aaa 세션 밖 터미널에서도 같은 공식 Google 로그인을 열 수 있다. 실행 머신에는 `agy acp --login`을 지원하는 공식 CLI와 위 머신 설정이 필요하다.

```sh
aaa account agy-login --machine mac-a
```

터미널에 나온 링크를 브라우저에서 열어 해당 머신에 등록한 Google 계정으로 로그인하고, 완료 화면의 일회용 코드를 터미널에 붙여 넣는다.
공식 agy가 실행 머신에서도 브라우저를 열 수 있다.
Esc 또는 Ctrl+C로 취소할 수 있다. 선택한 머신의 aaa에 진행 중인 agy 작업이나 로그인이 있으면 먼저 마친다.
공식 CLI가 실행 머신의 현재 로그인을 저장하고 갱신하며 그 머신의 새 작업이 재사용한다.
`agy-login` 완료와 brief 전달은 공식 CLI가 알린 계정 주소를 실행 머신의 최신 등록값과 대조한다.
로그인 계정이 등록한 개인 구독과 다르면 등록한 계정으로 로그인한다. 현재 로그인한 계정을 쓸 경우에는
그 머신의 세션 밖 터미널에서 `aaa config agy`로 주소를 다시 등록한다.
aaa는 시작한 연결에서만 브라우저 링크와 일회용 코드를 중계한다. 로그인 URL과 코드, Google 계정 주소는 pane과 작업 기록에 들어가지 않는다.
다른 실행 머신에도 같은 구독을 연결하려면 그 머신을 선택해 로그인한다.

설정의 **계정 → Gemini**와 `aaa account list`에 구독 별칭, 머신별 등록·로그인 상태와 5시간·주간 잔량이 나온다.
로그인 대조에는 공식 로그인이나 실행 중 상태줄이 확인한 결과를 쓴다. 대조 기록이 없으면 ‘일치 미확인’으로 표시한다.
불일치한 머신의 잔량은 구독에서 제외한다. 계정을 공유한 머신 중에서는 유효한 창이 있는 관측을 우선한다.
새 판의 agent에서 공식 CLI가 로그인 필요를 알리면 머신별로 한 번 알린다. 앱이 화면에 보이고 입력 알림이 켜져 있을 때
앱 알림이 뜨며, 누르면 계정 설정으로 간다. 프로젝트가 있는 host는 coordinator 알림함에도 남긴다.
연결 끊김과 사용량 조회 실패는 별도로 표시한다. 로그인 복구가 확인되면 알림함 항목을 닫는다.
host를 다시 시작한 경우에는 머신이 다시 연결될 때 등록을 읽는다.

프로필은 host 머신의 aaa 세션 밖 터미널에서 한 번 등록한다. 먼저 host에서도 위와 같이 agy를 설정하고
`agy models` 출력의 첫 열에서 모델 ID를 고른다. 지정한 effort는 ID 끝과 맞아야 한다.
effort 접미사가 없는 모델은 `--effort`를 생략한다. 편집에서 기존 effort를 비우려면 `--effort ''`를 쓴다.

```sh
"$HOME/.local/bin/agy" models
aaa profile add gemini-flash --agent agy --model gemini-3.8-flash-low --effort low
aaa profile edit gemini-flash --agent agy --model gemini-3.8-flash-low --effort low --description 'Gemini Flash'
aaa profile list
```

CLI는 저장 전에 host의 agy 목록에서 새 모델·effort를 검사한다. 실행할 때는 선택된 머신의 agy 목록으로 다시 검사한다.
머신마다 목록이 다르면 각 실행 머신에서 `agy models`를 확인한다.
웹에서는 설정의 프로필에서 **Gemini · Antigravity CLI**를 고르고 같은 모델 ID와 effort를 입력할 수 있다.
실행 머신에서 모델을 제공하지 않으면 시작이 보류된다. 프로젝트의 유효 yolo가 켜져 있으면 agy thread와 coordinator에
`--dangerously-skip-permissions`를 붙여 도구 요청을 자동 승인한다. yolo가 꺼져 있으면 pane의 승인창에서 필요한 도구에 답한다.
`trust_screens = coordinator`이면 agy thread를 시작하거나 다시 시작할 때와 대화를 이어 갈 때 자기 작업 폴더만
미리 신뢰한다. `--settings`의 `trustedWorkspaces`는 그 실행에서만 기존 목록을 대체한다. 사용자 설정 파일은 바꾸지 않는다.
구판 등에서 신뢰 창이 뜨면 화면의 경로가 실행 머신의 작업 폴더와 정확히 같고 「Yes, I trust this folder」가
선택되어 있을 때 Enter를 한 번 보내고 thread 사건과 감사 원장에 기록한다.
같은 폴더의 신뢰 창이 계속 떠 있으면 coordinator inbox에 알린다. `trust_screens = user`이거나 경로가 다르거나
확인되지 않으면 사람이 답한다. `user`일 때는 agy에 저장된 신뢰 목록을 그대로 쓴다. agy의 빈 입력창이 열리면 aaa가 brief를 보낸다.
로그인과 등록 구독이 다르다는 오류가 나오면 실행 머신의 agy 로그인과 구독 설정을 확인한다.
agy coordinator는 개인 로그인과 agy를 설정한 host 머신에서 연다.

목록 전체의 등록 명령을 준비하려면 host의 Bash에서 아래 명령을 실행한다. 출력에서 이름이 이미 있는 항목은 `profile edit`로
바꾼다. 이름이 40자를 넘거나 영문·숫자·`._-` 밖의 글자가 있으면 짧은 이름을 준다.
검토한 줄들을 같은 터미널에 붙여 넣으면 줄마다 등록된다.

```bash
models=$("$HOME/.local/bin/agy" models) &&
while IFS=$'\t' read -r id label; do
  [[ -n $id && -n $label ]] || continue
  printf 'aaa profile add %q --agent agy --model %q' "agy-$id" "$id"
  case ${id##*-} in
    low|medium|high|xhigh|max) printf ' --effort %q' "${id##*-}" ;;
  esac
  printf '\n'
done <<< "$models"
```

같은 agy 구독으로 한 머신이나 여러 머신에서 worker를 동시에 실행할 수 있다. 동시 실행은 머신별 동시 thread 한도를 따른다.
머신의 `agy usage` 조회 항목이 있으면 같은 머신·구독은 조회 카드로 표시한다. 상태줄만 수신한 구독에는 마지막 상태줄 관측이 나온다.
공급자가 리셋 시각을 주지 않은 소진 창은 시각 미상으로 표시한다.

## 구독 사용량 관측

agy를 등록한 실행 머신마다 `agy usage`로 Gemini Models의 주간·5시간 잔량을 읽는다.
등록한 구독 별칭과 로그인 주소가 같은 머신은 가장 최근에 받은 관측으로 카드 하나를 만든다. 로그인 주소는 실행 머신에서 대조용 값으로 변환한다.
막대를 누르면 구독 별칭과 관측 머신, 초기화까지 남은 시간을 볼 수 있다. 하단에는 폭에 들어가는 만큼 최대 6개를 보이고, +N은 접힌 계정 수다. 1970으로 온 초기화 시각은 생략한다.
조회가 실패하면 실패 상태와 함께 그 연결에서 마지막으로 읽은 수치를 표시한다.
실행 중인 agy thread 상세와 `aaa thread show`의 계정 선택 줄에는 해당 머신의 관측 잔량이 나온다.
Gemini 막대의 컬러 아이콘은 [Google Gemini 웹 앱](https://gemini.google.com/)에서 가져왔다.

구독 사용량의 세션·주간은 각각 숫자를 마지막으로 관측한 때를 표시한다. 주간만 갱신되면
주간은 최신 관측으로, 오래된 세션 숫자는 흐리게 표시하고 접어 둔다.
요금제에 5시간 제한이 없으면 「해당 없음」, 제공자가 창을 보내지 않으면 「제공 안 됨」으로 보인다.
계정별 드롭다운·자동 감지와 사용자 선택의 우선순위는 [계정 요금제](account-plans.md)를 따른다. 초기화 시각이
지났다고 새 잔량을 만들지 않는다. 경과 시간은 분·시간·일로 표시하며 계정 전체 시각은
가장 최근 창의 관측 시각이다.


등록 Claude pane의 마지막 상태줄 입력 진단은 agent 상태 폴더의 `sessions/<pane>/quota.json` 안
`input_diagnostic`에 있다. 수신 시각, `rate_limits`의 존재·형식, 세션·주간 창의 판정과 리셋 형식만
저장하며 다음 입력이 덮어쓴다. 원시 입력·인증·대화·임의 키·거부된 원래 값은 저장하지 않는다.

- `decision`: `missing`(창 없음), `invalid_container`(상위 필드 형식 오류), `invalid_window`(창 형식 오류),
  `invalid_percentage`(사용률 오류), `invalid_reset`(기존 검증이 리셋을 거부),
  `invalid_observation`(관측 시각 오류), `accepted`(파서 수용).
- `reset`: `missing`·`invalid`·`elapsed`·`future`. 파서는 리셋이 없거나 형식이 틀리면 리셋 미상으로
  수용하므로 `accepted`와 `invalid`가 함께 있을 수 있다. `accepted`가 새 잔량이나 최신 상태를 뜻하지 않는다.
- 진단이 없는 옛 파일도 읽는다. agent link 응답은 기존 사용량 형식을 유지하며 진단은 로컬 파일에만 있다.

host의 계정별 사용량 캐시 `account-quota-v1/<account>`는 OAuth 조회 실패를
`readings.host.http_status`에 보존한다. 401은 조회 인증 실패, 403은 조회 접근 거부,
429는 조회 제한이다. 코드가 없는 요청 실패는 코드 없이 남고 성공한 다음 조회는 이전 코드를 지운다.
오류 본문은 저장하지 않는다. 이 진단은 실행용 인증의 고장이나 모델 한도를 뜻하지 않으며
조회 backoff와 계정 배정 판단을 바꾸지 않는다.

### 계정 메일 등록·수정

웹 설정 → 계정의 새 계정 로그인에서 메일을 한 번 입력한다. 로그인 성공 뒤 host에 저장하며,
다음 조회 로그인·다시 로그인에서 사용한다. 기존 계정의 「메일 수정」에서 추가하거나 고칠 수 있다.
메일 수정은 실행 인증·인증 날짜를 바꾸지 않는다. 진행 중인 로그인·교체 확인이 있으면 먼저 마치거나 취소한다.

host의 aaa 세션 밖 CLI에서도 지정할 수 있다.

```sh
aaa account login work-claude --harness claude --email me@example.com
aaa account import work-claude --harness claude --file /private/path/setup-token.txt --email me@example.com
aaa account email work-claude me@example.com
```

### Claude 사용량 조회 로그인

웹 설정의 계정에서 「조회 로그인」을 누르거나 host의 aaa 세션 밖 터미널에서 `aaa account usage-login <별칭>`을 실행한다.
공식 Claude 구독 로그인으로 새 조회 인증을 연결하며, 실행용 인증과 실행 중 pane은 바꾸지 않는다.
등록 메일과 공식 CLI가 확인한 메일이 같아야 한다. 등록 메일이 「모름」이면 웹에서 조회할 계정 메일을 먼저 입력하거나
CLI의 `--email me@example.com`으로 기대 메일을 지정한다. 이는 사람이 별칭의 계정을 확인하는 단계이며, 실행용 토큰의 계정을 자동 증명하지 않는다.
기존 등록 메일은 유지한다. 등록 메일이 없던 계정은 조회 로그인이 성공하면 확인한 메일을 저장해 다음부터 사용한다.
CLI에서 시작한 로그인은 `aaa account login-status <로그인 ID>`로 확인하고 `aaa account login-cancel <로그인 ID>`로 취소한다.
macOS에서는 OS Keychain을 찾기 위해 host의 HOME을 보존한다. Claude 설정·인증은 로그인마다 별도 임시 폴더와
그 폴더 전용 Keychain 항목에 격리하며, 기본 Claude 인증 항목과 공유하지 않는다.

조회 접근 거부·인증 만료 뒤 같은 조회 인증은 자동으로 다시 사용하지 않는다. 조회 로그인을 새로 연결한다.
조회 대기(429)는 제공자가 지정한 때까지 유지한다. 상태줄 입력이 창을 알리지 않으면 「입력 미제공」으로 보이며,
마지막 숫자와 그 관측 시각은 유지한다. 조회 오류는 모델 사용 한도나 실행 계정의 고장으로 판정하지 않는다.

## 메시지 수락 확인

`aaa thread message`는 「수락됨」·「전달 대기」·「수락 확인 못함」 가운데 현재 상태를 먼저 표시한다.
「수락됨」은 harness가 메시지를 받았다는 뜻이다. `Queue`는 기본 전송 방식이고, `Interrupt`는 작업 중이면 먼저 멈추고 보내는 방식이다.
기존 CLI 문구를 읽는 자동화는 `aaa --json thread message`의 `state`와 `mode`를 읽는다.
PTY 입력 단계도 따로 표시된다. 「Enter 입력됨」은 PTY 쓰기 확인이다.
「메시지 수락 확인 못함」이면 먼저 입력창을 본다. 「본문 입력됨 · Enter 미전송」 또는 「Enter 쓰기 확인 못함」인 경우,
보내려던 본문만 입력창에 그대로 남아 있는지 확인하고 Enter만 누를 수 있다. 본문을 자동으로 다시 보내지 않는다.

Codex pane에 사이드 대화(⌃/)가 열려 있으면 본 작업 입력칸에 초점이 있을 때만 보낸다. 화면이 넓으면 사이드 대화는 오른쪽
칸에 열리고 터미널 커서가 있는 칸이 초점이다. 화면이 좁으면 사이드 대화가 화면 전체를 쓴다. 사이드에 초점이 있거나
초점을 가릴 수 없으면 Esc·글·Enter를 하나도 치지 않는다. `aaa thread message`는 `side_conversation:`으로 거부하고 보낸 쪽에
까닭을 알린다. 사이드 대화를 닫거나 본 작업으로 돌아간 뒤 다시 보낸다. 글을 붙여넣은 뒤 초점이 옮겨 가면 Enter를 보내지
않는다. 이때 수락 확인 못함·「본문 입력됨 · Enter 미전송」이 된다. 사이드에 남은 글은 본 작업 입력칸의 초안으로 치지 않는다.

카드 답은 전달할 메시지와 함께 저장된다. 입력칸에 글이 남거나 확인창·사용량 한도 화면이 열리거나 agy가 응답을 생성 중이면
질문 카드와 inbox에 「전달 대기」와 사유가 표시된다. 쓰던 글은 그대로 두며 입력칸이 비면 전달한다.
Claude·Codex 모델을 바꿔 다시 띄운 pane은 대화 기록을 읽을 수 있을 때까지 카드 답과 thread 메시지를 전달 대기로 둔다.
Codex를 `--resume`으로 다시 띄우면 저장된 대화 ID로 기록을 찾는다. 입력할 화면과 기록이 확인되면 대기 중인 지시를 한 번 보낸다.
모델을 바꿔 재개한 Codex 지시의 수락 확인에는 해당 머신의 agent가 `codex_resume_receipt.v1` 기능을 제공해야 한다.
같은 실행의 대화 기록에 입력 전 기준점 이후의 본문이 추가되면 수락으로 표시한다. 대기 중 pane에 직접 입력하거나 실행이 바뀌면 지시를 보류한다.
agy 입력창 아래의 백그라운드 작업 줄은 입력창이 비어 있으면 전달을 막지 않는다. 사람이 쓰던 초안은 보존한다.
긴 agy 초안은 앞부분·끝부분·가운데를 차례로 읽어 이어 붙인 전체가 보낸 본문과 같을 때만 Enter를 한 번 보낸다.
쉬는 agy의 입력창을 읽지 못하고 맨 아래에 단축키 안내만 보이면 Ctrl+L로 한 번 다시 그리게 한 뒤, 빈 입력창을 확인하고 쓴다.
같은 pane의 빈 입력창과 답을 이어 갈 수 있는 최신 보고가 확인되면 저장한 답을 한 번 보낸다. 보고 제목이나 진행을 고치거나
답을 접수한 질문을 빼도 전달 대기를 유지한다. 동일한 질문이 다시 나오면 기존 q-ID와 답이 이어진다.
질문을 철회했거나 내용·자료가 바뀌어 답을 이어 갈 수 없으면 inbox에 「전달 보류」가 남는다. thread 종료나 pane 교체도 같다.
일부 입력됐거나 수락을 확인할 수 없는 경우에는 위의 메시지 확인 절차를 따른다.

미답 질문을 빠뜨린 새 보고는 회수를 보류한다. 기존 카드와 첨부로 계속 답할 수 있고, coordinator inbox에 해당 q-ID가 남는다.
보고를 고칠 때는 질문 표지와 `## Questions`를 유지하거나 유효한 새 질문을 쓴다. 거둘 질문은 보고의 `## 질문 철회` 아래에
`- q-1000`처럼 한 줄씩 적는다.
같은 프로젝트의 coordinator는 `aaa question withdraw q-1000 --reason '새 지시로 대체됨'`으로 미답 보고 질문 하나를 거둘 수
있다. 다른 질문과 부분 답은 유지된다. 거둔 질문은 웹 「답할 것」에서 빠지고 `aaa question list --all`과 웹 이력에 거둔
사람·시각·까닭이 남는다. 보고 회수는 남은 질문으로 다시 판정하고, 작성 thread에는 철회 알림을 보낸다. 자세한 문법은
`aaa guide questions`에서 확인한다.

Windows Codex에서는 긴 붙여넣기를 확정하는 비문자 입력 경계를 두고 Enter를 한 번 보낸다.
이전부터 작업 중이라는 상태만으로 새 본문을 수락했다고 처리하지 않는다. 대화 기록을 지원하는 agent에서는 같은 실행·기록의
새 본문 영수증 또는 새 큐 항목을 확인한다. 처음 기다릴 때 확인하지 못했더라도 같은 실행에서 이 메시지로 특정되는 새 영수증이
나오면 기존 알림이 「늦게 수락 확인」으로 바뀐다. 그 사이 같은 pane에 다른 입력이 갔거나 앞서 같은 본문을 전송한 기록이 있으면
늦은 영수증의 대상을 특정할 수 없어 수락 미확인으로 남긴다. 대화 기록 영수증을 확인할 수 없는 옛 agent에서는 전송 뒤의 새 수락 사건을 기다린다.

`aaa debug input --thread t-0001 --since 10m`으로 전송 단위의 붙여넣기·입력 모드·Enter·수락/확인 못함을 조회한다.
thread 메시지는 m-ID로 연결되고, 진단에는 본문의 길이·해시·단계만 남는다. 인증 정보나 원문을 진단용으로 복사하지 않는다.

보고를 덮어쓰는 중의 0바이트 파일은 다음 본문을 기다리는 상태다. 첫 빈 파일은 보고 판으로 발행하지 않고,
기존 보고가 있으면 그 본문·질문·Next·첨부를 유지한다. 새 본문은 다음 파일 변경 사건 또는 기존 주기 점검에서 수집한다.
빈 파일을 써서 보고를 초기화하지 않는다. 이미 보관된 옛 빈 판은 자동 삭제하지 않는다.

새 보고에 실린 카드가 모두 기존 답을 이어받으면 inbox에는 「새 보고」로 남는다. 새 질문, 미답 카드,
카드 없이 명시한 확인 요청에는 「확인 필요」 알림을 보낸다.

`[착지]` 보고의 `## Questions`에 열린 질문의 본문·선택지·첨부를 그대로 옮기면 착지 단계와 기존 질문 번호·일부 답이 함께 유지된다.
질문이나 첨부가 바뀌거나 질문을 빼면 해당 카드는 닫힌다. 새 질문을 열 때는 `[결정 필요]` 같은 확인 요청 표지를 쓴다.

## 사용자 확인 요청의 선택지

`aaa question check <파일>`은 thread 보고서와 사용자 요청 본문의 `## Questions`를 로컬에서 검사합니다.
형식이 잘못되면 질문 번호와 원본 파일의 줄 번호, 수정 방법을 표시하고 종료 코드 1을 반환합니다.
`-`를 주면 표준 입력을 읽습니다. 연결할 기존 카드와 첨부 자료는 발행할 때 host가 확인합니다.

`aaa post user --request --needs-user`는 같은 프로젝트의 열린 미답변 thread 질문 카드에 연결하거나, 본문에 질문마다 선택지 2개 이상의 `## Questions`를 써야 합니다. 평문만 보내면 host가 형식 예시와 함께 거절합니다. 거절한 글을 고쳐 보낼 때는 새 post ID를 씁니다.

기존 카드 알림은 제목 끝에 `aaa:question/<thread 또는 현재 q-ID>`를 붙입니다. 제목·본문의 t-ID나 현재 q-ID가 열린 thread 하나만 가리키면 자동 연결합니다. 없는 카드·답한 카드·끝난 thread·옛 q-ID·다른 프로젝트를 가리키는 평문 요청은 새 카드로 만들지 않습니다. 별개 질문은 접미사를 빼고 `## Questions`로 씁니다. 구판에서 받은 평문 요청과 답 기록은 계속 읽고 처리할 수 있습니다.

사람 전용 행동은 질문에 행동과 까닭을 쓰고 `- A 완료했다`·`- B 보류한다`로 확인합니다. 전체 완료 알림은 `--notice --topic task-complete`, 보고서 알림은 `--notice --topic report`를 쓰며 답할 것에 올리지 않습니다. 질문·자료의 전체 형식은 `aaa guide questions`에서 확인합니다.

thread를 끝내면 해당 보고의 미답 질문과 연결된 확인 요청을 함께 닫습니다. 답을 만들어 넣지 않습니다. 따로 올린 요청과 재개한 뒤 새로 올린 질문은 그대로 남습니다. 이전 판에서 끝낸 작업의 연결 요청도 host가 정리합니다.

## 질문 카드 누락 알림

coordinator의 완료 답에서 기존 표현 검사로 찾은 누락 후보만 확인합니다. host가 검수용 Claude 계정을 골라 그 머신의 격리된 빈 폴더에서 도구 없이 글 전체를 한 번 판정합니다. 기존 카드로 답할 수 있거나 단순 안내이면 알림을 생략합니다. 별도 결정이나 정보가 필요하거나 불확실하면 알립니다. 오래된 카드 번호 경고는 따로 검사합니다.

host.toml에서 기본값을 바꿀 수 있습니다.

```toml
[question_guard]
enabled = true
model = "claude-haiku-5-5"
effort = "low"
```

같은 프로젝트의 같은 본문은 판정을 재사용합니다. 판정은 한 번에 한 건이고 검수 자리나 thread 한도를 쓰지 않습니다. 설정을 끄거나 민감한 값이 감지된 경우, 실행 중 다른 후보가 온 경우, 계정이나 지원하는 agent가 없는 경우에는 원래 규칙대로 알립니다. 실행 제한은 12초이고 계정 선택과 통신을 합쳐 최대 15초를 기다립니다. 시간 초과·실패·형식 오류도 알립니다. 감사 기록의 `question_judged`에는 판정과 짧은 까닭, 경과 시간과 입력·출력 토큰 수가 남습니다. `question_judge_fallback`에는 판정하지 못한 까닭이 남습니다. 이 기록에 답 원문은 넣지 않습니다.

## 사용자를 기다리는 thread

thread는 기다린다고 따로 알리지 않는다. host가 다음 가운데 하나로 정하고, 그동안 thread는 「확인 필요」 묶음과 빨간 점이 된다.

| 까닭(`user_wait`) | 언제 | 끝나는 때 |
| --- | --- | --- |
| `prompt` | 확인창이 30초 넘게 떠 있다 | 답하거나 창이 닫힌다 |
| `question` | 답하지 않은 질문 카드가 있다 | 답하거나 거둔다 |
| `report` | 카드 없이 `[확인 필요]` 같은 표지로 보고했다 | coordinator가 확인하고 그 뒤 thread에 말이 들어가거나 pane이 닫혀 있다 |

thread가 다시 일하는 동안은 기다리는 것으로 보지 않는다. coordinator의 빨간 점은 「답할 것」에 올린 요청이 열려 있을 때다.
대화로만 물으면 host가 모르므로 질문은 보고의 `## Questions`에 쓴다. `aaa report`는 없앤 명령이다. 옛 안내를 받은 thread가 부르면
어떤 인자든 성공으로 끝내고 버린다.

띄워 둔 배경 작업을 기다리며 쉬는 thread는 「작업 중」이다. 배경 작업 없이 쉬는 `[진행 중]` 보고는 바로 「검토 대기」가 되고,
같은 thread의 이런 알림은 5분에 한 번으로 합쳐 마지막 보고를 알린다.

## thread 멈춤 감시와 일시 오류 재개

host ticker는 작업 의도가 남았는데 harness가 idle인 thread를 감시한다. 기본 90초 동안 새 보고·질문·확인창이
없으면 inbox `thread stalled`에 thread와 마지막 화면 최대 6줄의 요약을 한 번 남긴다. 아직 첫 보고가 없는 thread도 감시한다.
상태 목록을 강제로 바꾸지는 않는다.
시작·재시작 뒤 첫 턴 없이 started로 남은 세션도 감시한다. 이은 대화는 앞 `[진행 중]` 보고 때문에 목록에서 검토 대기로
보일 수 있다: 이때도 멈춤으로 보고 「agent started(첫 턴 없음)」로 알린다. 질문·결정·검수·완료 보고와
병합 준비·착지 중이면 알리지 않는다.
같은 thread와 저장소의 열린 착지 창에 대해, 창 발급 뒤 접수한 최신 보고가 착지 성공을 알리면 창을 닫을 때까지
멈춤 알림과 자동 재개를 보류한다. 새 대화 턴으로 후속 작업을 시작하면 다시 감시한다.

다른 thread의 착지를 기다리는 동안에는 `[진행 중]` 보고의 독립 문단 하나에 `대기: t-0001 main 착지`를 쓴다.
같은 프로젝트의 연결된 열린 작업 thread에 저장소와 branch가 있고 대기 관계가 순환하지 않으면 멈춤 알림과 자동 재개를
보류한다. Git 감시가 해당 저장소와 thread의 main push를 기록하거나, 선행 작업이 착지 성공을 보고하거나,
착지 창이 닫혀 열린 창이 없어지면 다시 감시한다. 대기 보고의 원본이나 검증된 사본이 사라지거나,
선행 pane이 닫히거나 연결이 끊겨도 감시 시간을 다시 잰다.
새 입력 수락과 대화 턴도 대기를 끝낸다. 대기를 마쳤으면 보고에서 그 줄을 지운다.

Claude가 `Monitor`로 빌드나 시험을 감시하는 동안에는 배경 작업으로 보고 멈춤 알림을 미룬다. 마지막 감시가 끝나거나
취소돼 배경 대기가 풀리면 멈춤 시간을 다시 잰다.
`host.toml`의 `[projects] thread_stall_secs`로 시간을 바꾸며 0은 감시와 자동 재개를 모두 끈다. 적용은 통상 host 배포·재시작
절차를 따른다. host를 다시 띄우면 대기 시간은 그때부터도 재고, 이미 알린 idle과 최근 재개 예산은 DB에서 잇는다.

마지막 입력창 앞 결과가 Claude의 `API Error`·`Connection lost`, Codex의 `at capacity`·`stream disconnected`·`stream error`·
`Reconnecting`·`error sending request`·`unexpected status`·`Conversation interrupted`이면, 빈 입력창을 다시 확인한 뒤
고정 문장 「이어서 계속하라」를 한 번 보낸다. 화면 본문은 지시로 보내지 않는다. inbox `thread resumed`와 흐름 사건
`thread_stall_resume`에 수락·실패·전달 불명 결과를 남긴다. 실패·불명도 시도로 세며 자동으로 다시 보내지 않는다.
한 thread에서 최근 10분간 최대 3회 시도한다. 그다음 멈춤은 알림만 내며, 같은 idle은 시간이 지나도 다시 보내지 않는다.
다음 실제 턴이 끝나 새 멈춤이 생겼을 때 10분 밖의 시도만 예산에서 빠진다.

사용량·rate limit·인증 거부·`panicked`는 알림만 낸다. 작업 중 표시, 잘린 Codex 추론 제목, 배경 셸·subagent 대기,
사용자 응답 대기, 검수·결정·완료 보고, 병합 준비 보고, 보류·끝난 thread는 자동 재개하지 않는다. 확인창은 기존
`blocked on a prompt` 경로를 따른다. 예전 오류 뒤 새 응답·사용자 입력이 있으면 그 오류를 재개 근거로 쓰지 않는다.
입력창에 초안이 있거나 화면을 확인할 수 없으면 글을 치지 않는다. 모르는 화면의 오류는 자동 복구보다 알림·보류를 택한다.
