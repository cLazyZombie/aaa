//! 로그인 요청은 시작한 Front 또는 웹 연결과 그때 선택한 agent 연결에 묶인다.

use std::{sync::Arc, time::Duration};

use aaa_proto::{AgentRequest, AgentResponse, AgyLoginAction, AgyLoginState, ErrorBody, ErrorCode, FrontResponse};

use crate::{AgentConn, Host, err, util};

#[derive(Default)]
pub(crate) struct Login(Option<Target>);

pub(crate) enum Machine<'a> {
    Selector(&'a str),
    Id(&'a str),
}

struct Target {
    id: String,
    machine: String,
    conn: AgentConn,
    _host_login: Option<tokio::sync::OwnedRwLockWriteGuard<()>>,
}

impl Target {
    fn request(&self, action: AgyLoginAction) -> AgentRequest {
        AgentRequest::AgyLogin { id: self.id.clone(), action }
    }
}

impl Login {
    pub(crate) async fn call(
        &mut self,
        host: &Arc<Host>,
        actor: &str,
        machine: Option<Machine<'_>>,
        action: AgyLoginAction,
    ) -> Result<FrontResponse, ErrorBody> {
        if let AgyLoginAction::Start = action {
            if self.0.is_some() {
                return Err(err(ErrorCode::Conflict, "이 연결에서 agy 로그인을 이미 시작했다"));
            }
            let machine = match machine.ok_or_else(|| err(ErrorCode::BadRequest, "agy를 실행할 머신을 지정한다"))?
            {
                Machine::Selector(name) => host.resolve_machine(Some(name))?,
                Machine::Id(id) => id.to_owned(),
            };
            let conn = {
                let inner = host.inner.lock().unwrap();
                let target = inner
                    .machines
                    .get(&machine)
                    .filter(|m| m.conn.is_some())
                    .ok_or_else(|| err(ErrorCode::AgentDisconnected, "agy 실행 머신이 끊겼다"))?;
                if !target.features.iter().any(|feature| feature == aaa_proto::AGY_LOGIN_FEATURE) {
                    return Err(err(
                        ErrorCode::Unavailable,
                        "이 머신의 agent를 갱신하고 aaa config agy 설정을 확인한다",
                    ));
                }
                target.conn.clone().expect("connected machine")
            };
            let host_login = if host.machine_is_local(&machine) {
                Some(
                    host.agy_image_login
                        .clone()
                        .try_write_owned()
                        .map_err(|_| err(ErrorCode::Conflict, "host의 Gemini 이미지 작업 또는 로그인이 진행 중이다"))?,
                )
            } else {
                None
            };
            host.db.audit(actor, "agy_login_start", &machine);
            self.0 = Some(Target { id: util::new_id(), machine, conn, _host_login: host_login });
        } else if machine.is_some() {
            return Err(err(ErrorCode::BadRequest, "실행 머신은 agy 로그인을 시작할 때 고른다"));
        }
        let target =
            self.0.as_ref().ok_or_else(|| err(ErrorCode::NotFound, "이 연결에서 agy 로그인을 먼저 시작한다"))?;
        let response = target.conn.request(target.request(action)).await?;
        self.response(host, response)
    }

    fn response(&mut self, host: &Arc<Host>, response: AgentResponse) -> Result<FrontResponse, ErrorBody> {
        let AgentResponse::AgyLogin { login } = response else {
            return Err(err(ErrorCode::Internal, "agy 로그인 응답 종류가 다르다"));
        };
        if matches!(login, AgyLoginState::SignedIn | AgyLoginState::Cancelled | AgyLoginState::Failed { .. }) {
            let target = self.0.take().expect("로그인을 시작한 머신");
            let signed_in = matches!(login, AgyLoginState::SignedIn);
            let host = host.clone();
            tokio::spawn(async move {
                host.refresh_agy_after_login(&target.machine, target.conn.generation, signed_in).await
            });
        }
        Ok(FrontResponse::AgyLogin { login })
    }

    pub(crate) async fn close(mut self, host: &Arc<Host>) {
        if let Some(target) = self.0.as_ref()
            // Front가 끊기면 같은 agent 연결에 취소를 보낸다. agent가 끊긴 경우 자체 시한이 회수한다.
            && let Ok(response) = target.conn.request_timeout(target.request(AgyLoginAction::Cancel), Duration::from_secs(2)).await
        {
            let _ = self.response(host, response);
        }
    }
}
