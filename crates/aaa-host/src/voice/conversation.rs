//! 음성 전용 thread 대화. host가 보존한 왕복 기록과 현 실행의 harness 원문은 겹칠 수 있어 따로 읽는다.
use aaa_proto::{AgentRequest, AgentResponse, DeviceRole, Role, ThreadStatus};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

use super::{
    VoiceError, broken, fail,
    read::{Ask, bad, told},
};
use crate::{Host, db::ConversationPlace, orch::ThreadRec};

#[derive(Serialize, Deserialize)]
enum Place {
    Host(ConversationPlace),
    Harness(Option<String>),
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    project: String,
    thread: String,
    place: Place,
}

impl Cursor {
    fn encode(&self) -> String {
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).unwrap())
    }
    fn decode(raw: &str) -> Option<Self> {
        if raw.len() > 2048 {
            return None;
        }
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(raw).ok()?).ok()
    }
}

fn expired() -> VoiceError {
    fail(410, "cursor_expired", "대화 기록이 바뀌었다. after 없이 다시 읽는다")
}

impl Host {
    pub(super) async fn voice_conversation(
        self: &Arc<Self>,
        project: String,
        id: &str,
        ask: Ask,
    ) -> Result<Value, VoiceError> {
        ask.only(&["source", "after", "limit"])?;
        let thread = aaa_proto::canonical_short_id(id, 't').ok_or_else(|| bad("thread 번호는 t-0031 꼴이다"))?;
        let source = ask.one_of("source", &["host", "harness"])?;
        let limit = ask.limit()?;
        let rec = self.load(&project, &thread).map_err(told)?;
        if rec.project != project
            || rec.id != thread
            || rec.role != Role::Worker
            || rec.design.is_some()
            || rec.status == ThreadStatus::Resolved
        {
            return Err(fail(404, "not_found", "조회할 진행 중 thread가 없다"));
        }
        let mut cursor = match ask.get("after") {
            Some(raw) => Cursor::decode(raw)
                .filter(|c| c.project == project && c.thread == thread)
                .ok_or_else(|| bad("이 프로젝트와 thread의 대화 커서가 아니다"))?,
            None => Cursor {
                project,
                thread,
                place: if source == Some("harness") { Place::Harness(None) } else { Place::Host(Default::default()) },
            },
        };
        let mut items = Vec::new();
        let mut gaps = Vec::new();
        let name;
        let more;
        match &mut cursor.place {
            Place::Host(place) => {
                if source == Some("harness") {
                    return Err(bad("대화 커서의 출처가 다르다"));
                }
                name = "host";
                let (h, p, t, start) = (self.clone(), rec.project.clone(), rec.id.clone(), place.clone());
                let (rows, remaining) =
                    tokio::task::spawn_blocking(move || h.db.conversation_rows(&p, &t, start, limit))
                        .await
                        .map_err(broken)?
                        .map_err(broken)?;
                for r in rows {
                    if r.text.is_none() {
                        gaps.push(json!({"reason":"not_retained","id":r.id,"at_ms":r.at_ms}));
                    }
                    items.push(json!({"speaker":r.speaker,"at_ms":r.at_ms,"id":r.id,"text":r.text,"title":r.title,"state":r.state}));
                    *place = r.place;
                }
                more = remaining;
                if items.is_empty() {
                    gaps.push(json!({"reason":"no_retained_messages"}));
                }
            }
            Place::Harness(before) => {
                if source == Some("host") {
                    return Err(bad("대화 커서의 출처가 다르다"));
                }
                name = "harness";
                match self.voice_transcript(&rec, before.clone(), limit).await {
                    Ok(AgentResponse::Transcript { messages, before: next, skipped }) => {
                        *before = next;
                        more = before.is_some();
                        if skipped {
                            gaps.push(json!({"reason":"incomplete_record"}));
                        }
                        for m in messages {
                            if m.text.is_none() {
                                gaps.push(json!({"reason":"too_large","id":m.id}));
                            }
                            if m.at_ms.is_none() {
                                gaps.push(json!({"reason":"unknown_time","id":m.id}));
                            }
                            items.push(json!({"speaker":if m.assistant{"agent"}else{"input"},"at_ms":m.at_ms,"id":m.id,"text":m.text}));
                        }
                        if !more && items.is_empty() {
                            gaps.push(json!({"reason":"no_retained_messages"}));
                        }
                    }
                    Err("changed") => return Err(expired()),
                    Err(reason) => {
                        more = false;
                        gaps.push(json!({"reason":reason}));
                    }
                    _ => return Err(broken("기록 조회 응답이 아니다")),
                }
            }
        }
        Ok(json!({"project":cursor.project,"thread":cursor.thread,"source":name,"order":"newest_first",
            "coverage":if name=="host"{"retained_host_records"}else{"current_session_only"},
            "items":items,"gaps":gaps,"next":more.then(||cursor.encode())}))
    }

    async fn voice_transcript(
        &self,
        rec: &ThreadRec,
        before: Option<String>,
        limit: usize,
    ) -> Result<AgentResponse, &'static str> {
        let id = rec.pane.as_deref().ok_or("no_current_session")?;
        // 연결이 교체되거나 새 hook이 와도 같은 시점의 기능 목록·세션·경로만 짝지어 보낸다.
        let (snapshot, transcript, conn) = {
            let inner = self.inner.lock().unwrap();
            let pane = inner.panes.get(id).ok_or("no_current_session")?;
            let machine = inner.machines.get(&rec.machine_id).ok_or("offline")?;
            let conn = machine.conn.clone().ok_or("offline")?;
            if !machine.features.iter().any(|f| f == aaa_proto::TRANSCRIPT_FEATURE) {
                return Err("unsupported_agent");
            }
            (Self::pane_snapshot(&inner, id, pane, DeviceRole::Reader), pane.transcript.clone(), conn)
        };
        let pane = self.finish_pane_view(snapshot, &self.coordinator_projects(), |cwd| std::fs::canonicalize(cwd));
        if pane.machine_id != rec.machine_id
            || pane.coordinator_project.is_some()
            || pane.role == Some(Role::Coordinator)
            || !self
                .thread_of_pane(id)
                .is_some_and(|r| r.id == rec.id && r.project == rec.project && r.machine_id == rec.machine_id)
        {
            return Err("session_mismatch");
        }
        let agent = pane.agent.ok_or("no_current_session")?;
        if !matches!(agent.harness.as_str(), "claude" | "codex") {
            return Err("unsupported_harness");
        }
        let continuing = before.is_some();
        conn.request(AgentRequest::Transcript {
            session: id.into(),
            harness: agent.harness,
            transcript,
            harness_session: agent.harness_session,
            before,
            limit,
        })
        .await
        .map_err(|e| match e.code {
            aaa_proto::ErrorCode::NotFound if continuing => "changed",
            aaa_proto::ErrorCode::NotFound => "no_record",
            _ => "unavailable",
        })
    }
}
