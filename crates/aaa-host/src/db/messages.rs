//! thread에 보낸 말과 답 전달 상태.

use super::*;

pub(crate) enum MessageWithdrawal {
    Withdrawn(Option<aaa_proto::InboxItem>),
    Ineligible,
    NotWaiting(String),
}

impl Db {
    /// 답과 아직 쓰지 않은 메시지는 같이 확정한다. 어느 쪽이든 실패하면 질문은 열린 채다.
    pub(crate) fn save_card_answer(
        &self,
        thread_json: &str,
        pending: &crate::answer_delivery::PendingAnswer,
        state: &str,
    ) -> Result<()> {
        let m = &pending.message;
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        anyhow::ensure!(
            tx.execute(
                "UPDATE threads SET data=?3, updated_at=?4 WHERE project=?1 AND id=?2 AND status='open'",
                params![m.project, m.thread, thread_json, aaa_common::util::now_ms() as i64],
            )? == 1,
            "열린 질문을 저장하지 못했다"
        );
        tx.execute(
            "INSERT INTO messages(id,project,thread,state,data,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
            params![m.id, m.project, m.thread, state, serde_json::to_string(pending)?, m.created_at_ms],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn insert_queued_message(
        &self,
        message: &aaa_proto::MessageView,
        coordinator_instruction: bool,
    ) -> Result<()> {
        let data = serde_json::to_string(message)?;
        let c = self.conn.lock().unwrap();
        c.execute(
            "INSERT INTO messages(id,project,thread,state,data,created_at,coordinator_instruction)
             VALUES(?1,?2,?3,'queued',?4,?5,?6)",
            params![message.id, message.project, message.thread, data, message.created_at_ms, coordinator_instruction],
        )?;
        Ok(())
    }

    pub(crate) fn withdraw_waiting_message(&self, project: &str, id: &str) -> Result<MessageWithdrawal> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        // 대기 상태에서는 철회와 전송 직전 claim 중 먼저 바꾼 쪽만 성공한다.
        let thread: Option<String> = tx
            .query_row(
                "UPDATE messages SET state='message_withdrawn'
                 WHERE project=?1 AND id=?2 AND state IN ('message_waiting','message_held')
                   AND coordinator_instruction=1 RETURNING thread",
                params![project, id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(thread) = thread else {
            let state = tx
                .query_row(
                    "SELECT state FROM messages WHERE project=?1 AND id=?2 AND coordinator_instruction=1",
                    params![project, id],
                    |r| r.get(0),
                )
                .optional()?;
            return Ok(state.map_or(MessageWithdrawal::Ineligible, MessageWithdrawal::NotWaiting));
        };
        let item = Self::update_waiting_input_notice(
            &tx,
            project,
            &thread,
            id,
            "message withdrawn",
            &format!("{thread}: {id} · 메시지 철회됨"),
        )?;
        tx.commit()?;
        Ok(MessageWithdrawal::Withdrawn(item))
    }

    /// 전환 전 행만 새 pane에 묶는다. 이미 보류하거나 입력을 시작한 행은 되살리지 않는다.
    pub(crate) fn bind_restarted_answer(&self, id: &str, data: &str) -> Result<()> {
        let c = self.conn.lock().unwrap();
        anyhow::ensure!(
            c.execute(
                "UPDATE messages SET state='answer_waiting',data=?2 WHERE id=?1 AND state='answer_restart'",
                params![id, data],
            )? == 1,
            "{id}의 모델 전환 대기 기록이 바뀌었다"
        );
        Ok(())
    }

    pub(crate) fn delivery_waiting(&self, id: &str, state: &str) -> Result<bool> {
        Ok(self.conn.lock().unwrap().query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1 AND state=?2)",
            params![id, state],
            |row| row.get(0),
        )?)
    }

    pub(crate) fn advance_waiting_answer(&self, id: &str, expected: &str, state: &str) -> Result<bool> {
        let c = self.conn.lock().unwrap();
        Ok(c.execute("UPDATE messages SET state=?2 WHERE id=?1 AND state=?3", params![id, state, expected])? == 1)
    }

    pub(crate) fn advance_waiting_message(&self, id: &str, state: &str) -> Result<bool> {
        let c = self.conn.lock().unwrap();
        Ok(c.execute("UPDATE messages SET state=?2 WHERE id=?1 AND state='message_waiting'", params![id, state])? == 1)
    }

    pub(crate) fn hold_waiting_message(
        &self,
        project: &str,
        thread: &str,
        id: &str,
        summary: &str,
    ) -> Result<Option<aaa_proto::InboxItem>> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        if tx.execute("UPDATE messages SET state='message_held' WHERE id=?1 AND state='message_waiting'", [id])? != 1 {
            return Ok(None);
        }
        let item = Self::update_waiting_input_notice(&tx, project, thread, id, "message held", summary)?;
        tx.commit()?;
        Ok(item)
    }

