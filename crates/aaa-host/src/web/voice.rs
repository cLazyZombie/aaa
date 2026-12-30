//! 음성 API의 HTTP 입구(`/api/v1/voice/`). 이 Mac의 다른 프로그램(ChatGPT 앱의 로컬 작업)이 부른다.
//!
//! 음성으로 온 말은 사용자의 채팅과 같은 힘을 가지므로 토큰 하나로 열지 않는다. 문은 차례로 본다:
//! 1. 이 Mac 안의 직접 연결: 상대 주소 loopback, Host `127.0.0.1:<포트>`, 전달 머리 없음(tailscale serve도 127.0.0.1에서 온다)
//! 2. 브라우저가 아님: Origin·Sec-Fetch 없음, 정한 머리 `X-AAA-Voice: 1`(다른 사이트는 preflight 없이 붙이지 못한다), JSON 본문
//! 3. 설정에서 켜짐 → 4. 토큰 → 5. 부른 프로세스가 aaa의 pane·자동화가 아님(같은 사용자라 토큰 파일은 읽을 수 있다)

use std::net::SocketAddr;

use axum::extract::ConnectInfo;
use axum::extract::connect_info::Connected;
use axum::serve::IncomingStream;

use super::*;
use crate::voice::{MESSAGE_MAX, Message, VoiceError};

/// 연결한 쪽의 주소
#[derive(Clone, Copy)]
pub(super) struct Peer(pub SocketAddr);

impl Connected<IncomingStream<'_, ResourceListener>> for Peer {
    fn connect_info(stream: IncomingStream<'_, ResourceListener>) -> Self {
        Peer(*stream.remote_addr())
    }
}

const HEADER: &str = "x-aaa-voice";
const BODY_MAX: usize = 64 * 1024;

pub(super) fn router() -> Router<Arc<Host>> {
    read::routes()
        .fold(Router::new(), |router, (path, method)| router.route(path, method))
        .route("/health", get(health))
        .route("/messages", post(send))
        .route("/requests/{id}", get(request))
        .route("/conversations/{project}/messages", get(messages))
        .fallback(|| async { refuse(StatusCode::NOT_FOUND, "not_found", "그 주소가 없다") })
        .method_not_allowed_fallback(|| async {
            refuse(StatusCode::METHOD_NOT_ALLOWED, "bad_request", "방법이 다르다")
        })
        .layer(axum::extract::DefaultBodyLimit::max(BODY_MAX))
}

fn refuse(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(serde_json::json!({ "error": { "code": code, "message": message } }))).into_response()
}

fn answer(result: Result<serde_json::Value, VoiceError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(e) => refuse(StatusCode::from_u16(e.status).unwrap(), e.code, &e.message),
    }
}

/// 요청 머리만 보는 앞 두 문. 바꿔 칠 이름(DNS rebinding)과 프록시를 거친 요청, 브라우저를 거른다
fn direct(host: &Host, h: &HeaderMap, peer: Option<Peer>) -> Result<SocketAddr, (&'static str, &'static str)> {
    let port = host.web_port();
    let Some(Peer(peer)) = peer.filter(|p| p.0.ip().is_loopback()) else {
        return Err(("not_local", "이 Mac 안에서만 부를 수 있다"));
    };
    let forwarded = h.keys().any(|k| {
        let k = k.as_str();
        k.starts_with("x-forwarded") || k.starts_with("tailscale-") || matches!(k, "forwarded" | "via" | "x-real-ip")
    });
    let hosts = h.get_all(header::HOST).iter().count();
    if forwarded || hosts != 1 || host_header(h) != format!("127.0.0.1:{port}") {
        return Err(("not_local", "이 Mac 안에서 127.0.0.1 주소로 직접 불러야 한다"));
    }
    if h.keys().any(|k| k == header::ORIGIN || k.as_str().starts_with("sec-fetch-") || k == header::COOKIE) {
        return Err(("browser", "브라우저에서는 부를 수 없다"));
    }
    if h.get(HEADER).is_none_or(|v| v != "1") {
        return Err(("header", "`X-AAA-Voice: 1` 머리가 필요하다"));
    }
    Ok(peer)
}

