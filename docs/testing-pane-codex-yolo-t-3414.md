# 새 pane Codex의 yolo 검증(t-3414)

규칙은 plan §8.576에 있다. 여기에는 무엇을 왜 시험하는지만 둔다.

- aaa-config `codex_pane_skips_permissions_once_and_keeps_written_ones`: 인자를 한 번만, prompt를 가르는 `--` 앞에 넣는다.
  이미 있거나 sandbox·승인을 따로 적은 꼴(긴 이름, 짧은 이름, 붙여 쓴 값, `-c`)은 실행 명령에 있든 인자에 있든 그대로 둔다.
  감싼 프로그램(`env --`·`caffeinate -s`)의 인자는 Codex 것으로 보지 않는다.
- aaa-host `pane_yolo_follows_the_one_project_then_the_default`: 프로젝트 표가 기본 표를 덮고, 프로젝트가 없으면 기본 표,
  다른 이름의 표는 무시, 프로젝트가 둘이면 꺼짐.
- aaa-host `readers_cannot_open_a_pane_that_skips_permissions`: 보기 기기·thread·평가자·떼어 낸 프로세스는 yolo가 켜져도 거부.
- m13 `new_pane_codex_follows_project_yolo`: 실제 host·agent·session에서 프로젝트 표에만 켠 설정으로 연다.
  Codex는 한 번 붙고, `--sandbox`를 적은 profile과 claude에는 붙지 않는다. 끈 프로젝트는 기본 표가 켜져 있어도 붙지 않는다.
  끝난 pane을 다시 띄우면 인자가 같다.

실물 확인(저장하지 않은 임시 시험): 격리한 host·agent와 빈 `CODEX_HOME`에서 기본 `codex` profile로 새 pane을 열었다.
Codex 0.180.0이 인자를 받아들이고 로그인 화면까지 떴다. 인자 조합의 오류는 같은 판에 `features list`를 붙여 확인했다.

결함 되심기: 프로젝트 표를 보지 않고 기본 표만 보면 host 유닛과 m13이 함께 실패한다.
