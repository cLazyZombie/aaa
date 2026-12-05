//! agy 실행의 구독 귀속. 연결이 끊기거나 Spawn 응답이 늦어도 같은 실행을 복구한다.

use anyhow::{Result, ensure};
use rusqlite::OptionalExtension;
use rusqlite::{Connection, params};

use super::Db;

/// 새 thread 승인 및 기동에서 호출한다. 이미 쓴 행은 같은 실행의 미결 기록이어야 한다.
pub(crate) fn record_launch(conn: &Connection, subscription: &str, machine: &str, run: &str) -> Result<()> {
    let changed = conn.execute(
        "INSERT INTO agy_slots(subscription,machine,run) VALUES(?1,?2,?3) ON CONFLICT(run) DO NOTHING",
        params![subscription, machine, run],
    )?;
    if changed == 0 {
        let pending = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM agy_slots WHERE subscription=?1 AND machine=?2 AND run=?3 AND pane IS NULL)",
            params![subscription, machine, run],
            |r| r.get::<_, bool>(0),
        )?;
        ensure!(pending, "이 agy 작업의 기동 기록이 다른 머신·구독 또는 pane에 묶여 있다");
    }
    Ok(())
}

impl Db {
    pub(crate) fn agy_pane_subscription(&self, machine: &str, pane: &str) -> Result<Option<String>> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(
                "SELECT subscription FROM agy_slots WHERE machine=?1 AND pane=?2",
                params![machine, pane],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(crate) fn record_agy_launch(&self, subscription: &str, machine: &str, run: &str) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        record_launch(&tx, subscription, machine, run)?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn bind_agy_launch(&self, machine: &str, run: &str, pane: &str) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let changed = conn.execute(
            "UPDATE agy_slots SET pane=?3 WHERE machine=?1 AND run=?2 AND (pane IS NULL OR pane=?3)",
            params![machine, run, pane],
        )?;
        ensure!(changed == 1, "이 agy 작업의 기동 기록이 없거나 다른 pane에 묶여 있다");
        Ok(())
    }

    pub(crate) fn cancel_agy_launch(&self, machine: &str, run: &str) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM agy_slots WHERE machine=?1 AND run=?2 AND pane IS NULL", params![machine, run])?;
        Ok(())
    }

    pub(crate) fn remove_agy_pane(&self, machine: &str, pane: &str) -> Result<()> {
        self.conn
            .lock()
            .unwrap()
            .execute("DELETE FROM agy_slots WHERE machine=?1 AND pane=?2", params![machine, pane])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_runs_survive_upgrade_and_share_a_subscription() {
        let path = std::env::temp_dir().join(format!("agy-runs-{}", aaa_common::util::new_id()));
        let old = Connection::open(&path).unwrap();
        old.execute_batch(
            "CREATE TABLE agy_slots(
               subscription TEXT PRIMARY KEY, machine TEXT NOT NULL, run TEXT NOT NULL UNIQUE, pane TEXT UNIQUE);
             INSERT INTO agy_slots VALUES('personal','mac-a','first/t-0001','pane-a');
             INSERT INTO agy_slots VALUES('other','mac-a','second/t-0001',NULL);",
        )
        .unwrap();
        drop(old);

        let db = Db::open(&path).unwrap();
        assert_eq!(db.agy_pane_subscription("mac-a", "pane-a").unwrap().as_deref(), Some("personal"));
        db.bind_agy_launch("mac-a", "second/t-0001", "pane-other").unwrap();
        assert_eq!(db.agy_pane_subscription("mac-a", "pane-other").unwrap().as_deref(), Some("other"));
        db.record_agy_launch("personal", "mac-b", "third/t-0001").unwrap();
        db.record_agy_launch("personal", "mac-a", "first/t-0002").unwrap();
        db.bind_agy_launch("mac-a", "first/t-0002", "pane-b").unwrap();
        drop(db);

        let db = Db::open(&path).unwrap();
        db.record_agy_launch("personal", "mac-b", "third/t-0001").unwrap();
        assert!(db.record_agy_launch("other", "mac-b", "third/t-0001").is_err());
        assert!(db.record_agy_launch("personal", "mac-a", "third/t-0001").is_err());
        assert!(db.bind_agy_launch("mac-b", "third/t-0001", "pane-b").is_err());
        db.bind_agy_launch("mac-b", "third/t-0001", "pane-c").unwrap();
        db.bind_agy_launch("mac-a", "first/t-0001", "pane-a").unwrap();
        assert!(db.bind_agy_launch("mac-a", "first/t-0001", "wrong-pane").is_err());
        db.cancel_agy_launch("mac-a", "first/t-0001").unwrap();
        db.remove_agy_pane("mac-b", "pane-a").unwrap();
        assert_eq!(db.agy_pane_subscription("mac-a", "pane-a").unwrap().as_deref(), Some("personal"));
        db.remove_agy_pane("mac-a", "pane-a").unwrap();
        assert_eq!(db.agy_pane_subscription("mac-a", "pane-a").unwrap(), None);
        assert_eq!(db.agy_pane_subscription("mac-a", "pane-b").unwrap().as_deref(), Some("personal"));
        assert_eq!(db.agy_pane_subscription("mac-b", "pane-c").unwrap().as_deref(), Some("personal"));
        db.record_agy_launch("personal", "mac-a", "first/t-0001").unwrap();
        db.cancel_agy_launch("mac-a", "first/t-0001").unwrap();
        assert!(db.bind_agy_launch("mac-a", "first/t-0001", "pane-d").is_err());
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
}
