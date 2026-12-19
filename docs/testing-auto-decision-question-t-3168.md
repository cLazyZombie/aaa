## 자동 결정 카드 질문·근거 검증(t-3168, plan §8.570)

- host 유닛 `auto_mode::tests::auto_decision_post_keeps_the_report_copy_and_detail_and_old_posts_refill`: 실제 Host·SQLite에서 coordinator가
  auto-decision post를 보내면 `detail`이 `question.body`로, 그때 thread 보고가 `asks/<post ID>/report.md`로 남고 `files_base`가 그 주소인지 본다.
  결정 뒤 새 보고가 와도 사본은 그대로, 빈 `detail`은 본문 없음, 16KiB를 넘는 `detail`은 거절이다. 옛 꼴 원장(사본·주소 없이 `report_id`만)은 읽을 때
  `threads/r-NNNN.md`에서 사본을 떠 두고 주소를 채우며(두 번 읽어도 같다), 판 원문이 없거나 ID가 경로 밖이면 비워 두고, 원장 원문은 고치지 않는다.
  그 결정을 지우면 사본 폴더도 지운다. post 원장 저장 실패로 번호가 다시 쓰여 이미 원장에 있는 결정 번호로 post가 오면 거절하고 그 결정의 사본은 그대로다.
- 시험이 실제로 보는지: 읽을 때 채우는 호출(`auto_fill_copies`)을 빼면 옛 꼴 결정의 주소 비교에서 `left: None`으로 실패했다(되돌림). 같은 번호 거절을 끄면 기존 사본이 지워져 `NotFound`로 실패했다(되돌림).
- 독립 리뷰 지적으로 고친 것: 사본 뜨기 실패 때 폴더 정리, 읽을 때 채우는 사본은 임시 파일→이름 바꾸기로 쓰고 그사이 결정이 지워졌으면 다시 지운다.
- E2E100 「thread 질문 자동 답…」 단계(Chromium 1280·390, WebKit 390):
  - 옛 웹 보고서(index.html)가 있는 thread에 `[병합 준비됨]` 보고를 낸 뒤 `detail` 있는 착지 꼴 결정을 post한다. 원장의 `report_id`·`question.body`,
    `<files_base>report.md`가 그 보고와 같은지 본다.
  - 원장 DB에서 다른 결정의 `files_base`를 비우고 사본 폴더를 지운 뒤 다시 읽으면 같은 꼴 주소와 같은 보고 사본이 생기는지 본다.
  - thread에 새 보고가 온 뒤 카드(`#ask=a:<id>`)에서 질문 제목, 자세히, 「고른 답」, 그때 보고 첫 줄을 보고, 질문이 근거 보고보다 위에 있는지 잰다.
  - 촬영: `100-auto-decision-landing-{1280,390,390-webkit}`.
- 단계 시간: 「thread 질문 자동 답…」 약 5.7초(16코어 Mac, 단독, t-3114 뒤 약 4.5초). 고정 sleep·재시도·시한 확대는 없다.
