//! 브라우저가 문서로 연 md(공유 주소·새 탭·웹 보고서 안 링크)를 꾸민 페이지로 감싼다(plan §8.575).
//!
//! 남이 쓴 md가 온다. 글은 HTML에 끼우지 않고 `<`를 없앤 JSON 자료로 넣으며, script는 이 응답의 nonce가 붙은 것 하나만 돈다.
//! 권한·만료·폐기는 부르는 쪽이 원본을 연 뒤라 그대로다. fetch·HEAD·Range·내려받기·미리 읽기에는 원본을 보낸다.

use std::borrow::Cow;
use std::sync::OnceLock;

use super::*;

/// 앱 안 파일 보기의 md 예산과 같다(web filePreviewText.ts `TEXT_PREVIEW_BYTES`). 넘는 글은 앞부분과 「원문 전체 보기」(`?raw=1`)를 준다
pub(super) const DOC_BYTES: u64 = 256 * 1024;

const SANDBOX: &str = "sandbox allow-scripts allow-popups allow-popups-to-escape-sandbox allow-downloads";

/// 꾸민 페이지로 답할 요청인지. 웹 자산 없이 빌드한 host는 원본을 보낸다
pub(super) fn wanted(name: &str, method: &Method, headers: &HeaderMap, q: &FileQuery) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    matches!(ext.as_deref(), Some("md" | "markdown"))
        && q.download.is_none()
        && q.raw.is_none()
        && !headers.contains_key(header::RANGE)
        && report_navigation(method, headers)
        && bundle().is_some()
}

pub(super) struct Doc<'a> {
    /// 보고서 폴더 안 상대 경로(파일 하나만 읽는 주소는 이름)
    pub path: &'a str,
    /// 파일 앞부분(`DOC_BYTES`까지)과 전체 크기
    pub bytes: &'a [u8],
    pub size: u64,
    /// 옆 파일(그림·다른 md)도 읽는 보기 경로의 주소. 없으면 파일 하나만 읽는 주소라 링크·그림을 열지 않는다
    pub folder: Option<String>,
}

struct Bundle {
    script: Cow<'static, [u8]>,
    style: Cow<'static, [u8]>,
}

fn bundle() -> Option<&'static Bundle> {
    static BUNDLE: OnceLock<Option<Bundle>> = OnceLock::new();
    BUNDLE
        .get_or_init(|| {
            let read = |name: &str| {
                assets::WEB_ASSETS
                    .iter()
                    .find(|a| a.name == name)?
                    .identity()
                    .inspect_err(|error| aaa_common::diagnostic::observe(error, "문서 페이지 자산을 풀지 못했다"))
                    .ok()
            };
            Some(Bundle { script: read("doc-page/page.js")?, style: read("doc-page/page.css")? })
        })
        .as_ref()
}

fn csp(folder: Option<&str>, nonce: &str) -> String {
    let files = folder.unwrap_or("'none'");
    let images = folder.map_or("data:".to_string(), |f| format!("{f} data:"));
    format!(
        "{SANDBOX}; default-src 'none'; script-src 'nonce-{nonce}'; style-src 'unsafe-inline'; img-src {images}; \
         media-src {files}; connect-src {files}; base-uri 'none'; form-action 'none'; frame-ancestors 'self'"
    )
}

