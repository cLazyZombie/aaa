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
use crate::voice::VoiceError;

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

/// 문을 차례로 본다. 거절하면 그 답이다
async fn refused(host: &Arc<Host>, h: &HeaderMap, peer: Option<Extension<ConnectInfo<Peer>>>) -> Option<Response> {
    let deny = |code, message| {
        tracing::warn!(code, "음성 API 거절");
        Some(refuse(StatusCode::FORBIDDEN, code, message))
    };
    let peer = match direct(host, h, peer.map(|Extension(ConnectInfo(p))| p)) {
        Ok(peer) => peer,
        Err((code, message)) => return deny(code, message),
    };
    if !host.voice_on() {
        return deny("voice_off", "음성 API가 꺼져 있다. aaa 웹 설정 → 음성에서 켠다");
    }
    let token = h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer "));
    if !token.is_some_and(|t| host.voice_token_ok(t.trim())) {
        tracing::warn!(code = "unauthorized", "음성 API 거절");
        return Some(refuse(StatusCode::UNAUTHORIZED, "unauthorized", "토큰이 없거나 틀렸거나 버린 것이다"));
    }
    let (_, why) = judged(host, peer, false).await.err()?;
    host.db.audit("voice", "voice_refused", why);
    deny("aaa_process", why)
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

#[derive(Deserialize)]
struct Send {
    conversation_id: String,
    text: String,
}

async fn send(
    State(host): State<Arc<Host>>,
    peer: Option<Extension<ConnectInfo<Peer>>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let body = serde_json::from_slice::<Send>(&body);
    let asked = body.as_ref().ok().map(|body| host.db.voice_awaiting(&body.conversation_id));
    if let Some(refused) = refused(&host, &headers, peer).await {
        return refused;
    }
    let text = |name: &str| headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
    if text("content-type").split(';').next().is_none_or(|t| !t.trim().eq_ignore_ascii_case("application/json")) {
        return refuse(StatusCode::UNSUPPORTED_MEDIA_TYPE, "bad_request", "JSON 본문이 필요하다");
    }
    let (Ok(body), Some(asked)) = (body, asked) else {
        return refuse(StatusCode::BAD_REQUEST, "bad_request", "`conversation_id`와 `text`가 든 JSON이 필요하다");
    };
    let Ok(asked) = asked else {
        return refuse(
            StatusCode::INTERNAL_SERVER_ERROR,
            "internal",
            "읽어 간 되읽기를 확인하지 못했다. 보내지 않았다",
        );
    };
    let key = text("idempotency-key").trim().to_string();
    // 부른 쪽이 기다리다 끊어도 치던 글을 반쯤 남기지 않는다
    let work = tokio::spawn(async move { host.voice_send(&body.conversation_id, &body.text, &key, &asked).await });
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
