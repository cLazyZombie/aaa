//! 예약 변경·기동 선점은 같은 SQLite 잠금/트랜잭션을 쓴다.
use std::collections::HashMap;

use super::*;
use aaa_proto::{ArchivedTask, QueueState, TaskReservation};

/// 끝나지 않은 예약. 읽을 수 없는 기록도 넣어 판정이 전처럼 멈추게 한다.
/// `task_queue_live` 색인이 이 글자 그대로의 조건을 쓴다. 고치면 색인 이름도 바꾼다.
pub(super) const LIVE: &str = "CASE WHEN json_valid(data) THEN COALESCE(json_extract(data, '$.state') NOT IN ('finished', 'cancelled'), 1) ELSE 1 END";

/// 파일에서 뺀 것을 아직 확정하지 않은 완료 보관. `task_archive_uncommitted` 색인이 이 글자 그대로의 조건을 쓴다. 고치면 색인 이름도 바꾼다.
pub(super) const UNCOMMITTED: &str =
    "CASE WHEN json_valid(data) THEN json_extract(data, '$.committed') IS NOT 1 ELSE 1 END";

/// 본문이나 이력이 library 첨부를 가리킬 수 있는 완료 보관. 글자를 `\u`로 바꿔 적은 줄과 읽을 수 없는 줄도 넣어 보호 이름을 놓치지 않는다.
/// `task_archive_library` 색인이 이 글자 그대로의 조건을 쓴다. 고치면 색인 이름도 바꾼다.
pub(super) const LIBRARY_REFS: &str =
    "CASE WHEN json_valid(data) THEN instr(data, '](library/') > 0 OR instr(data, '\\u') > 0 ELSE 1 END";

/// 완료 보관의 thread와 저장소. `task_archive_repo` 색인이 이 글자 그대로의 식을 담아 원장 본문을 읽지 않는다. 고치면 색인 이름도 바꾼다.
pub(super) const ARCHIVED_REPO: &str = "CASE WHEN json_valid(data) THEN json_extract(data, '$.task.thread') END,
     CASE WHEN json_valid(data) THEN json_extract(data, '$.task.repo') END";

pub(super) fn library_refs_sql() -> String {
    format!("SELECT data FROM task_archive WHERE project=?1 AND {LIBRARY_REFS}")
}

pub(super) fn archived_repo_sql() -> String {
    format!("SELECT {ARCHIVED_REPO} FROM task_archive WHERE project=?1 ORDER BY task_id")
}

pub(super) fn live_sql() -> String {
    format!("SELECT data FROM task_queue WHERE project=?1 AND {LIVE}")
}

pub(super) fn uncommitted_sql() -> String {
    format!("SELECT 1 FROM task_archive WHERE project=?1 AND {UNCOMMITTED} LIMIT 1")
}

pub(super) fn commit_sql() -> String {
    format!(
        "UPDATE task_archive SET data = json_set(data, '$.committed', json('true'))
         WHERE project = ?1 AND {UNCOMMITTED} AND json_extract(data, '$.committed') = 0
         AND json_extract(data, '$.removed_sha256') = ?2"
    )
}

/// 머신 하나에서 자리를 차지한 Worker thread 수(모든 프로젝트 합산, 자동화·기획 대화·병합 대기 제외, 착지 1자리 제외).
pub(crate) fn machine_slots(tx: &Connection, mid: &str, except: Option<(&str, &str)>) -> Result<u32> {
    let mut st = tx.prepare("SELECT project,id,data FROM threads")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
    let mut count = 0;
    let mut landing = false;
    for row in rows {
        let (project, id, text) = row?;
        if except == Some((project.as_str(), id.as_str())) {
            continue;
        }
        let r: crate::orch::ThreadRec = serde_json::from_str(&text)?;
        if r.machine_id == mid && r.holds_worker_slot() {
            count += 1;
            landing |= r.execution_stage() == Some(aaa_proto::ThreadStage::Landing);
        }
    }
    // 착지는 한 번에 하나다. 중복 표지가 생겨도 추가 착지로 한도를 넓히지 않는다.
    Ok(count - u32::from(landing))
}

/// 모든 머신의 현재 Worker thread 자리 수(`machine_id` → 수). 화면 상태를 보낼 때마다 센다.
pub(crate) fn all_machine_slots(tx: &Connection) -> Result<HashMap<String, u32>> {
    let mut counts: HashMap<String, (u32, bool)> = HashMap::new();
    for text in super::threads::unfinished_rows(tx, None)? {
        let r: crate::orch::ThreadRec = serde_json::from_str(&text)?;
        if r.holds_worker_slot() {
            let landing = r.execution_stage() == Some(aaa_proto::ThreadStage::Landing);
            let entry = counts.entry(r.machine_id).or_default();
            entry.0 += 1;
            entry.1 |= landing;
        }
    }
    Ok(counts.into_iter().map(|(mid, (count, landing))| (mid, count - u32::from(landing))).collect())
}

