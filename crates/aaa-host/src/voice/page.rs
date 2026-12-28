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
    "caption",
    "dialog",
    "hgroup",
    "legend",
    "menu",
    "optgroup",
    "search",
];

/// 이 안의 글은 태그가 아니다. 제 닫는 태그만 끝이고 `/>`로 닫히지 않는다
const RAW: &[&str] = &["script", "style", "textarea", "title"];
/// 들여쓰기로 보이는 목록 깊이. 닫지 않은 목록이 이어지면 깊이만큼 글이 불어난다
const DEEP: usize = 8;

struct Tag<'a> {
    name: String,
    close: bool,
    attrs: &'a str,
    end: usize,
}

impl Tag<'_> {
    fn raw(&self) -> bool {
        RAW.contains(&self.name.as_str())
    }

    /// 여는 태그이고 그 안에 내용이 있다
    fn opens(&self) -> bool {
        !self.close && (self.raw() || !self.attrs.ends_with('/'))
    }
}

struct Page<'a> {
    html: &'a str,
    /// 끝까지 훑고도 태그의 끝을 못 찾은 수. 많으면 따옴표를 보지 않는다: 깨진 태그가 많아도 훑는 양이 글 크기에 비례한다
    misses: u32,
    /// 마지막 `>`. 이 뒤에는 태그가 없다
    last: usize,
}

impl<'a> Page<'a> {
    fn new(html: &'a str) -> Self {
        Page { html, misses: 0, last: html.rfind('>').unwrap_or(0) }
    }

    /// `at`의 `<`에서 시작하는 태그. 글 속의 부등호면 None. 따옴표로 싼 값 속의 `>`는 끝이 아니다
    fn tag(&mut self, at: usize) -> Option<Tag<'a>> {
        let rest = &self.html[at + 1..];
        let close = rest.starts_with('/');
        let start = at + 1 + usize::from(close);
        let body = &self.html[start..];
        if at > self.last || !body.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return None;
        }
        let len = body.find(|c: char| !c.is_ascii_alphanumeric() && c != '-')?;
        let mut end = None;
        if self.misses < 32 {
            // 따옴표는 `=` 바로 뒤에서만 값을 연다
            let (mut quote, mut value) = (None, false);
            for (i, c) in body.bytes().enumerate().skip(len) {
                match (quote, c) {
                    (Some(q), c) => {
                        if q == c {
                            quote = None;
                        }
                    }
                    (None, b'>') => {
                        end = Some(i);
                        break;
                    }
                    (None, b'"' | b'\'') if value => (quote, value) = (Some(c), false),
                    (None, b'=') => value = true,
                    (None, c) => value &= c.is_ascii_whitespace(),
                }
            }
            self.misses += u32::from(end.is_none());
        }
        let end = end.or_else(|| body.find('>'))?;
        let name = body[..len].to_ascii_lowercase();
        Some(Tag { name, close, attrs: body.get(len..end).unwrap_or_default(), end: start + end + 1 })
    }

    /// `from` 뒤 첫 `</이름>`의 (시작, 끝). 안의 태그와 주석은 풀지 않는다: 잘못 짚어 뒤 본문을 삼키느니 안의 글이 조금 남는 편이 낫다
    fn close(&self, name: &str, from: usize) -> Option<(usize, usize)> {
        let bytes = self.html.as_bytes();
        let (at, _) = self.html[from..].match_indices("</").find(|(i, _)| {
            let after = &bytes[from + i + 2..];
            after.get(..name.len()).is_some_and(|n| n.eq_ignore_ascii_case(name.as_bytes()))
                && after.get(name.len()).is_some_and(|c| !c.is_ascii_alphanumeric())
        })?;
        let at = from + at;
        Some((at, at + self.html[at..].find('>')? + 1))
    }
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

