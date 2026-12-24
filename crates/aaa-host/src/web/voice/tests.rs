use super::*;
use tower::ServiceExt;

const PUBLIC: &str = "mac-a.example.ts.net:8443";
const LOOP: &str = "127.0.0.1:7000";

struct Lab(Arc<Host>, std::path::PathBuf);
impl Drop for Lab {
    fn drop(&mut self) {
        aaa_common::diagnostic::ignored(std::fs::remove_dir_all(&self.1), "정리 실패가 시험 결과를 덮지 않게 한다");
    }
}

fn lab() -> Lab {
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
    let path = if method == "POST" { "/api/v1/voice/messages" } else { "/api/v1/voice/health" };
    let mut req = Request::builder().method(method).uri(path);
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

const LOCAL: Option<&str> = Some("127.0.0.1:50000");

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
            (LOCAL, vec![("host", PUBLIC), ("x-forwarded-for", "100.64.0.9"), ("x-forwarded-proto", "https")]),
            (LOCAL, vec![("host", PUBLIC)]),
            (LOCAL, vec![("x-forwarded-for", "100.64.0.9")]),
            (LOCAL, vec![("x-forwarded-host", PUBLIC)]),
            (LOCAL, vec![("tailscale-user-login", "a@example.com")]),
            (LOCAL, vec![("forwarded", "for=100.64.0.9")]),
            (Some("100.64.0.9:50000"), vec![]),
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