impl Db {
    #[cfg(test)]
    pub(crate) fn worker_slots_on_machine(&self, mid: &str) -> Result<u32> {
        machine_slots(&self.conn.lock().unwrap(), mid, None)
    }

    pub(crate) fn all_machine_worker_slots(&self) -> Result<HashMap<String, u32>> {
        all_machine_slots(&self.conn.lock().unwrap())
    }

    pub(crate) fn queue_list(&self, project: &str) -> Result<Vec<TaskReservation>> {
        let mut rows = {
            let c = self.conn.lock().unwrap();
            queue_rows(&c, project)?
        };
        for r in &mut rows {
            self.fill_queue_view(project, r)?;
        }
        Ok(rows)
    }

    /// 끝나지 않은 예약만 차례대로 읽는다. ticker가 되풀이해 물어 끝난 예약 이력은 풀지 않는다.
    pub(crate) fn queue_live(&self, project: &str) -> Result<Vec<TaskReservation>> {
        self.queue_live_where(project, |_| true)
    }

    /// 고른 예약만 보기 칸을 채운다. 고르지 않은 예약의 thread 기록이 깨져 있어도 읽힌다.
    pub(crate) fn queue_live_where(
        &self,
        project: &str,
        keep: impl Fn(&TaskReservation) -> bool,
    ) -> Result<Vec<TaskReservation>> {
        let mut rows = {
            let c = self.conn.lock().unwrap();
            queue_select(&c, &live_sql(), project)?
        };
        rows.retain(|r| keep(r));
        for r in &mut rows {
            self.fill_queue_view(project, r)?;
        }
        Ok(rows)
    }

    /// library 첨부를 가리킬 수 있는 완료 보관만. 이름은 부른 쪽이 `referenced_names`로 찾는다.
    pub(crate) fn archive_with_library(&self, project: &str) -> Result<Vec<ArchivedTask>> {
        let texts = {
            let c = self.conn.lock().unwrap();
            let mut st = c.prepare_cached(&library_refs_sql())?;
            st.query_map([project], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?
        };
        Ok(texts.iter().map(|s| serde_json::from_str(s)).collect::<serde_json::Result<_>>()?)
    }

    /// 완료 보관의 (thread, 저장소). 둘 다 적힌 것만, `archive_list`와 같은 차례다.
    pub(crate) fn archive_repos(&self, project: &str) -> Result<Vec<(String, String)>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare_cached(&archived_repo_sql())?;
        let rows = st.query_map([project], |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?.into_iter().filter_map(|(t, r)| t.zip(r)).collect())
    }

    /// 완료 보관 한 줄(짧은 번호는 채우지 않는다)
    pub(crate) fn archive_get(&self, project: &str, task_id: &str) -> Result<Option<ArchivedTask>> {
        let c = self.conn.lock().unwrap();
        let json: Option<String> = c
            .prepare_cached("SELECT data FROM task_archive WHERE project=?1 AND task_id=?2")?
            .query_row(params![project, task_id], |r| r.get(0))
            .optional()?;
        Ok(json.as_deref().map(serde_json::from_str).transpose()?)
    }

    /// 파일에서 뺀 것을 아직 확정하지 않은 완료 보관이 있나
    pub(crate) fn archive_uncommitted(&self, project: &str) -> Result<bool> {
        let c = self.conn.lock().unwrap();
        Ok(c.prepare_cached(&uncommitted_sql())?.exists([project])?)
    }

    /// 고른 예약만 보기 칸(짧은 ID·thread 단계)을 채운다. 끝난 예약 이력이 많아도 화면에 쓸 것만 읽는다.
    pub(crate) fn queue_list_where(
        &self,
        project: &str,
        keep: impl Fn(&TaskReservation) -> bool,
    ) -> Result<Vec<TaskReservation>> {
        let mut rows = {
            let c = self.conn.lock().unwrap();
            queue_rows(&c, project)?
        };
        rows.retain(|r| keep(r));
        for r in &mut rows {
            self.fill_queue_view(project, r)?;
        }
        Ok(rows)
    }

