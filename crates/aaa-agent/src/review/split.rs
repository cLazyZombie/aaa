//! 검수 patch를 모델 한 turn에 넣을 조각으로 나눈다. 파일은 되도록 통째로 한 조각에 둔다. 조각 상한보다 큰
//! 파일만 hunk 경계에서, hunk 하나가 넘으면 줄 경계에서 나누고 조각마다 파일 머리와 새 hunk 머리를 붙인다.
use anyhow::{Result, ensure};

/// 조각 순서는 patch 순서와 같다. 빈 patch는 빈 조각 하나다.
pub(super) fn parts(patch: &str, max: usize) -> Result<Vec<String>> {
    let mut parts = Vec::new();
    let mut current = String::new();
    for file in files(patch) {
        let units = if file.len() <= max { vec![file.to_string()] } else { file_units(file, max)? };
        for unit in units {
            if !current.is_empty() && current.len() + unit.len() > max {
                parts.push(std::mem::take(&mut current));
            }
            current.push_str(&unit);
        }
    }
    if !current.is_empty() || parts.is_empty() {
        parts.push(current);
    }
    Ok(parts)
}

/// `diff --git ` 줄에서 시작하는 파일 구역. 첫 구역 앞의 글은 첫 구역에 붙인다.
fn files(patch: &str) -> Vec<&str> {
    let mut starts: Vec<usize> = lines(patch)
        .filter(|(_, line)| line.starts_with("diff --git "))
        .map(|(at, _)| at)
        .filter(|at| *at > 0)
        .collect();
    starts.insert(0, 0);
    starts.push(patch.len());
    starts.windows(2).map(|w| &patch[w[0]..w[1]]).filter(|s| !s.is_empty()).collect()
}

/// 상한보다 큰 파일 하나를 파일 머리(첫 `@@` 앞)를 되풀이한 조각들로 나눈다.
fn file_units(file: &str, max: usize) -> Result<Vec<String>> {
    let path = file.lines().next().unwrap_or_default().trim_start_matches("diff --git ");
    let body = lines(file).find(|(_, line)| line.starts_with("@@ ")).map_or(file.len(), |(at, _)| at);
    let (head, hunks) = file.split_at(body);
    let mut units = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, units: &mut Vec<String>| {
        if !current.is_empty() {
            units.push(format!("{head}{}", std::mem::take(current)));
        }
    };
    for hunk in split_hunks(hunks) {
        if head.len() + current.len() + hunk.len() <= max {
            current.push_str(hunk);
            continue;
        }
        flush(&mut current, &mut units);
        if head.len() + hunk.len() <= max {
            current.push_str(hunk);
        } else {
            for piece in hunk_pieces(hunk, max.saturating_sub(head.len()), path)? {
                units.push(format!("{head}{piece}"));
            }
        }
    }
    flush(&mut current, &mut units);
    if units.is_empty() {
        // hunk 없는 큰 머리(이름 바꾸기 목록 등)는 나눌 곳이 없다.
        ensure!(
            file.len() <= max,
            "검수 patch 파일 머리 {}바이트가 조각 상한 {max}바이트를 넘는다: {path}",
            head.len()
        );
        units.push(file.to_string());
    }
    Ok(units)
}

/// `@@ ` 줄에서 시작하는 hunk들
fn split_hunks(hunks: &str) -> Vec<&str> {
    let mut starts: Vec<usize> = lines(hunks).filter(|(_, line)| line.starts_with("@@ ")).map(|(at, _)| at).collect();
    if starts.first() != Some(&0) {
        starts.insert(0, 0);
    }
    starts.push(hunks.len());
    starts.windows(2).map(|w| &hunks[w[0]..w[1]]).filter(|s| !s.is_empty()).collect()
}

