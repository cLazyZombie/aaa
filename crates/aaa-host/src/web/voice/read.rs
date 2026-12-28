//! 음성 조회의 입구. 주소는 `voice::READS` 하나에서 등록하고, 문·가림·감사·판 값이 모두 여기 한 곳에 있다.

use axum::RequestPartsExt;
use axum::extract::rejection::QueryRejection;
use axum::extract::{MatchedPath, RawPathParams};
use axum::http::request::Parts;
use axum::routing::MethodRouter;

use super::*;
use crate::voice::{Answer, Ask, READS};

pub(super) fn routes() -> impl Iterator<Item = (&'static str, MethodRouter<Arc<Host>>)> {
    READS.iter().map(|(_, path)| (*path, get(read)))
}

fn wrong(message: impl std::fmt::Display) -> VoiceError {
    VoiceError { status: 400, code: "bad_request", message: message.to_string() }
}

/// (정한 주소, 이름 칸과 인자)
async fn asked(parts: &mut Parts) -> Result<(String, Ask), VoiceError> {
    let route = parts.extract::<MatchedPath>().await.map_err(wrong)?;
    let route = route.as_str().strip_prefix("/api/v1/voice").unwrap_or(route.as_str()).to_string();
    let path = parts.extract::<RawPathParams>().await.map_err(wrong)?;
    let path = path.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let query: Result<Query<Vec<(String, String)>>, QueryRejection> = parts.extract().await;
    let mut ask = Ask { path, query: Default::default() };
    for (key, value) in query.map_err(wrong)?.0 {
        if ask.query.insert(key.clone(), value).is_some() {
            return Err(wrong(format!("인자가 두 번 있다: {key}")));
        }
    }
    Ok((route, ask))
}

async fn read(State(host): State<Arc<Host>>, req: Request) -> Response {
    let (parts, _) = req.into_parts();
    let peer = parts.extensions.get::<ConnectInfo<Peer>>().map(|p| Extension(ConnectInfo(p.0)));
    if let Some(refused) = refused(&host, &parts.headers, peer).await {
        return refused;
    }
    served(&host, parts).await
}

/// 문을 지난 조회
async fn served(host: &Arc<Host>, mut parts: Parts) -> Response {
    let result = match asked(&mut parts).await {
        Ok((route, ask)) => host.voice_read(&route, ask).await,
        Err(e) => Err(e),
    };
    // 되풀이해 묻는 소식에 바뀐 것이 없던 것까지 적으면 감사 기록이 그것으로 찬다. 찾은 낱말 같은 인자는 적지 않는다
    if !matches!(&result, Ok(Answer::News(v)) if v["changed"] == false) {
        host.db.audit("voice", "voice_read", parts.uri.path());
    }
    let mask = match host.voice_mask() {
        Ok(mask) => mask,
        Err(e) => return answer(Err(e)),
    };
    match result {
        Err(e) => answer(Err(VoiceError { message: mask.text(&e.message), ..e })),
        Ok(Answer::News(mut value)) => {
            mask.answer(&mut value);
            Json(value).into_response()
        }
        Ok(Answer::Json(mut value)) => {
            mask.answer(&mut value);
            // 가린 뒤의 내용으로 정한다: 내용이 같으면 판 값도 같다
            let revision = crate::tasks::sha256(&value.to_string())[..16].to_string();
            let etag = format!("\"{revision}\"");
            let same = parts
                .headers
                .get(header::IF_NONE_MATCH)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.split(',').any(|v| v.trim().trim_start_matches("W/") == etag));
            if same {
                return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
            }
            value["revision"] = revision.into();
            ([(header::ETAG, etag)], Json(value)).into_response()
        }
        Ok(Answer::File { source, name }) => file(*source, &name, &parts).await,
    }
}

/// 원본 bytes. 브라우저가 열어 실행할 답이 아니라 받아 둘 파일이다
async fn file(source: crate::library::ViewSource, name: &str, parts: &Parts) -> Response {
    let leaf = name.rsplit('/').next().unwrap_or(name);
    let named: String = leaf
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'-' | b'_' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    let base = Response::builder()
        .header(header::CONTENT_TYPE, aaa_proto::mime_of(leaf).unwrap_or("application/octet-stream"))
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename*=UTF-8''{named}"));
    let response = files::ranged(base, source, &parts.headers, &parts.method).await;
    if response.status() == StatusCode::RANGE_NOT_SATISFIABLE {
        let range = response.headers().get(header::CONTENT_RANGE).cloned();
        let mut out = refuse(StatusCode::RANGE_NOT_SATISFIABLE, "bad_range", "파일 크기를 벗어난 범위다");
        out.headers_mut().extend(range.map(|v| (header::CONTENT_RANGE, v)));
        return out;
    }
    if response.status().is_server_error() || response.status().is_client_error() {
        return refuse(StatusCode::SERVICE_UNAVAILABLE, "unavailable", "파일을 읽지 못했다");
    }
    response
}

#[cfg(test)]
mod tests;
