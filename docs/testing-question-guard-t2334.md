# 열린 카드가 있어도 뜨던 누락 경고

11월 29일 운영 감사의 완료 시각과 경고 행을 coordinator의 최종 답변에 대조했다. 회귀 자료에는 해당 구절과 카드 위치를 남겼다.

| 시각(KST) | 카드 | 경고를 낸 구절 | 수리 뒤 |
| --- | --- | --- | --- |
| 08:32 | q-5217 | 결정 제목 아래 카드 뒤의 선택적 의견 안내 | 경고 없음 |
| 12:47 | q-5240 | 결정 제목 아래 상황 설명 다음에 있는 카드 | 경고 없음 |
| 18:23 | q-5258, q-5259 | 번호 목록 뒤의 「위 링크에서 보고 답해 주세요」 | 두 카드가 열려 있으면 경고 없음 |
| 21:27, 21:36 | q-5293, q-5295 | 카드로 시작한 행에서 마침표 뒤에 「좋으면 A를 골라 주세요」 | 경고 없음 |
| 22:17, 22:39, 22:49, 23:09 | q-5305, q-5308, q-5310, q-5322 | 카드 링크와 요청 사이에 쉼표가 있음 | 경고 없음 |

쉼표와 마침표로 나눈 구절에서 같은 행의 카드가 빠졌고, 결정 목록에서 앞뒤 설명을 카드가 필요한 항목으로 셌다. 번호 목록을 가리키는 안내는 바로 앞의 목록 항목마다 카드를 확인한다. q-5258의 후속 교체와 같은 닫힘·교체 안내에는 기존 경고가 적용된다.

`question_guard::tests::november_29_*`는 운영 구절, 대상 카드 제거, 번호 중복, 목록 일부 누락, 다른 주제와 별개 승인, 이미 답한 카드를 대조한다.
`post::tests::question_guard_november_29_looks_up_open_post_and_thread_cards_at_completion`은 Host와 SQLite에 독립 요청과 thread 보고 카드를 올린 뒤 Claude 완료 사건을 넣는다. 완료 턴 안에 별도의 카드 접수가 없어도 열린 두 카드가 각각 조회됨을 확인한다. 이어서 연결 카드가 없는 승인과 답한 카드 재안내가 각각 경고를 내는지 확인한다. 열린 카드 조회 변경은 필요하지 않았다.

기존 Markdown 목록과 원문 위치를 사용한다. [pulldown-cmark](https://github.com/pulldown-cmark/pulldown-cmark)와 [markdown-it](https://github.com/markdown-it/markdown-it/blob/master/LICENSE)은 MIT 라이선스다. [cmark](https://github.com/commonmark/cmark/blob/master/COPYING)는 주 코드에 BSD 2-Clause를 적용하고 일부 파일의 별도 라이선스를 밝힌다. 외부 구현이나 의존성을 추가하지 않았다.
