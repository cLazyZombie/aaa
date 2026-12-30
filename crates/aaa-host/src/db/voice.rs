//! 음성 API로 온 말과 coordinator가 적은 답.

use super::*;

/// 이보다 오래된 요청은 새 요청을 넣을 때 지운다
const KEEP_MS: u64 = 30 * 24 * 3600 * 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VoiceRow {
    pub id: String,
    pub project: String,
    pub sha: String,
    /// 보낸 coordinator pane
    pub pane: String,
    /// `sending`·`sent`·`unknown`(쳤지만 받았는지 모른다)
    pub delivery: String,
    /// 대화 기록에서 한 번이라도 봤다
    pub seen: bool,
    /// coordinator가 적은 상태와 답
    pub state: Option<String>,
    pub answer: Option<String>,
    pub thread: Option<String>,
    pub created_ms: u64,
    pub updated_ms: u64,
}

pub(crate) struct NewVoice<'a> {
    pub id: &'a str,
    pub key: &'a str,
    pub project: &'a str,
    pub sha: &'a str,
    pub pane: &'a str,
    pub now: u64,
}

const COLS: &str = "id,project,sha,pane,delivery,seen,state,answer,thread,created_ms,updated_ms";

fn row(r: &rusqlite::Row) -> rusqlite::Result<VoiceRow> {
    Ok(VoiceRow {
        id: r.get(0)?,
        project: r.get(1)?,
        sha: r.get(2)?,
        pane: r.get(3)?,
        delivery: r.get(4)?,
        seen: r.get(5)?,
        state: r.get(6)?,
        answer: r.get(7)?,
        thread: r.get(8)?,
        created_ms: r.get(9)?,
        updated_ms: r.get(10)?,
    })
}

impl Db {
    pub(crate) fn voice_by_key(&self, key: &str) -> Result<Option<VoiceRow>> {
        let c = self.conn.lock().unwrap();
        Ok(c.query_row(&format!("SELECT {COLS} FROM voice_requests WHERE key=?1"), [key], row).optional()?)
    }

    pub(crate) fn voice_by_id(&self, id: &str) -> Result<Option<VoiceRow>> {
        let c = self.conn.lock().unwrap();
        Ok(c.query_row(&format!("SELECT {COLS} FROM voice_requests WHERE id=?1"), [id], row).optional()?)
    }

    /// 치기 전에 적는다: 치는 중 host가 끝나도 같은 key가 다시 가지 않는다. 읽어 간 되읽기(`asked`)를 이 말에 함께 쓰고(`heard=2`)
    /// 쓴 것을 돌려준다. 다시 읽어도 되살아나지 않고, 그 사이 글이 바뀌었거나 이미 쓴 것은 빠진다
    pub(crate) fn voice_insert(&self, new: &NewVoice, asked: &[(String, u64)]) -> Result<Vec<String>> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        tx.execute("DELETE FROM voice_requests WHERE created_ms<?1", [new.now.saturating_sub(KEEP_MS)])?;
        tx.execute(
            "INSERT INTO voice_requests(id,key,project,sha,pane,delivery,created_ms,updated_ms)
             VALUES(?1,?2,?3,?4,?5,'sending',?6,?6)",
            params![new.id, new.key, new.project, new.sha, new.pane, new.now],
        )?;
        let mut spent = Vec::new();
        for (id, updated) in asked {
            let hit = tx.execute(
                "UPDATE voice_requests SET heard=2 WHERE id=?1 AND state='needs_user' AND heard=1 AND updated_ms=?2 AND project=?3",
                params![id, updated, new.project],
            )?;
            if hit == 1 {
                spent.push(id.clone());
            }
        }
        tx.commit()?;
        Ok(spent)
    }

    pub(crate) fn voice_delivery(&self, id: &str, delivery: &str) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute("UPDATE voice_requests SET delivery=?2 WHERE id=?1", [id, delivery])?;
        Ok(())
    }

    pub(crate) fn voice_seen(&self, id: &str) -> Result<()> {
        self.conn.lock().unwrap().execute("UPDATE voice_requests SET seen=1 WHERE id=?1", [id])?;
        Ok(())
    }

    /// 한 글자도 치지 않은 요청을 거둔다(같은 key로 다시 보낼 수 있다). 이 말에 쓴 되읽기는 다음 말에 쓸 수 있게 되돌린다
    pub(crate) fn voice_forget(&self, id: &str, spent: &[String]) -> Result<()> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        tx.execute("DELETE FROM voice_requests WHERE id=?1", [id])?;
        for id in spent {
            tx.execute("UPDATE voice_requests SET heard=1 WHERE id=?1 AND state='needs_user' AND heard=2", [id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 확인 표시로 이미 나간 번호에 새 되읽기를 적으려 하면 적지 않고 거짓을 준다: 나간 표시가 새 글의 확인으로 읽힌다.
    /// 그 번호는 앞 글도 버리려던 것이므로 되돌아와 확인으로 쓰이지 않게 한다(`heard=3`)
    pub(crate) fn voice_answer(
        &self,
        id: &str,
        state: &str,
        answer: &str,
        thread: Option<&str>,
        now: u64,
    ) -> Result<bool> {
        let c = self.conn.lock().unwrap();
        if state == "needs_user" && c.execute("UPDATE voice_requests SET heard=3 WHERE id=?1 AND heard>=2", [id])? == 1
        {
            return Ok(false);
        }
        c.execute(
            "UPDATE voice_requests SET state=?2,answer=?3,thread=COALESCE(?4,thread),updated_ms=?5,
             heard=CASE WHEN heard>=2 THEN heard ELSE 0 END WHERE id=?1",
            params![id, state, answer, thread, now],
        )?;
        Ok(true)
    }

    /// 되읽은 글(`needs_user`)을 부른 쪽이 읽어 갔다. 읽은 뒤 글이 바뀌었으면(`updated`) 읽은 것이 아니다
    pub(crate) fn voice_heard(&self, id: &str, updated: u64) -> Result<()> {
        let c = self.conn.lock().unwrap();
        c.execute(
            "UPDATE voice_requests SET heard=1 WHERE id=?1 AND state='needs_user' AND updated_ms=?2 AND heard=0",
            params![id, updated],
        )?;
        Ok(())
    }

    /// 본문과 프로젝트를 읽기 전에 찍는다. voice_insert가 해당 프로젝트만 쓴다.
    /// 읽어 간 뒤 아직 다음 말이 없던 되읽기와 그 글을 적은 때(새것부터)
    pub(crate) fn voice_awaiting(&self) -> Result<Vec<(String, u64)>> {
        let c = self.conn.lock().unwrap();
        let mut q = c.prepare(
            "SELECT id,updated_ms FROM voice_requests WHERE state='needs_user' AND heard=1
             ORDER BY updated_ms DESC",
        )?;
        Ok(q.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    }

    /// 이 pane의 coordinator가 음성 답을 적은 적이 있다(안내를 안다)
    pub(crate) fn voice_versed(&self, pane: &str) -> Result<bool> {
        let c = self.conn.lock().unwrap();
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM voice_requests WHERE pane=?1 AND state IS NOT NULL)",
            [pane],
            |r| r.get(0),
        )?)
    }

    pub(crate) fn voice_last(&self) -> Result<Option<u64>> {
        let c = self.conn.lock().unwrap();
        Ok(c.query_row("SELECT MAX(created_ms) FROM voice_requests", [], |r| r.get(0))?)
    }
}
