# 자동화 정의와 실행

자동화는 `schema = 2` 정의 하나와 실행 원장 하나를 사용한다. 일정·CI·Git·thread 사건·수동 실행이 공통 내구 큐로 들어오며, 명령 조회도 같은 실행 안에서 처리한다. frontend는 aaa-proto에서 생성한 계약만 사용한다. 별도 workflow 서버는 없다.

```toml
#:schema ./automation.schema.json
schema = 2
title = "야간 검사 안내"
enabled = true

[trigger]
kind = "schedule"
daily = "03:00"
catch_up = "once"

[action]
kind = "notice"
text_file = "automations/nightly-coverage.brief.md"
```

`trigger`는 schedule(every/daily 중 하나, host 지역 시각) 또는 event(source=thread/ci/git)다. CI·Git의 저장소와 조회 머신은 trigger에, 사건 종류·저장소/branch/workflow 필터는 condition에 둔다. 기존 명령 출력 감시는 schedule + observe.command + condition.output_changed=true다. 현재 명령 조회는 일정에만 붙이며 한 규칙에 조회 명령과 직접 명령 동작을 함께 쓰지 않는다.

| action.kind | 동작 영수증 | 완료의 뜻 |
| --- | --- | --- |
| notice | notice_created | coordinator 안내 등록 |
| command | command_exited | 종료값 0이며 timeout 없음 |
| thread | thread_started | 새 thread 시작 |
| message / 열린 thread 재사용 | message_delivered | 입력 전달 |
| proposal | proposal_created | 배포 제안 등록 |

안내 등록·thread 시작은 본래 작업의 완료가 아니다. 실행 원장은 queued/waiting/running/succeeded/failed/skipped/cancelled/unknown과 단계·사유·설정 판·입력·thread·처리 신고·보고를 구분한다. 옛 routine의 `done`은 관측 기록으로만 표시한다. 명령이나 메시지를 보낸 뒤 결과를 잃으면 unknown으로 보존하며 자동으로 재전송하지 않는다. 사람의 `automation unblock --batch`도 결과를 성공으로 바꾸지 않는다.

thread 동작의 `repos = "design"`은 project.toml에 design 폴더가 있는 저장소마다 thread 하나를 띄운다. 상한·기다림·실행 기록은 저장소마다 따로이고 저장소 추가는 그 저장소만 재승인한다([자동화 보기](automations.md)의 「저장소마다 펼치기」).

정책은 policy.batch/min_gap/max_per_day/max_running/usage_session_below/usage_week_below다. `min_gap=0`, `max_per_day=0`은 무제한이며 thread 동시 상한의 기본은 1이다. 기억·재사용·close_idle·기다릴 조건은 thread action에 둔다. memory는 `reuse = "open"`에서만, close_idle은 new·open·저장소 펼치기 모두에서 쓴다. 조회 명령의 종료 실패도 출력 변화에 포함해 기존 오류 안내를 보존한다.

```sh
aaa automation list
aaa automation show nightly-coverage
aaa automation runs nightly-coverage
aaa automation runs nightly-coverage --before ar-...
aaa automation run show ar-...
aaa automation run show ar-... --before 120
aaa automation enable nightly-coverage
aaa automation disable nightly-coverage
aaa automation run nightly-coverage
```

실행 목록은 이력 없이 최대 100건씩(크면 384KiB에서 끊어) 읽으며 이전 페이지 cursor를 반환한다. 실행 하나의 이력은 실행 ID로 최근 200줄부터 같은 크기 안에서 읽고, 더 있으면 `이전 이력: --before N`을 보인다(웹은 「이전 이력 더 읽기」).