fn bearer(h: &HeaderMap) -> &str {
    h.get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("")
        .trim()
}

/// 문을 차례로 본다. 거절하면 그 답이다
async fn refused(host: &Arc<Host>, h: &HeaderMap, peer: Option<Extension<ConnectInfo<Peer>>>) -> Option<Response> {
    let peer = match authenticated(host, h, peer) {
        Ok(peer) => peer,
        Err(e) => return Some(answer(Err(e))),
    };
    process_refused(host, peer).await
}

fn authenticated(
    host: &Host,
    h: &HeaderMap,
    peer: Option<Extension<ConnectInfo<Peer>>>,
) -> Result<SocketAddr, VoiceError> {
    let deny = |code, message| {
        tracing::warn!(code, "음성 API 거절");
        Err(crate::voice::fail(403, code, message))
    };
    let peer = match direct(host, h, peer.map(|Extension(ConnectInfo(p))| p)) {
        Ok(peer) => peer,
        Err((code, message)) => return deny(code, message),
    };
    if !host.voice_on() {
        return deny("voice_off", "음성 API가 꺼져 있다. aaa 웹 설정 → 음성에서 켠다");
    }
    if !host.voice_token_ok(bearer(h)) {
        tracing::warn!(code = "unauthorized", "토큰이 없거나 틀렸거나 버린 것이다");
        return Err(crate::voice::fail(401, "unauthorized", "토큰이 없거나 틀렸거나 버린 것이다"));
    }
    Ok(peer)
}

async fn process_refused(host: &Arc<Host>, peer: SocketAddr) -> Option<Response> {
    let (_, why) = judged(host, peer, false).await.err()?;
    host.db.audit("voice", "voice_refused", why);
    Some(refuse(StatusCode::FORBIDDEN, "aaa_process", why))
}

/// 연결한 프로세스가 aaa 밖인가. 아니면 (그 프로세스를 찾았는가, 까닭)
async fn judged(host: &Arc<Host>, peer: SocketAddr, browser: bool) -> Result<(), (bool, &'static str)> {
    let SocketAddr::V4(peer) = peer else { return Err((false, "부른 프로세스를 찾지 못했다")) };
    let (caller, port) = (host.clone(), host.web_port());
    tokio::task::spawn_blocking(move || {
        let holders = aaa_common::tcp_peer::holders(peer, port);
        caller.voice_caller(&holders, browser).map_err(|why| (!holders.is_empty(), why))
    })
    .await
    .unwrap_or(Err((true, "부른 프로세스를 확인하지 못했다")))
}

/// 음성을 켜는 요청을 보낸 프로세스가 aaa 밖인가. `passkey`는 공개 주소의 승인이다: tailscale이 다른 사용자로 돌면 연결한
/// 프로세스가 보이지 않으므로 찾은 것만 가른다. 전달 머리를 흉내 낸 이 Mac의 자동화도 보통은 보이지만, 연결을 감추면 놓친다:
/// 그때 남는 문은 passkey다
pub(super) async fn person(host: &Arc<Host>, peer: Option<Peer>, passkey: bool) -> Result<(), ErrorBody> {
    let judged = match peer {
        Some(Peer(peer)) => judged(host, peer, true).await,
        None => Err((false, "부른 프로세스를 찾지 못했다")),
    };
    match judged {
        Err((found, why)) if found || !passkey => {
            host.db.audit("voice", "voice_refused", why);
            Err(crate::err(ErrorCode::Forbidden, format!("음성 API를 켜지 않았다: {why}")))
        }
        _ => Ok(()),
    }
}

async fn health(
    State(host): State<Arc<Host>>,
    peer: Option<Extension<ConnectInfo<Peer>>>,
    headers: HeaderMap,
) -> Response {
    if let Some(refused) = refused(&host, &headers, peer).await {
        return refused;
    }
    answer(Ok(host.voice_health()))
}

