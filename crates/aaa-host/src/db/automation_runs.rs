//! 큐·커서·receipt와 같은 SQLite transaction에 쓰는 실행 원장.
use super::*;
use aaa_proto::{
    AutomationExecution as Run, AutomationRunEvent, AutomationRunRepeat, AutomationRunState as Status,
    AutomationStage as Stage,
};
use anyhow::Context;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// 목록 한 쪽의 실행 수와 이력 한 쪽의 줄 수
const RUNS_PAGE: usize = 100;
const EVENTS_PAGE: usize = 200;
/// 한 쪽의 JSON 크기. `routine_runs`는 관측 기록과 파일 원문을 함께 실으므로 frame 상한보다 넉넉히 작게 둔다.
const PAGE_BYTES: usize = 384 * 1024;
const RUNNING: &str = "실행 중";
const NEXT_DECISION: &str = "다음 판정 대기";

pub(crate) fn id(name: &str, input: &str) -> String {
    format!("ar-{}", hex::encode(Sha256::digest(format!("{name}\n{input}").as_bytes())))
}
fn read(c: &Connection, p: &str, id: &str) -> Result<Option<Run>> {
    let raw: Option<String> = c
        .query_row("SELECT data FROM automation_runs WHERE project=?1 AND id=?2", params![p, id], |r| r.get(0))
        .optional()?;
    raw.map(|v| serde_json::from_str(&v).map_err(Into::into)).transpose()
}
fn event(run: &Run) -> AutomationRunEvent {
    AutomationRunEvent {
        at_ms: run.updated_at_ms,
        stage: run.stage,
        state: run.state,
        reason: run.reason.clone(),
        repeat: None,
    }
}
/// 이력에 하나를 더한다. 같은 까닭으로 다시 기다리면 앞 대기에 횟수와 마지막 시각만 보탠다.
/// 기다리는 입력은 차례마다 묶음을 잡았다가 되돌리므로 그 사이의 「실행 중」·「다음 판정 대기」도 그 대기에 든다.
/// 함께 묶인 둘째부터의 입력은 까닭이 따로 적히지 않아 「다음 판정 대기」가 그 대기다.
/// 조회 결과·실패·결과 불명·다른 까닭이 끼면 묶지 않는다.
fn append(events: &mut Vec<AutomationRunEvent>, new: AutomationRunEvent) {
    let waiting = |e: &AutomationRunEvent| (e.stage, e.state) == (Stage::Policy, Status::Waiting);
    let claimed =
        |e: &AutomationRunEvent| (e.stage, e.state) == (Stage::Action, Status::Running) && e.reason == RUNNING;
    // 여러 번 묶은 「다음 판정 대기」는 그 자체로 기록이므로 건너뛰지 않는다
    let returned = |e: &AutomationRunEvent| waiting(e) && e.reason == NEXT_DECISION && e.repeat.is_none();
    if waiting(&new) {
        let between = |e: &AutomationRunEvent| claimed(e) || new.reason != NEXT_DECISION && returned(e);
        let end = events.iter().rposition(|e| !between(e)).map_or(0, |at| at + 1);
        if let Some(last) = events[..end].last_mut().filter(|e| waiting(e) && e.reason == new.reason) {
            let count = |e: &AutomationRunEvent| e.repeat.map_or(1, |r| r.count);
            last.repeat = Some(AutomationRunRepeat {
                count: count(last).saturating_add(count(&new)),
                last_at_ms: new.repeat.map_or(new.at_ms, |r| r.last_at_ms),
            });
            events.truncate(end);
            return;
        }
    }
    events.push(new);
}
fn put(c: &Connection, p: &str, mut run: Run, batch: Option<&str>) -> Result<()> {
    let previous = read(c, p, &run.id)?;
    if previous.as_ref().is_none_or(|old| old.state != run.state || old.stage != run.stage || old.reason != run.reason)
    {
        let new = event(&run);
        append(&mut run.events, new);
    }
    c.execute("INSERT INTO automation_runs(project,id,name,input_id,batch,updated,data) VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(project,id) DO UPDATE SET batch=COALESCE(excluded.batch,automation_runs.batch),updated=excluded.updated,data=excluded.data",params![p,run.id,run.name,run.input_id,batch,run.updated_at_ms,serde_json::to_string(&run)?])?;
    Ok(())
}
fn fresh(name: &str, e: &Value, now: u64) -> Result<Run> {
    let input = e["id"].as_str().ok_or_else(|| anyhow::anyhow!("자동화 입력 ID 누락"))?;
    Ok(Run {
        id: id(name, input),
        name: name.into(),
        input_id: input.into(),
        revision: e["revision"].as_str().unwrap_or("").into(),
        source: e["source"].as_str().unwrap_or("legacy").into(),
        created_at_ms: e["at_ms"].as_u64().unwrap_or(now),
        updated_at_ms: now,
        state: Status::Queued,
        stage: Stage::Trigger,
        reason: "입력 접수".into(),
        receipt: None,
        thread: None,
        repo: e["repo"].as_str().map(str::to_owned),
        task: None,
        report: None,
        input_file: None,
        processed: false,
        outcome: None,
        legacy: false,
        events: vec![],
    })
}
fn entries(v: &Value) -> impl Iterator<Item = (&Value, Option<&Value>)> {
    v["pending"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| (e, None))
        .chain(v["inflight"]["events"].as_array().into_iter().flatten().map(|e| (e, Some(&v["inflight"]))))
}
/// meta의 큐 호환 표현을 유지하면서 모든 source가 원장을 빠뜨리지 못하게 한다.
pub(super) fn sync(
    c: &Connection,
    key: &str,
    old: Option<&str>,
    value: &str,
    extra: &[(String, String)],
) -> Result<()> {
    let Some(rest) = key.strip_prefix("automation:") else { return Ok(()) };
    let Some((p, name)) = rest.split_once(':') else { return Ok(()) };
    let before: Value = old.map(serde_json::from_str).transpose()?.unwrap_or(Value::Null);
    let after: Value = serde_json::from_str(value)?;
    let now = aaa_common::util::now_ms();
    let mut active = std::collections::HashSet::new();
    for (e, batch) in entries(&after) {
        let new = fresh(name, e, now)?;
        active.insert(new.id.clone());
        let mut run = read(c, p, &new.id)?.unwrap_or(new);
        run.updated_at_ms = now;
        if let Some(b) = batch {
            if run.stage == Stage::Observe && !b["command_result"].is_null() {
                let result = &b["command_result"];
                let ok = result["exit_code"].as_i64() == Some(0) && result["timed_out"].as_bool() == Some(false);
                run.events.push(AutomationRunEvent {
                    at_ms: now,
                    stage: Stage::Observe,
                    state: if ok { Status::Succeeded } else { Status::Failed },
                    reason: format!("조회 종료 코드 {} · timeout {}", result["exit_code"], result["timed_out"]),
                    repeat: None,
                });
            }
            run.state = if b["unknown"].as_bool() == Some(true) { Status::Unknown } else { Status::Running };
            run.stage =
                if e["observe"].is_object() && b["command_result"].is_null() { Stage::Observe } else { Stage::Action };
            run.reason =
                if run.state == Status::Unknown { "외부 실행 결과 불명 · 재실행 안 함" } else { RUNNING }.into();
            run.thread = b["target"].as_str().map(str::to_owned).or(run.thread);
            if e["action"]["start"]["reuse"] == "open" {
                run.input_file = b["input_name"].as_str().map(|s| format!("inbox/{s}.json"));
            }
        } else if run.state == Status::Failed && run.stage == Stage::Trigger {
            run.state = Status::Queued;
            run.reason = "입력 재접수 · 앞 접수 실패 이력 보존".into();
            run.revision = e["revision"].as_str().unwrap_or("").into();
            run.source = e["source"].as_str().unwrap_or("source").into();
        } else if run.state == Status::Running {
            run.state = Status::Waiting;
            run.stage = Stage::Policy;
            run.reason = NEXT_DECISION.into();
        }
        put(c, p, run, batch.and_then(|b| b["id"].as_str()))?;
    }
    for (e, batch) in entries(&before) {
        let new = fresh(name, e, now)?;
        if active.contains(&new.id) {
            continue;
        }
        let mut run = read(c, p, &new.id)?.unwrap_or(new);
        let receipt_key =
            format!("automation_done:{p}:{name}:{}", hex::encode(Sha256::digest(run.input_id.as_bytes())));
        let result =
            extra.iter().find(|(k, _)| k == &receipt_key).and_then(|(_, v)| serde_json::from_str::<Value>(v).ok());
        run.updated_at_ms = now;
        if let Some(v) = result {
            run.state = serde_json::from_value(v["state"].clone())?;
            run.stage = serde_json::from_value(v["stage"].clone())?;
            run.reason = v["reason"].as_str().unwrap_or("").into();
            run.receipt = serde_json::from_value(v["receipt"].clone())?;
            run.thread = v["thread"].as_str().map(str::to_owned).or(run.thread);
        } else {
            run.state = Status::Unknown;
            run.stage = Stage::Legacy;
            run.legacy = true;
            run.reason = "옛 receipt · 동작 결과를 구분할 수 없음".into();
        }
        put(c, p, run, batch.and_then(|b| b["id"].as_str()))?;
    }
    Ok(())
}
impl Db {
    /// 큐에 넣기 전 실패도 남긴다. 이미 접수한 실행의 결과·receipt는 관측 오류가 덮지 않는다.
    pub(crate) fn automation_source_failure(&self, p: &str, name: &str, old: &aaa_proto::RoutineRun) -> Result<()> {
        self.image_transaction(|c| {
            let input = serde_json::json!({"id":old.id,"at_ms":old.at_ms,"source":"source"});
            let new = fresh(name, &input, old.at_ms)?;
            let mut run = read(c, p, &new.id)?.unwrap_or(new);
            if old.at_ms < run.updated_at_ms {
                return Ok(());
            }
            if run.stage != Stage::Trigger || !matches!(run.state, Status::Queued | Status::Failed) {
                return Ok(());
            }
            if run.state == Status::Queued && !run.events.is_empty() {
                return Ok(());
            }
            run.state = Status::Failed;
            run.reason = old.detail.clone();
            run.updated_at_ms = old.at_ms;
            put(c, p, run, None)
        })
    }