    pub(crate) fn pending_deliveries(&self, project: &str) -> Result<Vec<(String, String)>> {
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            "SELECT state,data FROM messages WHERE project=?1 AND state IN ('answer_waiting','answer_restart','message_waiting')
             ORDER BY created_at,rowid",
        )?;
        let rows = st.query_map([project], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// 이 thread에 보낸 말 가운데 전달하지 못했거나 `since_ms`(마지막 보고) 뒤에 보낸 것이 있나. 철회한 말은 세지 않는다.
    pub(crate) fn thread_input_unsettled(&self, project: &str, thread: &str, since_ms: u64) -> Result<bool> {
        let c = self.conn.lock().unwrap();
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM messages WHERE project=?1 AND thread=?2 AND state<>'message_withdrawn'
               AND (state NOT IN ('accepted','unknown') OR created_at>=?3))",
            params![project, thread, since_ms],
            |r| r.get(0),
        )?)
    }

    /// 이 thread가 coordinator에게 보낸 요청 post 가운데 아직 끝내지 않은 것이 있나
    pub(crate) fn thread_request_open(&self, project: &str, thread: &str) -> Result<bool> {
        let c = self.conn.lock().unwrap();
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM inbox WHERE project=?1 AND done=0 AND kind='post' AND subject=?2
               AND event IN ('post request','post request for user'))",
            params![project, thread],
            |r| r.get(0),
        )?)
    }

    #[cfg(test)]
    pub(crate) fn pending_answers(&self, project: &str) -> Result<Vec<String>> {
        let c = self.conn.lock().unwrap();
        let mut st =
            c.prepare("SELECT data FROM messages WHERE project=?1 AND state='answer_waiting' ORDER BY created_at,id")?;
        let rows = st.query_map([project], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub(crate) fn revise_waiting_input_notice(
        &self,
        project: &str,
        thread: &str,
        message: &str,
        event: &str,
        summary: &str,
    ) -> Result<Option<aaa_proto::InboxItem>> {
        let c = self.conn.lock().unwrap();
        Self::update_waiting_input_notice(&c, project, thread, message, event, summary)
    }

    fn update_waiting_input_notice(
        conn: &Connection,
        project: &str,
        thread: &str,
        message: &str,
        event: &str,
        summary: &str,
    ) -> Result<Option<aaa_proto::InboxItem>> {
        let data: Option<String> = conn
            .query_row(
                "UPDATE inbox SET event=?5, data=json_set(data,'$.event',?5,'$.summary',?6)
                 WHERE project=?1 AND subject=?2 AND kind='thread-state'
                   AND (event IN (?3,?7) OR (event='message held' AND ?5='message withdrawn'))
                   AND instr(json_extract(data,'$.summary'),?4)=1 RETURNING data",
                params![
                    project,
                    thread,
                    crate::answer_delivery::WAITING_EVENT,
                    format!("{thread}: {message} · "),
                    event,
                    summary,
                    crate::answer_delivery::MESSAGE_WAITING_EVENT
                ],
                |r| r.get(0),
            )
            .optional()?;
        Ok(data.map(|json| serde_json::from_str(&json)).transpose()?)
    }

    /// 앞선 같은 본문의 늦은 기록이 이번 영수증으로 보일 수 있다. 미확인 전송은 즉시 판정도 막는다.
    pub(crate) fn previous_message(
        &self,
        m: &aaa_proto::MessageView,
    ) -> Result<crate::prompt_receipt::PreviousMessage> {
        use crate::prompt_receipt::PreviousMessage;
        let hash = crate::prompt_receipt::receipt_hash(&m.text);
        let c = self.conn.lock().unwrap();
        let mut st = c.prepare(
            "SELECT data FROM messages WHERE project=?1 AND thread=?2 AND state IN ('unknown','accepted') AND id<>?3",
        )?;
        let mut rows = st.query(params![m.project, m.thread, m.id])?;
        let mut found = PreviousMessage::None;
        while let Some(row) = rows.next()? {
            let previous: aaa_proto::MessageView = serde_json::from_str(&row.get::<_, String>(0)?)?;
            if previous.input != Some(aaa_proto::MessageInput::NotWritten)
                && crate::prompt_receipt::receipt_hash(&previous.text) == hash
            {
                if previous.state == aaa_proto::DeliveryState::Unknown {
                    return Ok(PreviousMessage::Unconfirmed);
                }
                found = PreviousMessage::Accepted;
            }
        }
        Ok(found)
    }

    /// 수락 상태와 기존 알림을 함께 바꾼다. 알림의 ID·읽음·완료 상태는 DB의 현재 값을 유지한다.
    pub(crate) fn message_accept_late(
        &self,
        project: &str,
        thread: &str,
        message: &str,
    ) -> Result<Option<aaa_proto::InboxItem>> {
        let mut c = self.conn.lock().unwrap();
        let tx = c.transaction()?;
        let n = tx.execute(
            "UPDATE messages SET state='accepted',data=json_set(data,'$.state','accepted')
             WHERE project=?1 AND thread=?2 AND id=?3 AND state='unknown' AND json_extract(data,'$.input')='submitted'",
            params![project, thread, message],
        )?;
        if n == 0 {
            return Ok(None);
        }
        let data: Option<String> = tx
            .query_row(
                "UPDATE inbox SET event='message accepted late',
                   data=json_set(data,'$.event','message accepted late','$.summary',?4)
                 WHERE project=?1 AND subject=?2 AND kind='thread-state' AND event='message not delivered'
                   AND instr(json_extract(data,'$.summary'),?3)=1 RETURNING data",
                params![
                    project,
                    thread,
                    format!("{thread}: {message} · "),
                    format!("{thread}: {message} · 늦게 수락 확인"),
                ],
                |r| r.get(0),
            )
            .optional()?;
        let item = data.map(|data| serde_json::from_str(&data)).transpose()?;
        tx.commit()?;
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn restart_wait_cannot_deliver_to_the_original_pane_or_revive_an_answer() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        for id in ["m-ready", "m-held"] {
            db.rec_put("messages", id, "answer_restart", "old", ("demo", "t-0001")).unwrap();
            assert!(!db.advance_waiting_answer(id, "answer_waiting", "queued").unwrap());
        }
        assert_eq!(db.pending_deliveries("demo").unwrap().len(), 2);
        assert!(db.advance_waiting_answer("m-held", "answer_restart", "answer_held").unwrap());
        assert!(db.bind_restarted_answer("m-held", "new").is_err());
        db.bind_restarted_answer("m-ready", "new").unwrap();
        assert_eq!(db.pending_deliveries("demo").unwrap(), [("answer_waiting".into(), "new".into())]);
        assert!(db.advance_waiting_answer("m-ready", "answer_waiting", "queued").unwrap());
        assert!(db.bind_restarted_answer("m-ready", "new").is_err());
        assert!(db.pending_deliveries("demo").unwrap().is_empty());
    }

    #[test]
    fn withdrawal_and_delivery_exclude_each_other() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let instruction = aaa_proto::MessageView {
            id: "m-instruction".into(),
            project: "demo".into(),
            thread: "t-0001".into(),
            mode: aaa_proto::MessageMode::Queue,
            state: aaa_proto::DeliveryState::Queued,
            input: Some(aaa_proto::MessageInput::NotWritten),
            text: "대기 지시".into(),
            created_at_ms: 1,
        };
        db.insert_queued_message(&instruction, true).unwrap();
        for (id, state) in
            [("m-instruction", "message_waiting"), ("m-automatic", "message_waiting"), ("m-answer", "answer_waiting")]
        {
            db.rec_put("messages", id, state, "{}", ("demo", "t-0001")).unwrap();
        }
        for (project, id) in [("other", "m-instruction"), ("demo", "m-automatic"), ("demo", "m-answer")] {
            assert!(matches!(db.withdraw_waiting_message(project, id).unwrap(), MessageWithdrawal::Ineligible));
        }
        assert_eq!(db.pending_deliveries("demo").unwrap().len(), 3);

        // 두 호출이 같은 대기 행을 동시에 차지하려 한다. 어느 쪽이 먼저여도 결과는 하나다.
        let gate = Barrier::new(3);
        let (withdrawal, delivery) = std::thread::scope(|scope| {
            let withdraw = scope.spawn(|| {
                gate.wait();
                db.withdraw_waiting_message("demo", "m-instruction").unwrap()
            });
            let deliver = scope.spawn(|| {
                gate.wait();
                db.advance_waiting_message("m-instruction", "queued").unwrap()
            });
            gate.wait();
            (withdraw.join().unwrap(), deliver.join().unwrap())
        });
        if delivery {
            assert!(matches!(withdrawal, MessageWithdrawal::NotWaiting(state) if state == "queued"));
        } else {
            assert!(matches!(withdrawal, MessageWithdrawal::Withdrawn(_)));
        }
        assert_eq!(db.pending_deliveries("demo").unwrap().len(), 2);
    }
}
