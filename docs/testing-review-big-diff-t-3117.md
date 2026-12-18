# 큰 diff 검수 조각 검증

- `review::tests::big_document_diffs_are_reviewed_whole_or_in_parts`는 실제 Git 저장소에서 한글 문서 후보를 만들고 검수 사본·조각 나누기·가짜 Codex app-server를 지난다. 가짜는 진짜처럼 userMessage로 입력을 되돌려 싣는다.
  - 237,000바이트대 patch(옛 상한 120,000바이트 초과)는 한 turn에 통째로 가고 받은 patch가 `git diff`와 같다.
  - 262,144바이트를 조금 넘는 두 파일은 두 조각으로 함께 돌고, 조각을 이으면 원래 patch이며 결과는 한 모델의 finding 둘이다.
  - 262,144바이트를 넘는 새 파일 하나(3,000줄)는 줄 경계에서 두 조각이 되고, 조각마다 파일 머리로 시작하며 뒤 조각의 hunk 머리 `+N`이 그 조각 첫 줄의 실제 번호다.
  - 다섯 조각이 되면 실행기를 시작하지 않고(`used=false`) 「5개」·「4개」를 알리며 임시 사본을 지운다.
  - 읽기 상한을 120,000바이트로 되돌리거나 조각 수 상한을 5로 바꾸면 이 시험이 실패한다.
- `review::tests::a_failed_part_stops_the_others_and_keeps_its_reason`는 한 조각이 인증 실패(401)로 끝나고 다른 조각이 응답하지 않을 때, 600초를 기다리지 않고(안전 상한 60초) 나머지를 멈춰 「검수 조각 1/2」·인증 사유로 끝나며 시간 초과 문구가 끼지 않고 임시 사본을 지우는지 본다. 가짜의 무응답은 sleep이 아니라 입력이 닫힐 때까지 읽기다. 실패 조각의 멈춤을 빼면 60초 상한에서 실패한다.
- `review::tests::unconfirmed_child_exit_outranks_cancel_and_the_first_failure`는 취소 중 한 조각만 종료를 확인하지 못하면 단일 실행처럼 결과 불명 쪽(StopError)을 고르고, 그 밖에는 처음 실패한 조각을 고르는지 본다.
- `review::tests::merged_parts_keep_the_most_severe_findings_within_the_result_limit`는 두 조각의 finding 80개가 50개·32 KiB 안으로 줄 때 P0·높은 확신부터 남고, 모델이 다르면 실패하는지 본다.
- `review::split::tests`는 파일 통째 유지, hunk 경계 나누기, 줄 경계 나누기의 새 hunk 머리 줄 번호(새 파일·문맥 섞인 hunk), `\ No newline at end of file` 줄을 앞 줄과 같은 조각에 두기, 조각보다 긴 한 줄 거부를 본다.

실측(12-18, codex-cli 0.179.0, 격리 `CODEX_HOME`·인증 없이): app-server `turn/start`는 1,048,576자를 받고 1,048,577자를 `input_too_large`로 거부한다. 32,756바이트 한글 문서 입력의 userMessage 사건 한 줄은 33,447바이트(1.02배)다. 이 저장소 diff의 o200k 토큰당 바이트는 문서 3.6~3.7, Rust 4.1, TypeScript 3.7이다(모델 tokenizer의 근사).