    /// 최근 실행부터 한 쪽과 다음 쪽의 `before`. 이력은 옛 기록에서 수 MiB일 수 있어 DB에서 빼고 읽는다.
    pub(crate) fn automation_executions(
        &self,
        p: &str,
        name: Option<&str>,
        before: Option<&str>,
    ) -> Result<(Vec<Run>, Option<String>)> {
        let c = self.conn.lock().unwrap();
        // 정렬보다 먼저 볼 실행을 고른다. 그러지 않으면 SQLite가 이름이 같은 모든 실행의 JSON을 풀어 정렬한다.
        let mut stmt = c.prepare(
            "SELECT json_set(data,'$.events',json('[]')) FROM automation_runs WHERE rowid IN (
               SELECT rowid FROM automation_runs WHERE project=?1 AND (?2 IS NULL OR name=?2)
                 AND (?3 IS NULL OR rowid<(SELECT rowid FROM automation_runs WHERE project=?1 AND id=?3))
               ORDER BY rowid DESC LIMIT ?4)
             ORDER BY rowid DESC",
        )?;
        let mut runs: Vec<Run> = vec![];
        let mut bytes = 0;
        for raw in stmt.query_map(params![p, name, before, RUNS_PAGE + 1], |r| r.get::<_, String>(0))? {
            let raw = raw?;
            bytes += raw.len();
            if runs.len() == RUNS_PAGE || !runs.is_empty() && bytes > PAGE_BYTES {
                let next = runs.last().map(|r| r.id.clone());
                return Ok((runs, next));
            }
            runs.push(serde_json::from_str(&raw)?);
        }
        Ok((runs, None))
    }
    /// 실행 하나와 이력 한 쪽(오래된 것부터), 더 오래된 이력의 `before`. 묶기 전에 쌓인 이력은 저장된 기록을 두고 묶어 보인다.
    pub(crate) fn automation_history(
        &self,
        p: &str,
        run: &str,
        before: Option<u64>,
    ) -> Result<Option<(Run, Option<u64>)>> {
        let Some(mut run) = self.automation_execution(p, run)? else { return Ok(None) };
        let mut events = Vec::new();
        for e in std::mem::take(&mut run.events) {
            append(&mut events, e);
        }
        if let Some(before) = before {
            events.truncate(usize::try_from(before)?);
        }
        let mut start = events.len();
        let mut bytes = 0;
        while start > 0 && events.len() - start < EVENTS_PAGE {
            bytes += serde_json::to_vec(&events[start - 1])?.len();
            if start < events.len() && bytes > PAGE_BYTES {
                break;
            }
            start -= 1;
        }
        run.events = events.split_off(start);
        Ok(Some((run, (start > 0).then_some(start as u64))))
    }
    pub(crate) fn automation_execution(&self, p: &str, run: &str) -> Result<Option<Run>> {
        read(&self.conn.lock().unwrap(), p, run)
    }
    pub(crate) fn automation_import_observations(
        &self,
        p: &str,
        name: &str,
        observations: &[aaa_proto::RoutineRun],
    ) -> Result<()> {
        self.image_transaction(|c| {
            for old in observations.iter().rev() {
                if read(c, p, &id(name, &old.id))?.is_some() {
                    continue;
                }
                let e = serde_json::json!({"id":old.id,"at_ms":old.at_ms,"source":"legacy"});
                let mut run = fresh(name, &e, old.at_ms)?;
                run.legacy = true;
                run.stage = Stage::Legacy;
                run.state = Status::Unknown;
                run.thread = old.thread.clone();
                run.reason = format!("옛 관측 {} · {}", old.status, old.detail);
                put(c, p, run, None)?;
            }
            Ok(())
        })
    }
    pub(crate) fn automation_complete(
        &self,
        p: &str,
        thread: &str,
        completion: &aaa_proto::AutomationCompletion,
    ) -> Result<()> {
        self.automation_complete_batch(p, thread, std::slice::from_ref(completion))
    }
    pub(crate) fn automation_complete_batch(
        &self,
        p: &str,
        thread: &str,
        completions: &[aaa_proto::AutomationCompletion],
    ) -> Result<()> {
        anyhow::ensure!(!completions.is_empty(), "실행 ID가 비었다");
        self.image_transaction(|c| {
            for completion in completions {
                (|| -> Result<()> {
                    let mut run = read(c, p, &completion.run)?.ok_or_else(|| anyhow::anyhow!("실행 ID가 없다"))?;
                    anyhow::ensure!(run.thread.as_deref() == Some(thread), "이 thread에 전달된 입력이 아니다");
                    if let Some(report) = &completion.report {
                        let source: Option<String> = c
                            .query_row(
                                "SELECT source FROM report_ids WHERE project=?1 AND id=?2 AND ready=1 AND deleted=0",
                                params![p, report],
                                |r| r.get(0),
                            )
                            .optional()?;
                        anyhow::ensure!(source.as_deref() == Some(thread), "이 thread의 준비된 보고가 아니다");
                    }
                    let outcome = serde_json::to_value(completion.outcome)?.as_str().unwrap().to_string();
                    if run.processed {
                        anyhow::ensure!(
                            run.outcome.as_deref() == Some(&outcome) && run.report == completion.report,
                            "이미 다른 처리 결과가 기록돼 있다"
                        );
                        return Ok(());
                    }
                    run.processed = true;
                    run.outcome = Some(outcome);
                    run.report = completion.report.clone();
                    run.updated_at_ms = aaa_common::util::now_ms();
                    run.events.push(AutomationRunEvent {
                        at_ms: run.updated_at_ms,
                        stage: Stage::FollowUp,
                        state: run.state,
                        reason: format!("입력 처리 신고: {:?}", completion.outcome),
                        repeat: None,
                    });
                    put(c, p, run, None)
                })()
                .with_context(|| format!("실행 {} 완료 등록 실패", completion.run))?;
            }
            Ok(())
        })
    }
    /// 대기 사유는 기존 관측 API도 받지만 완료 판정은 명시적 receipt만 맡는다.
    pub(crate) fn automation_wait(
        &self,
        p: &str,
        name: &str,
        input: &str,
        reason: &str,
        thread: Option<&str>,
    ) -> Result<()> {
        self.image_transaction(|c| {
            let mut stmt = c.prepare(
                "SELECT data FROM automation_runs WHERE project=?1 AND name=?2 AND (input_id=?3 OR batch=?3)",
            )?;
            let rows = stmt
                .query_map(params![p, name, input], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for raw in rows {
                let mut run: Run = serde_json::from_str(&raw)?;
                if !matches!(run.state, Status::Queued | Status::Waiting | Status::Running) {
                    continue;
                }
                let again = (run.stage, run.state) == (Stage::Policy, Status::Waiting) && run.reason == reason;
                run.state = Status::Waiting;
                run.stage = Stage::Policy;
                run.reason = reason.into();
                run.updated_at_ms = aaa_common::util::now_ms();
                if again {
                    // 상태가 그대로면 put이 이력을 더하지 않는다. 다시 기다린 횟수와 시각은 여기서 남긴다.
                    let new = event(&run);
                    append(&mut run.events, new);
                }
                run.thread = thread.map(str::to_owned).or(run.thread);
                put(c, p, run, None)?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admission_failures_recover_without_overwriting_accepted_runs() {
        let dir = std::env::temp_dir().join(format!("aaa-admission-{}", aaa_common::util::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("db")).unwrap();
        let failure = aaa_proto::RoutineRun {
            id: "flow:1".into(),
            at_ms: 1,
            status: "failed".into(),
            detail: "원본 저장 실패".into(),
            thread: None,
        };
        db.automation_source_failure("demo", "watch", &failure).unwrap();
        let run_id = id("watch", &failure.id);
        let failed = db.automation_execution("demo", &run_id).unwrap().unwrap();
        assert_eq!(failed.state, Status::Failed);
        db.automation_source_failure("demo", "watch", &failure).unwrap();
        assert_eq!(db.automation_execution("demo", &run_id).unwrap().unwrap().events.len(), 1);
        let event = serde_json::json!({"id":"flow:1","at_ms":2,"source":"events","revision":"rev"});
        db.update_meta("automation:demo:watch", |_| Ok(serde_json::json!({"pending":[event]}).to_string())).unwrap();
        let accepted = db.automation_execution("demo", &run_id).unwrap().unwrap();
        assert_eq!(accepted.state, Status::Queued);
        assert_eq!(accepted.revision, "rev");
        assert_eq!(accepted.source, "events");
        assert!(accepted.events.iter().any(|e| e.state == Status::Failed));
        let later = aaa_proto::RoutineRun { at_ms: accepted.updated_at_ms + 1, ..failure };
        db.automation_source_failure("demo", "watch", &later).unwrap();
        assert_eq!(db.automation_execution("demo", &run_id).unwrap().unwrap().state, Status::Queued);
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 한도 대기는 묶음을 잡았다가 되돌리는 일을 되풀이한다. 실제 큐 전이로 그 순환을 만든다(t-3330).
    #[test]
    fn repeated_waits_for_one_reason_stay_one_entry() {
        let dir = std::env::temp_dir().join(format!("aaa-waits-{}", aaa_common::util::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("db")).unwrap();
        let e =
            serde_json::json!({"id":"schedule:1","at_ms":1,"source":"routine","revision":"rev","action":{"start":{}}});
        let queue = |value: Value| db.update_meta("automation:demo:watch", |_| Ok(value.to_string())).unwrap();
        let pending = || serde_json::json!({"pending":[e],"inflight":null});
        let held = || serde_json::json!({"pending":[],"inflight":{"id":"batch","events":[e]}});
        let bounce = |reason: &str| {
            queue(held());
            queue(pending());
            db.automation_wait("demo", "watch", "schedule:1", reason, None).unwrap();
        };
        queue(pending());
        for _ in 0..200 {
            bounce("계정 한도");
        }
        let run = db.automation_execution("demo", &id("watch", "schedule:1")).unwrap().unwrap();
        assert!(run.events.len() < 10, "같은 까닭의 대기 200번이 이력 {}개로 쌓였다", run.events.len());
        let wait = run.events.last().unwrap();
        assert_eq!((run.events.len(), wait.reason.as_str()), (4, "계정 한도"));
        let first = wait.at_ms;
        let repeat = wait.repeat.unwrap();
        assert_eq!((repeat.count, repeat.last_at_ms), (200, run.updated_at_ms));
        assert!(first <= repeat.last_at_ms);
        // 상태가 그대로인 채 다시 기다려도 센다
        db.automation_wait("demo", "watch", "schedule:1", "계정 한도", None).unwrap();
        // 다른 까닭이 끼면 앞 대기와 합치지 않는다
        bounce("머신 대기");
        bounce("계정 한도");
        // 실제로 돌린 조회의 실패는 양쪽 대기를 가른다
        let mut observed = e.clone();
        observed["observe"] = serde_json::json!({"command":"check"});
        queue(serde_json::json!({"pending":[],"inflight":{"id":"batch","events":[observed]}}));
        queue(serde_json::json!({"pending":[],"inflight":{"id":"batch","events":[observed],
            "command_result":{"exit_code":1,"timed_out":false}}}));
        bounce("계정 한도");
        let run = db.automation_execution("demo", &run.id).unwrap().unwrap();
        let waits: Vec<_> = run
            .events
            .iter()
            .filter(|e| matches!(e.reason.as_str(), "계정 한도" | "머신 대기"))
            .map(|e| (e.reason.as_str(), e.repeat.map_or(1, |r| r.count)))
            .collect();
        assert_eq!(waits, [("계정 한도", 201), ("머신 대기", 1), ("계정 한도", 1), ("계정 한도", 1)]);
        assert!(run.events.iter().any(|e| (e.stage, e.state) == (Stage::Observe, Status::Failed)));
        // 실제 시작과 그 결과는 마지막 대기 뒤에 그대로 남는다
        queue(held());
        let receipt = format!("automation_done:demo:watch:{}", hex::encode(Sha256::digest(b"schedule:1")));
        let done = serde_json::json!({"state":"succeeded","stage":"action","reason":"시작","receipt":"thread_started","thread":"t-0001"});
        db.update_meta_checked("automation:demo:watch", &[], |_| {
            Ok((serde_json::json!({"pending":[],"inflight":null}).to_string(), vec![(receipt, done.to_string())]))
        })
        .unwrap();
        let run = db.automation_execution("demo", &run.id).unwrap().unwrap();
        let tail: Vec<_> = run.events.iter().rev().take(3).map(|e| e.reason.as_str()).collect();
        assert_eq!(tail, ["시작", RUNNING, "계정 한도"]);
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// 함께 묶였다가 되돌아온 둘째 입력에는 까닭이 따로 적히지 않는다. 그 이력도 자라지 않는다(t-3330).
    #[test]
    fn repeated_waits_of_a_batched_follower_stay_one_entry() {
        let dir = std::env::temp_dir().join(format!("aaa-batch-waits-{}", aaa_common::util::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(&dir.join("db")).unwrap();
        let events = serde_json::json!([{"id":"a","at_ms":1,"action":{}}, {"id":"b","at_ms":1,"action":{}}]);
        let queue = |value: Value| db.update_meta("automation:demo:watch", |_| Ok(value.to_string())).unwrap();
        queue(serde_json::json!({"pending":events,"inflight":null}));
        for _ in 0..200 {
            queue(serde_json::json!({"pending":[],"inflight":{"id":"batch","events":events}}));
            queue(serde_json::json!({"pending":events,"inflight":null}));
            db.automation_wait("demo", "watch", "a", "계정 한도", None).unwrap();
        }
        let shape = |input: &str| {
            let run = db.automation_execution("demo", &id("watch", input)).unwrap().unwrap();
            run.events.into_iter().map(|e| (e.reason, e.repeat.map_or(1, |r| r.count))).collect::<Vec<_>>()
        };
        let want = |last: &str, count| {
            let mut want = vec![("입력 접수".to_string(), 1), (RUNNING.into(), 1), (NEXT_DECISION.into(), 1)];
            if last == NEXT_DECISION {
                want.pop();
            }
            want.push((last.into(), count));
            want
        };
        assert_eq!(shape("a"), want("계정 한도", 200));
        assert_eq!(shape("b"), want(NEXT_DECISION, 200));
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn queue_receipt_and_execution_commit_together_and_survive_restart() {
        let dir = std::env::temp_dir().join(format!("aaa-ledger-{}", aaa_common::util::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("db");
        let db = Db::open(&path).unwrap();
        let key = "automation:demo:watch";
        let e =
            serde_json::json!({"id":"schedule:1","at_ms":1,"source":"routine","revision":"rev","action":{"inbox":{}}});
        let queued = serde_json::json!({"pending":[e],"inflight":null}).to_string();
        db.update_meta(key, |_| Ok(queued.clone())).unwrap();
        let run = db.automation_executions("demo", Some("watch"), None).unwrap().0.remove(0);
        assert_eq!(run.state, Status::Queued);
        let receipt = format!("automation_done:demo:watch:{}", hex::encode(Sha256::digest(b"schedule:1")));
        let empty = serde_json::json!({"pending":[],"inflight":null}).to_string();
        assert!(
            db.update_meta_checked(key, &[], |_| Ok((
                empty.clone(),
                vec![(receipt.clone(), "{\"state\":\"invalid\"}".into())]
            )))
            .is_err()
        );
        assert_eq!(db.meta(key).unwrap().as_deref(), Some(queued.as_str()));
        assert_eq!(db.automation_execution("demo", &run.id).unwrap().unwrap().state, Status::Queued);
        db.update_meta_checked(key,&[],|_|Ok((empty,vec![(receipt.clone(),serde_json::json!({"state":"succeeded","stage":"action","reason":"안내 전달","receipt":"notice_created","thread":null}).to_string())]))).unwrap();
        drop(db);
        let db = Db::open(&path).unwrap();
        let run = db.automation_execution("demo", &run.id).unwrap().unwrap();
        assert_eq!(run.state, Status::Succeeded);
        assert_eq!(run.receipt, Some(aaa_proto::AutomationReceipt::NoticeCreated));
        assert!(run.outcome.is_none(), "안내 전달을 작업 성공으로 승격하지 않는다");
        assert_eq!(run.events.len(), 2);
        assert!(db.meta(&receipt).unwrap().is_some());
        let completion = aaa_proto::AutomationCompletion {
            run: run.id.clone(),
            outcome: aaa_proto::AutomationOutcome::Completed,
            report: None,
        };
        assert!(db.automation_complete("demo", "t-0001", &completion).is_err());
        db.image_transaction(|c| {
            let mut run = run.clone();
            run.thread = Some("t-0001".into());
            put(c, "demo", run, None)
        })
        .unwrap();
        assert!(db.automation_complete("demo", "t-0002", &completion).is_err());
        assert!(
            db.automation_complete(
                "demo",
                "t-0001",
                &aaa_proto::AutomationCompletion { report: Some("r-0001".into()), ..completion.clone() }
            )
            .is_err()
        );
        db.automation_complete("demo", "t-0001", &completion).unwrap();
        db.automation_complete("demo", "t-0001", &completion).unwrap();
        assert!(
            db.automation_complete(
                "demo",
                "t-0001",
                &aaa_proto::AutomationCompletion { outcome: aaa_proto::AutomationOutcome::Failed, ..completion }
            )
            .is_err()
        );
        assert!(db.automation_execution("demo", &run.id).unwrap().unwrap().processed);
        drop(db);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
