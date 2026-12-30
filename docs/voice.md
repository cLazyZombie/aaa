# 음성 API

이 Mac에서 도는 다른 agent(ChatGPT 앱의 로컬 작업, Codex)가 사용자의 말을 coordinator에 전하고 답을 읽는 HTTP API다. 말은 채팅에
쓴 것과 같은 힘을 가진다. 지금 상태·보고서·할 일 같은 자료는 coordinator를 거치지 않고 [바로 조회](#조회)한다. 기본은 꺼짐이다.

## 켜고 끄기

웹 설정 → 음성에서 조작 기기로 켠다. 공개 주소에서는 passkey로 확인한다. host Mac에서 연 화면이면 브라우저가 aaa 밖의 프로세스인지
본다. CLI·coordinator·thread·음성 API로는 켜지 못한다.

- 켜면 토큰을 만들어 host 상태 폴더의 `voice-token`(본인만 읽기)에 둔다. DB에는 해시만 둔다. 화면에는 파일 경로만 보인다.
- 「토큰 다시 만들기」는 앞 토큰을 바로 버린다. 끄면 토큰을 버리고 파일을 지운다. 다시 켜면 새 토큰이다.
- 유효한 토큰 하나로 모든 프로젝트의 coordinator와 이야기한다. 토큰마다 권한을 나누지 않는다.
- 「사용 안내 복사」는 부르는 agent에게 붙여 넣을 글을 복사한다. 토큰 값 대신 파일에서 읽는 명령이 들어 있다.

## 부르는 법

주소는 `http://127.0.0.1:<웹 포트>/api/v1/voice`다. 모든 요청에 `Authorization: Bearer <토큰>`과 `X-AAA-Voice: 1`을 붙인다.

| 요청 | 하는 일 |
| --- | --- |
| `GET /health` | 프로젝트(`conversation_id`)와 coordinator 상태(`idle`·`working`·`question`·`off`·`unknown`). `api`(판, 지금 2)와 `features`(지원하는 기능 이름) |
| `POST /messages` | 말을 전한다. JSON에 `conversation_id`와 `text` 또는 [그림](#그림-보내기) `images`, `Idempotency-Key` 필수. 답은 `request_id`·`duplicate`·`confirmed` |
| `GET /requests/{request_id}` | 상태와 답 |
| `GET /conversations/{id}/messages?after=…` | 대화 글. `next`를 `after`에 넣어 이어 읽는다 |

글은 16 KiB까지이고 줄바꿈·탭 말고는 제어 문자를 받지 않는다. 같은 key로 같은 대화에 같은 글과 그림을 보내면 다시 치지 않고 앞 요청을 돌려준다(200). 새 요청은 202다.
요청 기록은 30일 동안 둔다.

| `state` | 뜻 |
| --- | --- |
| `sent` | 전했다. 대화 기록에는 아직 보이지 않는다 |
| `queued` | coordinator가 바빠 줄에 있다 |
| `working` | 하는 중이다. `answer`가 있으면 중간 답이다 |
| `needs_user` | 사용자의 확인이나 결정을 기다린다 |
| `done` | coordinator가 끝났다고 적었다. `answer`는 답 전체다 |
| `unconfirmed` | 전해졌는지 확인하지 못했다. 다시 보내지 않는다 |
| `unclear` | coordinator가 답을 적지 않았거나 꺼졌거나 바뀌었다. 끝났다고 보지 않는다. `said`는 확인되지 않은 채팅 글이다 |

오류는 `{"error":{"code","message"}}`다.

| HTTP | `code` | 까닭 |
| --- | --- | --- |
| 403 | `voice_off` | 꺼져 있다 |
| 403 | `not_local`·`browser`·`header` | 이 Mac에서 직접 부르지 않았다·브라우저다·정한 머리가 없다 |
| 401 | `unauthorized` | 토큰이 없거나 틀렸거나 버린 것이다 |
| 403 | `aaa_process` | aaa가 띄운 프로세스이거나 부른 프로세스를 가를 수 없다 |
| 409 | `input_busy` | 입력창에 쓰던 글이 있거나 입력창을 읽지 못했다. 보내지 않았다 |
| 409 | `coordinator_question` | coordinator 화면에 확인창이 떠 있다. 보내지 않았다 |
| 400 | `bad_request` | 글·키·JSON이 잘못됐거나, 그림이 1~8장이 아니거나, 모르는 필드가 있다 |
| 400 | `invalid_image`·`duplicate_image` | base64나 그림 형식이 잘못됐거나 같은 그림이 한 요청에 두 번 있다 |
| 409 | `idempotency_conflict` | 같은 key로 대화, 글, 그림 내용 또는 순서를 바꿨다 |
| 413 | `body_too_large`·`images_too_large` | 본문을 끝까지 받지 못했거나, 본문 또는 그림 합계가 상한을 넘었다 |
| 429 | `busy` | 동시에 처리 중인 전송이 4건이다. 이 요청은 받지 않았다 |
| 500 | `image_save_failed` | 그림을 모두 저장하지 못해 대화에 보내지 않았다 |
| 410 | `cursor_expired` | `after` 자리가 대화에 없다. `after` 없이 다시 읽는다 |
| 503 | `coordinator_off`·`coordinator_unreadable` | coordinator가 꺼졌거나 대화를 읽지 못했다 |

## 그림 보내기

먼저 `GET /health`의 `features`에 `message_images`가 있는지 확인한다. 구판은 모르는 필드를 무시해 글만 보낼 수 있다.
`POST /messages` 한 번에 `images`로 **표준 base64 문자열 배열**을 보낸다. 그림만 보내면 `text`를 생략해도 된다.
글만 보낼 때는 `images`를 생략한다. 같은 그림을 한 요청에 두 번 넣지 않는다.

- PNG·JPEG·GIF·WebP 1~8장, 원본 합계 16 MiB까지다. 글은 16 KiB, JSON 전체는 글만 있으면 64 KiB, 그림이 있으면 22,435,160바이트까지다.
- 클라이언트가 지정한 원본만 읽는다. 보고서 그림도 통화에서 지정한 원본을 받아 같은 방식으로 보낸다. 서버는 파일명, 경로, URL, 첨부 ID, data URL을 받지 않는다.
  웹이 첨부로 여는 `@경로.png` 같은 표시는 글에 직접 넣을 수 없다. 그림의 서명과 주요 블록·길이를 검사한다.
  픽셀 전체를 풀어 보지는 않으므로 일부 손상은 그림을 열 때에만 드러날 수 있다.

예를 들어 웹 설정에서 복사한 주소를 `api`, 토큰 파일 경로를 `token_file`에 두고, 새 메시지마다 `key`를 한 번 만든다.
아래 명령에서 프로젝트 이름, 말, 그림 파일 두 개를 바꾼다. 그림만 전하려면 두 번째 인자로 빈 문자열을 준다.

```sh
key=$(uuidgen)
python3 -c '
import base64, json, pathlib, sys
images = [base64.b64encode(pathlib.Path(p).read_bytes()).decode() for p in sys.argv[3:]]
print(json.dumps(dict(conversation_id=sys.argv[1], text=sys.argv[2], images=images)))
' demo '두 시안을 비교해 줘' 'a.png' 'b.jpg' | curl -sS --data-binary @- \
  -H "Authorization: Bearer $(cat "$token_file")" -H 'X-AAA-Voice: 1' \
  -H "Idempotency-Key: $key" -H 'Content-Type: application/json' "$api/messages"
```

- 202는 새 요청, 200과 `duplicate: true`는 앞 요청이다. 응답을 놓치면 같은 키와 같은 내용으로 다시 보낸다.
  `confirmed: true`는 입력 수락을 확인했다는 뜻이다. `false`면 새 키로 보내지 말고 `GET /requests/{request_id}`에서 확인한다.
- 한 장이라도 검사에 실패하면 저장도 전송도 하지 않는다. 묶음을 저장하다가 실패하면 이번에 만든 파일만 거둔다.
  모두 저장한 뒤 입력이 거절되거나 전달이 불확실하면 웹의 다른 첨부와 공유하는 원본은 남긴다. 입력 전 거절은 같은 키로 다시 보낼 수 있다.
  같은 바이트는 프로젝트마다 한 파일을 재사용한다. 웹 그림처럼 자동 만료하지 않는다. 30일은 요청 기록의 보존 기간이다.
- coordinator는 대화에서 `@uploads/파일명`으로 그림을 연다. 다른 머신의 작업에 넘길 때는 기존대로 해당 할 일 메모에
  `![그림](uploads/파일명)`을 넣고 `--from-task`로 시작한다. thread는 작업 폴더의 `attachments/`에서 사본을 읽는다.

## 조회

모두 `GET`이다. 문은 위와 같다(이 Mac에서 직접, 토큰, aaa가 띄운 프로세스 거절). 바꾸는 일은 이 주소에 없다. 말로 coordinator에 전한다.

조회는 자료를 바꾸지 않는다. 읽어도 보고서의 「안 봄」, 알림의 「봤다」, 되읽기의 「들은 확인」이 그대로다. host가 남기는 것은 셋이다.

- 감사 기록 한 줄(`voice_read`, 주소만). 찾은 낱말 같은 인자는 적지 않는다. 바뀐 것이 없던 `/changes`는 적지 않는다.
- 찾기 색인. `/search`가 웹의 기록 찾기와 같은 색인을 새로 맞춘다.
- 아직 번호가 없던 질문·할 일·자동화의 첫 번호. 웹이나 CLI로 처음 읽을 때 붙는 번호와 같다.

| 주소 (`/projects/{p}`는 `P`로 줄였다) | 주는 것 | 인자 |
| --- | --- | --- |
| `/overview` | 프로젝트마다 coordinator 상태, thread 수와 목록(확인 필요·검토 대기·작업 중), 안 본 보고, 열린 질문, 할 일 수. `trouble`은 지금 이상한 것 | `project` |
| `/changes` | [새 소식](#새-소식) | `after`·`since_ms`·`important=1`·`limit` |
| `P/reports` | 보고 목록 | `view=to_user`(기본)·`unseen`·`all`, `thread`, `since_ms` |
| `P/reports/{r-…·t-…·이름}` | 보고 하나: `say`, 절 목록, 첨부 목록, 판, 답할 질문 수 | |
| `P/reports/{…}/text` | 보고 글(Markdown). 웹 화면으로만 낸 보고는 [읽을 글](#웹-보고의-글)을 뽑는다 | `section`(절 번호) |
| `P/reports/{r-…·이름}/files/{경로}` | 첨부 원본. Range를 받는다 | `as=text`면 글을 나눠 준다(4 MiB, HTML은 32 MiB까지). `section`도 된다 |
| `P/uploads/{이름}` | 할 일·질문에 붙인 파일 | `as=text` |
| `P/threads` | 끝나지 않은 thread. 끝난 것은 `group=resolved` | `group`·`q` |
| `P/threads/{t-…}` | 목표, 정한 것, 한 것, 단계, 지금 하는 일, 다음 할 일(`next_steps`), 오류, branch | |
| `P/threads/{t-…}/messages` | [진행 중인 thread의 대화](#진행-중인-thread의-대화) | `source=host`(기본)·`harness`, `after`·`limit` |
| `P/tasks` | 할 일과 예약. `start`는 `manual`·`reserved`, `order`는 기다리는 차례, `reason`은 멈춘 까닭 | `start`·`state`·`list`·`q` |
| `P/tasks/{d-…}`, `P/tasks/{d-…}/log` | 메모와 첨부, 고친 기록 | |
| `P/tasks/archive` | 끝난 할 일 | `q`·`since_ms` |
| `/machines` | 머신 상태, thread 자리(`limit`이 null이면 제한 없음), 점유, 자동 배정이 되는지와 막힌 까닭 | `project`·`workspace` |
| `P/models` | 고를 수 있는 모델과 머신, 제공자별 남은 사용량(저장해 둔 값) | `machine` |
| `P/questions`, `P/questions/{q-…}` | 답할 질문. `kind`는 `report`·`request`·`prompt`(화면의 확인창) | `state=answered` |
| `P/search`, `P/search/{key}` | 지난 보고·질문·할 일 찾기와 원문 | `q`·`kind` |
| `P/landings` | 열린 착지 창, 병합 준비된 thread, 최근 닫힌 창 | |
| `P/ci` | 켜 둔 CI 감시 자동화가 본 branch마다의 상태와 최근 실행 | |
| `P/automations`, `P/automations/{이름}/runs` | 자동화와 실행 기록 | |
| `P/inbox`, `P/inbox/{i-…}` | coordinator 알림함과 원문 | `all=1`이면 끝난 것도 |
| `/deploys` | 배포와 재시작 | `project` |

- 목록은 `limit`(기본 20, 최대 50)개까지, 긴 글은 16 KiB씩 준다. `next`가 있으면 같은 주소에 `after=<next>`를 붙여 이어 읽는다.
  읽는 동안 글이 바뀌었거나 그 자리의 항목이 없어졌으면 410 `cursor_expired`다. 처음부터 다시 읽는다.
- 답에는 `revision`과 `ETag`가 있다. `If-None-Match`로 다시 물으면 바뀌지 않았을 때 304다(`/changes`와 첨부 원본은 없다).
- `say`는 소리로 읽을 짧은 글이다.
- 모르는 인자는 400이다. 그 밖의 오류는 404 `not_found`, 409 `ambiguous`·`not_copied`(첨부의 사본이 host에 없다), 416 `bad_range`,
  503 `unavailable`(머신이 끊겼거나 파일을 읽지 못했다)이다.

### 진행 중인 thread의 대화

`/health`의 `features`에 `thread_messages`가 있으면 다음처럼 읽는다. 아래 주소 앞에 `/api/v1/voice`를 붙인다.

```http
GET /projects/demo/threads/t-0031/messages?limit=10
GET /projects/demo/threads/t-0031/messages?source=harness&limit=10
```

해당 프로젝트의 끝나지 않은 작업 thread만 읽는다. 다른 프로젝트에서 같은 번호를 찾아 주지 않는다.
coordinator 자체, 기획 대화, 끝난 thread는 404다. pane 번호·파일 경로·명령은 인자로 받지 않는다.
조회해도 메시지 수락, 알림 읽음, 보고 확인은 그대로다. 이 주소는 대화를 새로 저장하지 않는다.

| 출처 | 읽는 범위 | 발화자 |
| --- | --- | --- |
| `host` (기본) | host에 남은 thread 입력과 해당 thread가 coordinator에게 보낸 post. 머신이 끊겨도 읽을 수 있다. | `coordinator`는 출처가 기록된 지시, `agent`는 답신, `input`은 보낸 이를 단정할 수 없는 입력 |
| `harness` | 현재 실행의 Claude·Codex 대화 파일에 남은 입력과 답. 도구 호출·결과, 생각, 시스템 알림, 하위 agent 글, 아직 흡수되지 않은 입력은 제외한다. | `agent`는 답, `input`은 입력. 기록만으로 사용자와 coordinator를 구분할 수 없다. |

- 두 출처에 같은 말이 있을 수 있다. 지시와 답신은 기본 조회에서, 실제 대화에 남은 설명은 `source=harness`에서 찾는다.
  `coverage`는 각각 `retained_host_records`, `current_session_only`다. 보존 전의 말이나 이전 세션의 글까지 모두 남았다는 뜻은 아니다.
- `items`는 최신 글부터다. 각 글은 `id`, `speaker`, `at_ms`(Unix 밀리초), `text`를 준다. host는 post 제목 `title`과 전달 상태 `state`도 준다.
  `accepted`는 수락됐고 `unknown`은 수락을 확인하지 못했다. 대기·보류·철회된 입력을 전달 완료로 읽지 않는다.
- `next`가 있으면 같은 주소에 `after=<next>`를 붙여 이전 글을 읽는다. 출처는 커서에 들어 있다. 다른 프로젝트·thread·출처의 커서는 400이다.
  대화 파일이 바뀌어 이어 읽을 수 없으면 410이다. `limit`은 글 개수의 상한이다. 한 글은 가린 뒤 통째로 주므로 긴 글 한 개가 16 KiB를 넘을 수 있다.
  본문이 큰 쪽은 개수보다 일찍 끝난다. `items`가 비어도 `next`가 있으면 이어 읽을 수 있다.
- `gaps`에는 확인 가능한 누락을 표시한다. 본문이 정리된 post는 `not_retained`와 글 ID·시각을 남기고 `text`는 null이다.
  보존된 글이 없으면 `no_retained_messages`, 읽지 못한 줄이나 작성 중인 끝줄은 `incomplete_record`, 시각이 없으면 `unknown_time`이다.
  전송 상한을 넘는 글은 `too_large`로 표시하고 본문을 생략한다.
- 현재 실행이 없거나 일치하지 않으면 `no_current_session`·`session_mismatch`, 머신 연결이 끊기면 `offline`, agy 등 미지원 harness나 구판 agent면
  `unsupported_harness`·`unsupported_agent`, 기록이 없거나 읽을 수 없으면 `no_record`·`unavailable`이다. 이때도 기본 조회에서 host 기록을 볼 수 있다.

### 웹 보고의 글

많은 보고는 내용이 `index.html`에만 있다. 이런 보고도 글 보고처럼 읽는다. `say`·`sections`·`/text`에 본문이 나오고 `text_from`이 어느
첨부에서 뽑았는지 말한다(글 보고면 null). 태그·스타일·스크립트·차례(`nav`)·단추는 빼고 제목은 `##`, 목록은 `-`, 표는 `| 칸 | 칸 |`,
그림은 설명(`alt`)만 `[그림: …]`으로 남긴다. HTML 첨부의 `as=text`도 같다. 원본은 `files`로 받는다.

- 스크립트가 그리는 표와 그래프, 다른 HTML에 있는 내용은 나오지 않는다.
- `index.html`이 없으면 하나뿐인 HTML이나 Markdown 첨부를 읽는다. 여럿이면 `/text`는 404이고 첨부를 골라 읽는다.

### 가리는 것

답은 음성 비서를 거쳐 밖의 서비스로 간다. 모든 글에서 등록한 비밀값, 이메일, 홈 폴더 경로(`~`로 줄인다), 「계정 work」처럼 계정이라는 말에 이어진 별칭을 가린다. 계정 이름,
웹·CLI 기기 이름, 명령 인자, 내부 번호는 칸 자체가 없다. **첨부 원본은 가리지 않는다.** `as=text`로 받은 글은 가린다.

머신 이름, Tailnet 주소, 프로젝트 이름, 다른 말 속에 홀로 적힌 계정 별칭(`work` 같은 흔한 낱말일 수 있다), 저장소의 홈 아래 경로, 보고서에 사람이 적은 이름·전화번호 같은 것은 가리지 않는다.

### 새 소식

통화 중에 2분마다 부른다. 답의 `next`를 다음 부름의 `after`에 넣는다. `next` 하나로 모든 프로젝트의 소식을 받는다.

- 바뀐 것이 없으면 `{"changed":false,"next":"…"}`다. `next`는 이때도 새 값으로 바꾼다.
- 답의 `important`는 이번에 준 중요한 소식의 수다.
- 소식은 `at_ms`·`projects`·`kind`·`important`·`why`(중요한 까닭)·`text`·`read`(더 읽을 주소)다. 머신·계정의 일이 프로젝트마다
  남은 것은 한 줄로 묶는다. `important=1`이면 중요한 것만 준다.
- 한 번에 다 담지 못하면 `more`가 true다. 바로 이어 부른다.
- 처음이거나, `after`가 7일보다 오래됐거나, 읽을 수 없는 값이면 `reset`이 true다. 소식 대신 `now`에 `/overview`와 같은 지금 상태를
  준다. 자리를 잃었어도 앞 통화의 시각을 알면 `since_ms`로 그 뒤의 소식부터 받는다(7일까지).

중요한 소식: 사용자에게 묻는 것과 사람이 할 일, 새 보고와 맡긴 일의 완료, thread의 멈춤·오류·다시 움직임, main 착지, CI 실패와 회복,
머신·계정의 이상과 회복, 자동화 승인 대기, 배포 결과. 중요하지 않은 소식: thread의 시작·쉼·끝, thread끼리의 post, CI 통과, main 아닌
branch의 push.

소식에 없는 것이다. 물으면 그 조회로 본다.

- 할 일 글을 고친 것, 예약 순서, 머신 자리 수, 모델과 설정 변경, 자동화의 켜고 끔.
- CI와 push는 그것을 감시하는 자동화가 켜져 있을 때만 있다.
- 머신 이상은 그 머신에 끝나지 않은 thread가 있을 때만 남는다. 나머지는 `/overview`의 `trouble`과 `/machines`에 있다.
- 착지 창이 닫힌 소식은 「착지 창이 닫혔다. 결과는 보고에 있다」까지만 말한다. main에 들어갔다는 소식은 main에 커밋이 올라온 것을
  감시 자동화가 봤을 때, 아니면 thread를 끝내며 확인했을 때 온다. 그 소식이 있으면 창이 닫힌 소식은 중요하지 않다.
- 착지와 coordinator 확인창의 소식은 5초 늦게 나온다.

## coordinator가 하는 일

말은 `[음성 v-…] 글`로 입력창에 들어간다. coordinator는 요청마다 `aaa voice reply <요청> --state done|working|needs-user`로 답을 적는다.
병합·배포·삭제·끝내기·force push·설정 변경은 한 문장으로 되읽고(`needs-user`), 다음 말에서 맞다는 답을 들은 뒤에 한다. 자동화 승인·
safety·profile은 음성으로 하지 않는다. 자세한 규칙은 `aaa guide voice`에 있다.

- 되읽은 글을 `GET /requests/…`로 읽어 간 뒤의 첫 말에 host가 `[음성 v-2 · 들은 확인 v-1]`을 붙인다. coordinator는 이 표시가 있을 때만
  「맞다」를 확인으로 본다. 되읽기 전에 보낸 「응」은 확인이 되지 않고, 한 번 쓴 표시는 다시 읽어도 되살아나지 않는다.
  읽어 간 되읽기가 둘 이상이면 어느 것이 맞다는 말인지 몰라 표시를 붙이지 않는다. coordinator가 하나씩 다시 묻는다.
- 음성 답을 적은 적이 없는 coordinator에는 표시에 「먼저 `aaa guide voice`」를 붙인다. 기능이 생기기 전에 띄운 세션도 규칙을 읽는다.
- host가 coordinator로 연 pane에만 말을 치고, 그 pane의 답만 받는다. 같은 폴더에서 사람이 따로 켠 agent는 꺼진 것으로 본다.

되읽기는 coordinator 모델이 따르는 안내다. host가 병합이나 배포를 막지는 않는다.

## 막는 것과 막지 못하는 것

막는다.

- Tailnet·프록시를 거친 요청: 상대 주소, 정확한 Host, 전달 머리로 본다.
- 웹 페이지: Origin·`Sec-Fetch-*`·Cookie가 있거나 `X-AAA-Voice`가 없으면 거절한다. 바꿔 친 이름은 Host에서 걸린다.
- aaa의 pane·자동화와 그 자손: 연결한 프로세스를 찾아 조상과 작업 묶음(macOS coalition, Linux cgroup)을 본다. host와 agent를 서비스로
  따로 띄웠으면 부모를 끊고 새 세션으로 달아난 프로세스도 거절한다. 이 부팅에서 본 묶음은 agent를 갱신한 뒤에도 기억한다.

같은 OS 사용자로 돌기 때문에 다음은 막지 못한다.

- thread가 aaa 밖의 프로그램에게 대신 부르게 하는 것: `open`·`osascript`·`launchctl`, 이미 떠 있는 tmux 서버, `ssh localhost`, 다른 agent 앱과 그 프록시.
- 사람이 승인한 자동화 명령은 원래 조작 기기의 짝짓기 코드를 만들 수 있다. 이 Mac의 주소로 직접 음성을 켜는 것은 막지만, 스스로 짝지은
  기기로 공개 주소의 요청을 보내거나 흉내 내고 passkey까지 등록하면 켤 수 있다. 공개 주소에서는 연결한 프로세스가 보일 때만 거른다.
- 이 기능이 처음 도는 host보다 먼저 떼어 낸 프로세스. 그것이 속한 옛 agent의 묶음에 도는 pane이 하나도 남지 않았으면 묶음을 알 수 없다.
  재부팅하면 사라진다.
- thread가 host DB나 토큰 해시를 직접 고치는 것.
- 부르는 agent가 되읽은 글을 사용자에게 읽지 않고 스스로 「맞다」를 보내는 것.
- host와 agent를 한 터미널에서 띄운 개발 실행은 작업 묶음이 같아 조상과 세션만으로 가른다. 터미널을 새로 만들어 달아나면 놓친다.

말을 붙여넣고 Enter를 누르는 사이에 사람이 입력창에 글자를 치면 Enter를 보내지 않는다. 글은 입력창에 남고 상태는 `unconfirmed`다.

Linux에서는 앱이 새 세션으로 띄운 명령을 떼어 낸 프로세스와 가르지 못해 거절할 수 있다. 실행 중인 pane 하나라도 프로세스 번호를 모르거나
agent가 막 다시 연결된 때에는 모든 요청을 `aaa_process`로 거절한다. 까닭은 `message`와 감사 기록(`voice_refused`)에 있다.

Windows host는 부른 프로세스를 찾는 길이 없어 모든 요청을 거절한다.
