# host 계정으로 이미지 생성·편집

어느 harness의 worker thread나 프로젝트 coordinator에서도 `aaa image`를 쓴다.
host 머신에서 기존 Codex 구독 또는 Gemini 개인 구독으로 생성하고 결과 파일을 요청한 머신에 받는다. 생성기는 프로젝트에서 허용한 프로필로 고른다.
로컬·원격 agent와 host 모두 `imagegen.v1`이 필요하다. 일반 thread의 Front 조작 권한은 그대로다.

## 준비와 실행

Codex를 쓸 때는 사람이 기존 [계정 관리](accounts.md)로 host의 Codex 기본 계정을 지정하거나 프로젝트의 공통 풀 참여를 켠다.
이 명령은 로그인·기본 계정·풀·profile·시스템 설정을 바꾸지 않는다.
host 생성 도구의 `--version` 결과는 로그와 이미지 작업의 시작 기록에 남긴다.
판이나 조회 실패로 인증 전달·생성을 막거나 경고하지 않는다.

`--profile`에는 host에서 허용한, 모델을 명시한 Codex 또는 agy 프로필 이름을 준다.
예시의 `codex-image`는 그런 profile의 자리표시다. helper는 그 profile의 모델·effort만 사용하며,
프로필에 덧붙인 argv·환경·custom command는 실행하지 않는다. profile 변경 뒤 초안 시작은 거부한다.

thread 안에서 설명을 파일에 쓰고 실행한다:

```sh
aaa image generate --profile codex-image --prompt-file prompt.txt \
  --output-dir .aaa/demo-t-0001/library

# 참고 이미지가 있으면 생성/편집 의도와 각 참고의 역할을 prompt.txt에 쓴다.
aaa image generate --profile codex-image --prompt-file edit.txt \
  --image reference.png --image style.png --transparent \
  --account work-codex --output-dir .aaa/demo-t-0001/library
```

설명은 32KB, 참고는 PNG·JPEG·WebP 5개/합계 50MiB까지다. 한 요청은 이미지 하나를 만들도록 지시한다.
투명 배경은 내장 도구에 alpha를 요청하는 지시이며 결과의 시각적 품질·정확한 크기까지 보장하지 않는다.
결과 파일 이름은 `<작업 ID>-<번호>.<형식>`이다. 길이·SHA-256을 확인한 뒤 저장한다.
같은 파일이면 재사용하고 다른 기존 파일·symlink를 덮어쓰지 않는다. 설명·인증은 명령 인자에 넣지 않는다.

## Nano Banana 생성·편집

