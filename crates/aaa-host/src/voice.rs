//! 음성 API: 이 Mac의 다른 agent(ChatGPT 앱의 로컬 작업)가 사용자의 말을 coordinator에 전하고 답을 읽는다.
//!
//! - 켜기: 사람이 웹 설정에서만. 켤 때 토큰을 만들어 host 폴더의 파일(본인만 읽기)에 두고 DB에는 해시만 둔다. 끄면 둘 다 버린다.
//!   토큰 하나로 모든 프로젝트의 coordinator와 이야기한다.
//! - 말은 `[음성 v-…] 글`로 coordinator 입력창에 친다. 사람이 쓰던 글이 있으면 치지 않고, 작업 중이면 harness가 줄 세운다.
//! - 답은 coordinator가 `aaa voice reply`로 적은 것만 끝으로 친다. 바쁠 때 온 말은 한 턴에 섞이므로 다음 답으로 어림하지 않는다.

use std::sync::Arc;

use aaa_common::util::now_ms;
use aaa_proto::{
    AgentActivity, ChatMessage, ChatRole, DeviceRole, ErrorBody, ErrorCode, FrontRequest, FrontResponse, PaneView,
    VoiceReplyState, VoiceView,
};
use serde_json::{Value, json};
use sha2::Digest;

mod changes;
mod conversation;
mod images;
pub(crate) use images::{BODY_MAX as MESSAGE_MAX, Message};
mod mask;
mod page;
mod read;
use read::features;
pub(crate) use read::{Answer, Ask, READS};

use crate::db::{NewVoice, VoiceRow};
use crate::{Host, err, token_hash};

/// 켜져 있으면 토큰의 해시, 꺼져 있으면 빈 값
const TOKEN_KEY: &str = "voice_token_hash";
const TEXT_MAX: usize = 16 * 1024;
/// 받은 말에 이만큼 아무 반응이 없으면 진행 중이라고 하지 않는다
const SILENT_MS: u64 = 30_000;

#[derive(Debug)]
pub(crate) struct VoiceError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
}

pub(crate) fn fail(status: u16, code: &'static str, message: impl Into<String>) -> VoiceError {
    VoiceError { status, code, message: message.into() }
}

fn broken(error: impl std::fmt::Display) -> VoiceError {
    tracing::warn!(error = %aaa_common::redact::text(&error.to_string()), "음성 API 처리 실패");
    fail(500, "internal", "host가 처리하지 못했다")
}

fn internal(error: anyhow::Error) -> ErrorBody {
    err(ErrorCode::Internal, format!("{error:#}"))
}

/// 말 머리의 표시. `heard`는 이 말 바로 앞에 사용자에게 읽어 준 되읽기다: 이것이 있어야 「맞다」가 확인이 된다.
/// 둘 이상이면 무엇이 맞다는 것인지 모르므로 붙이지 않는다(coordinator가 하나씩 다시 묻는다)
fn mark(id: &str, heard: &[String], versed: bool) -> String {
    let mut out = format!("[음성 {id}");
    if let [one] = heard {
        out += &format!(" · 들은 확인 {one}");
    }
    if !versed {
        out += " · 먼저 `aaa guide voice`";
    }
    out + "]"
}

/// 대화 글 머리의 표시에서 요청 번호를 읽는다
fn marked(text: &str) -> Option<&str> {
    let id = text.trim_start().strip_prefix("[음성 ")?.split_once(']')?.0.split(' ').next()?;
    id.starts_with("v-").then_some(id)
}

/// 대화 기록에서 찾은 이 요청
#[derive(Debug, Default, PartialEq, Eq)]
struct Heard {
    pending: bool,
    /// 이 말 뒤 다음 사용자 말 전까지의 답. 섞일 수 있어 끝의 근거로 쓰지 않는다
    said: String,
}

fn heard(messages: &[ChatMessage], id: &str) -> Option<Heard> {
    let at = messages.iter().position(|m| m.role == ChatRole::User && marked(&m.text) == Some(id))?;
    let said: Vec<&str> = messages[at + 1..]
        .iter()
        .take_while(|m| m.role != ChatRole::User)
        .filter(|m| m.role == ChatRole::Assistant)
        .map(|m| m.text.as_str())
        .collect();
    Some(Heard { pending: messages[at].pending, said: said.join("\n\n") })
}

