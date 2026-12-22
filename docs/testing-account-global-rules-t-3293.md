# 계정 격리 실행의 전역 규칙 사본 검증

동작은 [계정 문서](accounts.md#격리-계정-실행의-전역-규칙)에 있다.

## 시험이 지키는 것

- `user_files::tests`(세션 유닛): 원본 홈·파일이 없으면 조용히 넘어간다. 원본을 고치면 사본이 바뀌고 사본만 읽기 전용이다.
  원본을 지우면 그 사본만 내려가고 나머지 항목은 계속 갱신된다. `rules/`의 하위 폴더도 옮긴다. 격리 홈에 원래 있던
  `rules/`는 옆의 `CLAUDE.md` 사본 때문에 지워지지 않는다. Unix는 원본 파일 링크와 `rules/` 안의 링크를 거부하고 지난 사본을 내린다.
- `account::tests::codex_coordinator_gets_global_rules_but_only_threads_get_finish`: Codex coordinator도 규칙을 받고 finish는 thread만 받는다.
- m13 `account_finish_claude_…`·`account_finish_codex_…`: host → agent → session host를 거친 가짜 CLI가 규칙을 읽는다.
  `--resume`에서 고친 규칙이 보이고 지운 규칙은 사라진다. 다른 harness의 규칙 파일은 오지 않고, 규칙이 없다는 경고도 없다.

## 실제 CLI 확인(12-22, macOS)

이 작업의 `aaa session-host`에 가짜 인증을 넘겨 Claude Code 2.1.355와 Codex 0.179.0을 첫 말과 함께 띄웠다. 두 CLI의 모델 주소는
같은 머신의 가짜 서버로 돌리고 외부 연결을 막았다. 서버가 받은 첫 요청에서 규칙 글 전체의 자리를 찾았다.

| 원본 홈 | Claude | Codex |
| --- | --- | --- |
| 표지 문장을 넣은 임시 홈(Claude는 `rules/`도) | 첫 메시지에서 첫 말보다 앞 | 첫 말 바로 앞 항목 |
| 사용자의 실제 전역 규칙(읽기만 함) | 첫 메시지에서 첫 말보다 앞 | 첫 말 바로 앞 항목 |
| 표지 임시 홈, 고치기 전 설치본(대조) | 없음 | 없음 |

실제 전역 규칙은 앞뒤 해시가 같다. Windows에서는 실제 CLI로 확인하지 않았다.

## 참고한 공개 구현

- [Codex 0.179.0의 전역 규칙 읽기](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/codex-home/src/instructions/mod.rs)
  (Apache-2.0): `AGENTS.override.md`를 먼저 보고 비어 있으면 `AGENTS.md`를 읽는다. 두 파일을 모두 옮기는 근거다.
- [chezmoi](https://github.com/twpayne/chezmoi)(MIT): 원본과 설치한 사본을 구분하고 관리하는 항목만 바꾼다. 항목별 표지가 같은 생각이다.
- [GNU Stow](https://www.gnu.org/software/stow/)(GPL-3.0-or-later): 링크로 둔다. 격리 홈에서 원본을 고칠 수 있게 되고 Windows는 권한이
  필요해 따르지 않았다.

새 의존성과 외부 소스 사본은 없다.
