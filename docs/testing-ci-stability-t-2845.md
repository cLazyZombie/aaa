# Windows 자동 답과 CI 간헐 실패 수리

## 범위

2026-11-21~12-11 UTC의 GitHub Actions 실행 100개 중 ci는 95개다. 82개가 성공하고 13개가 실패했다.
release·설치 입구·release 계약 실행 5개는 성공했다. 최종 실패와 최초 시도 경고를 나눠 봤다.

| 실패한 ci 실행 | 건수 | 근거와 처리 |
| --- | ---: | --- |
| Windows host 스택 고갈 | 4 | [페어링](https://github.com/cLazyZombie/aaa/actions/runs/46117507684), [선택지 순서](https://github.com/cLazyZombie/aaa/actions/runs/47484730493)와 [그다음 실행](https://github.com/cLazyZombie/aaa/actions/runs/47485571272), [자동 결정 삭제](https://github.com/cLazyZombie/aaa/actions/runs/48895792165/job/150373833565). 아래 호출 경계를 분리했다. |
| macOS 작업 디스크 | 1 | [기존 실패](https://github.com/cLazyZombie/aaa/actions/runs/47285968831) 뒤 APFS 공유 볼륨 판정과 실험실 경로를 이미 수정했다. |
| macOS 웹 러너 미배정 | 2 | [첫 실행](https://github.com/cLazyZombie/aaa/actions/runs/46899148775)과 [다음 실행](https://github.com/cLazyZombie/aaa/actions/runs/46904054687)의 웹 job 5개가 step 없이 취소됐다. GitHub의 러너 용량 경고를 확인했다. |
| 현재 지원하지 않는 Intel Mac | 6 | 설치·작업 준비·서비스 로그 등 5건과 산출물 업로드 DNS 오류 1건이다. 현행 CI는 Apple Silicon에서 실행한다. |

## 기본 스택에서 비교

[직전 main](https://github.com/cLazyZombie/aaa/actions/runs/48779683889)과 실패 판을 같은 Windows 11 x86-64, Rust 1.100.0 MSVC, verify 프로필에서 빌드했다.
시험과 Tokio 워커 수는 CI와 같이 각각 2개다. 스택 설정은 바꾸지 않았다.
`auto_mode::tests::forgetting_decisions_clears_every_list_but_never_reopens_an_auto_resend`는
`710af531`에서 통과하고 `5f8c8832`에서 `0xc00000fd`로 종료됐다.

실패 판 실기 첫 예외에서 다음 호출을 확인했다. 삭제 요청을 보내기 전, 시험이 자동 답을 만드는 단계였다.

```text
answer → dispatch → auto_answer → reply_by_id_inner → thread_answer_with_model
→ thread_message_inner → deliver → submit_traced → submit_steps
→ input_event → thread_of_pane → ThreadRec 역직렬화 → 질문 선택지 읽기
```

재귀는 없었다. Windows 디버거의 인접 스택 포인터 차이로 잰 dispatch poll은 1,368,080바이트,
submit_steps는 192,640바이트였다. 모델 변경 뒤 입력 확인이 추가되면서 여러 단계의 상태가 커졌다.
같은 Rust의 macOS arm64에서 측정한 future 저장 크기는 아래와 같다. OS 스택 프레임과는 별개다.

| future | 직전 | 실패 판 |
| --- | ---: | ---: |
| dispatch | 24,704 | 24,848 |
| thread_answer_with_model | 19,024 | 22,056 |
| thread_message_inner | 13,088 | 16,064 |
| submit_steps | 8,272 | 8,640 |

기존 [페어링](testing-pairing-stack-t-2283.md)은 요청 가림·직렬화에서, [선택지 순서](testing-auto-answer-stack-t-2595.md)는 자동 답 진입에서 넘쳤다.
큰 공용 poll이 여러 호출과 겹친다는 공통점이 있다. 이번에는 과거의 heap 분리 뒤에도 입력과 기록 조회까지 들어가면 여유가 소진됐다.

권한 확인·입력 가림·프로젝트와 ID 정규화 뒤 답과 메시지를 직접 처리한다. 나머지 요청의 큰 match는 별도 future로 분리했다.
입력 단계 상태도 `Box::pin`으로 분리했다. 같은 시험에서 입력 기록 시 공용 poll이 217,952바이트로 줄었고 Windows host 유닛 1,015개가 통과했다(기존 제외 4개).
목록·사본 삭제, 권한 거부, 미확인 자동 답 재전송 차단과 기존 페어링·선택지 단언을 유지한다.
큰 future를 분리하는 [Tokio 런타임](https://github.com/tokio-rs/tokio/blob/master/tokio/src/runtime/runtime.rs)과
[타입을 지우는 Tower BoxService](https://github.com/tower-rs/tower/blob/master/tower/src/util/boxed/sync.rs)를 비교했다.
둘 다 MIT다. 기존 host처럼 구체적인 future 타입을 유지했다. 코드나 의존성을 들여오지 않았다.

## 최초 실패 경고

최근 ci 28개의 웹·Windows 경고에서 최초 실패 6개를 찾았다. 기존 CI 재확인 정책과 시한은 바꾸지 않았다.

- [웹 148](https://github.com/cLazyZombie/aaa/actions/runs/48895792165/job/150373833478)은 [두](https://github.com/cLazyZombie/aaa/actions/runs/47716763548) [실행](https://github.com/cLazyZombie/aaa/actions/runs/47489179797)에서도 닫히는 WebSocket 오류가 났다.
  시험의 중계 연결을 없애고 열린 앱 소켓에 사건을 전달한다. 실제 상태 교체만 통제하고 오류 배열·숫자·도형 단언은 유지한다.
- 같은 실행의 웹 123은 Safari에서 첫 질문 B를 누르고 둘째 질문 A에서 손을 뗐다. 시안 이미지 해독을 마친 뒤 실제 클릭한다.
- [웹 109](https://github.com/cLazyZombie/aaa/actions/runs/47719103629)는 복귀 직후 화면 위치가 0이고 버퍼는 3,998번째 줄이었다. 이어서 앞 기록을 요청하고 맨 위 줄을 그렸다.
  끝을 보던 터미널에서만 복귀 직후 두 위치를 맞춘다. 복귀만으로 앞 기록을 요청하지 않는지도 검사한다.
- [Windows 설치](https://github.com/cLazyZombie/aaa/actions/runs/48725148579/job/149780730722)는 여섯 번째 Enter가 관측됐으나 읽기가 반환하지 않았다.
  부모 종료 시험의 설치 방식·여유 공간·로그인 검사·PATH 선택은 동일한 CLI 인자로 준다. 마법사 왕복은 별도 wizard 시험이 맡는다.
  검토와 승인은 여전히 실제 터미널에서 한다. 읽기 진입 표지 뒤 [읽기 직전 신호와 소유 스레드의 I/O 대기](testing-win-stdin-read-entry-t-1734.md)를 매번 확인한다.
  부모 종료와 worker 기록 검사는 유지한다. 운영체제 내부 정체의 원인은 확정하지 못했다.

## 개발 검증

- Windows 실기에서 위 host 시험과 설치 관련 6개(부모 종료, 읽기 상태 2개, 스택 수집 3개)가 통과했다.
- macOS에서 host 유닛 1,046개(기존 제외 3개), 부모 종료와 의존 경계 2개가 통과했다.
  처음에는 다른 단계가 웹 번들을 다시 쓰는 중에 내장 파일 비교 시험이 사라진 파일을 열었다. 번들 생성이 끝난 뒤 고정된 입력으로 확인했다.
- 웹 유닛 730개와 E2E 07·109·123·148·150이 최초 실행에서 통과했다. 포맷과 macOS·Linux·Windows strict Clippy도 통과했다.
- 설치 입구·릴리스 계약은 macOS에서 16개가 통과했다. Windows 전용 1개는 해당 OS에서 실행한다.

## 첫 착지에서 드러난 E2E 150과 142

[17ecc277의 웹 3조](https://github.com/cLazyZombie/aaa/actions/runs/48912617744/job/150431570868)는 성공으로 표시되지만
150의 첫 시도가 실패했다. 구현 모델을 고른 뒤 실제 전환 전에 기존 pane을 작업 중으로 바꿔 답 거절을 검사하는 단계다.
`Working`이 20,004ms 안에 나타나지 않았다. 자동 재확인만 통과해 릴리스를 보류했다.

기존 시험은 부모와 PTY 자식이 같은 mode 파일을 덮어썼다. 자식은 파일 변경 통지를 받으면 즉시 읽고,
내용이 working과 다르면 빈 입력창을 그렸다. 파일을 비운 순간과 새 값을 다 쓴 뒤를 구별하지 못했다.
macOS에서 Node의 작성자와 별도 worker의 감시자가 같은 방식으로 prompt와 working을 번갈아 주고받았다.
원하는 값을 읽은 뒤에만 다음 값을 썼다. 5,000회에서 2번, 별도의 100,000회에서 114번 빈 값이 먼저 보였다.
이 실험에서는 나중에 온 통지로 최종 값도 읽었다. CI에 남은 기록만으로 마지막 통지가 빠졌는지까지 확정할 수는 없다.

- 같은 덮어쓰기와 감시를 쓰던 142의 한도 대기·재개도 함께 고쳤다. 나머지 파일 감시는 누적 로그와 삭제 완료 여부를 확인한다.
- 시작 시 실제 PTY가 brief의 Enter를 처리한 출력을 확인한다. 이후 thread마다 별도 Unix 소켓으로 화면을 지시한다.
  자식은 stdout 쓰기 완료 뒤 응답한다. 실제 입력은 host만 보낸다. 150은 전환한 실행의 기록도 확인한 뒤 수락 시험을 진행한다.
- 기존 E2E 09의 [PTY 출력·입력 분리](../web/e2e/lib/composition-pty.mjs)와
  [Node의 HTTP 요청과 응답](https://github.com/nodejs/node/blob/main/lib/http.js)을 참고했다.
  [libuv의 파일 사건](https://github.com/libuv/libuv/blob/v1.x/docs/src/fs_event.rst)과 달리 지시마다 응답을 받는다.
  Node와 libuv는 MIT다. 별도 패키지를 추가하지 않았다.
- 화면 문자열·host 활동·전환 거절·새 모델의 단 한 번 수락·한도 중 입력 0바이트·재개 뒤 한 번 제출 단언과 기존 시한을 유지했다.
- macOS에서 고정한 실행 파일로 `--spec 142,150 --repeat 10 --workers 2 --retries 0`을 실행했다.
  각 10회, 총 20개 실험실이 100.7초에 첫 시도로 통과했다. 실패와 재확인은 0건이다.