/// 상태 판정. coordinator가 적은 답이 먼저고, 적지 않은 채 쉬면 끝났다고 하지 않는다(`unclear`).
fn judge_state(row: &VoiceRow, coordinator: Option<(&str, bool)>, heard: Option<&Heard>, now: u64) -> &'static str {
    match row.state.as_deref() {
        Some("done") => return "done",
        Some("needs_user") => return "needs_user",
        Some("working") => return "working",
        _ => {}
    }
    let Some((activity, same)) = coordinator else { return "unclear" };
    if !same {
        return "unclear";
    }
    match heard {
        Some(h) if h.pending => "queued",
        None if row.seen => "unclear",
        None if row.delivery == "sent" => "sent",
        None => "unconfirmed",
        Some(_) if activity == "working" => "working",
        Some(_) if activity == "question" => "needs_user",
        // 받은 직후에는 작업 시작 사건이 아직 오지 않았을 수 있다
        Some(h) if h.said.is_empty() && now.saturating_sub(row.created_ms) < SILENT_MS => "working",
        Some(_) => "unclear",
    }
}

fn activity(pane: &PaneView) -> &'static str {
    match &pane.agent {
        None => "unknown",
        Some(a) if a.background_wait => "working",
        Some(a) => match a.activity {
            AgentActivity::Working => "working",
            AgentActivity::Question => "question",
            AgentActivity::Idle | AgentActivity::Started => "idle",
            _ => "unknown",
        },
    }
}

impl Host {
    fn voice_token_file(&self) -> std::path::PathBuf {
        self.state.join("voice-token")
    }

