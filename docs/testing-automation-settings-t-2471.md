# 자동화 일정·배정·승인 화면 검증

| 경계 | 시험 | 확인 내용 |
| --- | --- | --- |
| 프로젝트 자동 배정 | `project_default_and_reviewer_are_pinned_to_the_human_grant` | 고정 후보와 자동을 섞은 규칙을 거부한다. 자동의 실제 모델과 검수 모델을 승인 범위에 묶고 생성한 thread에서 확인한다. 프로젝트 기본 변경 뒤 옛 hash를 거부한다. |
| 명령 승인 | `command_review_explains_the_change_without_replacing_the_grant` | 최초 요청, 같은 명령과 머신, 머신만 바꾼 경우, 명령만 바꾼 경우를 구분한다. 사유 조회는 기존 승인을 바꾸지 않는다. |
| 브라우저 자동화 | `149-automation-settings.mjs` | Chromium 1920×1080 및 WebKit 390×844에서 매일·간격 예정, 배정 기본값, 명시한 검수 모델, 저장 후 승인 검토와 취소, schema 2 파일, 기존 후보 순서·주석 보존, 실제 안내 전달과 후속 결과 표시, 다시 열기를 확인한다. |
| 할 일 배정 | `145-task-review-settings.mjs` | 두 화면이 공유하는 입력으로 검수 모델을 저장하고 다시 열어 확인한다. 기존 할 일의 검수 계정과 다음 배정 동작도 검사한다. |

브라우저 시험은 격리한 프로젝트의 실제 host 응답과 저장 파일을 사용한다. 다음 예정은 host가 반환한 시각과 UTC 오프셋으로 표시한다.
