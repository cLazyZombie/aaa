# Codex 대화 재개 뒤 지시 전달과 철회 검증

모델을 바꿀 때 host는 Codex가 이을 대화 ID를 저장하지만, 입력 수락 기준점은 새 pane의 hook이 알려 준 ID에만 의존했다.
새 pane에 입력창이 열려도 hook에서 ID를 받지 못하면 대화 기준점을 얻지 못해 지시가 계속 대기했다.
이제 모델 변경으로 재개한 같은 pane은 저장된 대화 ID로 기록을 읽고, 입력창과 입력 감시가 유효할 때 한 번 제출한다.
재개 지시의 기준점과 수락을 확인하는 요청은 별도의 agent 기능을 사용한다. 경로를 알려 주는 hook이 없을 때는 재개 ID와 정확히 일치하는 기록 하나를 확인한다.
일반 대화 조회와 감시는 계정 기록의 파일명과 hook ID가 다를 때 기존 메타데이터 조회를 이어 간다.
대기 원인은 `aaa debug input`의 `receipt_baseline_unavailable`과 `restart_prompt_wait`에서 본문과 경로 없이 확인한다.

- `aaa-host`의 `restarted_input_waits_for_its_transcript_and_is_written_once`는 hook이 대화 ID를 알리기 전의 Codex 재개를 재현한다. 같은 본문이 이미 있거나 다른 기록에 새로 나타나면 수락으로 세지 않는다. 현재 기록의 기준점 뒤에 나타난 본문만 인정한다. 직접 입력이나 대화 변경 뒤에는 대기 지시를 쓰지 않는다. 재개 ID를 따로 저장하지 않은 기존 대기 행, 일반·중단 지시, Claude 카드 답도 함께 확인한다.
- `aaa-agent`의 `codex_resume_id_uses_only_its_own_record_before_the_hook`는 같은 파일에 대해 일반 조회의 계정 메타데이터 연결과 재개 수락 확인의 정확한 ID 대조를 함께 본다. 수락 확인은 다른 ID의 기록이 있으면 기다리고, 정확한 기록이 여러 개면 검증된 경로를 기다린다.
- `m13`의 `account_credentials_parallel_refresh_and_all_records_are_redacted`는 hook이 알린 ID로 재개한 뒤 이름에 별도 rollout ID가 있는 계정 기록을 일반 대화에서 계속 읽는지 확인한다.
- `m13`의 `profile_resume_delivers_once_and_can_withdraw_after_manual_input`은 host·agent·PTY를 띄우고 Codex 자리에 시험 프로그램을 실행한다. CLI로 모델을 바꿔 같은 기록을 재개하고, 기록을 잠시 숨겨 지시를 대기시킨다. 기록을 다시 공개하면 이미 나온 본문을 한 번 더 제출하고 대기 알림을 전달됨으로 갱신한다. 별도로 기록을 읽을 수 없는 동안 coordinator가 보낸 지시와 같은 본문을 pane에 직접 넣어 중복 제출 없이 보류되는지, 철회 뒤 같은 알림이 「메시지 철회됨」으로 바뀌는지 확인한다.

같은 PTY 시험을 수정 전 실행 파일로 실행했을 때 기록이 돌아온 뒤에도 알림은 `message waiting`이었다. 수정한 실행 파일에서는 같은 알림이 `message accepted`로 바뀌고 PTY가 새 본문을 한 번 받았다.

Codex CLI의 명시적 대화 ID, herdr의 저장된 식별자 재개, shepherdr의 빈 입력창 검사를 참고했다. [Codex CLI, Apache-2.0](https://github.com/openai/codex/blob/main/codex-rs/cli/src/main.rs) · [herdr, Apache-2.0](https://github.com/herdrdev/herdr/blob/v0.9.5/src/agent_resume.rs) · [shepherdr, MIT](https://github.com/eliasstravik/shepherdr/blob/v0.2.35/src/prompt_box.rs)
