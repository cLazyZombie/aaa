# 질문 본문의 키 설명과 짧은 ID 검증

수정 전 `aaa question check -`로 보존된 r-21173과 r-21148을 읽으면 각각 19번 줄의 `J: 한 번 누르면 …`과 28번 줄의 `r-21140에서 …`에 선택지 글자 범위 경고를 냈다. 두 보고 모두 끝에 A·B가 있었다.

- `report_questions_keep_short_id_with_particle_and_key_description_in_body`는 두 글머리의 원문, A·B의 글자와 이름, 경고 없음까지 확인한다.
- `report_questions_diagnose_invalid_letters_at_the_choices`는 선택지 바로 앞·사이·뒤의 `J:`, 일반 선택지 모양의 `J`, 선택지가 하나뿐일 때의 `J:`에 줄 번호가 있는 범위 경고를 확인한다.
- 기존 `aaa-proto` 시험은 잘못된 형식, 배치, 누락, 중복과 원문 글자를 유지하는 재배열을 함께 확인한다. `aaa`의 `question_check` 통합 시험은 발행 전 CLI 경로를 확인한다.

키 설명으로 처리하는 범위는 선택지가 둘 이상 있고 앞 본문이 빈 줄로 구분된 경우의 `J:`~`Z:` 글머리다. 짧은 ID는 기존 순번 검사를 거치며 한글이 붙은 경우에도 여기에서 숫자 부분을 읽는다.

수정 후 같은 보고서 두 판을 새 CLI에서 검사해 모두 종료 코드 0을 확인했다. A·B 뒤에 `J:`를 둔 입력은 종료 코드 1과 5번 줄의 범위 경고를 반환했다.

cmark와 markdown-it의 일반 Markdown 목록 규칙을 확인했다. 글머리의 용도는 aaa가 기존에 찾는 선택지 범위로 판정한다. [CommonMark 목록](https://spec.commonmark.org/0.31.2/#list-items), [cmark 라이선스](https://github.com/commonmark/cmark/blob/master/COPYING), [markdown-it 목록 구현](https://github.com/markdown-it/markdown-it/blob/14.1.0/lib/rules_block/list.mjs), [markdown-it MIT 라이선스](https://github.com/markdown-it/markdown-it/blob/14.1.0/LICENSE).
