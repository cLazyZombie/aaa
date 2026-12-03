# 구현 결정 카드의 모델 선택 검증

- `150-implementation-model`의 Chromium에서 같은 대화 ID를 새 모델로 재개하고, 새 pane이 구현 답을 한 번 받는 것을 확인했다. 오래된 보고 판, 보기 권한 기기, 응답 중인 pane은 거부했다.
- 같은 시험의 WebKit 휴대폰 폭에서 현재 모델이 기본으로 표시되고, 「폐기」를 고르면 모델 칸이 사라졌다. 「할 일로 만들기」에서 고른 모델은 coordinator가 해당 q-ID로 등록한 새 할 일 한 건에만 적용됐다. 답을 보내기 전 등록과 중복 등록은 거부됐다.
- 브라우저 회귀 시험은 `53-thread-questions`, `142-card-answer-delivery`, `146-thread-profile-change`, `149-automation-settings`를 검사했다.
- 웹 유닛 728건, host 유닛 1,012건(별도 실행으로 표시된 2건 제외), protocol 유닛 65건, crate 의존 경계 2건을 확인했다. macOS·Linux·Windows strict Clippy와 공개 저장소 검사도 확인했다.

첫 브라우저 실행에서는 오류 응답의 `err` 필드를 확인하도록 시험 코드를 고쳤다. 다음 실행에서 실제 재시작 중 host의 비동기 호출 스택이 넘쳤다. 재시작 호출을 heap으로 옮기고, 새 모델의 입력창이 준비된 뒤 답을 저장하고 보내도록 고쳤다. 마지막 확인에 재시도와 시한 연장을 사용하지 않았다.