이력에서 같은 까닭의 대기는 한 줄로 묶어 횟수와 처음·마지막 시각을 남긴다. 기다리는 입력은 차례마다 잡았다가 되돌리므로 그 사이의 「실행 중」·「다음 판정 대기」도 그 대기에 든다. 함께 묶인 다른 입력은 「다음 판정 대기」로 센다. 까닭이 다르거나 조회 결과·실패·결과 불명·동작 결과가 끼면 묶지 않는다. 묶기 전 host가 쌓은 기록은 DB에서 고치지 않고 읽을 때 같은 규칙으로 묶어 보인다(Front API 1.213).
기존 routine list/runs/toggle/approve와 automation convert API는 호환 입구다. routine_runs 응답에는 새 executions와 옛 runs가 함께 있다. 웹은 host 1.120 이상에서 직접 명령 동작을 편집한다. 구형 host에는 기존 편집 동작만 보낸다.

## 웹 설정과 배정

규칙의 **고치기** 또는 **새 자동화**에서 트리거, 조건, 동작을 차례로 고른다. 일정의 반복 간격은 숫자와 단위로 넣는다. 다음 예정은 host 지역 시각이며 처음 보는 규칙은 현재 시각을 기준으로 예상한다. 규칙의 **실행 기록**에서 실행 영수증과 이전 관측 기록을 확인할 수 있다.

thread 시작의 **모델**, **머신**, **검수 모델**은 할 일과 같은 선택 줄이다. 추가 후보에서 기존 후보를 보거나 순서를 바꾼다. 새 모델의 기본값인 **자동**은 시작 시점의 프로젝트 기본 profile을 사용한다. **구현 모델과 같음**은 실제 배정된 구현 profile을 사용하고 별도 검수 모델은 새 thread에 기록한다. 열린 thread를 재사용하면 그 thread의 검수 설정을 따른다.

Front API 1.197부터 schema 2의 thread 동작은 `project_profile = true`와 빈 `profiles` 조합, 선택 필드 `review_profile`을 지원한다. 기존 파일은 이관 작업 없이 같은 명시 후보·순서·승인으로 읽는다. 예전 host로 되돌릴 때는 새 값을 쓰는 규칙에서 명시 profile 목록을 복원하고 두 선택 필드를 제거한 뒤 범위를 검토한다. 프로젝트 기본이나 검수 모델 변경으로 시작 범위가 바뀌면 host가 기존 승인을 다시 대조한다.

## 권한과 입력 처리

명령은 기존 safety `routine_commands`와 사람의 명령·머신 hash 승인이 모두 필요하다. 직접 명령과 출력 조회는 승인 해시를 구별하므로 조회 승인이 직접 실행으로 확대되지 않는다. thread 시작 승인·workspace 허용·holds·실행 상한은 기존 owner가 검사한다. profiles와 harness에 별도 허용 목록을 만들지 않는다.

사람은 제어 권한이 있는 웹 기기에서 「자동화 → 해당 규칙 → 승인 검토」로 들어가 thread 시작 범위를 확인한 뒤 승인한다. 터미널에서는 범위 또는 명령을 확인한 뒤 aaa 세션 밖에서 승인한다.

```sh
aaa automation approve --capability thread ci-watch <시작-범위-hash>
aaa automation approve --capability command check <명령-hash>
```

Reader·worker·coordinator는 사람 전용 승인·safety 변경을 할 수 없다. 이관은 grant를 만들지 않고, 배포는 proposal만 지원한다. 일반 merge/push/deploy/resolve 동작을 추가하지 않는다. idle-audit의 웹 읽기 전용 보호와 close_idle 수명 조건([자동화 보기](automations.md)의 「짧은 끝내기」)을 유지한다.

기억은 기존 `.memory` 경로와 processed.txt를 유지한다. SessionStart(compact/resume)은 t-0941의 harness 공통 재독 안내를 쓴다. processed.txt는 입력 ACK이며 작업 성공 증거가 아니다. 새 입력 JSON의 execution_ids에 대해 현재 thread가 같은 처리 결과를 묶어 남길 수 있다.

```sh
aaa automation input complete ar-... ar-... --outcome completed --report r-0123
```

