//! 음성 조회의 답이 밖으로 나가기 전에 지나는 한 곳: 칸 고르기, 가림, 글 나누기.
//!
//! 답은 음성 비서를 거쳐 밖의 서비스로 나간다. 그래서 안쪽 자료를 그대로 싣지 않고 `pick`으로 정한 칸만 옮기고,
//! 모든 글은 `mask`를 지난다(등록한 비밀값, 이메일, 홈 폴더). 첨부 파일의 bytes는 원본 그대로 준다.

use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde_json::{Map, Value};

/// 뒤가 잘린 요약의 끝(`이름@회`)도 메일로 본다
static EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"([A-Za-z0-9._%+-]+)@(?:[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}|[A-Za-z][A-Za-z0-9.-]*…?\s*$)")
        .unwrap()
});
/// 이름 끝에 `@2x` 같은 배율이 붙은 그림 파일은 메일이 아니다
static SCALED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)@[1-9]x(\.[a-z0-9-]+)*\.(png|jpe?g|webp|gif|avif|svg)$").unwrap());
/// macOS·Linux·Windows의 홈 폴더. JSON 글 안의 `\\`와 harness 기록 폴더의 `-Users-이름-` 꼴도 본다
static HOME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?P<before>^|[^A-Za-z0-9._~-])(?P<root>/home/|/var/home/)(?P<a>[^/\s"'`<>()\[\]{},:;|*]+)|/Users/(?P<b>[^/\s"'`<>()\[\]{},:;|*]+)|[A-Za-z]:[\\/]{1,2}Users[\\/]{1,2}(?P<c>[^\\/\s"'`<>()\[\]{},:;|*]+)|-Users-(?P<d>[^-/\s"'`<>()]+)"#,
    )
    .unwrap()
});

/// 답을 가리는 규칙. 계정 별칭은 host마다 달라 부를 때 받는다
pub(crate) struct Mask {
    accounts: Option<Regex>,
}

impl Mask {
    pub(crate) fn new(accounts: &[String]) -> Self {
        let mut names: Vec<&String> = accounts.iter().filter(|n| !n.is_empty()).collect();
        // 앞부분이 같은 별칭은 긴 것부터 견준다
        names.sort_by_key(|n| std::cmp::Reverse(n.len()));
        let names = names.iter().map(|n| regex::escape(n)).collect::<Vec<_>>().join("|");
        let accounts = (!names.is_empty())
            .then(|| {
                // 뒤엣것은 배정하지 못한 까닭 「계정 배정 대기 · 별칭: 까닭; 별칭: 까닭」이다
                Regex::new(&format!(
                    r"(계정|account(?: [a-z]+)?)(?: |: | \| |\n{{1,2}})(?:{names})([^A-Za-z0-9_-]|$)|([·;] )(?:{names})(: )"
                ))
                .ok()
            })
            .flatten();
        Self { accounts }
    }

    /// 글 하나를 가린다. 홈 폴더는 `~`로 줄여 그 아래 경로는 읽을 수 있게 둔다
    pub(crate) fn text(&self, value: &str) -> String {
        let mut value = aaa_common::redact::text(value);
        if let Some(home) = std::env::home_dir().map(|h| h.display().to_string())
            // 이름에 빈칸이 든 홈은 꼴만으로 끝을 알 수 없다
            && home.contains(' ')
        {
            value = value.replace(&home, "~");
        }
        let value = HOME.replace_all(&value, |c: &Captures| {
            if c.name("b").or(c.name("c")).is_some_and(|n| matches!(n.as_str(), "Shared" | "Public")) {
                c[0].to_string()
            } else if c.name("d").is_some() {
                "-~".to_string()
            } else {
                format!("{}~", c.name("before").map_or("", |m| m.as_str()))
            }
        });
        let value = EMAIL.replace_all(&value, |c: &Captures| {
            // 저장소 주소의 `git@`은 사람의 메일이 아니다
            let kept = &c[1] == "git" || SCALED.is_match(&c[0]);
            if kept { c[0].to_string() } else { "(이메일 가림)".to_string() }
        });
        match &self.accounts {
            Some(names) => names
                .replace_all(&value, |c: &Captures| match c.get(3) {
                    Some(before) => format!("{}계정: ", before.as_str()),
                    None => format!("{}{}", &c[1], &c[2]),
                })
                .into_owned(),
            None => value.into_owned(),
        }
    }

