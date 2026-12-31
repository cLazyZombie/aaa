//! 질문 ID의 영속 원장. 답한 것·post 보존 기간과 별개로 삭제하지 않아 순번을 재사용하지 않는다.
use super::*;
use crate::question_ids::Target;

impl Db {
    /// 보고가 돌아와도 폐기한 번호를 다시 열지 않는다. 이어갈 번호만 새 판·위치로 옮긴다.
    pub(crate) fn refresh_thread_question_ids(
        &self,
        project: &str,
        subject: &str,
        previous: &str,
        revision: &str,
        retained: &[(String, usize)],
    ) -> Result<()> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        tx.execute(
            "UPDATE question_ids SET revision='retired:' || id
             WHERE project=?1 AND kind='thread' AND subject=?2 AND revision IN (?3,?4)",
            params![project, subject, previous, revision],
        )?;
        for (id, position) in retained {
            let n = tx.execute(
                "UPDATE question_ids SET revision=?4,position=?5
                 WHERE project=?1 AND kind='thread' AND subject=?2 AND id=?3 AND revision='retired:' || id",
                params![project, subject, id, revision, *position as i64],
            )?;
            anyhow::ensure!(n == 1, "이어갈 질문 번호가 없다: {id}");
        }
        tx.execute(
            "UPDATE question_ids SET draft=NULL
             WHERE project=?1 AND kind='thread' AND subject=?2 AND revision='retired:' || id",
            params![project, subject],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// 독립 post로 한 번 식별한 요청은 나중의 thread 카드에 다시 붙이지 않는다.
    pub(crate) fn has_post_questions(&self, project: &str, subject: &str) -> Result<bool> {
        Ok(self.conn.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM question_ids WHERE project=?1 AND kind='post' AND subject=?2)",
            params![project, subject],
            |r| r.get(0),
        )?)
    }

    pub(crate) fn question_id(
        &self,
        project: &str,
        kind: &str,
        subject: &str,
        revision: &str,
        position: usize,
    ) -> Result<String> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        if let Some(id) = tx.query_row(
            "SELECT id FROM question_ids WHERE project=?1 AND kind=?2 AND subject=?3 AND revision=?4 AND position=?5",
            params![project, kind, subject, revision, position as i64], |r| r.get::<_, String>(0),
        ).optional()? { return Ok(id); }
        let n: u64 =
            tx.query_row("SELECT COALESCE(MAX(seq),999)+1 FROM question_ids WHERE project=?1", [project], |r| {
                r.get(0)
            })?;
        let id = format!("q-{n:04}");
        tx.execute(
            "INSERT INTO question_ids(project,seq,id,kind,subject,revision,position) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![project, n, id, kind, subject, revision, position as i64],
        )?;
        tx.commit()?;
        Ok(id)
    }

    pub(crate) fn question_target(&self, project: Option<&str>, id: &str) -> Result<Option<Target>> {
        let original = id;
        let canonical = aaa_proto::canonical_short_id(id, 'q');
        let id = canonical.as_deref().unwrap_or(id);
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare("SELECT project,id,kind,subject,revision,position,draft FROM question_ids WHERE (?1 IS NULL OR project=?1) AND id=?2")?;
        let mut rows = st.query(params![project, id])?;
        let Some(r) = rows.next()? else { return Ok(None) };
        let draft: Option<String> = r.get(6)?;
        let target = Target {
            project: r.get(0)?,
            id: r.get(1)?,
            kind: r.get(2)?,
            subject: r.get(3)?,
            revision: r.get(4)?,
            position: r.get::<_, i64>(5)? as usize,
            draft: draft.as_deref().map(serde_json::from_str).transpose()?,
        };
        anyhow::ensure!(rows.next()?.is_none(), "같은 질문 ID가 여러 프로젝트에 있다. 프로젝트를 지정한다");
        let legacy = c.query_row("SELECT 1 FROM questions WHERE id=?1", [original], |_| Ok(())).optional()?.is_some();
        anyhow::ensure!(
            !legacy || target.kind == "harness" && target.subject == original,
            "옛 확인창 ID와 질문 번호가 겹친다. 현재 표시한 질문 번호를 지정한다"
        );
        Ok(Some(target))
    }

    pub(crate) fn question_claim_draft(&self, target: &Target, answer: &aaa_proto::QuestionAnswerView) -> Result<bool> {
        let n = self.conn.lock().unwrap().execute(
            "UPDATE question_ids SET draft=?3 WHERE project=?1 AND id=?2 AND draft IS NULL AND revision=?4 AND position=?5",
            params![target.project, target.id, serde_json::to_string(answer)?, target.revision, target.position as i64],
        )?;
        Ok(n == 1)
    }

    pub(crate) fn question_clear_drafts(&self, project: &str, kind: &str, subject: &str, revision: &str) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE question_ids SET draft=NULL WHERE project=?1 AND kind=?2 AND subject=?3 AND revision=?4",
            params![project, kind, subject, revision],
        )?;
        Ok(())
    }

    pub(crate) fn question_set_draft(
        &self,
        target: &Target,
        answer: Option<&aaa_proto::QuestionAnswerView>,
    ) -> Result<()> {
        self.conn.lock().unwrap().execute(
            "UPDATE question_ids SET draft=?3 WHERE project=?1 AND id=?2 AND revision=?4 AND position=?5",
            params![
                target.project,
                target.id,
                answer.map(serde_json::to_string).transpose()?,
                target.revision,
                target.position as i64
            ],
        )?;
        Ok(())
    }
}