실행 ID는 하나 이상 받으며 중복 ID는 한 번만 기록한다. outcome과 선택 report는 묶음 전체에 적용한다. 실행 ID·thread 소유권·보고·기존 결과 중 하나라도 잘못되면 묶음 전체를 취소하고 오류에 해당 실행 ID와 원인을 남긴다.

outcome은 completed/failed/needs-decision 중 하나다. 기존 peer+token post 전송 경로로 오며, host는 실행에 연결된 thread와 준비된 보고의 소유자를 확인한다. 다른 thread·coordinator·웹·자기 신고 session으로 대신 기록할 수 없다. 완료 신고는 agent의 보고이며 작업 권한·resolve를 만들지 않는다. 같은 결과는 멱등이고 다른 결과로 덮을 수 없다. 완료 등록은 일반 post의 속도 제한·음소거·내용 중복 제한과 별개다. 일반 post 한도를 소모하거나 음소거를 풀지 않으며 coordinator inbox·사용자 알림을 만들지 않는다. 완료와 거부의 영수증·감사 기록은 보존한다. 새 CLI는 명시적 automation_completed 영수증을 확인하며 묶음은 전체 실행 ID가 일치해야 성공으로 인정한다. 단건의 기존 JSON과 영수증도 계속 받는다. 구형 host/agent와 섞인 동안에는 기존 processed.txt를 유지하고 입력 결과 명령은 CLI·agent·host를 함께 업그레이드한 뒤 쓴다. 구형 host는 새 묶음 본문을 거부하고 구형 agent는 묶음 영수증의 ID 목록을 잃을 수 있으므로 CLI가 성공으로 처리하지 않는다.

## 이관과 복구

```sh
aaa automation migrate --dry-run
aaa automation migrate --plan-sha256 <미리보기-hash>
```

계획은 적용 직전의 파일을 읽는다. on/do/limits와 옛 routine/mission을 v2로 바꾸고 본문·정규화된 범위가 같은지 검사한다. 현재 profiles·머신·시각·enabled·상한을 보존한다. 야간 검사·git-backup의 notice를 thread나 command로 승격하지 않는다. 긴 본문은 brief 파일로 분리하고 원문은 `.converted/`에 보존한다. 기존 a-ID·기억·processed·열린 thread·예산·source cursor·중복 방지 영수증·승인은 그 자리에 유지한다.

프로젝트 dispatch gate는 실행 중 RPC가 끝나기를 기다린다. DB journal에 계획을 내구 저장한 뒤 완성된 파일을 rename하며, 중단되면 알려진 원본/목적 bytes만 써서 재개한다. 다른 편집이나 사본 충돌은 덮지 않고 실행을 막는다. 외부 동작 뒤 과거 DB snapshot을 복원하면 중복 실행할 수 있으므로 영수증을 보존한 전진 복구를 한다. schema 2를 모르는 바이너리로 내리지 않는다.

큐·cursor·budget·receipt의 기존 meta 저장은 호환 정본으로 유지한다. 새 automation_runs 테이블은 같은 SQLite transaction에서 갱신하며, UI의 관측 고리 버퍼로 실행 여부를 판정하지 않는다. 명령 intent를 기록한 뒤 응답을 잃으면 재실행하지 않고, 결과를 저장했다면 후속 동작만 이어간다.

## 참고

[herdr](https://github.com/devswha/herdr)(Apache-2.0), [herdr-projects](https://github.com/devswha/herdr-projects)(MIT), [herdr-web-ui](https://github.com/devswha/herdr-web-ui)(MIT)의 프로젝트·일정·thread 소유 구조를 따른다. [GitHub Actions runner](https://github.com/actions/runner)(MIT)의 명시적 단계/결과, [systemd timer](https://www.freedesktop.org/software/systemd/man/latest/systemd.timer.html)(LGPL-2.1-or-later)의 일정/실행 분리, [Temporal server](https://github.com/temporalio/temporal)(MIT)의 내구 상태와 결과 불명 구분을 비교했다. 외부 코드·새 의존성은 복사하지 않았다.
