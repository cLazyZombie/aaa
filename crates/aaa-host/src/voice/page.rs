//! 웹 보고서(HTML)에서 읽을 글만 뽑는다. 화면을 그리지 않으므로 HTML 해석기는 쓰지 않는다: 태그·스타일·스크립트를 빼고
//! 제목은 `##`, 목록은 `-`, 표는 `|`로 남겨 Markdown 보고와 같은 길(절 나누기·`say`)로 읽는다.
//!
//! 스크립트가 그리는 내용은 원문에 글로 없으므로 나오지 않는다.

use std::collections::HashSet;

/// 글이 아니거나 읽어 줄 것이 아닌 것. 통째로 뺀다
const SKIP: &[&str] = &[
    "script", "style", "template", "noscript", "nav", "svg", "canvas", "iframe", "object", "video", "audio", "button",
    "select", "textarea",
];
const BLOCK: &[&str] = &[
    "address",
    "article",
    "aside",
    "body",
    "dd",
    "details",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "header",
    "hr",
    "main",
    "section",
    "summary",
    "tbody",
    "tfoot",
    "thead",
];

struct Tag<'a> {
    name: String,
    close: bool,
    attrs: &'a str,
    end: usize,
}

/// `at`의 `<`에서 시작하는 태그. 글 속의 부등호면 None. 따옴표 안의 `>`는 끝이 아니다
fn tag(html: &str, at: usize) -> Option<Tag<'_>> {
    let rest = &html[at + 1..];
    let close = rest.starts_with('/');
    let body = &rest[usize::from(close)..];
    let len = body.find(|c: char| !c.is_ascii_alphanumeric() && c != '-').unwrap_or(body.len());
    if !body.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut quote = None;
    for (i, c) in body[len..].char_indices() {
        match (quote, c) {
            (None, '>') => {
                let start = at + 1 + usize::from(close);
                let attrs = &body[len..len + i];
                return Some(Tag { name: body[..len].to_ascii_lowercase(), close, attrs, end: start + len + i + 1 });
            }
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if q == c => quote = None,
            _ => {}
        }
    }
    None
}

fn attr(tag: &Tag, name: &str) -> Option<String> {
    let lower = tag.attrs.to_ascii_lowercase();
    let at = lower.match_indices(name).map(|(i, _)| i).find(|i| {
        lower[..*i].ends_with(|c: char| c.is_ascii_whitespace())
            && lower[i + name.len()..].trim_start().starts_with('=')
    })?;
    let value = tag.attrs[at + name.len()..].trim_start().strip_prefix('=')?.trim_start();
    let value = match value.chars().next()? {
        q @ ('"' | '\'') => value[1..].split(q).next()?,
        _ => value.split_ascii_whitespace().next()?,
    };
    Some(decode(value)).filter(|v| !v.trim().is_empty())
}

/// 여는 태그 뒤 `from`에서 짝이 되는 닫는 태그의 (시작, 끝)
fn close(html: &str, name: &str, from: usize) -> Option<(usize, usize)> {
    let raw = matches!(name, "script" | "style" | "textarea" | "title");
    let (mut at, mut depth) = (from, 1);
    while let Some(i) = html[at..].find('<') {
        at += i;
        match tag(html, at) {
            Some(t) if t.name == name && t.close => {
                depth -= 1;
                if depth == 0 {
                    return Some((at, t.end));
                }
                at = t.end;
            }
            // 스크립트 글 속의 `<`는 태그가 아니다
            Some(t) if !raw => {
                depth += usize::from(t.name == name && !t.attrs.ends_with('/'));
                at = t.end;
            }
            _ => at += 1,
        }
    }
    None
}

fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        let found = end.and_then(|end| {
            let name = &rest[1..end];
            let code = match name.strip_prefix('#') {
                Some(n) => match n.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => n.parse().ok()?,
                },
                None => u32::from(match name {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    "nbsp" | "ensp" | "emsp" | "thinsp" => ' ',
                    "middot" => '·',
                    "bull" => '•',
                    "hellip" => '…',
                    "ndash" => '–',
                    "mdash" => '—',
                    "lsquo" => '‘',
                    "rsquo" => '’',
                    "ldquo" => '“',
                    "rdquo" => '”',
                    "laquo" => '«',
                    "raquo" => '»',
                    "larr" => '←',
                    "rarr" => '→',
                    "uarr" => '↑',
                    "darr" => '↓',
                    "times" => '×',
                    "deg" => '°',
                    "plusmn" => '±',
                    "le" => '≤',
                    "ge" => '≥',
                    "ne" => '≠',
                    "copy" => '©',
                    _ => return None,
                }),
            };
            Some((char::from_u32(if code == 0xa0 { 0x20 } else { code })?, end + 1))
        });
        let (c, len) = found.unwrap_or(('&', 1));
        out.push(c);
        rest = &rest[len..];
    }
    out + rest
}

