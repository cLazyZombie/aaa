//! 음성 소식(`/changes`)의 재료. 읽기만 한다.
use super::*;

/// 흐름 사건에서 소식이 되는 것. 나머지는 알림함 항목이 같은 일을 이미 말한다
const FLOW_NEWS: &str = "(kind IN ('thread_started','deployment_finished','message_unknown','message_accepted_late')
      OR (thread IS NULL AND (kind LIKE 'ci\\_%' ESCAPE '\\' OR kind LIKE 'git\\_%' ESCAPE '\\')
          AND kind NOT LIKE '%\\_query\\_failing' ESCAPE '\\'))";

/// 착지 창이 열리거나 닫힌 일
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LandingRow {
    pub project: String,
    pub thread: String,
    pub repo: String,
    pub candidate: String,
    pub base: String,
    pub issued_ms: u64,
    pub closed_ms: Option<u64>,
}

impl Db {
    /// (흐름 사건, 알림함)의 지금 끝 번호
    pub(crate) fn news_heads(&self, project: &str) -> Result<(u64, u64)> {
        let c = self.conn.lock().unwrap();
        let flow: i64 =
            c.query_row("SELECT COALESCE(MAX(seq),0) FROM flow_events WHERE project=?1", [project], |r| r.get(0))?;
        let inbox: i64 =
            c.query_row("SELECT COALESCE(MAX(number),0) FROM inbox_ids WHERE project=?1", [project], |r| r.get(0))?;
        Ok((flow as u64, inbox as u64))
    }

