# 사용자 영상 올리기 측정·검증(t-3539)

웹의 네 자리(대화, 터미널, 질문의 답 칸, 할 일)에서 영상을 올려 agent까지 보내고 그 자리에서 재생한다. 쓰는 법은 [usage.md](usage.md)의 「영상 올리기」에 있다.

## 길

`POST /api/v1/videos` → `PUT /api/v1/videos/<ID>?offset=<받은 위치>`(1 MiB 조각) → `POST …/finish` → agent의 기존 첨부 조각(512 KiB).
host는 조각 하나만 메모리에 두고 상태 폴더 `video-uploads/<ID>`에 쓴다. 위치가 다르면 쓰지 않고 받은 위치를 답한다. 다시 시도하는 간격은
herdr-projects `web/src/uploads.ts`(MIT)를 따른다.

옛 agent는 `attach_video.v1` 기능이 없다. host는 그 머신으로 영상을 보내기 전에 거절하고, 영상이 달린 할 일은 thread 기록을 만들기 전에 거절한다.

## 시험

| 무엇 | 실행 |
|---|---|
| 이어 올리기 위치, 한도, 다른 기기, 취소, 버려진 올리기, 보관 정리(기간·링크·다른 이름·할 일) | `cargo test -p aaa-host --lib video_upload` |
| 백업에서 영상 빼기 | `cargo test -p aaa-host --lib file_backup` |
| agent의 이름·영상 한도 | `cargo test -p aaa-agent --lib attach::` |
| 형식 판별 | `cargo test -p aaa-common --lib util` |
| 고르기, 이어 올리기, 다시 하기, 취소, 초안 경로 | `cd web && node --test test/videoUpload.test.mjs` |
| 휴대폰 WebKit·데스크톱의 네 자리, 끊김, 취소, 재생, thread 작업 폴더 | `node web/e2e/web.e2e.mjs --spec 163-user-video` |

웹 E2E는 `serviceWorkers: "block"`으로 조각을 가로챈다. service worker를 거친 요청은 `page.route`가 잡지 못한다.
`AAA_VIDEO_FIXTURE=<파일>`로 다른 영상을 줄 수 있다. 시험용 Chromium은 HEVC를 풀지 못하므로 HEVC MOV를 주면 할 일 단계에서 첫 장면을 기다리다 실패한다.

## 휴대폰에서 오는 크기

iOS 27 시뮬레이터(iPhone 18 Pro)의 Safari에서 사진 보관함의 영상을 골라 host에 도착한 파일을 쟀다. 영상은 시험 무늬라 실제 촬영과 크기가 다를 수 있다.

| 고른 것 | 원본 | 도착한 것 | 1분이면 |
|---|---|---|---|
| 1080p HEVC MOV 6초 | 5.9MB | H.264 MOV 11MB(1080p 그대로) | 약 110MB |
| 4K HEVC MOV 12초 | 33MB | H.264 MOV 36MB(4K 그대로) | 약 180MB |