impl Db {
    /// 종료 도중 host가 멈춰도 이력 없는 카드 삭제나 낡은 번호 재사용이 생기지 않게 한 번에 확정한다.
    pub(crate) fn close_report_questions(
        &self,
        project: &str,
        revision: &str,
        thread_json: &str,
        record: &aaa_proto::AskRecord,
    ) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let updated = tx.execute(
            "UPDATE threads SET data=?3 WHERE project=?1 AND id=?2 AND status='resolved'
             AND COALESCE(json_extract(data, '$.report_hash'), '')=?4 AND json_extract(data, '$.question_answer') IS NULL",
            params![project, record.subject, thread_json, revision],
        )?;
        anyhow::ensure!(updated == 1, "종료할 보고가 바뀌었다");
        tx.execute(
            "UPDATE question_ids SET revision='retired:' || id,draft=NULL
             WHERE project=?1 AND kind='thread' AND subject=?2 AND revision=?3",
            params![project, record.subject, revision],
        )?;
        if !record.items.is_empty() {
            insert_closed_question(&tx, project, record)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// 질문 번호·thread 카드·철회 이력을 함께 저장한다. 부분 답을 받은 질문은 거둘 수 없다.
    pub(crate) fn withdraw_question(
        &self,
        target: &Target,
        remaining: &[aaa_proto::ThreadQuestion],
        thread_json: &str,
        record: &aaa_proto::AskRecord,
        actor: &str,
    ) -> Result<bool> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let retired = tx.execute(
            "UPDATE question_ids SET revision='withdrawn:' || id
             WHERE project=?1 AND id=?2 AND revision=?3 AND position=?4 AND draft IS NULL",
            params![target.project, target.id, target.revision, target.position as i64],
        )?;
        if retired == 0 {
            return Ok(false);
        }
        // 먼저 거둔 자리의 번호를 비웠으므로 남은 번호를 앞에서부터 한 칸씩 옮길 수 있다.
        for (position, item) in remaining.iter().enumerate().skip(target.position) {
            let moved = tx.execute(
                "UPDATE question_ids SET position=?5
                 WHERE project=?1 AND id=?2 AND revision=?3 AND position=?4",
                params![target.project, item.id, target.revision, position as i64 + 1, position as i64],
            )?;
            anyhow::ensure!(moved == 1, "남은 질문의 번호가 달라졌다");
        }
        let updated = tx.execute(
            "UPDATE threads SET data=?3,updated_at=?4 WHERE project=?1 AND id=?2 AND status='open'",
            params![target.project, target.subject, thread_json, record.done_ms as i64],
        )?;
        anyhow::ensure!(updated == 1, "철회할 thread가 열려 있지 않다");
        insert_closed_question(&tx, &target.project, record)?;
        tx.execute(
            "INSERT INTO audit(ts,actor,action,detail) VALUES(?1,?2,'question_withdraw',?3)",
            params![
                record.done_ms as i64,
                actor,
                format!(
                    "{}/{} {} · {}",
                    target.project,
                    target.subject,
                    target.id,
                    record.withdrawal_reason.as_deref().unwrap_or_default()
                )
            ],
        )?;
        tx.commit()?;
        Ok(true)
    }
}