async fn request(
    State(host): State<Arc<Host>>,
    peer: Option<Extension<ConnectInfo<Peer>>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if let Some(refused) = refused(&host, &headers, peer).await {
        return refused;
    }
    answer(host.voice_request(&id).await)
}

#[derive(Deserialize)]
struct After {
    after: Option<String>,
}

async fn messages(
    State(host): State<Arc<Host>>,
    peer: Option<Extension<ConnectInfo<Peer>>>,
    headers: HeaderMap,
    Path(project): Path<String>,
    Query(q): Query<After>,
) -> Response {
    if let Some(refused) = refused(&host, &headers, peer).await {
        return refused;
    }
    answer(host.voice_messages(&project, q.after.as_deref()).await)
}

// 인증 전에는 큰 본문을 모으지 않는다. 연결을 끊어도 전송 작업이 끝날 때까지 한 자리를 차지한다.
static RECEIVING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);

fn parse(body: &[u8]) -> Result<(Message, Vec<Vec<u8>>), VoiceError> {
    let mut message = serde_json::from_slice::<Message>(body).map_err(|_| {
        crate::voice::fail(400, "bad_request", "conversation_id와 text 또는 images(1~8장)가 든 JSON이 필요하다")
    })?;
    if !message.has_images() && body.len() > BODY_MAX {
        return Err(crate::voice::fail(413, "body_too_large", "글만 보낼 때 본문은 64 KiB까지다"));
    }
    let images = message.decode()?;
    Ok((message, images))
}

async fn send(State(host): State<Arc<Host>>, peer: Option<Extension<ConnectInfo<Peer>>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let headers = parts.headers;
    let peer = match authenticated(&host, &headers, peer) {
        Ok(peer) => peer,
        Err(e) => return answer(Err(e)),
    };
    // 부른 쪽 확인과 큰 본문 수신 중에 새로 들은 확인을 이 말에 쓰지 않는다.
    let asked = host.db.voice_awaiting();
    if let Some(refused) = process_refused(&host, peer).await {
        return refused;
    }
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
    if text("content-type").split(';').next().is_none_or(|t| !t.trim().eq_ignore_ascii_case("application/json")) {
        return refuse(StatusCode::UNSUPPORTED_MEDIA_TYPE, "bad_request", "JSON 본문이 필요하다");
    }
    let Ok(asked) = asked else {
        return refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "읽어 간 되읽기를 확인하지 못했다. 보내지 않았다",
        );
    };
    let key = text("idempotency-key").trim().to_string();
    let Ok(slot) = RECEIVING.try_acquire() else {
        return refuse(StatusCode::TOO_MANY_REQUESTS, "busy", "받는 요청이 많아 보내지 않았다");
    };
    let Ok(body) = axum::body::to_bytes(body, MESSAGE_MAX).await else {
        return refuse(StatusCode::PAYLOAD_TOO_LARGE, "body_too_large", "본문이 너무 크거나 끝까지 받지 못했다");
    };
    // 긴 수신 도중 소켓을 넘긴 경우도 기존처럼 본문 도착 시점의 소유자로 거른다.
    if let Some(refused) = process_refused(&host, peer).await {
        return refused;
    }
    // 부른 쪽이 기다리다 끊어도 치던 글을 반쯤 남기지 않는다
    let work = tokio::spawn(async move {
        let _slot = slot;
        let (message, images) = tokio::task::spawn_blocking(move || parse(&body))
            .await
            .map_err(|_| crate::voice::fail(500, "internal", "본문을 처리하지 못했다"))??;
        host.voice_send(&message.conversation_id, &message.text, &key, &asked, images, bearer(&headers)).await
    });
    match work.await {
        Ok(Ok((value, duplicate))) => {
            (if duplicate { StatusCode::OK } else { StatusCode::ACCEPTED }, Json(value)).into_response()
        }
        Ok(Err(e)) => answer(Err(e)),
        Err(_) => refuse(StatusCode::INTERNAL_SERVER_ERROR, "internal", "보내는 중 오류가 났다"),
    }
}

mod read;
#[cfg(test)]
mod tests;
