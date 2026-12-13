# Claude 재개 시험의 pane 종료 대기

GitHub CI 첫 시도의 macOS 작업에서 `accounts::account_finish_claude_refreshes_skill_and_reviewer_on_resume`이 `thread restart --resume`의 `bad_request`로 실패했다. 오류는 「세션이 아직 실행 중이다」였다. [첫 시도 macOS 작업](https://github.com/cLazyZombie/aaa/actions/runs/49177559701/job/151282482915)

시험은 harness 활동이 `exited`가 된 뒤 재개했다. agent는 harness 종료 사건을 내고 pane 수명 갱신을 별도 메시지로 보낸다. 재개 요청은 host가 반영한 pane의 실행 상태를 본다. 두 메시지 사이에 재개가 도착하면 살아 있는 pane을 보호하는 판정이 적용된다. 착지 전후에 이 사건의 발행과 적용 경로, 판정과 시험 본문은 같았다.

macOS에서 착지 전 `2a613e75`와 착지 뒤 `98459c1a`의 같은 시험을 각각 24회 실행했다. 각 판에서 단독 8회와 4개 동시 실행 묶음 16회가 모두 통과했다. 자연 실패는 재현되지 않았다.

별도 계측에서는 앞선 main의 pane 수명 갱신을 재개 요청의 판정까지 보류했다. 자식 종료부터 같은 시계로 재면 15.525ms에 harness 종료를 발행했고 21.001ms에 host가 활동을 반영했다. 34.085ms에 재개는 실행 중인 pane을 관측했고, 34.227ms에 pane 종료가 반영됐다. 기존 시험은 이 순서에서 CI와 같은 오류로 실패했다. 보류 시점은 사건으로 제어했다.

수리한 시험은 가짜 harness에 종료 신호를 주기 전에 상태 사건을 구독한다. 같은 pane의 `SessionState::Exited`가 도착한 뒤 재개하거나 다시 시작한다. 이어진 대화에서 skill·reviewer 갱신 및 파일 검사 단언은 그대로 적용한다.

같은 계측 경계에서 수리한 시험은 이전 상태를 관측하고도 실제 pane 상태 사건까지 기다렸다. 자식 종료부터 14.612ms에 harness 활동을 발행했고 20.090ms에 host 활동이 바뀌었다. 30.850ms에 pane 종료를 적용했고, 43.667ms의 재개 요청은 실행 중인 pane이 없음을 확인했다. 이어진 대화와 갱신 파일을 검사하는 전체 시험이 통과했다.
