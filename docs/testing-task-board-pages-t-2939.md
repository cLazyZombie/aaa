# 큰 할 일 보드의 편집 응답과 조회 페이지

편집 처리 뒤 `task_edited`에 원문·항목·예약을 담은 보드 전체를 넣어 1 MiB frame 상한을 넘었다. 파일과 원장은 저장됐지만 CLI는 전송 오류로 처리했고, 같은 할 일이 중복 등록된 사례가 있었다. `task_board` 조회도 같은 상한을 만났다.

## 계약

- `task_edited.receipt`는 실제로 쓴 판의 해시, 저장 여부, 변경 기록의 대상만 담는다. `log_ids`와 메모 교체 경고를 유지한다. 일괄 편집 상세가 응답 한도를 넘으면 `details_omitted`로 표시하고 `task log`에 보존한다.
- 편집 충돌은 여전히 쓰기 전에 거절한다. 한 항목의 최신 원문이 응답 예산을 넘으면 해당 ID로 보드 페이지의 원문을 찾는다. 확인 카드 조작도 작은 성공 응답 뒤 보드를 읽는다.
- 페이지 커서는 가린 전체 보드 JSON의 해시와 UTF-8 바이트 위치로 이뤄진다. 원문을 포함한 단일 항목이 frame보다 커도 페이지를 이어 원래 보드 모양을 복원한다. 파일이나 예약·열린 thread 상태가 바뀌었으면 조각을 버리고 새 판을 한 번 읽는다. CLI 목록 출력은 기존 JSON 한 건이다.
- 1.208 CLI와 웹은 작은 편집 응답과 조회 페이지를 요청한다. 구판 호스트는 새 선택 필드를 무시하며 새 클라이언트는 구판 보드 응답도 읽는다. 구판 클라이언트의 일괄 보드 요청은 기존 frame 제약을 따른다.

## 함께 확인한 경로

| 응답 | 크기 경계 |
| --- | --- |
| `task_archive`, `task_log` | 검색 결과에 바이트 상한과 커서가 있다. 큰 보관 기록은 기존 절단 표지를 쓴다. |
| `task_attention_answer` | 조작 뒤 전체 보드를 보내던 경로다. 1.208에서는 성공만 보내고 같은 페이지 조회를 쓴다. |
| `task_queue` | 예약 조회·변경 후 전체 예약 배열을 반환한다. 쌓인 예약의 승인 내용이 커지면 같은 위험이 있다. |
| `context` | inbox는 바이트 제한이 있으나 할 일·열린 thread·담당 후보를 한 응답에 담는다. |

## 회귀 시험

- 호스트는 원문과 한 항목이 큰 실제 `TASKS.md`로 기존 보드의 frame 초과, 같은 보드에서의 편집 결과·메모 경고, 예전 판 커서 거절, 저장 충돌, 페이지를 이은 뒤의 원문·ID 보존을 검사한다.
- CLI 통합 시험은 변경 대상 ID, 실제 파일 바이트, 기록 번호·충돌 원문을 검사한다.
- 웹 E2E 145는 frame보다 큰 보드에서 CLI 추가와 CLI·웹 조회, 웹 메모 저장과 경고 갱신을 같은 격리 host에서 확인한다.

작은 조작 결과와 별도 조회를 두는 구조는 저장소의 자동 답 선례와 참고 구현을 따랐다. [t-1692 검증](testing-auto-answer-ack-t1692.md) · [herdr Apache-2.0](https://github.com/herdrdev/herdr/blob/v0.9.5/LICENSE) · [herdr-projects MIT](https://github.com/eliasstravik/shepherdr/blob/v0.2.35/src/threads.rs#L3350) · [herdr-web-ui MIT](https://github.com/devswha/ovis/blob/aa624cb56f550f9a7dd8bf4d59ed99ffc3921741/LICENSE)
