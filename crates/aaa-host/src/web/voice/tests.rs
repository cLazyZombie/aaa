use super::*;
use tower::ServiceExt;

const PUBLIC: &str = "mac-a.example.ts.net:8443";
const LOOP: &str = "127.0.0.1:7000";

pub(super) struct Lab(pub Arc<Host>, pub std::path::PathBuf);
impl Drop for Lab {
    fn drop(&mut self) {
        aaa_common::diagnostic::ignored(std::fs::remove_dir_all(&self.1), "정리 실패가 시험 결과를 덮지 않게 한다");
    }
}

pub(super) fn lab() -> Lab {
    let dir = std::env::temp_dir().join(format!("aaa-voice-web-{}", aaa_common::util::new_id()));
    let mut cfg = aaa_config::HostConfig::default();
    cfg.projects.root = dir.join("projects").display().to_string();
    let h = Host::open(cfg, dir.clone()).unwrap();
    h.web_port.store(7000, Ordering::Relaxed);
    h.db.set_meta("publish_origin", &format!("https://{PUBLIC}")).unwrap();
    Lab(h, dir)
}

/// 거절 코드. `extra`의 host는 기본 Host를 바꾼다
async fn ask(l: &Lab, method: &str, peer: Option<&str>, extra: &[(&str, &str)]) -> (u16, String) {
    send_raw(l, method, if method == "POST" { "/messages" } else { "/health" }, peer, extra).await
}

