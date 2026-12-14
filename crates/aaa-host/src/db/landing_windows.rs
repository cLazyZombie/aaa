use super::*;
use aaa_common::util;
use aaa_proto::FrontResponse;

pub(crate) struct LandingTarget<'a> {
    pub project: &'a str,
    pub thread: &'a str,
    pub repo: &'a str,
    pub candidate: &'a str,
    pub base: &'a str,
}

pub(crate) struct LandingWindow {
    id: String,
    pub repo: String,
    pub candidate: String,
    pub base: String,
    pub issued_ms: u64,
}

impl LandingWindow {
    pub(crate) fn response(self, project: &str, thread: &str) -> FrontResponse {
        FrontResponse::LandingWindow {
            window: self.id,
            project: project.into(),
            thread: thread.into(),
            repo: self.repo,
            candidate: self.candidate,
            base: self.base,
            issued_ms: self.issued_ms,
        }
    }
}

fn open_window(conn: &Connection, project: &str, thread: &str) -> Result<Option<LandingWindow>> {
    Ok(conn
        .query_row(
            "SELECT id,repo,candidate,base,issued_ms FROM landing_windows
             WHERE project=?1 AND thread=?2 AND closed_ms IS NULL",
            [project, thread],
            |r| {
                Ok(LandingWindow {
                    id: r.get(0)?,
                    repo: r.get(1)?,
                    candidate: r.get(2)?,
                    base: r.get(3)?,
                    issued_ms: r.get(4)?,
                })
            },
        )
        .optional()?)
}

impl Db {
    pub(crate) fn landing_window(&self, project: &str, thread: &str) -> Result<Option<LandingWindow>> {
        open_window(&self.conn.lock().unwrap(), project, thread)
    }

    /// 후보 교체는 닫기와 새 발급을 한 transaction에서 한다. 새 창이 열려 있으면 대기는 이어진다.
    pub(crate) fn landing_window_closed_since(
        &self,
        project: &str,
        thread: &str,
        repo: &str,
        received: u64,
    ) -> Result<bool> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare_cached(
            "SELECT 1 FROM landing_windows
             WHERE project=?1 AND thread=?2 AND repo=?3 AND closed_ms>=?4
               AND NOT EXISTS (
                 SELECT 1 FROM landing_windows
                 WHERE project=?1 AND thread=?2 AND repo=?3 AND closed_ms IS NULL
               )
             LIMIT 1",
        )?;
        Ok(st.exists(params![project, thread, repo, received])?)
    }

    pub(crate) fn grant_landing_window(&self, target: &LandingTarget<'_>, actor: &str) -> Result<LandingWindow> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let LandingTarget { project, thread, repo, candidate, base } = *target;
        anyhow::ensure!(
            tx.query_row("SELECT status FROM threads WHERE project=?1 AND id=?2", [project, thread], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .as_deref()
                == Some("open"),
            "착지 창을 기록하기 전에 thread가 닫혔다"
        );
        if let Some(current) = open_window(&tx, project, thread)?
            && current.repo == repo
            && current.candidate == candidate
            && current.base == base
        {
            return Ok(current);
        }
        let id = util::new_id();
        let now = util::now_ms();
        tx.execute(
            "UPDATE landing_windows SET closed_ms=?3 WHERE project=?1 AND thread=?2 AND closed_ms IS NULL",
            params![project, thread, now],
        )?;
        tx.execute(
            "INSERT INTO landing_windows(id,project,thread,repo,candidate,base,issued_by,issued_ms)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![id, project, thread, repo, candidate, base, actor, now],
        )?;
        tx.commit()?;
        Ok(LandingWindow { id, repo: repo.into(), candidate: candidate.into(), base: base.into(), issued_ms: now })
    }

    pub(crate) fn close_landing_window(&self, project: &str, thread: &str, id: &str) -> Result<bool> {
        Ok(self.conn.lock().unwrap().execute(
            "UPDATE landing_windows SET closed_ms=?4
             WHERE project=?1 AND thread=?2 AND id=?3 AND closed_ms IS NULL",
            params![project, thread, id, util::now_ms()],
        )? == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_survives_db_reopen_but_not_thread_reopen() {
        let root = std::env::temp_dir().join(format!("aaa-landing-{}", util::new_id()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("host.db");
        let db = Db::open(&path).unwrap();
        let target = LandingTarget {
            project: "demo",
            thread: "t-0001",
            repo: "repo",
            candidate: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            base: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        };
        assert!(db.thread_import(target.project, target.thread, "open", "{}").unwrap());
        let window = db.grant_landing_window(&target, "coordinator").unwrap();
        drop(db);

        let db = Db::open(&path).unwrap();
        let read = || db.landing_window(target.project, target.thread).unwrap();
        assert_eq!(read().unwrap().id, window.id);
        assert!(db.thread_save(target.project, target.thread, "resolved", "{}").unwrap());
        assert!(db.thread_save(target.project, target.thread, "open", "{}").unwrap());
        assert!(read().is_none(), "thread를 다시 열어도 옛 착지 창은 닫혀 있다");
        drop(db);
        std::fs::remove_dir_all(root).unwrap();
    }
}
