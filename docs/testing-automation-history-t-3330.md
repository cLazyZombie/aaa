# 큰 자동화 실행 기록 조회 검증(t-3330)

계정 한도를 오래 기다린 실행 하나의 기록이 3 MiB를 넘으면 `automation runs`가 frame 상한 1024 KiB에 걸려 거절됐다.
기다릴 때마다 「실행 중 → 다음 판정 대기 → 계정 배정 대기」 셋이 쌓였고, 목록이 모든 실행의 이력을 함께 실었다.

| 지키는 것 | 시험 | 고치기 전 |
| --- | --- | --- |
| 묶기 전 형식의 3 MiB 기록이 있어도 실행 목록·실행 상세·웹 기록 응답이 frame에 들어가고, 저장된 기록은 바뀌지 않는다 | `aaa-host` `automation::tests::large_old_execution_history_fits_every_response` | 세 응답 모두 3.27 MB로 실패 |
| 묶이지 않는 이력과 까닭이 긴 실행 목록도 줄 수와 크기로 나뉘고, 모든 줄이 한 번씩 차례대로 나온다 | `automation::tests::execution_history_and_list_pages_cover_everything_once` | 해당 API 없음 |
| 실제 큐 전이로 되풀이한 같은 까닭의 대기 200번은 한 줄이고 횟수·처음·마지막 시각이 남는다. 다른 까닭·조회 실패·시작 결과는 따로 남는다 | `db::automation_runs::tests::repeated_waits_for_one_reason_stay_one_entry` | 이력 601개로 실패 |
| 함께 묶였다가 되돌아온 둘째 입력의 이력도 한 줄로 센다 | `db::automation_runs::tests::repeated_waits_of_a_batched_follower_stay_one_entry` | 이력 401개로 실패 |
| 웹이 이전 쪽과 다시 읽은 최근 쪽을 빠짐·겹침 없이 잇는다 | `web/test/automationModel.test.mjs` 「실행 이력」 | 해당 화면 없음 |
| 실제 host에서 CLI 목록·이력·이전 이력과 웹(Chromium 넓은 화면, WebKit 휴대폰) 이력이 열린다 | E2E `149-automation-settings` | 목록 요청이 거절됨 |

```sh
nice -n 15 cargo test --profile verify --locked -p aaa-host --lib -- automation
nice -n 15 bash scripts/ci-local.sh --only web,e2e,public --spec 149
```