pub(super) async fn send_raw(
    l: &Lab,
    method: &str,
    path: &str,
    peer: Option<&str>,
    extra: &[(&str, &str)],
) -> (u16, String) {
    let token = std::fs::read_to_string(l.1.join("voice-token")).unwrap_or_default();
    let mut headers: Vec<(&str, String)> = vec![
        ("host", LOOP.into()),
        ("x-aaa-voice", "1".into()),
        ("authorization", format!("Bearer {token}")),
        ("content-type", "application/json".into()),
    ];
    for (name, value) in extra {
        headers.retain(|(n, _)| n != name);
        if !value.is_empty() {
            headers.push((name, value.to_string()));
        }
    }
    let mut req = Request::builder().method(method).uri(format!("/api/v1/voice{path}"));
    for (name, value) in headers {
        req = req.header(name, value);
    }
    let mut req = req.body(Body::from(r#"{"conversation_id":"demo","text":"말"}"#)).unwrap();
    if let Some(peer) = peer {
        req.extensions_mut().insert(ConnectInfo(Peer(peer.parse().unwrap())));
    }
    let res = super::super::router(l.0.clone()).oneshot(req).await.unwrap();
    let status = res.status().as_u16();
    let bytes = axum::body::to_bytes(res.into_body(), 4096).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    (status, body["error"]["code"].as_str().unwrap_or("ok").to_string())
}

pub(super) const LOCAL: Option<&str> = Some("127.0.0.1:50000");

/// 꺼져 있으면 토큰이 있든 없든 까닭을 JSON으로 거절하고, 끄면 앞 토큰이 되살아나지 않는다
#[tokio::test]
async fn off_by_default_and_off_kills_the_token() {
    let l = lab();
    assert_eq!(ask(&l, "GET", LOCAL, &[]).await, (403, "voice_off".into()));
    assert_eq!(ask(&l, "POST", LOCAL, &[]).await, (403, "voice_off".into()));
    l.0.voice_set(true, false, "device:t").unwrap();
    let old = std::fs::read_to_string(l.1.join("voice-token")).unwrap();
    assert!(l.0.voice_token_ok(&old));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(l.1.join("voice-token")).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(l.0.db.meta("voice_token_hash").unwrap().is_some_and(|h| h != old), "DB에는 해시만");
    l.0.voice_set(true, true, "device:t").unwrap();
    assert!(!l.0.voice_token_ok(&old), "다시 만들면 앞 토큰은 끝");
    let new = std::fs::read_to_string(l.1.join("voice-token")).unwrap();
    l.0.voice_set(false, false, "device:t").unwrap();
    assert!(!l.1.join("voice-token").exists() && !l.0.voice_token_ok(&new) && !l.0.voice_token_ok(""));
    assert_eq!(ask(&l, "GET", LOCAL, &[]).await, (403, "voice_off".into()));
}

/// tailscale serve도 127.0.0.1에서 붙는다: 공개 주소의 Host와, Host를 loopback으로 속여도 남는 전달 머리로 거른다
#[tokio::test]
async fn refuses_tailnet_and_proxied_requests_even_with_the_token() {
    let l = lab();
    l.0.voice_set(true, false, "device:t").unwrap();
    for method in ["GET", "POST"] {
        for (peer, extra) in [
            (LOCAL, vec![("host", PUBLIC), ("x-forwarded-for", "192.0.2.9"), ("x-forwarded-proto", "https")]),
            (LOCAL, vec![("host", PUBLIC)]),
            (LOCAL, vec![("x-forwarded-for", "192.0.2.9")]),
            (LOCAL, vec![("x-forwarded-host", PUBLIC)]),
            (LOCAL, vec![("tailscale-user-login", "a@example.com")]),
            (LOCAL, vec![("forwarded", "for=192.0.2.9")]),
            (Some("192.0.2.9:50000"), vec![]),
            (None, vec![]),
        ] {
            assert_eq!(ask(&l, method, peer, &extra).await, (403, "not_local".into()), "{method} {peer:?} {extra:?}");
        }
    }
}

/// 다른 사이트가 사용자 브라우저로 부르기: 단순 요청·preflight를 거친 요청·이름 바꿔치기
#[tokio::test]
async fn refuses_browsers_and_rebound_names() {
    let l = lab();
    l.0.voice_set(true, false, "device:t").unwrap();
    for (extra, code) in [
        (vec![("origin", "https://evil.example")], "browser"),
        (vec![("origin", "null")], "browser"),
        (vec![("origin", "http://127.0.0.1:7000")], "browser"),
        (vec![("sec-fetch-site", "cross-site")], "browser"),
        (vec![("cookie", "a=b")], "browser"),
        (vec![("x-aaa-voice", "")], "header"),
        (vec![("host", "evil.example:7000")], "not_local"),
        (vec![("host", "localhost:7000")], "not_local"),
        (vec![("host", "127.0.0.1:7001")], "not_local"),
    ] {
        for method in ["GET", "POST"] {
            assert_eq!(ask(&l, method, LOCAL, &extra).await, (403, code.to_string()), "{method} {extra:?}");
        }
    }
    // 브라우저가 묻는 preflight에 허용을 주지 않는다
    let req = Request::builder()
        .method("OPTIONS")
        .uri("/api/v1/voice/messages")
        .header("host", LOOP)
        .header("origin", "https://evil.example")
        .body(Body::empty())
        .unwrap();
    let res = super::super::router(l.0.clone()).oneshot(req).await.unwrap();
    assert!(!res.status().is_success() && !res.headers().contains_key("access-control-allow-origin"));
}

#[tokio::test]
async fn needs_the_token_then_a_known_outside_process() {
    let l = lab();
    l.0.voice_set(true, false, "device:t").unwrap();
    for bad in ["", "Bearer ", "Bearer wrong", "Basic x"] {
        assert_eq!(ask(&l, "GET", LOCAL, &[("authorization", bad)]).await, (401, "unauthorized".into()), "{bad}");
    }
    // 이 포트를 가진 프로세스가 없다: 모르면 거절하고 기록한다
    assert_eq!(ask(&l, "GET", Some("127.0.0.1:1"), &[]).await, (403, "aaa_process".into()));
    assert!(l.0.db.audit_actions().iter().any(|(_, action)| action == "voice_refused"));
}

/// 자동화는 스스로 짝지은 cookie를 가질 수 있다: 이 Mac의 주소로 켜려면 부른 프로세스가 aaa 밖이어야 한다(끄기는 언제나 된다)
#[tokio::test]
async fn a_paired_cookie_alone_cannot_turn_it_on_from_this_mac() {
    let l = lab();
    let (code, _) = l.0.mint_pairing(DeviceRole::Controller, std::time::Instant::now());
    let (cookie, _) = l.0.redeem_pairing(&code, "자동화").unwrap();
    let set = async |on: bool, peer: Option<&str>| {
        let mut req = Request::builder()
            .method("POST")
            .uri("/api/v1/call")
            .header("host", LOOP)
            .header("origin", format!("http://{LOOP}"))
            .header("content-type", "application/json")
            .header("cookie", format!("{}={cookie}", cookie_name(false)))
            .body(Body::from(serde_json::json!({ "op": "voice_set", "on": on, "renew": true }).to_string()))
            .unwrap();
        if let Some(peer) = peer {
            req.extensions_mut().insert(ConnectInfo(Peer(peer.parse().unwrap())));
        }
        let res = super::super::router(l.0.clone()).oneshot(req).await.unwrap();
        String::from_utf8(axum::body::to_bytes(res.into_body(), 4096).await.unwrap().to_vec()).unwrap()
    };
    for peer in [None, Some("127.0.0.1:1")] {
        let refused = set(true, peer).await;
        assert!(refused.contains("forbidden") && !l.0.voice_on(), "{peer:?} {refused}");
    }
    l.0.voice_set(true, false, "device:t").unwrap();
    let off = set(false, None).await;
    assert!(!off.contains("forbidden") && !l.0.voice_on(), "{off}");
}

/// 휴대폰의 공개 주소에서 켜기: tailscale이 연 연결은 프로세스가 보이지 않아도 passkey를 묻는다. 이 Mac의 프로세스가 전달 머리만
/// 흉내 내면 부른 쪽이 보인다(시험 host에는 agent가 없어 모름으로 거절한다)
#[tokio::test]
async fn the_public_address_asks_for_the_passkey_unless_a_local_process_forges_it() {
    let l = lab();
    let (code, _) = l.0.mint_pairing(DeviceRole::Controller, std::time::Instant::now());
    let (cookie, _) = l.0.redeem_pairing(&code, "휴대폰").unwrap();
    let id = l.0.device_role(&cookie).unwrap().0;
    let at = format!("https://{PUBLIC}");
    l.0.db.passkey_put("cred", &id, "mac-a.example.ts.net", &[1], 0).unwrap();
    let ask = async |path: &str, on: bool, peer: &str| {
        let mut req = Request::builder()
            .method("POST")
            .uri(path)
            .header("host", PUBLIC)
            .header("origin", &at)
            .header("x-forwarded-for", "192.0.2.9")
            .header("x-forwarded-proto", "https")
            .header("content-type", "application/json")
            .header("cookie", format!("{}={cookie}", cookie_name(true)))
            .body(Body::from(serde_json::json!({ "op": "voice_set", "on": on, "renew": false }).to_string()))
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(Peer(peer.parse().unwrap())));
        let res = super::super::router(l.0.clone()).oneshot(req).await.unwrap();
        String::from_utf8(axum::body::to_bytes(res.into_body(), 8192).await.unwrap().to_vec()).unwrap()
    };
    let begin = "/api/v1/passkey/approve/begin";
    assert!(ask("/api/v1/call", true, "127.0.0.1:1").await.contains("passkey_required"));
    let asked = ask(begin, true, "127.0.0.1:1").await;
    assert!(asked.contains("challenge"), "{asked}");
    // 이 시험 프로세스가 실제로 연 연결이다
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    l.0.web_port.store(listener.local_addr().unwrap().port(), Ordering::Relaxed);
    let stream = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let mine = stream.local_addr().unwrap().to_string();
    let forged = ask(begin, true, &mine).await;
    assert_eq!(forged.contains("forbidden"), cfg!(any(target_os = "macos", target_os = "linux")), "{forged}");
    assert!(ask(begin, false, &mine).await.contains("challenge"), "끄기는 언제나 된다");
    assert!(!l.0.voice_on());
}

/// 음성은 말을 전하고 읽기만 한다: 토큰으로도, 음성의 신원으로도 새 pane을 열거나 pane에 치거나 설정을 바꿔 권한을 넓히지 못한다
#[tokio::test]
async fn voice_cannot_open_a_pane_or_widen_permissions() {
    let l = lab();
    l.0.voice_set(true, false, "device:t").unwrap();
    let token = std::fs::read_to_string(l.1.join("voice-token")).unwrap();
    for request in [
        serde_json::json!({ "op": "pane_run", "argv": [], "profile": "codex" }),
        serde_json::json!({ "op": "pane_submit", "pane": "p", "text": "말" }),
        serde_json::json!({ "op": "voice_set", "on": true, "renew": true }),
    ] {
        // 토큰은 웹 API의 인증이 아니고, 음성 주소는 웹 요청을 받지 않는다
        for (path, want) in [("/api/v1/call", 401), ("/api/v1/voice/call", 404), ("/api/v1/voice/messages", 403)] {
            let mut req = Request::builder()
                .method("POST")
                .uri(path)
                .header("host", LOOP)
                .header("x-aaa-voice", "1")
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .header("idempotency-key", "k")
                // 웹 주소에는 같은 주소의 화면처럼 보내 앞문을 지나게 한다: 인증에서 막히는지 본다
                .header(if path == "/api/v1/call" { "origin" } else { "x-none" }, format!("http://{LOOP}"))
                .body(Body::from(request.to_string()))
                .unwrap();
            req.extensions_mut().insert(ConnectInfo(Peer("127.0.0.1:1".parse().unwrap())));
            assert_eq!(
                super::super::router(l.0.clone()).oneshot(req).await.unwrap().status(),
                want,
                "{path} {request}"
            );
        }
        // 음성이 host 안에서 쓰는 신원은 보기뿐이다
        let request: FrontRequest = serde_json::from_value(request).unwrap();
        assert_eq!(l.0.call(DeviceRole::Reader, "voice", request).await.unwrap_err().code, ErrorCode::Forbidden);
    }
}

/// 글만 보낸 옛 형식과 한 요청의 모든 그림을 함께 본다. 파일 참조나 경로가 글만 남기고 통과해선 안 된다.
#[test]
fn message_image_limits_and_references() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use serde_json::json;
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";
    let gif = "R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==";
    let read = |body: serde_json::Value| parse(body.to_string().as_bytes());
    let message = |images| json!({"conversation_id":"demo","images":images});
    let rejected = |body| read(body).err().expect("잘못된 첨부가 전송됐다").code;
    let (_, empty) = read(json!({"conversation_id":"demo","text":"말"})).unwrap();
    assert!(empty.is_empty());
    let (body, files) = read(message(json!([png, gif]))).unwrap();
    assert!(body.text.is_empty());
    assert_eq!(files, [STANDARD.decode(png).unwrap(), STANDARD.decode(gif).unwrap()]);
    for value in [
        json!([]),
        json!(null),
        json!(vec![png; 9]),
        json!([{"path":"../../a.png"}]),
        json!([{"id":"other/uploads/abcd.png"}]),
        json!([{"name":"../x.png","bytes":png}]),
    ] {
        assert_eq!(rejected(message(value)), "bad_request");
    }
    assert_eq!(rejected(json!({"conversation_id":"demo","text":"글","attachments":["foreign"]})), "bad_request");
    for bad in [
        "".into(),
        "../a.png".into(),
        STANDARD.encode(b"\x89PNG\r\n\x1a\nnot png"),
        STANDARD.encode(b"\xff\xd8\xff"),
        STANDARD.encode(b"GIF89a"),
        STANDARD.encode(b"RIFFxxxxWEBP"),
        STANDARD.encode(b"\0\0\0\x14ftypmp42"),
        STANDARD.encode(b"<svg/>"),
    ] {
        assert_eq!(rejected(message(json!([png, bad]))), "invalid_image");
    }
    assert_eq!(rejected(message(json!([png, png]))), "duplicate_image");
    let mut text = br#"{"conversation_id":"demo","text":"hello"}"#.to_vec();
    text.resize(65536, b' ');
    assert!(parse(&text).is_ok());
    text.push(b' ');
    assert_eq!(parse(&text).err().unwrap().status, 413);
    let too_big = "A".repeat(4 * 5_592_406);
    assert_eq!(rejected(message(json!([png, too_big]))), "images_too_large");
}

/// 큰 본문을 읽기 전에 실제 음성 입구에서 토큰과 호출 프로세스를 모두 확인한다.
#[tokio::test]
async fn message_images_require_known_caller() {
    let l = lab();
    let credential = aaa_common::util::new_id();
    l.0.db.set_meta("voice_token_hash", &crate::token_hash(&credential)).unwrap();
    for (token, expected) in [("wrong", "unauthorized"), (credential.as_str(), "aaa_process")] {
        let mut req = Request::builder()
            .method("POST")
            .uri("/api/v1/voice/messages")
            .header("host", LOOP)
            .header("x-aaa-voice", "1")
            .header("content-type", "application/json")
            .header("authorization", format!("Bearer {token}"))
            .header("idempotency-key", "k")
            .body(Body::from(r#"{"conversation_id":"demo","images":["bad"]}"#))
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(Peer("127.0.0.1:1".parse().unwrap())));
        let response = super::super::router(l.0.clone()).oneshot(req).await.unwrap();
        let body = axum::body::to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["error"]["code"], expected);
    }
    assert!(l.0.db.voice_by_key("k").unwrap().is_none());
}
