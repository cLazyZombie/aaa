# 기본 검수 카드의 대표 자료 검증

- `report_ids::tests::default_review_uses_referenced_media_from_the_card_version`은 직접 가리킨 자료의 본문 순서, 코드 예시, 이전 판 사본과 링크 없는 파일을 대조한다. 보고 글이 같은 두 판의 파일 바이트와 답 제출·자동 답의 거절을 확인하고, 답한 카드에서 답할 때의 판을 읽는다.
- `orch::report_tests::default_review_recovers_same_body_media_after_version_and_transfer_failures`는 같은 글의 새 판 보존 실패 뒤 전송 오류가 한 번 더 와도 카드가 이전 판을 가리키지 않고, 회수에 성공하면 새 파일을 표시하는지 확인한다.
- `web/test/questionDraft.test.mjs`는 기본 검수 카드의 질문 번호와 자료 경로가 같아도 새 판에서 초안을 다시 시작하는지 확인한다.
- 웹 E2E 115는 실제 host가 회수한 보고에서 그림을 열고, 영상의 디코드·재생을 확인하고, 웹의 검수 답이 thread에 전달되는지 확인한다. E2E 53·69는 명시 질문과 답 보존의 관련 경로를 검사한다.

host에 이미 있는 `pulldown-cmark`의 링크·이미지 이벤트로 자료를 찾는다. Comrak과 markdown-rs도 CommonMark를 읽지만 이 변경에는 별도 AST가 필요하지 않다. 파일명 인코딩에는 Cargo.lock에 있던 `percent-encoding`을 직접 사용한다. [pulldown-cmark(MIT)](https://github.com/pulldown-cmark/pulldown-cmark) · [Comrak(BSD-2-Clause)](https://github.com/kivikakk/comrak#legal) · [markdown-rs(MIT)](https://github.com/wooorm/markdown-rs) · [percent-encoding](https://docs.rs/crate/percent-encoding/2.3.2)
