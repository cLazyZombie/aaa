# 데스크톱 배지에서 보고서 제외(t-2762)

- `app_badge::tests::excludes_unseen_reports_and_counts_open_decisions_once_per_pane`은 안 본 library 보고와 완료 보고를 제외하고 확인 요청, 열린 질문, 미처리 결정 보고를 센다. 보고서를 열면 안 본 수만 줄며 같은 pane의 결정은 한 건이다.
- `web/test/faviconBadge.test.mjs`는 focus 없는 탭에서 완료 보고를 제외하고 같은 자리의 확인 요청을 한 번 센다. 다른 작업 알림과 focus로 지우기도 검사한다.
- `web/test/appBadge.test.mjs`는 Badging API의 숫자·0·미지원·거부와 창 없는 worker push의 최신 host 수·offline payload·로그아웃을 검사한다.
- `33-app-badge.mjs`는 실제 host·agent와 Chromium으로 보고서 게시·열람, 완료 보고 알림, 결정 보고와 처리 뒤의 배지 갱신을 검사한다. OS 아이콘 표시와 브라우저 push 전달은 실기기 절차를 따른다. [실기기 절차](app-badging.md)
