# 열린 thread의 검수 모델 변경 검증

- `m13::review::remote_review_is_pinned_owned_and_cancellable`은 실제 coordinator pane에서 근거를 생략한 변경과 호환되지 않는 지정 계정을 거부하는지 확인한다. 사용자 지시를 인용해 바꾸면 기존 worker pane과 구현 모델을 유지하고, thread 상세에 검수 설정의 변경 전후 값과 변경자·시각·인용을 기록한다.
- 같은 시험에서 원격 agent의 첫 검수는 시작할 때 받은 Codex profile과 고정 계정을 쓴다. 모델 변경 뒤 같은 검수 ID는 원래 결과를 돌려주고, 새 ID는 Claude profile과 자동 계정을 사용한다. fixture 실행기가 읽은 모델·인증과 후보 커밋을 대조한다.
- `145-task-review-settings.mjs`는 실제로 기동한 예약의 검수 모델을 CLI에서 바꾸고, 열린 할 일 상세와 thread 상세가 바뀐 값을 읽는지 확인한다. 기존 예약 선택과 다음 배정용 검수 설정을 보존하며, 초기화하면 thread의 구현 모델이 표시된다.
- host의 `independent_review_uses_another_profile_or_the_same_profile_with_a_pinned_account`는 지정값이 없을 때 구현 profile을 사용하고 구현 profile 변경을 따라가는지 확인한다.