/// 보일 앞부분: 잘렸으면 마지막 온전한 줄까지(한 줄이 예산보다 길면 글자 경계까지). 깨진 UTF-8은 대체 글자로 보인다
fn shown(bytes: &[u8], size: u64) -> &[u8] {
    if bytes.len() as u64 >= size {
        return bytes;
    }
    if let Some(at) = bytes.iter().rposition(|b| *b == b'\n') {
        return &bytes[..=at];
    }
    match std::str::from_utf8(bytes) {
        Err(e) if e.error_len().is_none() => &bytes[..e.valid_up_to()],
        _ => bytes,
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn html(doc: &Doc, bundle: &Bundle, nonce: &str) -> Vec<u8> {
    let part = shown(doc.bytes, doc.size);
    let data = serde_json::json!({
        "path": doc.path,
        "text": String::from_utf8_lossy(part),
        "size": doc.size,
        "shown": part.len(),
        "folder": doc.folder.is_some(),
    })
    .to_string()
    // `</script>`·`<!--`가 자료 밖으로 나가지 못한다
    .replace('<', "\\u003c");
    let title = escape(doc.path.rsplit('/').next().unwrap_or(doc.path));
    let mut out = Vec::with_capacity(bundle.script.len() + bundle.style.len() + data.len() + 512);
    out.extend_from_slice(b"<!doctype html><html lang=\"ko\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width, initial-scale=1, viewport-fit=cover\"><meta name=\"color-scheme\" content=\"dark light\"><title>");
    out.extend_from_slice(title.as_bytes());
    out.extend_from_slice(b"</title><style>");
    out.extend_from_slice(&bundle.style);
    out.extend_from_slice(b"</style></head><body><div id=\"root\"></div><script type=\"application/json\" id=\"doc\">");
    out.extend_from_slice(data.as_bytes());
    out.extend_from_slice(format!("</script><script nonce=\"{nonce}\">").as_bytes());
    out.extend_from_slice(&bundle.script);
    out.extend_from_slice(b"</script></body></html>");
    out
}

/// 꾸민 페이지(`wanted`가 참인 요청에만)
pub(super) fn response(doc: &Doc, headers: &HeaderMap) -> Response {
    let Some(bundle) = bundle() else { return StatusCode::INTERNAL_SERVER_ERROR.into_response() };
    let nonce = hex::encode(rand::random::<[u8; 16]>());
    let policy = HeaderValue::from_str(&csp(doc.folder.as_deref(), &nonce))
        .expect("검증한 웹 origin과 percent encoding은 안전한 헤더다");
    let page = html(doc, bundle, &nonce);
    let mut res = Response::builder()
        .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
        .header(header::CACHE_CONTROL, "private, no-store")
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, policy)
        .header(header::X_FRAME_OPTIONS, "SAMEORIGIN")
        .header(header::VARY, "Accept-Encoding, Sec-Fetch-Mode, Sec-Fetch-Dest");
    let body = if assets::accepts_gzip(headers) {
        res = res.header(header::CONTENT_ENCODING, "gzip");
        Body::from_stream(report_delivery::gzip(futures_util::stream::iter([Ok(page)]).boxed()))
    } else {
        res = res.header(header::CONTENT_LENGTH, page.len());
        Body::from(page)
    };
    res.body(body).unwrap()
}

/// 기기 cookie로 읽는 파일 하나(`/f/`·첨부·질문 자료). 페이지에서 다시 부르면 cookie가 없어 옆 파일도 원본도 읽지 못한다. 그래서
/// 글 전체를 그대로 담을 수 있을 때만 꾸미고, 크거나 깨진 글은 None(부르는 쪽이 원본을 보낸다)이다
pub(super) fn single(path: &str, bytes: &[u8], headers: &HeaderMap) -> Option<Response> {
    (bytes.len() as u64 <= DOC_BYTES && std::str::from_utf8(bytes).is_ok())
        .then(|| response(&Doc { path, bytes, size: bytes.len() as u64, folder: None }, headers))
}

/// 스트림의 앞부분을 모은다
pub(super) async fn collect(
    mut body: impl futures_util::Stream<Item = Result<Vec<u8>, std::io::Error>> + Unpin,
) -> Result<Vec<u8>, std::io::Error> {
    let mut out = Vec::new();
    while let Some(chunk) = body.next().await {
        out.extend(chunk?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(text: &[u8], size: u64) -> String {
        let bundle = Bundle { script: Cow::Borrowed(b"run()"), style: Cow::Borrowed(b"a{}") };
        String::from_utf8(html(
            &Doc { path: "a/<b>.md", bytes: text, size, folder: Some("https://example.ts.net/v/cap/".into()) },
            &bundle,
            "n0",
        ))
        .unwrap()
    }

    #[test]
    fn hostile_text_stays_data_and_only_the_nonce_script_runs() {
        let text = "</script><script>steal()</script><!-- <img src=x onerror=steal()>";
        let html = page(text.as_bytes(), text.len() as u64);
        assert_eq!(html.matches("<script").count(), 2, "{html}");
        assert_eq!(html.matches("</script").count(), 2);
        assert!(!html.contains("<!--") && !html.contains("<img") && !html.contains("<b>"));
        let data = html.split("id=\"doc\">").nth(1).unwrap().split("</script>").next().unwrap();
        let data: serde_json::Value = serde_json::from_str(data).unwrap();
        assert_eq!(data["text"], text);
        assert_eq!(data["path"], "a/<b>.md");

        let policy = csp(Some("https://example.ts.net/v/cap/"), "n0");
        assert!(policy.contains("script-src 'nonce-n0';") && policy.contains("default-src 'none'"));
        assert!(policy.contains("img-src https://example.ts.net/v/cap/ data:;"));
        assert!(policy.contains("connect-src https://example.ts.net/v/cap/;"));
        for loose in ["allow-same-origin", "allow-top-navigation", "allow-forms", "unsafe-eval", "'self' "] {
            assert!(!policy.contains(loose), "{loose}: {policy}");
        }
        assert!(!policy.split("style-src").next().unwrap().contains("unsafe-inline"));
        assert!(csp(None, "n0").contains("connect-src 'none'") && csp(None, "n0").contains("img-src data:;"));
    }

    #[test]
    fn a_single_file_is_a_page_only_when_it_holds_the_whole_text() {
        let headers = HeaderMap::new();
        if bundle().is_none() {
            return;
        }
        assert!(single("a.md", &vec![b'a'; DOC_BYTES as usize], &headers).is_some());
        assert!(single("a.md", &vec![b'a'; DOC_BYTES as usize + 1], &headers).is_none());
        assert!(single("a.md", b"a\xff", &headers).is_none());
    }

    #[test]
    fn large_and_broken_text_is_cut_on_a_line_and_never_fails() {
        assert_eq!(shown(b"one\ntwo\nthr", 100), b"one\ntwo\n");
        assert_eq!(shown(b"one\ntwo", 7), b"one\ntwo");
        assert_eq!(shown("가나".as_bytes().split_at(5).0, 6), "가".as_bytes());
        assert_eq!(shown(b"", 0), b"");
        let html = page(b"a\xff\xfeb\0c", 6);
        assert!(html.contains("a\u{fffd}\u{fffd}b\\u0000c"), "{html}");
    }
}