    /// 그 시각 뒤 첫 기록의 바로 앞 번호. 자리 값에 없던 프로젝트를 처음 볼 때 쓴다. 늦게 저장된 이른 시각의 기록이
    /// 뒤 번호를 받을 수 있어 「그 시각까지의 끝 번호」로는 빠뜨린다
    pub(crate) fn news_marks_at(&self, project: &str, at_ms: u64) -> Result<(u64, u64)> {
        let c = self.conn.lock().unwrap();
        let flow: i64 = c.query_row(
            "SELECT COALESCE((SELECT MIN(seq)-1 FROM flow_events WHERE project=?1 AND at_ms>?2),
                             (SELECT MAX(seq) FROM flow_events WHERE project=?1), 0)",
            params![project, at_ms as i64],
            |r| r.get(0),
        )?;
        let inbox: i64 = c.query_row(
            "SELECT COALESCE((SELECT MIN(n.number)-1 FROM inbox_ids n JOIN inbox i ON i.id=n.item_id
                              WHERE n.project=?1 AND i.created_at>?2),
                             (SELECT MAX(number) FROM inbox_ids WHERE project=?1), 0)",
            params![project, at_ms as i64],
            |r| r.get(0),
        )?;
        Ok((flow as u64, inbox as u64))
    }

    /// `after`보다 뒤이고 `head`까지인 소식 사건(번호순)
    pub(crate) fn news_flow(
        &self,
        project: &str,
        after: u64,
        head: u64,
        limit: usize,
    ) -> Result<Vec<aaa_proto::FlowEvent>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(&format!(
            "SELECT project,seq,at_ms,boot_id,kind,thread,role,profile,machine,evidence,detail,repo,actor
             FROM flow_events WHERE project=?1 AND seq>?2 AND seq<=?3 AND {FLOW_NEWS} ORDER BY seq LIMIT ?4"
        ))?;
        let rows = st.query_map(params![project, after as i64, head as i64, limit as i64], Self::flow_from)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// `after`보다 뒤이고 `head`까지인 알림함 항목(번호순). 끝낸 항목도 준다
    pub(crate) fn news_inbox(
        &self,
        project: &str,
        after: u64,
        head: u64,
        limit: usize,
    ) -> Result<Vec<(u64, aaa_proto::InboxItem)>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            "SELECT n.number, i.data FROM inbox_ids n JOIN inbox i ON i.id=n.item_id
             WHERE n.project=?1 AND n.number>?2 AND n.number<=?3 ORDER BY n.number LIMIT ?4",
        )?;
        let rows = st
            .query_map(params![project, after as i64, head as i64, limit as i64], |r| {
                Ok((r.get::<_, i64>(0)? as u64, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(n, data)| {
                let mut item: aaa_proto::InboxItem = serde_json::from_str(&data)?;
                item.short_id = Some(format!("i-{n:04}"));
                Ok((n, item))
            })
            .collect()
    }

    fn landing_from(r: &rusqlite::Row) -> rusqlite::Result<LandingRow> {
        Ok(LandingRow {
            project: r.get(0)?,
            thread: r.get(1)?,
            repo: r.get(2)?,
            candidate: r.get(3)?,
            base: r.get(4)?,
            issued_ms: r.get::<_, i64>(5)? as u64,
            closed_ms: r.get::<_, Option<i64>>(6)?.map(|v| v as u64),
        })
    }

    /// 열린 착지 창 전부와 최근에 닫힌 `recent`개(새것부터)
    pub(crate) fn landing_list(&self, project: &str, recent: u32) -> Result<(Vec<LandingRow>, Vec<LandingRow>)> {
        let c = self.conn.lock().unwrap();
        let mut open = c.prepare(
            "SELECT project,thread,repo,candidate,base,issued_ms,closed_ms FROM landing_windows
             WHERE project=?1 AND closed_ms IS NULL ORDER BY issued_ms",
        )?;
        let open = open.query_map([project], Self::landing_from)?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut closed = c.prepare(
            "SELECT project,thread,repo,candidate,base,issued_ms,closed_ms FROM landing_windows
             WHERE project=?1 AND closed_ms IS NOT NULL ORDER BY closed_ms DESC, issued_ms DESC LIMIT ?2",
        )?;
        let closed =
            closed.query_map(params![project, recent], Self::landing_from)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((open, closed))
    }

    /// (`after`, `until`] 사이에 닫힌 착지 창. 후보를 바꾸느라 닫고 곧바로 다시 연 것은 뺀다
    pub(crate) fn landing_closed_between(&self, after: u64, until: u64) -> Result<Vec<LandingRow>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            "SELECT project,thread,repo,candidate,base,issued_ms,closed_ms FROM landing_windows w
             WHERE closed_ms>?1 AND closed_ms<=?2 AND NOT EXISTS (
               SELECT 1 FROM landing_windows n
               WHERE n.project=w.project AND n.thread=w.thread AND n.issued_ms=w.closed_ms AND n.id<>w.id)
             ORDER BY closed_ms",
        )?;
        let rows = st.query_map(params![after as i64, until as i64], Self::landing_from)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// `since`부터 그 thread의 커밋이 그 저장소(끝 이름)의 main에 올라온 소식이 있나
    pub(crate) fn main_pushed(&self, project: &str, thread: &str, repo: &str, since: u64) -> Result<bool> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            "SELECT repo FROM flow_events WHERE project=?1 AND at_ms>=?2 AND kind='git_pushed' AND thread IS NULL
               AND (instr(detail,'\"branch\":\"main\"')>0 OR instr(detail,'\"branch\":\"master\"')>0)
               AND instr(detail,?3)>0",
        )?;
        let rows = st
            .query_map(params![project, since as i64, format!("\"{thread}\"")], |r| r.get::<_, Option<String>>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.iter().flatten().any(|r| crate::brief_text::repo_leaf(r) == repo))
    }

    /// 그 thread가 마지막으로 받은 착지 창
    pub(crate) fn landing_last(&self, project: &str, thread: &str) -> Result<Option<LandingRow>> {
        let c = self.conn.lock().unwrap();
        Ok(c.query_row(
            "SELECT project,thread,repo,candidate,base,issued_ms,closed_ms FROM landing_windows
             WHERE project=?1 AND thread=?2 ORDER BY issued_ms DESC LIMIT 1",
            [project, thread],
            Self::landing_from,
        )
        .optional()?)
    }

    pub(crate) fn message_accepted(&self, project: &str, message: &str) -> Result<bool> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT 1 FROM messages WHERE project=?1 AND id=?2 AND state='accepted'")?;
        Ok(st.exists([project, message])?)
    }
}

#[cfg(test)]
impl Db {
    /// 감사 기록과 찾기 색인을 뺀 모든 표의 내용(시험용). 조회가 아무것도 바꾸지 않는지 견준다
    pub(crate) fn dump(&self) -> std::collections::BTreeMap<String, Vec<String>> {
        let c = self.conn.lock().unwrap();
        let mut names = c.prepare("SELECT name FROM sqlite_master WHERE type='table'").unwrap();
        let names: Vec<String> = names.query_map([], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect();
        let kept = |n: &String| n != "audit" && !n.starts_with("work_record") && !n.starts_with("sqlite_");
        names
            .into_iter()
            .filter(kept)
            .map(|name| {
                let mut st = c.prepare(&format!("SELECT * FROM \"{name}\"")).unwrap();
                let width = st.column_count();
                let rows = st
                    .query_map([], |r| {
                        Ok((0..width).map(|i| format!("{:?}", r.get_ref(i).unwrap())).collect::<Vec<_>>().join("|"))
                    })
                    .unwrap()
                    .map(|r| r.unwrap())
                    .collect();
                (name, rows)
            })
            .collect()
    }

    pub(crate) fn run(&self, sql: &str) {
        self.conn.lock().unwrap().execute_batch(sql).unwrap();
    }
}