host 머신의 [Gemini 등록과 로그인](usage.md#gemini-worker)을 사용한다. `--profile`에 기존 agy 프로필 이름을 주면 host의 공식 Antigravity CLI가 내장 이미지 도구를 실행한다. 예시의 `gemini-draw`는 등록한 프로필 이름으로 바꾼다.

```sh
aaa image generate --profile gemini-draw --prompt-file draw.txt --output-dir library
aaa image generate --profile gemini-draw --prompt-file edit.txt --image library/reference.png --output-dir library
```

선택한 프로필의 모델·effort는 agy 대화 모델에 적용된다. 그림은 그 대화의 `generate_image` 도구가 만들며, 이미지 모델 버전은 Google이 제공한다. [Google의 Nano Banana 3 제공 안내](https://antigravity.google/blog/nano-banana-3/)

- 등록된 구독 별칭은 `--account`로 지정할 수 있다. host가 그 머신에 등록한 Google OAuth 계정과 현재 로그인을 대조한다. 실제 생성은 host에서만 진행한다.
- host에서 등록 구독의 인증을 확인할 수 없으면 작업은 `waiting`이다. macOS의 운영 host와 agent는 같은 사용자의 Aqua 세션에서 agy를 실행한다. SSH의 Background 세션에서는 같은 홈에서도 Keychain 조회 결과가 다를 수 있다. 웹 설정의 계정 → Gemini에서 **host 머신 행**의 상태를 확인하고, 운영 세션에서 구독이 확인되면 같은 ID로 `aaa image start`한다.
- 결과를 가져오거나 보고서에 붙이는 방법은 두 생성기가 같다. 받은 파일을 thread의 library 안에 두고 `![편집 결과](library/파일이름.png)`처럼 첨부한다.
- JSON 작업 상태의 `engine`은 `agy` 또는 `codex`이다. Gemini 사용량은 등록한 Gemini 구독에서 관측하고 토큰 합계는 agy가 알려 준 값만 기록한다. Codex 계정 예약과 이름 변경은 Codex 작업에 적용된다.

## Codex 계정과 사용량

- 풀 참여 프로젝트는 현재 허용한 Codex 계정·profile 모델·인증 세대·공유 그룹과 최신 창을 검사한다.
  `--account`는 그 풀의 특정 계정으로 후보를 좁힌다. 공유 별칭의 관측은 계속 제약에 포함한다.
- 풀 미참여 프로젝트는 host의 Codex 기본 계정만 사용한다. `--account`도 그 별칭이어야 한다.
  이 경로는 일반 기본 계정 thread와 같이 자동 잔량 선택을 하지 않으며 실제 제공자 한도가 적용된다.
  기본 미지정·인증 오류에 머신 로컬 로그인이나 다른 계정으로 넘어가지 않는다.
- 이미지 한 요청은 기존 small 작업과 같은 5%p를 예약한다. 자동 풀에서는 5시간·주간과 해당 모델의
  각 창에 동일하게 적용하며, 둘로 나눠 쓰지 않는다. 일반 thread·공유 별칭의 미소진 예약을 합쳐
  `각 창 잔량 - 기존 예약 - 안전 여유 10%p - 이번 5%p >= 0`이어야 배정한다.
  미참여 기본 계정 요청도 5%p 원장을 남겨 같은 그룹의 자동 thread 배정에 반영한다.
- 5%p는 기존 small 정책을 재사용한 초기 배정값이며 실측 소비율·제공자 보장·소비 상한이 아니다.
  [공식 이미지 안내](https://learn.chatgpt.com/docs/image-generation)는 비슷한 턴보다 평균 3~5배라고
  설명하지만 구독 창의 %p로 환산할 기준은 주지 않는다. 종전 medium 전체 15%p × 5 = 75%p 추론은 철회했다.
  잔량 51%에서 4~8회 요청에 필요한 예약 상한은 `(51 - 10) / 8 = 5.125%p`이므로 기존 small 5%p를 택했다.
  이 산식은 사용성 조건이다. 실제 소비가 5%p라는 근거로 쓰지 않는다.
- 새 관측이 없는 계정의 첫 실행 규칙도 기존 풀과 공유한다. 이미지와 일반 thread가 각각 첫 실행을 만들지 않는다.
  실행 종료 뒤의 신선한 사용량 관측이 있어야 예약을 걷는다. 결과 불명은 예약을 보존한다.
  생성 전의 확정 실패(인증 파일 쓰기 실패 등)는 예약을 해제한다.
- 내장 이미지 사용량은 기존 계정별 구독 사용량 조회에 포함된다. 작업 상태의 `total_tokens`는 Codex가
  알린 합계일 때만 보이며, 이미지 토큰 비용·남은 %·요금으로 환산하지 않는다.
- host에서 동시에 4건, thread/coordinator 소유자마다 미완료 4건, forget하지 않은 작업 1024건까지다.
  입력·결과 파일을 받았으면 `forget`으로 host 사본을 정리할 수 있다.
  입력은 작업당 합계 50MiB, 결과는 최대 5개·각 50MiB여서 1024건의 입력·결과 파일은 최대 300GiB다.
  DB·중복 방지 영수증·로그·실행 중 임시 파일은 별도이며 전체 디스크 사용량의 상한은 아니다.
  목록은 이미지 파일을 읽지 않고 작업 정보만 읽는다. 목록 사유는 JSON 내용 200바이트까지 요약하고,
  전체 사유는 `status`로 읽는다. forget 영수증도 DB 읽기에는 남지만 작업 한도와 목록에서는 빠진다.

주간 잔량 51%, 5시간·모델 창도 충분하고 다른 예약이 없다고 가정하면 다음과 같다.
아래는 요청 사이에 종료 뒤 새 관측이 한 번도 없어 예약이 모두 남는 경계다.

| 누적 요청 | 남은 이미지 예약 | 다음 medium thread(15%p) | 다음 이미지 |
| --- | --- | --- | --- |
| 1건 | 5%p | 가능: 51−5−10−15=21 | 가능 |
| 4건 | 20%p | 가능: 51−20−10−15=6 | 가능 |
| 8건 | 40%p | 대기: 51−40−10−15=−14 | 9번째 대기 |

medium thread 예약 15%p가 먼저 있으면 이미지 5건까지 배정하고 6번째는 대기한다.
따라서 다른 thread를 항상 방해하지 않는다거나, 주간 51%만으로 8장 실제 생성 성공을 보장하지 않는다.
5시간 잔량 14%면 첫 이미지도 대기한다. 모델 창·공유 별칭·오래된 관측·조회 실패·제공자 실제 한도도 제약이다.

시안 8장은 **한 장씩 다른 ID로 8회** 요청한다. 한 요청에서 8장을 만들도록 요청하지 않는다.
성공만으로 예약이 즉시 없어지지 않으며, 종료 뒤 신선한 사용량 관측으로 실제 잔량에 교체한다.
계정 선택 때 기존 조회 주기·최소 간격·backoff를 따르므로 매 이미지마다 새 관측이 보장되지 않는다.
대기하면 상태의 사유를 확인한 뒤 사용량 갱신 후 같은 ID의 `aaa image start`로 배정만 다시 판정한다.
새 관측에서 실제 잔량이 줄었으면 이후 배정 수는 표보다 적을 수 있다. 실패·불명은 자동 반복하지 않는다.

API key·종량 과금으로 자동 전환하지 않는다. [공식 인증 안내](https://learn.chatgpt.com/docs/auth)의
구독 로그인과 API key 로그인을 구분하고, helper에는 구독 인증만 전달한다.

## 응답 유실·대기·정리

생성 전에 작업 ID를 stderr에 출력한다. `--id <ID>`로 같은 설명·profile·참고 SHA를 다시 보내도
이미 보낸 생성은 반복하지 않는다. 다른 내용을 같은 ID에 보내면 충돌이다.
host 재시작과 같은 thread의 새 pane에서도 원장과 소유권을 유지한다. worker는 다른 thread의 작업을 읽지 못한다.
프로젝트 coordinator는 소속 프로젝트의 목록·상태·결과를 읽고 끝난 파일을 정리할 수 있다.
다른 worker의 입력 전송·생성 시작 권한은 주지 않는다. 원래 thread가 끝난 뒤의 host 파일 정리도 이 경로를 쓴다.

```sh
aaa image list
aaa image status <ID>
aaa image fetch <ID> --output-dir .aaa/demo-t-0001/library
# 사용량·동시 실행 대기만 다시 판정한다. 실패/불명/완료 작업을 재생성하지 않는다.
aaa image start <ID> --output-dir .aaa/demo-t-0001/library
# 초안·대기·완료·확정 실패의 host 입력/출력 파일을 정리한다.
aaa image forget <ID>
```

`waiting`은 계정 배정 대기이며 자동 재시작하지 않는다. `queued`·`running`은 상태 사건을 기다린다.
CLI가 끊겨도 host 작업은 이어진다. `failed`는 확정 실패, `unknown`은 송신 뒤 응답 유실·host 중단 등으로
결과를 모르는 경우다. 둘 다 같은 ID로 재생성하지 않는다. 새 생성은 새 ID를 명시적으로 요청한다.
생성 상한은 10분이며 시한 초과도 불명으로 보존한다. `unknown` 작업은 파일 정리·예약 해제를 자동으로 하지 않는다.

`forget` 뒤에도 중복 방지 영수증과 필요한 사용량 예약은 보존한다. 현재 머신에 이미 받은 파일은 남는다.
helper가 끝나면 자식 종료를 기다린 뒤 인증·임시 홈을 지운다. host 강제 종료 뒤에는 재시작 때
해당 원장 소유의 잔여 인증 파일만 지운다. 남은 결과 파일과 private 임시 홈 전체를 무조건 지우거나
이전 자식을 추측해 종료하지 않는다.

결과 전송은 64 KiB 조각마다 `B64` 타입을 유지해 가린 뒤 JSON으로 만든다. 완성된 JSON을
일반 글 가림에 다시 넣지 않는다. base64 글자가 인증 조각과 우연히 같아도 원시 PNG는 보존하며,
실제 인증 bytes와 상태·오류 글의 가림은 계속 적용한다. CLI 수신 실패에는 작업 ID·출력 번호·원시
offset과 hook JSON/base64 해독의 원인 사슬을 남긴다. 전송 실패 뒤에는 같은 ID의 `fetch`를 쓴다.

이 경로는 `aaa image` 요청을 중계한다. harness가 따로 실행한 로컬 Codex나 기존 내장 도구 호출을 가로채지는 않는다.