#[derive(Default)]
struct Writer {
    out: String,
    /// 다음 글 앞에 넣을 줄바꿈 수
    breaks: usize,
    space: bool,
    /// 제목·표 칸 안: 줄을 바꾸지 않는다
    line: bool,
    row: bool,
    pre: bool,
    /// 방금 목록 표시를 썼다. 그 안의 첫 문단은 같은 줄에 쓴다
    mark: bool,
    /// 제목 안의 숫자 배지(`<span>8</span>1단계`)가 끝났다. 화면에는 떨어져 보인다
    badge: bool,
    /// 열린 목록. 번호 목록이면 다음 번호
    lists: Vec<Option<u32>>,
}

impl Writer {
    fn lines(&mut self, n: usize) {
        if self.line {
            self.space = true;
        } else if !std::mem::take(&mut self.mark) {
            self.breaks = self.breaks.max(n);
        }
    }

    fn word(&mut self, text: &str) {
        self.mark = false;
        if self.breaks > 0 {
            if !self.out.is_empty() {
                self.out.extend(std::iter::repeat_n('\n', self.breaks));
            }
            (self.breaks, self.space) = (0, false);
        } else if self.space && !self.out.is_empty() && !self.out.ends_with([' ', '\n']) {
            self.out.push(' ');
        }
        self.space = false;
        self.out.push_str(text);
    }

    fn text(&mut self, text: &str) {
        let text = decode(text);
        if self.pre {
            if !text.is_empty() {
                self.word(&text);
            }
            return;
        }
        let blank = |c: char| c.is_ascii_whitespace();
        if !text.is_empty() {
            self.space |= std::mem::take(&mut self.badge) && text.starts_with(char::is_alphanumeric);
        }
        self.space |= text.starts_with(blank);
        for word in text.split_ascii_whitespace() {
            self.word(word);
            self.space = true;
        }
        self.space = text.ends_with(blank) || (self.space && text.trim_ascii().is_empty());
    }

    fn end_row(&mut self) {
        if std::mem::take(&mut self.row) {
            self.space = true;
            self.word("|");
            self.line = false;
            self.lines(1);
        }
    }

