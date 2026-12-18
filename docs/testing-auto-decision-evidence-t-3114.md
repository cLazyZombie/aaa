## 자동 결정 카드의 그때 보고 근거(t-3114, plan §8.569)

- host 유닛 `auto_mode::tests::automatic_review_answer_keeps_the_report_version_and_title_for_the_card`: 실제 Host·SQLite에 Questions 없는
  `[검수 대기]` 보고와 보존 판(`snapshot_report_version`, r-0001)을 두고 기본 검수 카드를 자동 답한다. 원장 원문에 `"report_id":"r-0001"`이
  있는지(답 기록 채우기가 아닌 저장 값), 제목 「글자 시안」, `review`, `asks/auto-<q>/report.md` 사본과 `files_base`를 본다. 답 기록을 지운 뒤에도
  `referenced_versions`가 r-0001을 남기는지 본다.
- host 유닛 `old_ledger_without_report_fields_decodes_and_fills_from_answer_records`: 새 칸이 없는 옛 원장 JSON을 그대로 읽고, 같은 질문 ID의
  「답한 것」 기록에서 r-0007·「옛 제목」을 채우며, 답 기록이 없는 결정은 비워 두고 원장 원문은 고치지 않는지 본다.
- 시험이 실제로 보는지: 자동 답의 `review`를 `false`로 바꾸면 첫 시험이 `assertion failed: d.review`로, `referenced_versions`의 자동 결정 줄을
  빼면 `{}`로 실패했다(되돌림).
- 웹 유닛 `asksModel.test.mjs` `reportHead`: 첫 줄과 첫 단락, CRLF, 빈 줄·절 머리·code 울타리에서 끝남, 첫 단락 없음, 빈 보고.
- E2E100 「thread 질문 자동 답…」 단계(Chromium 1280px·390px):
  - 묶음 일부만 자동 답한 카드에도 그때 판의 「보고서 열기 r-NNNN」과 보고 첫 줄이 보이고 「다른 답으로 다시 정하기」를 열어도 근거가 남는다.
  - 새 thread의 기본 검수 카드를 자동 답한 뒤 원장의 `report_id`·`title`·`review`, `<files_base>report.md` 200, 보고 첫 줄, 「기본 검수 카드」 표지,
    thread 열기 글, 본문 대표 그림의 `naturalWidth > 0`, 「보고서 열기」 iframe의 `h1`, 「그때 보고 보기」 전체 글을 데스크톱·휴대폰에서 본다.
  - 같은 thread에 새 보고가 수집된 뒤에도 카드가 결정할 때의 보고를 보인다.
  - 촬영: `100-auto-decision-review-{1280,390}`·`100-auto-decision-report-open-{1280,390}`.
- 단계 시간: 「thread 질문 자동 답…」 약 4.5초(16코어 Mac, 단독). 고정 sleep·재시도·시한 확대는 없다.