/// 문자 참조를 풀고 폭 없는 글자를 뺀다. 남겨 두면 그것으로 끊긴 이메일과 경로가 가림을 지나친다
fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        match entity(rest) {
            Some((c, len)) => {
                out.push(c);
                rest = &rest[len..];
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out.retain(
        |c| !matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{feff}'),
    );
    out
}

/// `&` 뒤의 (글자, 길이)
fn entity(rest: &str) -> Option<(char, usize)> {
    if let Some(number) = rest.strip_prefix('#') {
        let hex = number.starts_with(['x', 'X']);
        let digits = &number[usize::from(hex)..];
        let radix = if hex { 16 } else { 10 };
        let len = digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len());
        let code = u32::from_str_radix(&digits[..len], radix).ok()?;
        // 번호 참조는 `;`가 없어도 참조다
        let end = 1 + usize::from(hex) + len;
        return Some((
            char::from_u32(if code == 0xa0 { 0x20 } else { code })?,
            end + usize::from(rest[end..].starts_with(';')),
        ));
    }
    let len = rest.bytes().take(12).position(|b| b == b';')?;
    let c = match &rest[..len] {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" | "ensp" | "emsp" | "thinsp" | "Tab" | "NewLine" => ' ',
        "shy" | "zwj" | "zwnj" => '\u{200b}',
        "commat" => '@',
        "sol" => '/',
        "bsol" => '\\',
        "colon" => ':',
        "period" => '.',
        "lowbar" => '_',
        "plus" => '+',
        "percnt" => '%',
        "num" => '#',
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
    };
    Some((c, len + 1))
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
    /// 열린 코드 글이 시작한 자리(fence 앞)
    pre: Option<usize>,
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
        if self.pre.is_some() {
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

    fn end_pre(&mut self) {
        let Some(start) = self.pre.take() else { return };
        // 안의 글에 fence가 있으면 더 긴 것으로 싼다
        let inside = self.out[start..].split(|c| c != '`').map(str::len).max().unwrap_or(0);
        let more = (inside + 1).saturating_sub(3);
        self.out.insert_str(start, &"`".repeat(more));
        if !self.out.ends_with('\n') {
            self.word("\n");
        }
        self.word(&"`".repeat(3 + more));
        self.lines(2);
    }

    fn tag(&mut self, t: &Tag) {
        let heading = matches!(t.name.as_str(), "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
        match (t.name.as_str(), t.close) {
            // 표 칸 안의 제목은 칸의 글이다
            (_, false) if heading && !self.row => {
                // 닫지 않은 코드 글이 뒤의 절을 삼키지 않는다
                self.end_pre();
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
                let depth = self.lists.len().saturating_sub(1).min(DEEP);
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
            // 표 칸 안의 제목은 줄을 바꾸지 않고 띄운다
            _ if heading => self.lines(1),
            ("pre", false) if !self.line && self.pre.is_none() => {
                // fence는 목록 표시 뒤가 아니라 제 줄에서 시작한다
                self.mark = false;
                self.lines(2);
                self.word("```");
                self.pre = Some(self.out.len());
                self.word("\n");
            }
            ("pre", true) => self.end_pre(),
            ("br", _) if self.pre.is_some() => self.word("\n"),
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
    let (mut w, mut page) = (Writer::default(), Page::new(html));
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
        } else if let Some(t) = page.tag(at) {
            at = t.end;
            let whole = t.opens() && (t.name == "title" || SKIP.contains(&t.name.as_str()));
            if !whole {
                w.tag(&t);
            } else if !open.contains(&t.name) {
                if t.name == "svg"
                    && let Some(label) = attr(&t, "aria-label")
                {
                    w.text(&format!(" [그림: {}] ", label.trim()));
                }
                match page.close(&t.name, at) {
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
    w.end_pre();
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
        assert_eq!(read("<script src=https://a.example/b/>let x=1</script><style/>p{}</style>글").1, "글");
        assert_eq!(
            read("<img alt=It's src=x><p>결론</p><p>it's</p><a href=\"x\"\">끝</a>").1,
            "[그림: It's]\n\n결론\n\nit's\n\n끝"
        );
        assert_eq!(
            read("<table><tr><td><h3>속도</h3>빠름</table><legend>제목</legend>본문").1,
            "| 속도 빠름 |\n\n제목\n본문"
        );
        let many = "<nav>글 ".repeat(200_000);
        assert_eq!(read(&many).1.matches('글').count(), 200_000);
        assert!(read(&"<".repeat(300_000)).1.len() >= 300_000);
    }

    /// 훑는 양과 나오는 글이 원문 크기에 비례한다. 제곱이면 이 크기에서 몇 분이 걸리거나 수십 GB가 된다
    #[test]
    fn hostile_pages_cost_only_their_size() {
        const N: usize = 300_000;
        for html in [
            "<ul><li>가".repeat(N),
            "<b ".repeat(N),
            "<b a=\"".repeat(N) + ">\"",
            "<b a='\">".repeat(N),
            format!("<script>{}</script>", "<a".repeat(N)),
            format!("<nav>{}", "<script>".repeat(N)),
            format!("<nav>{}", "</nav ".repeat(N)),
            "<pre>```".repeat(N),
            "<title><textarea><svg>".repeat(N),
        ] {
            assert!(read(&html).1.len() <= html.len() * 10 + 100);
        }
    }

    /// 화면에 이어 보이는 이메일과 경로는 글에서도 이어진다: 그래야 가림이 알아본다
    #[test]
    fn references_cannot_hide_text_from_the_mask() {
        for html in [
            "jane&commat;leak.example.com",
            "jane&#64leak.example.com",
            "jane&#x0000000040;leak.example.com",
            "jane&#8203;@leak&shy;.example.com",
            "ja\u{200b}ne@<b>leak</b>.example.com",
        ] {
            assert_eq!(read(html).1, "jane@leak.example.com", "{html}");
        }
        assert_eq!(read("&sol;Users&sol;me").1, concat!("/Users", "/me"));
    }

    #[test]
    fn an_empty_style_or_title_in_a_drawing_keeps_the_text_after_it() {
        for empty in ["<style/>", "<script/>", "<title/>"] {
            let html = format!(
                "<p>앞</p><svg>{empty}<path d='M0 0'/></svg><h2>결론</h2><p>본문</p><svg><title>축</title></svg>"
            );
            assert_eq!(read(&html).1, "앞\n\n## 결론\n\n본문", "{empty}");
        }
    }

    #[test]
    fn a_tag_named_in_a_comment_keeps_the_text_after_it() {
        for name in ["script", "nav"] {
            let html = format!("<nav><!-- <{name}> --></nav><p>결론</p><script>x</script><nav>차례</nav>끝");
            assert_eq!(read(&html).1, "결론\n\n끝", "{name}");
        }
    }

    #[test]
    fn code_right_inside_a_list_does_not_hide_later_sections() {
        let text = read("<ul><li><pre>code</pre></li></ul><h2>다음</h2><p>글</p>").1;
        assert_eq!(text, "- \n\n```\ncode\n```\n\n## 다음\n\n글");
        let titles: Vec<_> = super::super::mask::sections(&text).into_iter().map(|s| s.title).collect();
        assert_eq!(titles, ["결론", "다음"]);
    }

    #[test]
    fn a_fence_inside_code_does_not_hide_later_sections() {
        let text = read("<pre>```\ncode</pre><h2>다음</h2><p>글</p>").1;
        assert_eq!(text, "````\n```\ncode\n````\n\n## 다음\n\n글");
        let titles: Vec<_> = super::super::mask::sections(&text).into_iter().map(|s| s.title).collect();
        assert_eq!(titles, ["결론", "다음"]);
        assert_eq!(read("<pre>code<h2>다음</h2>글<pre>끝").1, "```\ncode\n```\n\n## 다음\n\n글\n\n```\n끝\n```");
    }
}
