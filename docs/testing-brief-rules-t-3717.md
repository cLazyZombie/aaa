# t-3717 · 단계별 시작 규칙 검증

선택 기능 `thread_rules.v1`은 새 작업, 자리 재생성, 새 대화와 기존 pane 가져오기에 같은 규칙 게시 경로를 쓴다. 첫 안내와 규칙 판이 준비된 뒤에만 안내를 보낸다. 기존 agent에는 새 요청을 보내지 않는다.

| 검사 | 보존할 동작 |
|---|---|
| aaa-host의 brief_rules·brief_text | 정상·비정상 범위 표시, 기존 형식, 첫 동작 선택과 명시적 단계 우선, 필수 우선 배정과 초과 시 중단, 참고용 파일 조회, 기존 agent 안내 |
| aaa-agent의 threads | 경로 이탈을 거부하고 동일 판의 다른 내용이 이미 게시된 안내를 바꾸지 못하게 한다 |
| m13의 rules | 별도 host와 원격 agent에서 규칙 조회 CLI를 실행한다. 시작한 뒤 원본을 바꾸어도 받은 파일을 유지한다. 새 대화에서는 다른 판을 받고 양쪽 사본을 보존한다. 잘못된 머리말은 작업 폴더 생성 전 거부하고 본문 없이 알린다 |
| m13의 기존 시작·재시작·가져오기·설정 시험 | 작업 폴더에 규칙 묶음이 추가돼도 보고·해결·설정·첨부와 재시작 계약을 유지한다 |

원격 시험의 첫 작성 때 호스트 상태 경로 한 단계를 빠뜨렸다. 실험실의 실제 저장 경로와 두 사본, 해시, 안내 수신 표지를 확인해 시험의 조회 위치를 바로잡았다. 판별식이나 시한은 완화하지 않았다. 시험은 셸 fixture의 보고·안내 전달·pane 종료 사건을 기다린다. 실제 모델의 규칙 이해와 유료 호출은 이 계약의 범위 밖이다.

구조는 [herdr의 필요한 명령 조회](https://github.com/herdrdev/herdr/blob/v0.9.5/skills/herdr/SKILL.md)(Apache-2.0), [projects의 시작 안내 조합](https://github.com/eliasstravik/shepherdr/blob/v0.2.35/src/thread.rs#L363-L436)(MIT), [web-ui의 명령 색인](https://github.com/ovis-sh/ovis/blob/aa624cb56f550f9a7dd8bf4d59ed99ffc3921741/server/commands.ts#L46-L78)(MIT)을 참고했다. 외부 소스를 추가하지 않았다.