/// hunk 하나를 줄 경계에서 나누고 조각마다 그 줄 위치의 hunk 머리를 새로 쓴다.
fn hunk_pieces(hunk: &str, max: usize, path: &str) -> Result<Vec<String>> {
    let mut body = lines(hunk).map(|(_, line)| line);
    let first = body.next().unwrap_or_default();
    let header = Header::parse(first);
    let Some(Header { mut old, mut new, tail }) = header else {
        // 머리를 읽지 못하는 hunk는 줄 번호를 지어낼 수 없다.
        ensure!(
            hunk.len() <= max,
            "검수 patch hunk {}바이트가 조각 상한을 넘고 머리를 읽을 수 없다: {path}",
            hunk.len()
        );
        return Ok(vec![hunk.to_string()]);
    };
    let mut pieces = Vec::new();
    let mut lines: Vec<&str> = Vec::new();
    let mut size = 0;
    let (mut piece_old, mut piece_new) = (old, new);
    let (mut old_count, mut new_count) = (0u64, 0u64);
    let mut push = |lines: &mut Vec<&str>, old_count: u64, new_count: u64, piece_old: u64, piece_new: u64| {
        let start = |at: u64, count: u64| if count == 0 { at.saturating_sub(1) } else { at };
        let mut piece = format!(
            "@@ -{},{old_count} +{},{new_count} @@{tail}",
            start(piece_old, old_count),
            start(piece_new, new_count)
        );
        piece.extend(lines.drain(..));
        pieces.push(piece);
    };
    for line in body {
        // 새 머리는 길어야 숫자 넷과 원래 꼬리다. `\ No newline at end of file`(29바이트)은 앞 줄의 표시라
        // 떼지 않고 앞 조각에 붙이므로 그 몫(32)을 남긴다.
        let budget = max.saturating_sub(64 + 32 + tail.len());
        if !lines.is_empty() && size + line.len() > budget && !line.starts_with('\\') {
            push(&mut lines, old_count, new_count, piece_old, piece_new);
            (piece_old, piece_new, old_count, new_count, size) = (old, new, 0, 0, 0);
        }
        ensure!(
            line.len() <= budget,
            "검수 patch의 한 줄 {}바이트가 조각 상한 {max}바이트를 넘는다: {path}",
            line.len()
        );
        match line.as_bytes().first() {
            Some(b' ') => (old, new, old_count, new_count) = (old + 1, new + 1, old_count + 1, new_count + 1),
            Some(b'-') => (old, old_count) = (old + 1, old_count + 1),
            Some(b'+') => (new, new_count) = (new + 1, new_count + 1),
            _ => {}
        }
        size += line.len();
        lines.push(line);
    }
    if !lines.is_empty() {
        push(&mut lines, old_count, new_count, piece_old, piece_new);
    }
    Ok(pieces)
}

/// `@@ -a,b +c,d @@꼬리`. 시작 줄은 다음에 읽을 줄 번호로 바꿔 둔다(줄 수 0이면 git은 앞 줄을 적는다).
struct Header<'a> {
    old: u64,
    new: u64,
    tail: &'a str,
}

impl<'a> Header<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let rest = line.strip_prefix("@@ -")?;
        let (ranges, tail) = rest.split_once(" @@")?;
        let (old, new) = ranges.split_once(" +")?;
        let next = |range: &str| -> Option<u64> {
            let (start, count) = range.split_once(',').unwrap_or((range, "1"));
            let (start, count) = (start.parse::<u64>().ok()?, count.parse::<u64>().ok()?);
            Some(if count == 0 { start + 1 } else { start })
        };
        Some(Self { old: next(old)?, new: next(new)?, tail })
    }
}

