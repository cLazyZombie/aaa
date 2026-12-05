# agy yolo 실행 검증

- m13의 `agy_thread_and_coordinator_follow_project_yolo`는 격리된 host와 agent에서 yolo를 켜고 끈다.
  두 상태에서 worker와 coordinator를 띄워 권한 인자의 개수와 sandbox 인자를 확인하고, `aaa safety show`의 agy 안내를 검사한다.
- agent의 `agy_argv_keeps_model_as_one_arg_and_resumes_only_by_id`는 Unix와 Windows 경로를 각 OS에 맞춰 쓴다.
  공백이 있는 모델 ID, 처음 띄우기와 대화 재개의 권한 인자, 외부 인자 거부를 검사한다.
- macOS에서 공식 agy 1.5.24와 Gemini 4 Neon High로 격리 host·agent의 실제 worker를 띄웠다.
  새 작업 폴더의 신뢰 창은 한 번 답했고, 셸 명령은 도구 승인 입력 없이 실행됐다.
  같은 후보의 실제 coordinator를 띄워 권한 인자와 새 폴더 신뢰 창을 확인했다.