    fn voice_hash(&self) -> Option<String> {
        self.db
            .meta(TOKEN_KEY)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "음성 설정을 읽지 못하면 꺼진 것으로 본다"))
            .ok()
            .flatten()
            .filter(|hash| !hash.is_empty())
    }

    pub(crate) fn voice_on(&self) -> bool {
        self.voice_hash().is_some()
    }

    pub(crate) fn voice_token_ok(&self, token: &str) -> bool {
        // 해시끼리 비교하므로 걸린 시간에서 토큰을 알 수 없다
        let ok = !token.is_empty() && self.voice_hash().is_some_and(|hash| hash == token_hash(token));
        if ok {
            aaa_common::redact::remember(token);
        }
        ok
    }

    pub(crate) fn voice_view(&self) -> Result<VoiceView, ErrorBody> {
        Ok(VoiceView {
            on: self.voice_on(),
            url: format!("http://127.0.0.1:{}/api/v1/voice", self.web_port()),
            token_file: self.voice_token_file().display().to_string(),
            last_ms: self.db.voice_last().map_err(internal)?,
        })
    }

    /// 켜기·끄기. `renew`면 켜진 채 토큰을 새로 만든다(앞 토큰은 바로 무효)
    pub(crate) fn voice_set(&self, on: bool, renew: bool, actor: &str) -> Result<VoiceView, ErrorBody> {
        let file = self.voice_token_file();
        if on && (renew || !self.voice_on()) {
            let token =
                base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, rand::random::<[u8; 32]>());
            aaa_common::redact::remember(&token);
            // 해시를 먼저 바꾼다: 파일을 쓰지 못하면 앞 토큰도 새 토큰도 쓸 수 없는 닫힌 쪽이다
            self.db.set_meta(TOKEN_KEY, &token_hash(&token)).map_err(internal)?;
            aaa_common::util::write_private(&file, token.as_bytes()).map_err(|e| internal(e.into()))?;
        } else if !on {
            // 해시를 먼저 버린다: 파일을 지우지 못해도 그 토큰은 이미 쓸 수 없다
            self.db.set_meta(TOKEN_KEY, "").map_err(internal)?;
            match std::fs::remove_file(&file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(internal(e.into())),
                _ => {}
            }
        }
        self.db.audit(
            actor,
            "voice_set",
            match (on, renew) {
                (true, true) => "renew",
                (true, false) => "on",
                _ => "off",
            },
        );
        self.voice_view()
    }

    /// host가 coordinator로 연 pane. 같은 폴더에서 사람이 따로 켠 agent에는 치지 않는다
    fn voice_coordinator(&self, project: &str) -> Result<Option<PaneView>, VoiceError> {
        let dir = self.project_directories().into_iter().find(|(name, _)| name == project).map(|(_, dir)| dir);
        let dir = dir.ok_or_else(|| fail(404, "not_found", "그 대화(프로젝트)가 없다"))?;
        let mut panes = self.coordinator_panes(&dir);
        panes.retain(|p| {
            p.agent.as_ref().is_some_and(|a| {
                matches!(a.harness.as_str(), "claude" | "codex") && a.activity != AgentActivity::Exited
            }) && p.role == Some(aaa_proto::Role::Coordinator)
                && self.thread_of_pane(&p.id).is_none()
        });
        Ok(panes.into_iter().next())
    }

    pub(crate) fn voice_health(&self) -> Value {
        let conversations: Vec<Value> = self
            .active_projects()
            .into_iter()
            .map(|p| {
                let pane = self.voice_coordinator(&p.name).ok().flatten();
                json!({ "conversation_id": p.name, "coordinator": pane.as_ref().map_or("off", activity) })
            })
            .collect();
        let mut available = features();
        available.push("message_images");
        json!({ "ok": true, "api": 2, "features": available, "conversations": conversations })
    }

    async fn voice_chat(self: &Arc<Self>, pane: &str) -> Result<Vec<ChatMessage>, VoiceError> {
        let req = FrontRequest::PaneChat {
            pane: pane.into(),
            thinking: false,
            compact: false,
            commands: false,
            before: None,
        };
        match Box::pin(self.call(DeviceRole::Reader, "voice", req)).await {
            Ok(FrontResponse::Chat(view)) => Ok(view.messages),
            Ok(_) => Err(broken("대화 응답이 아니다")),
            Err(e) => Err(fail(503, "coordinator_unreadable", e.message)),
        }
    }

    /// 보낸다. `asked`는 이 말이 도착했을 때까지 읽어 간 되읽기다: 부른 쪽을 가리거나 차례를 기다리는 동안 읽은 것은 듣기 전에
    /// 한 말이다. 돌려주는 것은 (답, 이미 받은 요청인가)
    pub(crate) async fn voice_send(
        self: &Arc<Self>,
        project: &str,
        text: &str,
        key: &str,
        asked: &[(String, u64)],
        images: Vec<Vec<u8>>,
        auth: &str,
    ) -> Result<(Value, bool), VoiceError> {
        let text = text.trim();
        if key.is_empty() || key.len() > 200 {
            return Err(fail(400, "bad_request", "`Idempotency-Key` 머리가 필요하다(200자까지)"));
        }
        if (text.is_empty() && images.is_empty()) || text.len() > TEXT_MAX {
            return Err(fail(400, "bad_request", "글이 비었거나 너무 길다(16 KiB까지)"));
        }
        // 제어 문자는 붙여넣기를 끝내고 키를 누를 수 있다
        if text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\t')) {
            return Err(fail(400, "bad_request", "글에 제어 문자를 넣을 수 없다"));
        }
        // 웹의 imagePaths가 글에 적힌 @경로를 실제 파일로 연다. 첨부 표시는 저장 뒤에만 만든다.
        if text.split_whitespace().any(|word| {
            word.starts_with('@')
                && word.rsplit_once('.').is_some_and(|(_, ext)| {
                    matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpeg" | "jpg" | "gif" | "webp")
                })
        }) {
            return Err(fail(400, "bad_request", "그림 경로를 글에 넣을 수 없다. images에 원본을 보낸다"));
        }
        // 글만 보낸 옛 요청의 해시는 유지한다. 글에 NUL은 없고 그림 해시는 고정 길이다.
        let mut digest = sha2::Sha256::new();
        digest.update(format!("{project}\0{text}"));
        for bytes in &images {
            digest.update([0]);
            digest.update(ring::digest::digest(&ring::digest::SHA256, bytes).as_ref());
        }
        let sha = hex::encode(digest.finalize());
        let _one = self.voice_send.lock().await;
        let check_auth = || {
            if !self.voice_token_ok(auth) {
                return Err(fail(401, "unauthorized", "보내는 동안 음성 인증이 바뀌었다"));
            }
            Ok(())
        };
        check_auth()?;
        if let Some(row) = self.db.voice_by_key(key).map_err(broken)? {
            return if row.sha == sha && row.project == project {
                Ok((json!({ "request_id": row.id, "duplicate": true, "confirmed": row.delivery == "sent" }), true))
            } else {
                Err(fail(409, "idempotency_conflict", "같은 key로 다른 대화·글·그림을 보냈다"))
            };
        }
        let off = || fail(503, "coordinator_off", "coordinator가 꺼져 있다. 보내지 않았다");
        let pane = self.voice_coordinator(project)?.ok_or_else(off)?;
        if activity(&pane) == "question" {
            return Err(fail(409, "coordinator_question", "coordinator 화면에 확인창이 떠 있다. 보내지 않았다"));
        }
        let mut mentions = String::new();
        if !images.is_empty() {
            let host = self.clone();
            let name = project.to_owned();
            let saved = tokio::task::spawn_blocking(move || {
                let files = images.iter().map(Vec::as_slice).collect::<Vec<_>>();
                host.save_voice_images(&name, &files)
            })
            .await
            .map_err(broken)?
            .map_err(|e| {
                tracing::warn!(code=?e.code, "음성 그림 저장 실패");
                fail(500, "image_save_failed", "그림을 모두 저장하지 못해 보내지 않았다")
            })?;
            // coordinator는 프로젝트에서 열린다. @상대경로는 공백 있는 상위 폴더에도 한 단어다.
            for path in saved {
                mentions.push_str(&format!(" @{path}"));
            }
            check_auth()?;
        }
        let id = format!("v-{}", hex::encode(rand::random::<[u8; 4]>()));
        let versed = self.db.voice_versed(&pane.id).map_err(broken)?;
        let new = NewVoice { id: &id, key, project, sha: &sha, pane: &pane.id, now: now_ms() };
        let heard = self.db.voice_insert(&new, asked).map_err(broken)?;
        // 글은 남기지 않고 길이만 남긴다
        self.db.audit("voice", "voice_send", &format!("{id} {project} {} bytes", text.len()));
        let typed = format!("{}{mentions} {text}", mark(&id, &heard, versed)).trim_end().to_owned();
        let delivery = match self.send_voice(&pane.machine_id, &pane.id, &typed).await {
            Ok(true) => "sent",
            Ok(false) => "unknown",
            Err(e) if e.typed => "unknown",
            Err(e) => {
                self.db.voice_forget(&id, &heard).map_err(broken)?;
                return Err(fail(409, "input_busy", format!("보내지 않았다: {}", e.msg)));
            }
        };
        self.db.voice_delivery(&id, delivery).map_err(broken)?;
        Ok((json!({ "request_id": id, "duplicate": false, "confirmed": delivery == "sent" }), false))
    }

    pub(crate) async fn voice_request(self: &Arc<Self>, id: &str) -> Result<Value, VoiceError> {
        let row = self.db.voice_by_id(id).map_err(broken)?.ok_or_else(|| fail(404, "not_found", "그 요청이 없다"))?;
        let pane = self.voice_coordinator(&row.project).ok().flatten();
        let same = pane.as_ref().is_some_and(|p| p.id == row.pane);
        let mut found = None;
        if row.state.is_none() && same {
            found = heard(&self.voice_chat(&row.pane).await?, id);
            if found.is_some() && !row.seen {
                self.db.voice_seen(id).map_err(broken)?;
            }
        }
        if row.state.as_deref() == Some("needs_user") {
            self.db.voice_heard(id, row.updated_ms).map_err(broken)?;
        }
        let coordinator = pane.as_ref().map(|p| (activity(p), same));
        let state = judge_state(&row, coordinator, found.as_ref(), now_ms());
        let thread = row.thread.as_deref().map(|t| match self.thread_show(&row.project, t) {
            Ok(view) => json!({ "id": t, "title": view.title, "group": view.group }),
            Err(_) => json!({ "id": t }),
        });
        let text = |s: &str| aaa_common::redact::text(s);
        Ok(json!({
            "request_id": row.id,
            "conversation_id": row.project,
            "state": state,
            "answer": row.answer.as_deref().map(text),
            "said": found.filter(|h| state == "unclear" && !h.said.is_empty()).map(|h| text(&h.said)),
            "thread": thread,
            "coordinator": pane.as_ref().map_or("off", activity),
            "created_ms": row.created_ms,
            "updated_ms": row.updated_ms,
        }))
    }

    pub(crate) async fn voice_messages(
        self: &Arc<Self>,
        project: &str,
        after: Option<&str>,
    ) -> Result<Value, VoiceError> {
        let off = || fail(503, "coordinator_off", "coordinator가 꺼져 있다");
        let pane = self.voice_coordinator(project)?.ok_or_else(off)?;
        let mut messages = self.voice_chat(&pane.id).await?;
        messages.retain(|m| matches!(m.role, ChatRole::User | ChatRole::Assistant) && !m.pending);
        if let Some(after) = after {
            let at = messages
                .iter()
                .position(|m| m.id.as_deref() == Some(after))
                .ok_or_else(|| fail(410, "cursor_expired", "이 위치부터 이을 수 없다. `after` 없이 다시 읽는다"))?;
            messages.drain(..=at);
        }
        let next = messages.iter().rev().find_map(|m| m.id.clone()).or_else(|| after.map(str::to_string));
        let messages: Vec<Value> = messages
            .iter()
            .map(|m| {
                json!({
                    "id": m.id,
                    "role": if m.role == ChatRole::User { "user" } else { "assistant" },
                    "request_id": (m.role == ChatRole::User).then(|| marked(&m.text)).flatten(),
                    "text": aaa_common::redact::text(&m.text),
                })
            })
            .collect();
        Ok(json!({ "conversation_id": project, "messages": messages, "next": next }))
    }

    /// coordinator가 자기 프로젝트에 온 음성 말의 답을 적는다
    pub(crate) fn voice_reply(
        &self,
        id: &str,
        state: VoiceReplyState,
        text: &str,
        thread: Option<&str>,
        actor: &str,
    ) -> Result<(), ErrorBody> {
        // 폴더만 같은 pane은 누구나 열 수 있다: host가 coordinator로 연 pane인지도 본다
        let opened = actor
            .rsplit_once('@')
            .and_then(|(_, pane)| self.pane_view_of(pane, DeviceRole::Local))
            .is_some_and(|pane| pane.role == Some(aaa_proto::Role::Coordinator));
        let project = self
            .coordinator_project_of_actor(actor)
            .filter(|_| opened)
            .ok_or_else(|| err(ErrorCode::Forbidden, "음성 답은 그 프로젝트의 coordinator만 적는다"))?;
        let row = self.db.voice_by_id(id).map_err(internal)?.filter(|row| row.project == project);
        if row.is_none() {
            return Err(err(ErrorCode::NotFound, format!("이 프로젝트에 온 음성 요청이 아니다: {id}")));
        }
        if text.trim().is_empty() {
            return Err(err(ErrorCode::BadRequest, "답이 비었다"));
        }
        if let Some(thread) = thread {
            self.thread_show(&project, thread)?;
        }
        if !self.db.voice_answer(id, state.as_str(), text.trim(), thread, now_ms()).map_err(internal)? {
            return Err(err(
                ErrorCode::BadRequest,
                format!("{id}의 되읽기에는 이미 다음 말이 왔다. 다시 물을 것은 그 말의 번호에 적는다"),
            ));
        }
        self.db.audit(actor, "voice_reply", &format!("{id} {} {} bytes", state.as_str(), text.len()));
        Ok(())
    }
}

#[cfg(test)]
mod tests;
