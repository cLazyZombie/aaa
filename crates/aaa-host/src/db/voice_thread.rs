//! thread의 입력과 post 원장을 최신순으로 합친다. 본문은 해당 쪽의 행에서만 읽는다.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Default, Clone, Serialize, Deserialize)]
pub(crate) struct ConversationPlace {
    message: Option<(i64, String)>,
    post: Option<(i64, i64)>,
}

pub(crate) struct ConversationRow {
    pub place: ConversationPlace,
    pub id: String,
    pub at_ms: i64,
    pub speaker: &'static str,
    pub state: String,
    pub text: Option<String>,
    pub title: Option<String>,
}

impl Db {
    pub(crate) fn conversation_rows(
        &self,
        project: &str,
        thread: &str,
        mut place: ConversationPlace,
        limit: usize,
    ) -> Result<(Vec<ConversationRow>, bool)> {
        let c = self.conn.lock().unwrap();
        // 같은 밀리초에는 post가 먼저다. 두 색인을 따로 이어서 같은 시각에 들어온 행도 빠뜨리지 않는다.
        let mut inputs = c.prepare_cached(
            "SELECT created_at,id,state,coordinator_instruction,json_extract(data,'$.text')
             FROM messages WHERE project=?1 AND thread=?2 AND (created_at,id)<(?3,?4)
             ORDER BY created_at DESC,id DESC LIMIT ?5",
        )?;
        let mut posts = c.prepare_cached(
            "SELECT created_ms,seq,json_extract(result,'$.id'),json_extract(data,'$.body'),json_extract(data,'$.title')
             FROM posts WHERE project=?1 AND sender=?2 AND (created_ms,seq)<(?3,?4)
             AND json_extract(result,'$.state')='accepted'
             AND (data IS NULL OR json_extract(data,'$.to')='coordinator')
             ORDER BY created_ms DESC,seq DESC LIMIT ?5",
        )?;
        let (at, id) = place.message.clone().unwrap_or((i64::MAX, String::new()));
        let (ms, seq) = place.post.unwrap_or((i64::MAX, i64::MAX));
        // 한 행을 더 보아 마지막 칸을 채웠을 때에도 이전 쪽이 남았는지 구분한다.
        let mut messages = inputs.query(params![project, thread, at, id, limit + 1])?;
        let mut replies = posts.query(params![project, thread, ms, seq, limit + 1])?;
        let mut m = messages.next()?;
        let mut p = replies.next()?;
        let mut out = Vec::new();
        let mut bytes = 0;
        while out.len() < limit && (m.is_some() || p.is_some()) {
            if let Some(r) = p
                && r.get::<_, i64>(0)? >= m.map(|r| r.get::<_, i64>(0)).transpose()?.unwrap_or(i64::MIN)
            {
                let at_ms = r.get(0)?;
                place.post = Some((at_ms, r.get(1)?));
                if place.message.as_ref().is_none_or(|(ms, _)| *ms > at_ms) {
                    place.message = Some((at_ms, "\u{10ffff}".into()));
                }
                out.push(ConversationRow {
                    place: place.clone(),
                    id: r.get(2)?,
                    at_ms,
                    speaker: "agent",
                    state: "accepted".into(),
                    text: r.get(3)?,
                    title: r.get(4)?,
                });
                p = replies.next()?;
            } else if let Some(r) = m {
                let at_ms = r.get(0)?;
                let id: String = r.get(1)?;
                place.message = Some((at_ms, id.clone()));
                place.post = Some((at_ms, 0));
                out.push(ConversationRow {
                    place: place.clone(),
                    id,
                    at_ms,
                    speaker: if r.get(3)? { "coordinator" } else { "input" },
                    state: r.get(2)?,
                    text: r.get(4)?,
                    title: None,
                });
                m = messages.next()?;
            }
            let row = out.last().unwrap();
            bytes += row.text.as_ref().map_or(0, String::len) + row.title.as_ref().map_or(0, String::len);
            if bytes > 28 * 1024 && out.len() > 1 {
                out.pop();
                return Ok((out, true));
            }
            if bytes >= 28 * 1024 && (m.is_some() || p.is_some()) {
                return Ok((out, true));
            }
        }
        Ok((out, m.is_some() || p.is_some()))
    }
}
