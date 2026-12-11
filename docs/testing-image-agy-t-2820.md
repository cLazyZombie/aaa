# host의 Nano Banana 생성·편집 검증

`aaa`의 m13 시험 `image_agy::host_agy_image_generate_edit_status_and_fetch`는 원격 worker의 실제 CLI에서 그림을 요청한다. 요청을 받은 host에만 모의 agy와 전용 홈을 두고, 입력과 결과는 기존 agent 연결로 전송한다.

- host에 로그인하기 전에는 작업이 대기하고, 같은 ID의 `start`가 로그인 뒤에 시작한다.
- agy 모의 실행기는 실제 aaa의 도구 hook을 호출한다. 다른 도구와 두 번째 생성은 거절되고, 허용된 한 번의 호출에 원본 설명·참고 파일·투명 배경 지시가 전달된다.
- 원격 worker가 첫 그림을 편집에 쓰고, `status`·`list`의 생성기·구독·토큰 합계와 `fetch`로 다시 받은 원본 바이트를 검사한다.
- host 유닛 시험은 생성기 필드가 없는 기존 원장을 Codex로 복원하고, 이름이 같은 Codex 계정을 바꿔도 Gemini 구독과 작업 기록이 유지되는지 검사한다.

구독을 실제로 쓰는 `image_agy::tests::host_subscription_draws_and_edits_a_reference`는 기본 실행에서 제외한다. host 머신의 기존 Google OAuth 로그인과 등록 프로필을 확인한 뒤 같은 후보의 aaa 경로, 결과 폴더, 모델·effort를 지정해 실행한다. 첫 장은 파란 찻잔, 둘째 장은 첫 장을 입력으로 받아 주황색으로 편집한 그림이다.

macOS 실기는 운영 host가 속한 사용자 로그인 세션에서 실행한다. 이 작업의 운영 agent는 등록된 agy로 한도를 읽었고, 같은 머신의 SSH에서 같은 도구로 실행한 `usage`와 `login --status`는 모두 종료 코드 1을 반환했다. host와 agent의 LaunchAgent는 Aqua에 있었고 SSH는 Background였다. 후보는 인증 조회 실패 시 이 세션 종류를 진단에 표시한다. 모의 시험은 host의 사용자 데이터 경로가 agy의 인증 조회와 생성 양쪽에 전달되는지도 확인한다.

운영 host의 Aqua 세션에서 실기 시험이 51.85초 만에 종료 코드 0으로 끝났다. 기존 구독으로 1024 × 1024 JPEG 원본을 생성하고 그 파일을 참고 입력으로 전달해 같은 크기의 JPEG를 얻었다. 두 그림을 비교해 왼쪽 손잡이와 흰 별, 배경과 구도가 유지되고 찻잔 색이 남색에서 주황 갈색으로 바뀌었음을 확인했다. 보고서에 첨부한 두 파일의 SHA-256은 각각 host의 결과 파일과 일치했다.