/// 줄과 그 시작 바이트 위치(줄 끝 문자 포함)
fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    text.split_inclusive('\n').scan(0, |at, line| {
        let start = *at;
        *at += line.len();
        Some((start, line))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, body: &str) -> String {
        format!("diff --git a/{path} b/{path}\nindex 1111111..2222222 100644\n--- a/{path}\n+++ b/{path}\n{body}")
    }

    #[test]
    fn small_patch_is_one_part_and_files_stay_whole() {
        let a = file("a.md", "@@ -1,1 +1,1 @@\n-가\n+나\n");
        let b = file("b.md", "@@ -1,1 +1,1 @@\n-다\n+라\n");
        let patch = format!("{a}{b}");
        assert_eq!(parts(&patch, patch.len()).unwrap(), [patch.as_str()]);
        assert_eq!(parts(&patch, patch.len() - 1).unwrap(), [a, b]);
        assert_eq!(parts("", 10).unwrap(), [""]);
    }

    #[test]
    fn big_file_splits_on_hunks_with_its_header() {
        let head = "diff --git a/c.rs b/c.rs\nindex 1111111..2222222 100644\n--- a/c.rs\n+++ b/c.rs\n";
        let one = "@@ -1,2 +1,2 @@ fn a()\n x\n-y\n+z\n";
        let two = "@@ -40,2 +40,2 @@ fn b()\n p\n-q\n+r\n";
        let patch = format!("{head}{one}{two}");
        let parts = parts(&patch, head.len() + one.len().max(two.len())).unwrap();
        assert_eq!(parts, [format!("{head}{one}"), format!("{head}{two}")]);
    }

    #[test]
    fn big_hunk_splits_on_lines_with_new_line_numbers() {
        let head =
            "diff --git a/n.md b/n.md\nnew file mode 100644\nindex 0000000..2222222\n--- /dev/null\n+++ b/n.md\n";
        let line = |n: usize| format!("+줄{n}{}\n", "x".repeat(30));
        let body: String = (1..=6).map(line).collect();
        let patch = format!("{head}@@ -0,0 +1,6 @@\n{body}");
        // 파일 머리 + 새 hunk 머리 여유(64 + `\` 줄 몫 32 + 꼬리 "\n") + 두 줄
        let max = head.len() + 97 + 2 * line(1).len();
        assert!(patch.len() > max);
        let got = parts(&patch, max).unwrap();
        assert_eq!(
            got,
            [
                format!("{head}@@ -0,0 +1,2 @@\n{}{}", line(1), line(2)),
                format!("{head}@@ -0,0 +3,2 @@\n{}{}", line(3), line(4)),
                format!("{head}@@ -0,0 +5,2 @@\n{}{}", line(5), line(6)),
            ]
        );
        assert!(got.iter().all(|part| part.len() <= max));

        let l = |line: &str| format!("{line}{}\n", "y".repeat(60));
        let mixed =
            format!("{head}@@ -10,4 +10,4 @@ tail\n{}{}{}{}{}{}", l(" a"), l("-b"), l("+c"), l(" d"), l("-e"), l("+f"));
        // 꼬리 " tail\n"(6) + 세 줄
        let got = parts(&mixed, head.len() + 96 + 6 + 3 * l(" a").len()).unwrap();
        assert_eq!(
            got,
            [
                format!("{head}@@ -10,2 +10,2 @@ tail\n{}{}{}", l(" a"), l("-b"), l("+c")),
                format!("{head}@@ -12,2 +12,2 @@ tail\n{}{}{}", l(" d"), l("-e"), l("+f")),
            ]
        );
    }

    #[test]
    fn no_newline_marker_stays_with_its_line() {
        let head = "diff --git a/e.md b/e.md\nindex 1111111..2222222 100644\n--- a/e.md\n+++ b/e.md\n";
        let l = |line: &str| format!("{line}{}\n", "z".repeat(60));
        let marker = "\\ No newline at end of file\n";
        let patch = format!("{head}@@ -1,2 +1,2 @@\n{}{}{marker}{}{marker}", l(" a"), l("-b"), l("+b"));
        // 조각마다 두 줄: 경계가 `\` 줄 앞에 오지만 `\` 줄은 앞 조각에 남는다.
        let got = parts(&patch, head.len() + 96 + 1 + 2 * l(" a").len()).unwrap();
        assert_eq!(
            got,
            [
                format!("{head}@@ -1,2 +1,1 @@\n{}{}{marker}", l(" a"), l("-b")),
                format!("{head}@@ -2,0 +2,1 @@\n{}{marker}", l("+b")),
            ]
        );
    }

    #[test]
    fn a_line_over_the_part_limit_is_refused_with_the_file() {
        let patch = file("min.js", &format!("@@ -1,1 +1,1 @@\n-a\n+{}\n", "x".repeat(500)));
        let error = parts(&patch, 300).unwrap_err().to_string();
        assert!(error.contains("502바이트") && error.contains("min.js"), "{error}");
    }
}