Safari가 스스로 H.264로 바꿔 올리므로 서버에 변환 프로그램이 필요 없다. 원본 1분은 1080p 30fps HEVC 약 60MB, 4K 30fps 약 170MB로 알려져 있다([Gadget Hacks](https://ios.gadgethacks.com/how-to/enable-4k-video-recording-your-iphone-0164933)).

## host 메모리와 CPU

최적화하지 않은 시험 빌드로 쟀다. 배포 빌드의 CPU는 이보다 적을 것으로 보지만 재지 않았다. 「다른 요청」은 올리는 동안 20ms마다 보낸 상태 조회다.

| 일 | 걸린 시간 | host 메모리(최고) | host CPU | agent 메모리(최고) | 다른 요청 p95 |
|---|---|---|---|---|---|
| 쉼 | 2.0초 | 64MB | 0.05초 | 36MB | 4.5ms |
| 44MB를 agent로 | 1.4초 | 72MB | 1.2초 | 39MB | 1.5ms |
| 44MB 3개 함께 | 1.5초 | 87MB | 3.8초 | 41MB | 1.4ms |
| 166MB를 agent로 | 5.4초 | 87MB | 4.6초 | 41MB | 1.4ms |
| 166MB 3개 함께 | 5.6초 | 87MB | 9.8초 | 42MB | 1.4ms |

## 끊김과 섞임

- 조각이 끊기면 「연결 대기」 뒤 받은 곳부터 잇는다. 처음부터 다시 보내지 않는 것을 요청 위치로 확인했다.
- 느린 망(초당 2MB)에서 5%일 때 홈 화면으로 나갔다가 14초 뒤 돌아왔다. 79%였고 끝까지 올라갔다. 시뮬레이터라 실제 기기처럼 앱이 잠들었는지는 모른다.
- 취소하면 host의 임시 파일이 지워진다.
- 옛 agent(0.1.12)에는 까닭을 말하고 영상을 거절한다. 그림은 그대로 된다. 영상이 달린 할 일의 시작도 거절하며 thread 기록을 남기지 않는다.
- 새 agent와 옛 host는 돌려 보지 않았다.

## 재생

| 브라우저 | MP4(H.264) | MOV(HEVC) |
|---|---|---|
| 맥 Google Chrome 159(창 없이) | 재생 | 재생 |
| iOS 27 Safari(시뮬레이터) | 확인하지 않음 | 올릴 때 H.264로 바뀌어 재생 |
| Playwright WebKit | 재생 | 재생 |
| 시험용 Chromium 156 | 재생 | 못 함: 이름, 크기, 내려받기를 보인다 |

## Windows로 전달

맥의 실험실 host에 실제 Windows 11의 agent를 TLS로 붙이고, 웹의 터미널 화면과 영상이 달린 할 일의 thread 시작으로 보냈다.
agent는 작업 전용 폴더에서 서비스 등록 없이 띄웠다. 서비스·예약 작업·Run 키·사용자 PATH·방화벽 규칙은 시험 전후가 같았다.

| 자리 | 파일 | 결과 |
|---|---|---|
| 터미널 | HEVC MOV 5.9MB | Windows 경로가 pane에 들어가고 SHA-256이 같다 |
| 터미널 | MP4 166MB | 20초, SHA-256이 같다 |
| thread 작업 폴더 `attachments/` | HEVC MOV 5.9MB | SHA-256이 같다 |

새 agent와 옛 host(0.1.12)를 섞어도 그림 첨부와 그림이 달린 할 일의 시작은 그대로 된다.
여러 조각짜리 영상이 원격 agent의 작업 폴더로 가고 다시 시작해도 남는 것은 `m13`의 `task_attachments_reach_a_remote_agent`가 지킨다.

## 독립 리뷰에서 고친 것

| 문제 | 고친 뒤 |
|---|---|
| 첨부가 1 GiB를 넘은 thread는 다시 시작하지 못했다 | 이미 있는 같은 이름은 상한에 걸리지 않는다 |
| 옮기다 취소한 조각이 agent 디스크에 하루 남고 합계에서 빠졌다 | 합계에 넣고 10분 뒤 지운다. 다른 이름의 `.part`는 건드리지 않는다 |
| agent와 끊기면 다 받은 영상을 버렸다 | 받은 파일을 두고 옮기기만 다시 한다 |
| 마지막 조각의 시한이 15초였다 | 파일 요청 시한(기본 120초)을 쓴다 |
| 할 일 저장이 올리던 영상을 말없이 버렸다 | 올리는 동안 저장과 시작을 막는다 |
| 터미널이 사라진 뒤 남은 파일이 계속 들어갔다 | 다음 파일부터 멈춘다 |
| 할 일 파서와 다른 눈으로 열린 일을 골랐다 | 파서의 줄 판정을 같이 쓴다 |
| 프로젝트로 옮긴 뒤에야 취소를 봤다 | 이름을 바꾸기 직전에 본다 |
| `uploads/.<ID>.part`가 남을 수 있었다 | 실패하면 바로, host가 꺼졌으면 하루 뒤 지운다 |

## 확인하지 못한 것

- 실제 아이폰에서의 올리기와, 화면이 오래 꺼진 뒤 이어지는지는 확인하지 않았다.
- 터미널이 사라지면 다음 파일부터 멈추는 고침은 소스로만 확인했고 시험이 없다.