    pub(crate) fn queue_get(&self, project: &str, task_id: &str) -> Result<Option<TaskReservation>> {
        let c = self.conn.lock().unwrap();
        let json: Option<String> = c
            .query_row("SELECT data FROM task_queue WHERE project=?1 AND task_id=?2", params![project, task_id], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(json.as_deref().map(serde_json::from_str).transpose()?)
    }

    pub(crate) fn fill_queue_view(&self, project: &str, r: &mut TaskReservation) -> Result<()> {
        r.task.short_id = Some(self.task_short_id(project, &r.task_id)?);
        r.after_short_id = r.after.as_deref().map(|id| self.task_short_id(project, id)).transpose()?;
        r.after_all_short_ids =
            r.predecessors().iter().map(|id| self.task_short_id(project, id)).collect::<Result<_>>()?;
        r.stage = r
            .thread
            .as_deref()
            .map(|id| self.thread_get(project, id))
            .transpose()?
            .flatten()
            .map(|text| serde_json::from_str::<crate::orch::ThreadRec>(&text))
            .transpose()?
            .and_then(|thread| thread.execution_stage());
        Ok(())
    }

    pub(crate) fn queue_change<T>(
        &self,
        project: &str,
        actor: &str,
        change: impl FnOnce(&mut Vec<TaskReservation>) -> Result<T>,
    ) -> Result<T> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        let mut rows = queue_rows(&tx, project)?;
        // 줄마다 한 번 직렬화해 변경 기록(목록 JSON과 같은 글)과 바뀐 줄 찾기에 함께 쓴다
        let old_rows = rows.iter().map(serde_json::to_string).collect::<serde_json::Result<Vec<_>>>()?;
        let before = format!("[{}]", old_rows.join(","));
        let old: HashMap<String, String> = rows.iter().map(|r| r.task_id.clone()).zip(old_rows).collect();
        let result = change(&mut rows)?;
        let after = serde_json::to_string(&rows)?;
        if before != after {
            // 바뀐 예약만 다시 쓴다(끝난 예약 이력이 수백 건이어도 한 건 바꾸는 데 한 건만 쓴다)
            for row in &rows {
                let data = serde_json::to_string(row)?;
                if old.get(&row.task_id) == Some(&data) {
                    continue;
                }
                tx.execute("INSERT INTO task_queue(project,task_id,data) VALUES(?1,?2,?3) ON CONFLICT(project,task_id) DO UPDATE SET data=excluded.data", params![project, row.task_id, data])?;
            }
            tx.execute(
                "INSERT INTO task_queue_log(project,actor,at_ms,before,after) VALUES(?1,?2,?3,?4,?5)",
                params![project, actor, aaa_common::util::now_ms() as i64, before, after],
            )?;
        }
        tx.commit()?;
        Ok(result)
    }

    pub(crate) fn archive_list(&self, project: &str) -> Result<Vec<ArchivedTask>> {
        let c = self.conn.lock().unwrap();
        // 짧은 번호를 행마다 따로 묻지 않는다(t-3499). 아직 번호가 없는 옛 행만 아래에서 매긴다.
        let mut st = c.prepare(
            "SELECT a.data, a.task_id, i.number FROM task_archive a
             LEFT JOIN task_ids i ON i.project=a.project AND i.task_id=a.task_id
             WHERE a.project=?1 ORDER BY a.task_id",
        )?;
        let rows = st
            .query_map([project], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(st);
        drop(c);
        rows.into_iter()
            .map(|(json, id, number)| {
                let mut row: ArchivedTask = serde_json::from_str(&json)?;
                row.task.short_id = Some(match number {
                    Some(n) if id == row.task_id => super::task_ids::short_task_id(n),
                    _ => self.task_short_id(project, &row.task_id)?,
                });
                Ok(row)
            })
            .collect()
    }
    pub(crate) fn archive_save(&self, project: &str, row: &ArchivedTask) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute("INSERT INTO task_archive(project,task_id,data) VALUES(?1,?2,?3) ON CONFLICT(project,task_id) DO UPDATE SET data=excluded.data",params![project,row.task_id,serde_json::to_string(row)?])?;
        Ok(())
    }