    /// 나가는 답. 글 하나인 `next`는 그대로 되돌려 받을 자리 값이라 건드리지 않는다
    pub(crate) fn answer(&self, value: &mut Value) {
        let next = value.get_mut("next").filter(|v| v.is_string()).map(Value::take);
        self.all(value);
        if let Some(next) = next {
            value["next"] = next;
        }
    }

    /// 답 전체의 글을 가린다
    fn all(&self, value: &mut Value) {
        match value {
            Value::String(s) => *s = self.text(s),
            Value::Array(items) => items.iter_mut().for_each(|v| self.all(v)),
            Value::Object(map) => map.values_mut().for_each(|v| self.all(v)),
            _ => {}
        }
    }
}

/// 정한 칸만 옮긴다. 없는 칸과 null은 뺀다. 안쪽 자료에 칸이 늘어도 저절로 나가지 않는다
pub(super) fn pick(from: &impl serde::Serialize, keys: &[&str]) -> Map<String, Value> {
    let mut out = Map::new();
    if let Ok(Value::Object(mut map)) = serde_json::to_value(from) {
        for key in keys {
            if let Some(value) = map.remove(*key).filter(|v| !v.is_null()) {
                out.insert((*key).to_string(), value);
            }
        }
    }
    out
}

/// 글 한 쪽의 크기
pub(super) const TEXT_PAGE: usize = 16 * 1024;

/// 가린 글을 `at`부터 한 쪽 자른다: (글, 다음 자리). 되도록 줄 끝에서 자른다. 자리가 글자 중간이면 None
pub(super) fn slice(text: &str, at: usize) -> Option<(&str, Option<usize>)> {
    let rest = text.get(at..)?;
    if rest.len() <= TEXT_PAGE {
        return Some((rest, None));
    }
    let end = (0..=TEXT_PAGE).rev().find(|i| rest.is_char_boundary(*i))?;
    let end = rest[..end].rfind('\n').map_or(end, |i| i + 1);
    Some((&rest[..end], Some(at + end)))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Section {
    pub title: String,
    pub start: usize,
    pub end: usize,
}

/// `## ` 제목으로 나눈 절. 첫 제목 앞은 「결론」이다. code fence 안의 `##`은 제목이 아니다
pub(super) fn sections(text: &str) -> Vec<Section> {
    let mut out = vec![Section { title: "결론".into(), start: 0, end: text.len() }];
    let (mut at, mut fence) = (0, None);
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let mark = ['`', '~'].into_iter().find_map(|c| {
            let len = trimmed.len() - trimmed.trim_start_matches(c).len();
            (len >= 3).then_some((c, len))
        });
        match (fence, mark) {
            (None, Some(m)) => fence = Some(m),
            // 여는 것보다 짧은 fence는 안의 글이다
            (Some((open, long)), Some((c, len))) if open == c && len >= long => fence = None,
            _ => {}
        }
        if fence.is_none()
            && let Some(title) = line.strip_prefix("## ")
        {
            out.last_mut().unwrap().end = at;
            out.push(Section { title: title.trim().into(), start: at, end: text.len() });
        }
        at += line.len();
    }
    out.retain(|s| !text[s.start..s.end].trim().is_empty());
    out
}

