# 음성 API

이 Mac에서 도는 다른 agent(ChatGPT 앱의 로컬 작업, Codex)가 사용자의 말을 coordinator에 전하고 답을 읽는 HTTP API다. 말은 채팅에
쓴 것과 같은 힘을 가진다. 기본은 꺼짐이다.

## 켜고 끄기

웹 설정 → 음성에서 조작 기기로 켠다. 공개 주소에서는 passkey로 확인한다. CLI·coordinator·thread·음성 API로는 켜지 못한다.

- 켜면 토큰을 만들어 host 상태 폴더의 `voice-token`(본인만 읽기)에 둔다. DB에는 해시만 둔다. 화면에는 파일 경로만 보인다.
- 「토큰 다시 만들기」는 앞 토큰을 바로 버린다. 끄면 토큰을 버리고 파일을 지운다. 다시 켜면 새 토큰이다.
- 유효한 토큰 하나로 모든 프로젝트의 coordinator와 이야기한다. 토큰마다 권한을 나누지 않는다.
- 「사용 안내 복사」는 부르는 agent에게 붙여 넣을 글을 복사한다. 토큰 값 대신 파일에서 읽는 명령이 들어 있다.

## 부르는 법

주소는 `http://127.0.0.1:<웹 포트>/api/v1/voice`다. 모든 요청에 `Authorization: Bearer <토큰>`과 `X-AAA-Voice: 1`을 붙인다.

| 요청 | 하는 일 |
| --- | --- |
| `GET /health` | 프로젝트(`conversation_id`)와 coordinator 상태(`idle`·`working`·`question`·`off`·`unknown`) |
| `POST /messages` | 말을 전한다. JSON `{"conversation_id","text"}`, `Idempotency-Key` 필수. 답은 `request_id`·`duplicate`·`confirmed` |
| `GET /requests/{request_id}` | 상태와 답 |
| `GET /conversations/{id}/messages?after=…` | 대화 글. `next`를 `after`에 넣어 이어 읽는다 |

글은 16 KiB까지이고 줄바꿈·탭 말고는 제어 문자를 받지 않는다. 같은 key와 같은 글은 다시 치지 않고 앞 요청을 돌려준다(200). 새 요청은 202다.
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
| 409 | `idempotency_conflict` | 같은 key로 다른 글을 보냈다 |
| 410 | `cursor_expired` | `after` 자리가 대화에 없다. `after` 없이 다시 읽는다 |
| 503 | `coordinator_off`·`coordinator_unreadable` | coordinator가 꺼졌거나 대화를 읽지 못했다 |

## coordinator가 하는 일

말은 `[음성 v-…] 글`로 입력창에 들어간다. coordinator는 요청마다 `aaa voice reply <요청> --state done|working|needs-user`로 답을 적는다.
병합·배포·삭제·끝내기·force push·설정 변경은 한 문장으로 되읽고, 다음 말에서 맞다는 답을 들은 뒤에 한다. 자동화 승인·safety·profile은
음성으로 하지 않는다. 자세한 규칙은 `aaa guide voice`에 있다. 되읽기는 coordinator 모델이 따르는 안내이고 host가 강제하지 않는다.

## 막는 것과 막지 못하는 것

막는다.

- Tailnet·프록시를 거친 요청: 상대 주소, 정확한 Host, 전달 머리로 본다.
- 웹 페이지: Origin·`Sec-Fetch-*`·Cookie가 있거나 `X-AAA-Voice`가 없으면 거절한다. 바꿔 친 이름은 Host에서 걸린다.
- aaa의 pane·자동화와 그 자손: 연결한 프로세스를 찾아 조상과 작업 묶음(macOS coalition, Linux cgroup)을 본다. 부모를 끊고 새 세션으로
  달아난 프로세스도 거절한다.

같은 OS 사용자로 돌기 때문에 다음은 막지 못한다.

- thread가 aaa 밖의 프로그램에게 대신 부르게 하는 것: `open`·`osascript`·`launchctl`, 이미 떠 있는 tmux 서버, `ssh localhost`, 다른 agent 앱과 그 프록시.
- host와 agent를 한 터미널에서 띄운 개발 실행에서는 작업 묶음이 같아 조상과 세션만으로 가른다.

Windows host는 부른 프로세스를 찾는 길이 없어 모든 요청을 거절한다.
