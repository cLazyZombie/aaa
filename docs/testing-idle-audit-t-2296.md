# 변경 없는 coordinator 정기 점검의 응답 생략 검증

## 대화와 처리 이력

coordinator 안내 원문에서 변경 없는 `idle-audit` 응답을 종료 표지 한 줄로 바꿨다. 점검만 처리했고
새 소식이 없을 때 `aaa inbox done <id>`가 성공한 뒤 출력한다. host는 coordinator의 `PaneChat` 응답에서
본문 전체가 표지와 일치하는 assistant 행만 뺀다. 웹 대화 보기와 `aaa pane chat`이 이 요청을 공유한다.

`aaa inbox list --all`에서 같은 `routine idle-audit due` 항목의 `끝남`과 완료 시각을 확인한다.
자동화 실행 원장의 성공은 알림 생성까지의 결과다. `inbox/done/` 사본은 coordinator가 끝낸 항목을 보존한다.

## 하네스 근거

- Claude Code의 `Stop` hook은 응답이 끝난 뒤 호출된다. `MessageDisplay` hook은 스트리밍 표시를 바꿀 수 있으며 원본
  기록에는 원래 내용이 남는다. Codex의 터미널도 자체 응답 흐름을 그린다. 두 하네스에서 공통으로 쓰는 aaa의 대화 읽기
  경계에서 종료 표지를 뺐다. 하네스 터미널과 원본 기록에는 표지가 남을 수 있다.
  [Claude Code의 Stop](https://code.claude.com/docs/en/hooks#stop), [MessageDisplay](https://code.claude.com/docs/en/hooks#messagedisplay), [Codex 터미널의 턴 처리](https://github.com/openai/codex/blob/main/codex-rs/tui/src/chatwidget/turn_runtime.rs)
- OpenClaw의 완전 일치 무응답 표지와 Home Assistant의 알림과 독립된 자동화 실행 이력을 참고했다. aaa는 기존 inbox 완료
  기록을 이용한다. 외부 코드는 가져오지 않았다.
  [OpenClaw 대화 규칙](https://docs.openclaw.ai/concepts/messages), [MIT 라이선스](https://github.com/openclaw/openclaw/blob/main/LICENSE), [Home Assistant 자동화 이력](https://www.home-assistant.io/docs/automation/troubleshooting/), [Apache-2.0 라이선스](https://github.com/home-assistant/core/blob/dev/LICENSE.md)

## 검증 범위

- `aaa-host` 유닛은 Codex의 최신·이전 대화 쪽에서 표지만 빠지고 페이지 위치와 정상 응답이 보존되는지 검사한다. 일반 pane의
  같은 문자열은 보인다. 생성된 coordinator 안내의 16 KiB·200줄 상한도 검사한다.
- `m13`의 `idle_audit`는 격리한 host·agent와 고정한 자동화 시계로 10분 경계를 만든다. CLI로 점검 전후의 inbox를 읽고
  `inbox done`과 사본을 확인한다. 시험용 Claude 기록을 실제 `aaa pane chat`으로 읽어 종료 표지와 일반 응답을 대조한다.
  모델이 안내를 따르는지 확인하는 시험은 운영 coordinator에 안내가 적용된 뒤 가능하다.

macOS의 `aaa-host` 유닛 1,003개와 `idle_audit` 통합 시험 1개가 통과했다. 유닛 2개는 기존 제외 항목이다.
착지 검증은 승인 뒤 최종 통합 SHA에서 수행한다.
