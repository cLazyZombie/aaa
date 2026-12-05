# agy 긴 메시지와 전달 대기 검증

r-21857의 운영 사례에서 긴 본문 6건은 붙여넣기 뒤 Enter가 보류됐다. 작업 중 입력 전 보류도 6건이었다.
실제 agy 1.5.25의 100열 PTY에서 길게 붙여넣으면 편집기 위쪽 몇 줄이 가려졌다. 모델 상태줄 또한 화면 너비를
넘길 수 있다. aaa의 ANSI 사본은 빈 칸을 커서 이동으로 기록하므로 편집기 행과 상태줄의 칸 위치는 같은 스냅샷의
평문 줄로 확인한다. 1,752자 본문의 23개 화면 행을 대조한 뒤 실제 agy에 Enter를 한 번 보내고, 모델 응답과
빈 입력창 복귀를 확인했다.

- `agy_waits_for_the_complete_draft_and_sends_at_most_one_enter`는 입력창 판독 실패, 일부 본문만 보임,
  작업 상태 변경 뒤에 같은 편집기의 양끝을 대조해 Enter를 한 번 보내는지 확인한다.
  도중 확인창이 열리거나 직접 입력이 끼면 제출하지 않는다.
- `agy_reads_wrapped_model_status_and_distinguishes_hidden_draft_rows`는 모델 상태줄이 감긴 화면에서
  편집기를 읽고 가려진 줄 수를 본문과 구별한다.
- `agy_defers_unwritten_input_until_the_same_empty_pane`은 작업 중 PTY에 쓰지 않은 일반 메시지와 카드 답을
  같은 pane이 입력 대기로 바뀐 뒤 한 번만 보낸다. 새 보고 판, 바뀐 pane, 직접 입력 뒤에는 이전 카드 답을 보류한다.
- 기존 카드 답 검증은 사용량 한도 대기, 이전 대기 기록의 재개, 시작 뒤 host 재시작, 보고 갱신 경합을 확인한다.
  m13의 기존 agy 신뢰 창 시험은 붙여넣기 모드와 PreInvocation을 포함한 초기 brief 전달 경로를 확인한다.

편집기 양끝에서 본문 전체를 대조할 수 있는 경우에 자동 제출한다. agy가 긴 붙여넣기를 요약 한 줄로 접거나
양끝으로도 가운데 원문이 보이지 않으면 초안을 남긴다. 대기 중 직접 입력과 agent 연결 교체는 같은 답을 이미
수동으로 보냈을 가능성을 확인할 수 없어 보류로 기록한다.

참고한 입력 경계는 [herdr의 붙여넣기와 Enter 분리](https://github.com/herdrdev/herdr/blob/v0.9.5/src/app/api_helpers.rs)
(Apache-2.0), [herdr-projects의 입력 전 거절과 초안 보존](https://github.com/eliasstravik/herdr-projects/blob/v0.2.35/src/threads.rs)
(MIT), [herdr-web-ui의 보낼 글과 입력 응답 상태](https://github.com/devswha/herdr-web-ui/blob/aa624cb56f550f9a7dd8bf4d59ed99ffc3921741/server/prompt.ts)
(MIT)다. 자동 전달은 aaa의 기존 카드 답 대기를 사용한다.
