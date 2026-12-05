//! 공식 로그인 자료는 이 조작 기기의 일회 연결에서만 전달한다.

use std::time::Duration;

use super::*;
use crate::front::agy_login::{Login, Machine};

pub(super) async fn upgrade(State(host): State<Arc<Host>>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    let Some((dev, role)) = device(&host, &headers) else { return unauthorized() };
    if !role.can_control() {
        return StatusCode::FORBIDDEN.into_response();
    }
    ws.max_message_size(8192).max_frame_size(8192).on_upgrade(move |socket| session(host, dev, socket))
}

async fn session(host: Arc<Host>, dev: String, mut socket: WebSocket) {
    let mut revoked = host.device_revoked.subscribe();
    let mut login = Login::default();
    let actor = format!("device:{dev}");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(310);
    while !host.is_revoked(&dev) {
        let message = tokio::select! {
            biased;
            _ = tokio::time::sleep_until(deadline) => break,
            _ = revoked.recv() => continue,
            message = socket.next() => message,
        };
        let Some(Ok(message)) = message else { break };
        let text = match message {
            Message::Text(text) => text,
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => break,
        };
        let result = match serde_json::from_str::<FrontRequest>(&text) {
            Ok(FrontRequest::AgyLogin { machine, action }) => {
                login.call(&host, &actor, machine.as_deref().map(Machine::Id), action).await
            }
            _ => Err(ErrorBody::new(ErrorCode::BadRequest, "잘못된 Gemini 로그인 요청이다")),
        };
        if host.is_revoked(&dev) {
            break;
        }
        let Ok(response) = serde_json::to_string(&Outcome::from(result)) else { break };
        if !matches!(tokio::time::timeout_at(deadline, socket.send(Message::Text(response.into()))).await, Ok(Ok(()))) {
            break;
        }
    }
    login.close(&host).await;
}