    /// 파일 제거를 확인한 판의 영수증만 확정한다. 이름 이전이 갱신한 본문과 선택은 유지한다.
    pub(crate) fn archive_commit_revision(&self, project: &str, revision: &str) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.prepare_cached(&commit_sql())?.execute(params![project, revision])?;
        Ok(())
    }

    /// 이미 자리를 가진 Open의 재개는 같은 자리다. Failed 재시작의 새 자리만 원자적으로 잡는다.
    pub(crate) fn thread_restart_claim(
        &self,
        project: &str,
        id: &str,
        machine_name: &str,
        admission: Option<&StartAdmission>,
    ) -> Result<()> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        let text: String =
            tx.query_row("SELECT data FROM threads WHERE project=?1 AND id=?2", params![project, id], |r| r.get(0))?;
        let mut rec: crate::orch::ThreadRec = serde_json::from_str(&text)?;
        let already_held = rec.status == aaa_proto::ThreadStatus::Open;
        if !rec.holds_slot()
            && let Some(policy) = admission
        {
            policy.check(&tx, project, Some(id))?;
        }
        // 자동화·기획 대화 thread는 실행 한도에 세지 않는다(holds_worker_slot과 같은 규칙, t-1255 결정 19)
        if rec.automation.is_none()
            && !rec.chat_only()
            && !rec.holds_slot()
            && let Some(limit) = crate::machine_reserve::max_threads_tx(&tx, &rec.machine_id)?.effective()
        {
            anyhow::ensure!(
                machine_slots(&tx, &rec.machine_id, Some((project, id)))? < limit,
                "start_wait: {machine_name} 실행 한도 {limit}. `aaa task reserve`로 예약한다"
            );
        }
        rec.launch_existing_slot = already_held;
        rec.launch_sent = false;
        rec.status = aaa_proto::ThreadStatus::Starting;
        tx.execute(
            "UPDATE threads SET status='starting',data=?3 WHERE project=?1 AND id=?2",
            params![project, id, serde_json::to_string(&rec)?],
        )?;
        tx.commit()?;
        Ok(())
    }
}

fn queue_rows(c: &Connection, project: &str) -> Result<Vec<TaskReservation>> {
    queue_select(c, "SELECT data FROM task_queue WHERE project=?1", project)
}

fn queue_select(c: &Connection, sql: &str, project: &str) -> Result<Vec<TaskReservation>> {
    let mut st = c.prepare_cached(sql)?;
    let texts = st.query_map([project], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut rows: Vec<TaskReservation> =
        texts.into_iter().map(|s| serde_json::from_str(&s)).collect::<serde_json::Result<_>>()?;
    rows.sort_by_key(|r| (r.position, r.created_ms, r.task_id.clone()));
    Ok(rows)
}

pub(super) fn queue_claim(tx: &Connection, project: &str, task: &str, block: &str, thread: &str) -> Result<()> {
    let mut rows = queue_rows(tx, project)?;
    let before = serde_json::to_string(&rows)?;
    let row = rows.iter_mut().find(|r| r.task_id == task).ok_or_else(|| anyhow::anyhow!("예약이 없다"))?;
    anyhow::ensure!(
        row.state == QueueState::Queued && row.approved_block == block,
        "예약이 취소·수정됐거나 이미 기동했다"
    );
    row.thread = Some(thread.to_string());
    row.launch_id = Some(format!("{project}/{thread}"));
    row.state = QueueState::Starting;
    row.updated_ms = aaa_common::util::now_ms();
    row.reason = "기동 선점".into();
    tx.execute(
        "UPDATE task_queue SET data=?3 WHERE project=?1 AND task_id=?2",
        params![project, task, serde_json::to_string(row)?],
    )?;
    tx.execute(
        "INSERT INTO task_queue_log(project,actor,at_ms,before,after) VALUES(?1,'host',?2,?3,?4)",
        params![project, aaa_common::util::now_ms() as i64, before, serde_json::to_string(&rows)?],
    )?;
    Ok(())
}

#[cfg(test)]
impl Db {
    pub(crate) fn test_archive_fault(&self, fail: bool) {
        self.conn.lock().unwrap().execute_batch(if fail {"CREATE TRIGGER deny_archive BEFORE INSERT ON task_archive BEGIN SELECT RAISE(FAIL,'archive fault'); END;"} else {"DROP TRIGGER deny_archive;"}).unwrap();
    }
}

#[cfg(test)]
impl Db {
    /// 앞 예약의 자리 대기 기록 직후 resolve가 완료되는 경합을 같은 DB 쓰기 경계에 고정한다.
    pub(crate) fn test_queue_release_on_wait(&self, project: &str, task: &str, thread: &str) {
        let quote = |s: &str| format!("'{}'", s.replace('\'', "''"));
        let (project, task, thread) = (quote(project), quote(task), quote(thread));
        self.conn
            .lock()
            .unwrap()
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER release_queue_slot AFTER UPDATE ON task_queue
                 WHEN NEW.project={project} AND NEW.task_id={task}
                   AND json_extract(NEW.data,'$.reason')='자리 대기'
                 BEGIN
                   UPDATE threads SET status='resolved',data=json_set(data,'$.status','resolved')
                   WHERE project={project} AND id={thread};
                 END;",
            ))
            .unwrap();
    }

    pub(crate) fn test_archive_finalize_fault(&self, fail: bool) {
        self.conn.lock().unwrap().execute_batch(if fail {"CREATE TRIGGER deny_archive_update BEFORE UPDATE ON task_archive BEGIN SELECT RAISE(FAIL,'archive finalize fault'); END;"} else {"DROP TRIGGER deny_archive_update;"}).unwrap();
    }
}