/// 소리로 읽을 첫 단락. 표지·강조·링크 주소를 뗀다. 제목과 표는 건너뛰고, 단락이 없으면 첫 제목이다
pub(super) fn lead(text: &str) -> String {
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!?\[([^\]]*)\]\([^)]*\)").unwrap());
    let (mut out, mut heading) = (String::new(), String::new());
    for line in text.trim_start_matches('\u{feff}').lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', '|']) || line.starts_with("```") {
            if !out.is_empty() {
                break;
            }
            if heading.is_empty() && line.starts_with('#') {
                heading = line.trim_start_matches(['#', ' ']).into();
            }
            continue;
        }
        let line = line.trim_start_matches(['-', '*', '>', ' ']);
        let line = if out.is_empty() && line.starts_with('[') {
            line.split_once(']').filter(|(_, rest)| !rest.starts_with('(')).map_or(line, |(_, rest)| rest.trim())
        } else {
            line
        };
        if line.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&LINK.replace_all(line, "$1").replace(['`', '*'], ""));
    }
    if out.is_empty() {
        out = heading;
    }
    if out.chars().count() > 400 {
        out = out.chars().take(400).collect::<String>() + "…";
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 원격 머신의 홈도, 이 Mac이 아닌 이름도 가린다. 웹 주소와 판 번호는 건드리지 않는다
    #[test]
    fn hides_emails_and_home_folders_of_any_machine() {
        for (raw, want) in [
            ("보낸 사람 jane.doe+x@mail.example.com으로", "보낸 사람 (이메일 가림)으로"),
            ("git@github.com:o/r.git", "git@github.com:o/r.git"),
            ("npm i playwright@1.64.1", "npm i playwright@1.64.1"),
            (concat!("img/icon@", "2x.png"), concat!("img/icon@", "2x.png")),
            ("a@2x.png.example.com", "(이메일 가림)"),
            ("/Users/me/work/a.rs:10", "~/work/a.rs:10"),
            ("(/home/me/x) `/Users/u/`", "(~/x) `~/`"),
            ("/data/Users/me/y", "/data~/y"),
            ("/Users/Shared/z", "/Users/Shared/z"),
            (r"C:\Users\jane\z", r"~\z"),
            (r"C:\\Users\\jane\\z", r"~\\z"),
            ("projects/-Users-jane-work", "projects/-~-work"),
            ("https://example.com/home/me/page", "https://example.com/home/me/page"),
        ] {
            assert_eq!(Mask::new(&[]).text(raw), want, "{raw}");
        }
    }

    /// 300자에서 잘린 알림 요약의 끝에 메일 앞부분만 남아도 가린다
    #[test]
    fn hides_a_cut_email_and_account_aliases() {
        let mask = Mask::new(&["work".into(), "work-2".into()]);
        assert_eq!(mask.text("보낸 사람 jane@exam"), "보낸 사람 (이메일 가림)");
        assert_eq!(
            mask.text("계정 work-2(claude) 끊김. `aaa account login work --harness claude`. work는 일이다"),
            "계정(claude) 끊김. `aaa account login --harness claude`. work는 일이다"
        );
        assert_eq!(mask.text("계정 workspace"), "계정 workspace");
        assert_eq!(mask.text("| 계정 | work |\n계정\n\nwork-2"), "| 계정 |\n계정");
        assert_eq!(
            mask.text("계정 배정 대기 · work: 사용 한도 도달; work-2: 인증 끊김"),
            "계정 배정 대기 · 계정: 사용 한도 도달; 계정: 인증 끊김"
        );
    }

    #[test]
    fn long_text_continues_at_a_line_without_losing_a_byte() {
        let long: String = (0..4000).map(|n| format!("{n}번째 줄\n")).collect();
        let (mut at, mut got) = (0, String::new());
        loop {
            let (part, next) = slice(&long, at).unwrap();
            assert!(part.len() <= TEXT_PAGE && part.ends_with('\n'));
            got.push_str(part);
            let Some(next) = next else { break };
            at = next;
        }
        assert_eq!(got, long);
        assert!(slice("가나", 1).is_none(), "글자 중간");
        let one_line = "가".repeat(TEXT_PAGE);
        assert!(slice(&one_line, 0).unwrap().1.is_some(), "줄이 없어도 나아간다");
    }

    #[test]
    fn sections_skip_fences_and_lead_reads_plainly() {
        let report = "[완료] 색인을 **더했다**. [표](library/a.md)를 본다.\n둘째 줄.\n\n## Report\n```\n## 아님\n```\n글\n## Next\n없음\n";
        let titles: Vec<_> = sections(report).into_iter().map(|s| s.title).collect();
        assert_eq!(titles, ["결론", "Report", "Next"]);
        assert_eq!(lead(report), "색인을 더했다. 표를 본다. 둘째 줄.");
        assert_eq!(lead("# 제목\n\n| 표 |\n\n본문"), "본문");
        assert_eq!(lead("# 제목\n"), "제목");
    }
}