    fn tag(&mut self, t: &Tag) {
        let heading = matches!(t.name.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
        match (t.name.as_str(), t.close) {
            // 표 칸 안의 제목은 칸의 글이다
            (_, false) if heading && !self.row => {
                self.line = false;
                self.lines(2);
                self.word(&"#".repeat(usize::from(t.name.as_bytes()[1] - b'0')));
                (self.line, self.space) = (true, true);
            }
            (_, true) if heading && !self.row => {
                self.line = false;
                self.lines(2);
            }
            ("table", _) | ("tr", _) => {
                self.end_row();
                self.lines(if t.name == "table" { 2 } else { 1 });
            }
            ("td" | "th", false) => {
                self.line = false;
                if !std::mem::replace(&mut self.row, true) {
                    self.lines(1);
                }
                self.space = true;
                self.word("|");
                (self.line, self.space) = (true, true);
            }
            ("ul" | "ol", false) => {
                self.lines(if self.lists.is_empty() { 2 } else { 1 });
                let first = attr(t, "start").and_then(|n| n.parse().ok()).unwrap_or(1);
                self.lists.push((t.name == "ol").then_some(first));
            }
            ("ul" | "ol", true) => {
                self.lists.pop();
                self.lines(if self.lists.is_empty() { 2 } else { 1 });
            }
            ("li", false) => {
                self.lines(1);
                let depth = self.lists.len().saturating_sub(1);
                let mark = match self.lists.last_mut() {
                    Some(Some(n)) => {
                        *n = n.saturating_add(1);
                        format!("{}.", *n - 1)
                    }
                    _ => "-".into(),
                };
                self.word(&format!("{}{mark} ", if self.line { String::new() } else { "  ".repeat(depth) }));
                self.mark = !self.line;
            }
            ("pre", false) if !self.line => {
                self.lines(2);
                self.word("```\n");
                self.pre = true;
            }
            ("pre", true) if self.pre => {
                self.pre = false;
                self.word(if self.out.ends_with('\n') { "```" } else { "\n```" });
                self.lines(2);
            }
            ("br", _) if self.pre => self.word("\n"),
            ("br", _) | ("li", true) => self.lines(1),
            ("p" | "blockquote", _) => self.lines(2),
            ("span", true) if self.line && !self.row => {
                self.badge = self.out.ends_with(|c: char| c.is_ascii_digit());
            }
            ("img", _) => {
                if let Some(alt) = attr(t, "alt") {
                    self.text(&format!(" [그림: {}] ", alt.trim()));
                }
            }
            (name, _) if BLOCK.contains(&name) => self.lines(1),
            _ => {}
        }
    }
}

/// (제목, 글)
pub(super) fn read(html: &str) -> (Option<String>, String) {
    let mut w = Writer::default();
    let mut title = None;
    let mut open: HashSet<String> = HashSet::new();
    let mut at = 0;
    while at < html.len() {
        let Some(i) = html[at..].find('<') else {
            w.text(&html[at..]);
            break;
        };
        w.text(&html[at..at + i]);
        at += i;
        let rest = &html[at..];
        if rest.starts_with("<!--") {
            at = rest.find("-->").map_or(html.len(), |n| at + n + 3);
        } else if rest.starts_with("<!") || rest.starts_with("<?") {
            at = rest.find('>').map_or(html.len(), |n| at + n + 1);
        } else if let Some(t) = tag(html, at) {
            at = t.end;
            let whole = !t.close && !t.attrs.ends_with('/') && (t.name == "title" || SKIP.contains(&t.name.as_str()));
            if !whole {
                w.tag(&t);
            } else if !open.contains(&t.name) {
                if t.name == "svg"
                    && let Some(label) = attr(&t, "aria-label")
                {
                    w.text(&format!(" [그림: {}] ", label.trim()));
                }
                match close(html, &t.name, at) {
                    Some((end, next)) => {
                        if t.name == "title" && title.is_none() {
                            title = Some(decode(&html[at..end]).split_whitespace().collect::<Vec<_>>().join(" "));
                        }
                        at = next;
                    }
                    // 닫지 않은 스크립트는 끝까지 스크립트다
                    None if matches!(t.name.as_str(), "script" | "style") => break,
                    None => _ = open.insert(t.name),
                }
            }
        } else {
            w.text("<");
            at += 1;
        }
    }
    w.end_row();
    (title.filter(|t| !t.is_empty()), w.out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_headings_paragraphs_lists_and_tables_only() {
        let html = "<!doctype html><html><head><title>주간 &amp; 정리</title><style>p > a{color:red}</style>\
            <script>if (a < b) document.write('<p>숨은 글</p>')</script></head><body><nav><a href=\"#a\">차례</a></nav>\
            <header><h1>주간 정리</h1></header>\n<p>색인을 <b>더했다</b>.\n  둘째&nbsp;문장<br>새 줄 3 < 4</p>\
            <section id=\"a\"><h2><span>8</span>1단계 <span>일</span></h2><ul><li>하나<ul><li>안쪽</li></ul></li><li><p>둘</p></li></ul>\
            <ol start=\"3\"><li>셋<li>넷</ol>\
            <table><thead><tr><th>이름</th><th>값</th></tr></thead><tr><td><p>느림</p><p>빠름</p><td>3&#x2e;5</table>\
            <pre><code>## 제목 아님\n  a &lt; b</code></pre><!-- <p>주석</p> --><img src='x>y.png' alt=\"전 > 후\">\
            <svg aria-label=\"속도 그래프\"><title>축</title><text>10</text></svg><button>복사</button></section></body></html>";
        let (title, text) = read(html);
        assert_eq!(title.as_deref(), Some("주간 & 정리"));
        assert_eq!(
            text,
            "# 주간 정리\n\n색인을 더했다. 둘째 문장\n새 줄 3 < 4\n\n## 8 1단계 일\n\n- 하나\n  - 안쪽\n- 둘\n\n3. 셋\n4. 넷\n\n\
             | 이름 | 값 |\n| 느림 빠름 | 3.5 |\n\n```\n## 제목 아님\n  a < b\n```\n\n[그림: 전 > 후] [그림: 속도 그래프]"
        );
    }

    /// 깨진 HTML에서도 멈추거나 남은 글을 잃지 않는다. 많은 미완성 태그도 한 번만 찾는다
    #[test]
    fn broken_pages_still_read() {
        assert_eq!(read("앞 <nav><p>뒤").1, "앞\n\n뒤");
        assert_eq!(read("앞 <b 끝없는").1, "앞 <b 끝없는");
        assert_eq!(read("a<script>b").1, "a");
        assert_eq!(read("</ul></table></pre>글&unknown; &#xffffffff; &").1, "글&unknown; &#xffffffff; &");
        let many = "<nav>글 ".repeat(200_000);
        assert_eq!(read(&many).1.matches('글').count(), 200_000);
        assert!(read(&"<".repeat(300_000)).1.len() >= 300_000);
    }
}