fn insert_closed_question(tx: &rusqlite::Transaction<'_>, project: &str, record: &aaa_proto::AskRecord) -> Result<()> {
    tx.execute(
        "INSERT INTO asks(project,id,kind,subject,done_ms,data) VALUES(?1,?2,'question',?3,?4,?5)",
        params![project, record.id, record.subject, record.done_ms as i64, serde_json::to_string(record)?],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aaa_proto::{AskKind, AskRecord, QuestionAnswerView};
    use std::sync::Barrier;

    // 짧은 ID의 부분 답과 철회를 같은 행에 동시에 요청해도 하나만 확정한다.
    #[test]
    fn question_withdrawal_and_draft_claim_exclude_each_other() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let id = db.question_id("demo", "thread", "t-0001", "report", 0).unwrap();
        let target = db.question_target(Some("demo"), &id).unwrap().unwrap();
        db.thread_import("demo", "t-0001", "open", "{}").unwrap();
        let history = AskRecord {
            id: "history".into(),
            report_id: None,
            question_id: Some(id.clone()),
            kind: AskKind::Question,
            subject: target.subject.clone(),
            title: "제목".into(),
            asked_ms: 1,
            done_ms: 2,
            by: "coordinator".into(),
            summary: "질문 철회".into(),
            items: vec![],
            answer: None,
            withdrawal_reason: Some("새 지시".into()),
            body: None,
            files_base: None,
            revisions: vec![],
            thread: None,
            correction: None,
        };
        let answer = QuestionAnswerView {
            delivery: None,
            delivery_reason: None,
            implementation_model: None,
            picks: vec![Some(0)],
            text: None,
            comments: vec![],
            summary: "A".into(),
            by: "CLI".into(),
            at_ms: 2,
        };
        let gate = Barrier::new(3);
        let (withdrawn, answered) = std::thread::scope(|s| {
            let withdraw = s.spawn(|| {
                gate.wait();
                db.withdraw_question(&target, &[], r#"{"questions":[]}"#, &history, "local:cli@coord").unwrap()
            });
            let answer = s.spawn(|| {
                gate.wait();
                db.question_claim_draft(&target, &answer).unwrap()
            });
            gate.wait();
            (withdraw.join().unwrap(), answer.join().unwrap())
        });
        assert_ne!(withdrawn, answered);
        let target = db.question_target(Some("demo"), &id).unwrap().unwrap();
        let archived = db.ask_list("demo").unwrap();
        assert_eq!(target.draft.is_some(), answered);
        assert_eq!(target.revision.starts_with("withdrawn:"), withdrawn);
        assert_eq!(archived.len(), usize::from(withdrawn));
        let thread = db.thread_get("demo", "t-0001").unwrap().unwrap();
        assert_eq!(thread, if withdrawn { r#"{"questions":[]}"# } else { "{}" });
        assert_eq!(db.audit_actions().len(), usize::from(withdrawn));
    }
}
