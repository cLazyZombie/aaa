//! thread 작업 요약(plan §8.259). coordinator가 thread마다 `threads/<id>.summary.md`를 통째로 다시 쓰고(보고와 같은 규칙),
//! host는 그 위에 thread 보고의 `## 진행`·`## Decisions`(agent가 정한 것), 요약 뒤에 쌓인 지시(task.md `## Follow-ups`), 요약이 없을
//! 때의 할 일 첫 줄을 붙여 웹 hover 카드·「요약」 단추에 보인다. 참고 넷에는 지시마다 갱신하는 요약이 없어 형식은 새로 정했다.
//!
//! 파일 첫 줄은 host가 쓰는 표지(`<!-- aaa summary at=<ms> by=<누가> seen=<n> -->`)다. `seen`은 요약을 쓸 때의 Follow-ups
//! 수이고, 그보다 늘어난 만큼이 「요약 뒤 지시」다. 사람이 파일을 손으로 고쳐 표지를 지우면 모든 지시가 요약 뒤로 보인다.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use aaa_proto::{
    ErrorBody, FollowUpLine, StepCount, SummaryEntry, SummaryMark, SummaryStep, SummaryStepState, ThreadSummaryView,
};
use serde::{Deserialize, Serialize};

use crate::Host;
use crate::orch::{internal, write_atomic};

// 아래 넷은 파일·화면이 끝없이 커지지 않게 막는 안전 한도다. 짧게 쓰라는 권고는 안내에만 두고, 넘쳐도 거부하지 않는다:
// 한도까지 받고 넘친 것을 쓴 쪽에 알린다(거부하면 옛 목록이 말없이 남아 진행도가 틀린다, t-3294).
/// 요약 파일 상한(바이트)
pub(crate) const MAX_BYTES: usize = 16 * 1024;
/// 진행 외 목록 절마다 줄 수 상한
pub(crate) const MAX_ITEMS: usize = 15;
/// 진행 목록 줄 수 상한
pub(crate) const MAX_STEPS: usize = 60;
/// 한 줄 상한(글자, 앞의 「누가 시각」은 빼고 센다)
pub(crate) const MAX_LINE: usize = 80;
/// 뺀 작업 기록 상한. 넘으면 도중에 더했다 뺀 것부터 잊는다
const MAX_DROPPED: usize = 100;
/// 요약 뒤 지시를 몇 개까지 보이나(마지막 것부터)
const PENDING_LINES: usize = 3;
const META: &str = "<!-- aaa summary ";

/// 요약 형식(`aaa thread summary --help`·coordinator 안내와 같다)
pub(crate) const FORMAT: &str = "\
# 목표
<지금 목표, 짧은 구>
처음: <목표가 바뀌었으면 처음 일(선택)>
## 진행
- [x] <끝낸 작업>
- [~] <진행 중인 작업>
- [ ] <남은 작업, 아는 것을 모두>
- [-] <하지 않기로 한 작업(있을 때)>
## 정함
- 사용자 15:0x <정한 것>
## 바뀜
- ~~사용자 14:0x <무효가 된 것>~~
- 사용자 14:1x <최근 바뀐 것은 맨 아래>";

#[derive(Debug, Default, PartialEq)]
pub(crate) struct Parsed {
    pub goal: Option<String>,
    pub origin: Option<String>,
    pub progress: Vec<SummaryStep>,
    pub now: Vec<String>,
    pub decided: Vec<SummaryEntry>,
    pub changed: Vec<SummaryEntry>,
    pub done: Vec<String>,
    /// 진행 목록의 `[-]`(하지 않기로 한 작업)
    pub dropped: Vec<String>,
    /// 한도를 넘어 줄인 것(쓴 쪽에 알린다)
    pub notes: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Goal,
    Progress,
    Now,
    Decided,
    Changed,
    Done,
}

/// 요약 글을 읽는다. 형식을 어기면 까닭을 돌려준다(쓰기는 거부하고, 읽기는 글만 보인다). 상한을 넘으면 거기까지 받고 `notes`에 남긴다
pub(crate) fn parse(text: &str) -> Result<Parsed, String> {
    parse_at(text, 1)
}

pub(crate) fn parse_at(text: &str, first_line: usize) -> Result<Parsed, String> {
    let whole = text.len();
    let text = within_bytes(text);
    let mut p = Parsed::default();
    if text.len() < whole {
        p.notes.push(format!("요약이 {whole}바이트라 앞 {MAX_BYTES}바이트까지만 받았다"));
    }
    let mut part: Option<Part> = None;
    // 절마다 한도를 넘은 줄 수(진행 절과 나머지)
    let mut over: Vec<(Part, usize)> = Vec::new();
    for (n, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let at = first_line + n;
        if line.is_empty() {
            continue;
        }
        if line.starts_with('#') {
            part = Some(match line {
                "# 목표" => Part::Goal,
                "## 진행" => Part::Progress,
                "## 지금" => Part::Now,
                "## 정함" => Part::Decided,
                "## 바뀜" => Part::Changed,
                "## 끝남" => Part::Done,
                _ => {
                    return Err(format!(
                        "{at}번 줄: 모르는 머리 `{line}`. 머리는 `# 목표`·`## 진행`·`## 지금`·`## 정함`·`## 바뀜`·`## 끝남`이다"
                    ));
                }
            });
            continue;
        }
        match part {
            None => return Err(format!("{at}번 줄: `# 목표` 머리 앞에 글이 있다")),
            Some(Part::Goal) => {
                if let Some(o) = line.strip_prefix("처음:") {
                    p.origin = Some(short(at, o.trim(), &mut p.notes)).filter(|o| !o.is_empty());
                } else if p.goal.is_none() {
                    p.goal = Some(short(at, line, &mut p.notes));
                } else {
                    return Err(format!("{at}번 줄: 목표는 한 줄이다"));
                }
            }
            Some(list) => {
                let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).map(str::trim) else {
                    return Err(format!("{at}번 줄: 목록 줄은 `- `로 시작한다"));
                };
                if item.is_empty() {
                    continue;
                }
                let full = match list {
                    Part::Progress => p.progress.len() >= MAX_STEPS,
                    Part::Now => p.now.len() >= MAX_ITEMS,
                    Part::Decided => p.decided.len() >= MAX_ITEMS,
                    Part::Changed => p.changed.len() >= MAX_ITEMS,
                    _ => p.done.len() >= MAX_ITEMS,
                };
                if full {
                    match over.iter_mut().find(|(part, _)| *part == list) {
                        Some((_, n)) => *n += 1,
                        None => over.push((list, 1)),
                    }
                    continue;
                }
                match list {
                    Part::Progress => {
                        let (state, text) = step(item).map_err(|e| format!("{at}번 줄: {e}"))?;
                        let text = short(at, text, &mut p.notes);
                        match state {
                            Some(state) => p.progress.push(SummaryStep { text, state, added: false }),
                            None => p.dropped.push(text),
                        }
                    }
                    Part::Now => p.now.push(short(at, item, &mut p.notes)),
                    Part::Decided | Part::Changed => {
                        let mut e = entry(item);
                        e.text = short(at, &e.text, &mut p.notes);
                        if list == Part::Decided { p.decided.push(e) } else { p.changed.push(e) }
                    }
                    _ => p.done.push(short(at, item, &mut p.notes)),
                }
            }
        }
    }
    for (list, n) in over {
        let limit = if list == Part::Progress { MAX_STEPS } else { MAX_ITEMS };
        p.notes.push(format!("`{}`이 {}줄이라 앞 {limit}줄까지만 받았다", list.head(), limit + n));
    }
    if p.goal.is_none() {
        return Err("`# 목표` 아래 목표 한 줄이 없다".into());
    }
    Ok(p)
}

impl Part {
    fn head(self) -> &'static str {
        match self {
            Part::Goal => "# 목표",
            Part::Progress => "## 진행",
            Part::Now => "## 지금",
            Part::Decided => "## 정함",
            Part::Changed => "## 바뀜",
            Part::Done => "## 끝남",
        }
    }
}

/// 앞에서부터 MAX_BYTES 안에 드는 온전한 줄들
fn within_bytes(text: &str) -> &str {
    if text.len() <= MAX_BYTES {
        return text;
    }
    let end = (0..=MAX_BYTES).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0);
    text[..end].rfind('\n').map_or(&text[..end], |n| &text[..n])
}

/// 진행 한 줄의 상태와 이름. `[-]`(하지 않기로 함)는 상태가 없다
fn step(item: &str) -> Result<(Option<SummaryStepState>, &str), String> {
    let (state, text) = if let Some(t) = item.strip_prefix("[x] ").or_else(|| item.strip_prefix("[X] ")) {
        (Some(SummaryStepState::Done), t)
    } else if let Some(t) = item.strip_prefix("[~] ") {
        (Some(SummaryStepState::Working), t)
    } else if let Some(t) = item.strip_prefix("[ ] ") {
        (Some(SummaryStepState::Pending), t)
    } else if let Some(t) = item.strip_prefix("[-] ") {
        (None, t)
    } else {
        return Err("진행은 `[x] 완료`·`[~] 진행 중`·`[ ] 대기`·`[-] 뺌`으로 쓴다".into());
    };
    let text = text.trim();
    if text.is_empty() {
        return Err("진행 항목에 작업 이름이 없다".into());
    }
    Ok((state, text))
}

/// 한 줄은 MAX_LINE자까지. 넘으면 줄이고 알린다
fn short(at: usize, text: &str, notes: &mut Vec<String>) -> String {
    let n = text.chars().count();
    if n > MAX_LINE {
        notes.push(format!("{at}번 줄이 {n}자라 {MAX_LINE}자로 줄였다"));
    }
    clip(text)
}

/// 목록 한 줄: `[~~]누가 시각 글[~~]`. 누가·시각은 없어도 된다
pub(crate) fn entry(item: &str) -> SummaryEntry {
    let (mut dropped, body) = match item.strip_prefix("~~").and_then(|x| x.strip_suffix("~~")) {
        Some(x) => (true, x.trim()),
        None => (false, item),
    };
    let mut who = None;
    let mut at = None;
    let mut rest = body;
    if let Some((w, r)) = body.split_once(' ') {
        let w = match w {
            "사용자" => Some("사용자"),
            "coordinator" | "coord" => Some("coordinator"),
            "agent" => Some("agent"),
            _ => None,
        };
        if let Some(w) = w {
            who = Some(w.to_string());
            rest = r.trim_start();
            let time = |t: &str| {
                t.contains(':') && t.chars().all(|c| c.is_ascii_digit() || matches!(c, ':' | 'x' | '~' | '-'))
            };
            match rest.split_once(' ') {
                Some((t, r)) if time(t) => {
                    at = Some(t.to_string());
                    rest = r.trim_start();
                }
                None if time(rest) => {
                    at = Some(rest.to_string());
                    rest = "";
                }
                _ => {}
            }
        }
    }
    // 칩 뒤의 글만 그은 것(`사용자 14:0x ~~없앰~~`)
    if let Some(x) = rest.strip_prefix("~~").and_then(|x| x.strip_suffix("~~")) {
        dropped = true;
        rest = x.trim();
    }
    SummaryEntry { who, at, text: rest.to_string(), dropped }
}

/// host가 쓴 표지
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Meta {
    pub at_ms: u64,
    pub by: String,
    pub seen: u32,
}

/// 파일 = 표지 줄 + 요약 글. 표지가 없거나 깨졌으면 None과 파일 전체
pub(crate) fn split_meta(file: &str) -> (Option<Meta>, &str) {
    let (first, rest) = file.split_once('\n').unwrap_or((file, ""));
    let Some(body) = first.trim_end().strip_prefix(META).and_then(|x| x.strip_suffix("-->")) else {
        return (None, file);
    };
    let mut at = None;
    let mut by = None;
    let mut seen = None;
    for kv in body.split_whitespace() {
        match kv.split_once('=') {
            Some(("at", v)) => {
                at = v
                    .parse()
                    .inspect_err(|error| {
                        aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                    })
                    .ok()
            }
            Some(("by", v)) => by = Some(v.to_string()),
            Some(("seen", v)) => {
                seen = v
                    .parse()
                    .inspect_err(|error| {
                        aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                    })
                    .ok()
            }
            _ => {}
        }
    }
    match (at, by, seen) {
        (Some(at_ms), Some(by), Some(seen)) => (Some(Meta { at_ms, by, seen }), rest),
        _ => (None, file),
    }
}

pub(crate) fn file_text(meta: &Meta, text: &str) -> String {
    format!("{META}at={} by={} seen={} -->\n{}\n", meta.at_ms, meta.by, meta.seen, text.trim())
}

fn clip(s: &str) -> String {
    let s = s.trim();
    if s.chars().count() <= MAX_LINE {
        return s.to_string();
    }
    let mut t: String = s.chars().take(MAX_LINE - 1).collect();
    t.push('…');
    t
}

/// task.md Follow-ups의 지시 전문. 제목/시각 표지만 떼고 본문은 자르지 않는다.
pub(crate) fn follow_ups(task: &str) -> Vec<FollowUpLine> {
    let mut out: Vec<FollowUpLine> = Vec::new();
    let mut inside = false;
    for line in task.lines() {
        let t = line.trim();
        if !inside {
            if t == "## Follow-ups" {
                inside = true;
            }
            continue;
        }
        if let Some(when) = t.strip_prefix("### ")
            && let Some(at) = aaa_common::util::parse_iso(when)
        {
            out.push(FollowUpLine { at_ms: Some(at), text: String::new() });
            continue;
        }
        if let Some(last) = out.last_mut() {
            last.text.push_str(line);
            last.text.push('\n');
        }
    }
    for line in &mut out {
        line.text = line.text.trim().to_string();
    }
    out
}

/// 요약이 없을 때 보이는 할 일 첫 줄: 첫 `# ` 제목, 없으면 첫 글 줄(Follow-ups 앞에서)
pub(crate) fn task_line(task: &str) -> Option<String> {
    let head = task.split("\n## Follow-ups").next().unwrap_or(task);
    head.lines()
        .find_map(|l| l.trim().strip_prefix("# ").map(clip))
        .or_else(|| head.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).map(clip))
}

/// thread 보고의 `## Decisions` 줄(agent가 정한 것, 상한 MAX_ITEMS)
pub(crate) fn decisions(report: &str) -> Vec<String> {
    aaa_proto::section_lines(report, "Decisions").into_iter().take(MAX_ITEMS).map(|l| clip(&l)).collect()
}

/// 보고 `## 진행`에서 읽은 목록
#[derive(Debug, Default, PartialEq)]
struct ReportSteps {
    steps: Vec<SummaryStep>,
    dropped: Vec<String>,
    notes: Vec<String>,
}

/// 보고의 독립된 `## 진행` 절만 읽는다(코드 예제·다른 절은 아니다). 절이 없으면 `Ok(None)`. 목록 사이의 설명·딸린 줄은 건너뛰고,
/// 읽을 작업이 하나도 없거나 절이 둘이면 까닭을 돌려준다(그때는 마지막 정상 목록이 남으므로 쓴 쪽에 알린다).
fn report_progress(report: &str) -> Result<Option<ReportSteps>, String> {
    let mut out = ReportSteps::default();
    let mut inside = false;
    let mut found = false;
    let mut fence: Option<(char, usize)> = None;
    let mut total = 0;
    for (n, raw) in report.lines().enumerate() {
        let line = raw.trim();
        if let Some((ch, len)) = fence {
            let count = line.chars().take_while(|c| *c == ch).count();
            if count >= len && line[count..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if raw.starts_with("    ") || raw.starts_with('\t') {
            continue;
        }
        if line.starts_with("```") || line.starts_with("~~~") {
            let ch = line.chars().next().unwrap();
            fence = Some((ch, line.chars().take_while(|c| *c == ch).count()));
            continue;
        }
        if line.starts_with('#') {
            inside = line == "## 진행";
            if inside && found {
                return Err("`## 진행` 절이 둘이다. 하나로 합친다".into());
            }
            found |= inside;
            continue;
        }
        let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).filter(|_| inside) else {
            continue;
        };
        match step(item.trim_start()) {
            Err(e) => out.notes.push(format!("{}번 줄을 읽지 못했다: {e}", n + 1)),
            Ok((None, text)) if out.dropped.len() < MAX_DROPPED => {
                out.dropped.push(short(n + 1, text, &mut out.notes));
            }
            Ok((None, _)) => {}
            Ok((Some(state), text)) => {
                total += 1;
                if total <= MAX_STEPS {
                    let text = short(n + 1, text, &mut out.notes);
                    out.steps.push(SummaryStep { text, state, added: false });
                }
            }
        }
    }
    if total > MAX_STEPS {
        out.notes.push(format!("`## 진행`이 {total}줄이라 앞 {MAX_STEPS}줄까지만 받았다"));
    }
    if !found {
        return Ok(None);
    }
    if out.steps.is_empty() {
        return Err(out.notes.into_iter().next().unwrap_or_else(|| "`## 진행`에 작업이 없다".into()));
    }
    Ok(Some(out))
}

/// 이름 끝의 괄호 토(「(착지 대기)」 같은 상태 말)를 떼고 견준다: 토만 바뀐 것은 같은 작업이다
fn same_key(text: &str) -> &str {
    let mut key = text.trim();
    while key.ends_with(')')
        && let Some(at) = key.rfind('(')
        && !key[..at].trim().is_empty()
    {
        key = key[..at].trim_end();
    }
    key
}

/// 앞 목록과 견줘 도중에 더한 작업에 표지를 달고, 사라진 작업을 뺀 것으로 남긴다. 처음 수는 표지 없는 것의 수라 따로 두지 않는다.
/// 하나도 이어지지 않으면 새 일을 받은 것이라 그 목록이 첫 목록이다.
fn carry(prev: Option<&ReportProgress>, new: &mut [SummaryStep], marked: &[String]) -> Vec<SummaryStep> {
    let gone = |text: &String, added| SummaryStep { text: text.clone(), state: SummaryStepState::Pending, added };
    let first = || marked.iter().map(|text| gone(text, false)).collect::<Vec<_>>();
    let Some(prev) = prev.filter(|p| !p.progress.is_empty()) else { return first() };
    // 앞 목록이 먼저, 그다음 앞서 뺀 것. 똑같은 이름을 먼저 짝짓고 남은 것만 토를 떼고 견준다
    let mut old: Vec<Option<&SummaryStep>> = prev.progress.iter().chain(&prev.dropped).map(Some).collect();
    let mut found = vec![false; new.len()];
    for exact in [true, false] {
        for (step, found) in new.iter_mut().zip(&mut found).filter(|(_, found)| !**found) {
            let hit = old.iter_mut().find(|o| {
                o.is_some_and(|o| if exact { o.text == step.text } else { same_key(&o.text) == same_key(&step.text) })
            });
            if let Some(o) = hit.and_then(Option::take) {
                step.added = o.added;
                *found = true;
            }
        }
    }
    let rest: Vec<&SummaryStep> = old.into_iter().flatten().collect();
    let known = |text: &str| rest.iter().any(|o| same_key(&o.text) == same_key(text));
    if !found.contains(&true) && !marked.iter().any(|text| known(text)) {
        new.iter_mut().for_each(|s| s.added = false);
        return first();
    }
    for (step, found) in new.iter_mut().zip(found) {
        step.added |= !found;
    }
    let fresh: Vec<_> = marked.iter().filter(|text| !known(text)).map(|text| gone(text, true)).collect();
    let mut dropped: Vec<SummaryStep> = rest.into_iter().cloned().chain(fresh).collect();
    while dropped.len() > MAX_DROPPED
        && let Some(at) = dropped.iter().position(|s| s.added)
    {
        dropped.remove(at);
    }
    dropped
}

fn count(steps: &[SummaryStep]) -> Option<StepCount> {
    let of = |state| steps.iter().filter(|s| s.state == state).count() as u32;
    (!steps.is_empty()).then(|| StepCount {
        done: of(SummaryStepState::Done),
        working: of(SummaryStepState::Working),
        total: steps.len() as u32,
    })
}

/// host의 수신 영수증. 같은 보고 재수집·재시작이 나중 지시를 반영한 것으로 바꾸지 못한다.
#[derive(Serialize, Deserialize)]
struct ReportProgress {
    hash: String,
    at_ms: u64,
    seen: u32,
    progress: Vec<SummaryStep>,
    /// 뺀 작업. 옛 영수증에는 없다
    #[serde(default)]
    dropped: Vec<SummaryStep>,
}

fn progress_path(dir: &Path, id: &str) -> std::path::PathBuf {
    dir.join("threads").join(format!("{id}.progress.json"))
}

fn read_progress(dir: &Path, id: &str) -> Option<ReportProgress> {
    serde_json::from_slice(
        &std::fs::read(progress_path(dir, id))
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
            .ok()?,
    )
    .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
    .ok()
}

fn effective_meta(meta: Option<Meta>, progress: Option<&ReportProgress>) -> Option<Meta> {
    let seen = meta.as_ref().map_or(0, |m| m.seen).max(progress.map_or(0, |p| p.seen));
    let mut result = match progress {
        Some(p) if meta.as_ref().is_none_or(|m| p.at_ms > m.at_ms) => {
            Some(Meta { at_ms: p.at_ms, by: "agent".into(), seen: p.seen })
        }
        _ => meta,
    };
    if let Some(m) = &mut result {
        m.seen = seen;
    }
    result
}

/// thread 목록이 매번 파일을 읽지 않게 host가 기억하는 표지 재료
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MarkCache {
    pub at_ms: Option<u64>,
    pub seen: u32,
    pub total: u32,
    pub steps: Option<StepCount>,
}

impl MarkCache {
    pub(crate) fn mark(&self) -> SummaryMark {
        // 표지가 없는 요약(손으로 쓴 것)은 모든 지시를 요약 뒤로 본다
        let pending = if self.at_ms.is_some() { self.total.saturating_sub(self.seen) } else { self.total };
        SummaryMark { at_ms: self.at_ms, pending, steps: self.steps }
    }
}

pub(crate) type MarkMap = std::sync::Mutex<HashMap<(String, String), MarkCache>>;

fn summary_path(dir: &Path, id: &str) -> std::path::PathBuf {
    dir.join("threads").join(format!("{id}.summary.md"))
}

impl Host {
    /// 수집 시작 때 지시 수를 잡아 전송 중 도착한 지시는 경고에 남긴다.
    pub(crate) fn summary_report_seen(&self, dir: &Path, id: &str) -> u32 {
        let _guard = self.follow_up_lock.lock().unwrap();
        read_cache(dir, id).total
    }

    /// 받은 보고의 진행 목록을 영수증에 남긴다. 다 받지 못했으면 쓴 쪽에 알릴 까닭을 돌려준다
    pub(crate) fn summary_report_received(
        &self,
        project: &str,
        id: &str,
        report: &str,
        hash: &str,
        seen: u32,
    ) -> Result<Vec<String>, ErrorBody> {
        let ReportSteps { mut steps, dropped, notes } = match report_progress(report) {
            Ok(Some(read)) => read,
            Ok(None) => return Ok(Vec::new()),
            Err(e) => return Ok(vec![format!("{e}. 웹에는 앞서 받은 목록이 그대로 보인다")]),
        };
        let dir = self.project_dir(project)?;
        let _guard = self.follow_up_lock.lock().unwrap();
        let before = read_progress(&dir, id);
        if before.as_ref().is_some_and(|p| p.hash == hash) {
            return Ok(notes);
        }
        let dropped = carry(before.as_ref(), &mut steps, &dropped);
        let previous = read_cache(&dir, id);
        let receipt = ReportProgress {
            hash: hash.into(),
            at_ms: aaa_common::util::now_ms().max(previous.at_ms.unwrap_or(0).saturating_add(1)),
            seen,
            progress: steps,
            dropped,
        };
        write_atomic(&progress_path(&dir, id), &serde_json::to_vec(&receipt).map_err(internal)?).map_err(internal)?;
        self.summary_marks.lock().unwrap().insert((project.into(), id.into()), read_cache(&dir, id));
        Ok(notes)
    }

    /// thread 줄의 요약 표지. 처음 한 번 파일을 읽고, 뒤로는 요약 쓰기·지시 덧붙이기가 고친다
    pub(crate) fn summary_mark(&self, project: &str, id: &str) -> Option<SummaryMark> {
        let key = (project.to_string(), id.to_string());
        if let Some(c) = self.summary_marks.lock().unwrap().get(&key) {
            return Some(c.mark());
        }
        let dir = self
            .project_dir(project)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
            .ok()?;
        let c = read_cache(&dir, id);
        Some(self.summary_marks.lock().unwrap().entry(key).or_insert(c).mark())
    }

    /// task.md에 지시를 덧붙인 뒤(같은 잠금 안): 그 글로 Follow-ups 수를 고친다
    pub(crate) fn summary_follow_ups(&self, project: &str, id: &str, task: &str) {
        let total = follow_ups(task).len() as u32;
        let key = (project.to_string(), id.to_string());
        let mut map = self.summary_marks.lock().unwrap();
        match map.get_mut(&key) {
            Some(c) => c.total = total,
            None => {
                if let Ok(dir) = self.project_dir(project) {
                    let mut c = read_cache(&dir, id);
                    c.total = total;
                    map.insert(key, c);
                }
            }
        }
    }

    pub(crate) fn thread_summary(&self, project: &str, id: &str) -> Result<ThreadSummaryView, ErrorBody> {
        self.load(project, id)?;
        let dir = self.project_dir(project)?;
        let _guard = self.follow_up_lock.lock().unwrap();
        let read = |name: String| {
            std::fs::read_to_string(dir.join("threads").join(name))
                .inspect_err(|error| {
                    aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                })
                .ok()
        };
        let file = read(format!("{id}.summary.md"));
        let task = read(format!("{id}.task.md")).unwrap_or_default();
        let report = read(format!("{id}.md")).unwrap_or_default();
        let all = follow_ups(&task);
        let (meta, text) = match &file {
            Some(f) => {
                let (m, t) = split_meta(f);
                (m, Some(t.trim().to_string()))
            }
            None => (None, None),
        };
        let mut parsed = text
            .as_deref()
            .and_then(|t| {
                parse(t)
                    .inspect_err(|error| {
                        aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                    })
                    .ok()
            })
            .unwrap_or_default();
        let mut dropped = carry(None, &mut [], &parsed.dropped);
        let progress = read_progress(&dir, id);
        let meta = effective_meta(meta, progress.as_ref());
        if let Some(p) = progress {
            parsed.progress = p.progress;
            dropped = p.dropped;
        }
        let progress_start = (!parsed.progress.is_empty())
            .then(|| parsed.progress.iter().chain(&dropped).filter(|s| !s.added).count() as u32);
        let total = all.len() as u32;
        let pending = match &meta {
            Some(m) => total.saturating_sub(m.seen),
            None => total,
        };
        let skip = all.len().saturating_sub((pending as usize).min(PENDING_LINES));
        Ok(ThreadSummaryView {
            project: project.to_string(),
            thread: id.to_string(),
            goal: parsed.goal,
            origin: parsed.origin,
            progress: parsed.progress,
            progress_start,
            dropped: dropped.into_iter().map(|s| s.text).collect(),
            now: parsed.now,
            decided: parsed.decided,
            changed: parsed.changed,
            done: parsed.done,
            decisions: decisions(&report),
            at_ms: meta.as_ref().map(|m| m.at_ms),
            by: meta.map(|m| m.by),
            follow_ups: total,
            pending,
            pending_lines: all.into_iter().skip(skip).collect(),
            task: if text.is_none() { task_line(&task) } else { None },
            text,
        })
    }

    /// 요약을 통째로 다시 쓴다. 그때의 Follow-ups 수를 표지에 남겨, 그 뒤 지시만 「요약 뒤」로 센다
    pub(crate) fn thread_summary_set(
        self: &Arc<Self>,
        project: &str,
        id: &str,
        text: &str,
        actor: &str,
    ) -> Result<ThreadSummaryView, ErrorBody> {
        let rec = self.load(project, id)?;
        let dir = self.project_dir(project)?;
        crate::validate_thread_summary(text)?;
        let text = within_bytes(text.trim());
        let by = self.summary_writer(project, actor);
        {
            // 지시 덧붙이기와 엇갈리지 않게(그 사이에 온 지시를 「본 것」으로 세지 않는다)
            let _guard = self.follow_up_lock.lock().unwrap();
            let task = std::fs::read_to_string(dir.join("threads").join(format!("{id}.task.md")))
                .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 파일을 읽지 못해 기본값을 쓴다"))
                .unwrap_or_default();
            let total = follow_ups(&task).len() as u32;
            let at_ms = aaa_common::util::now_ms().max(read_cache(&dir, id).at_ms.unwrap_or(0).saturating_add(1));
            let meta = Meta { at_ms, by, seen: total };
            write_atomic(&summary_path(&dir, id), file_text(&meta, text).as_bytes()).map_err(internal)?;
            self.summary_marks.lock().unwrap().insert((project.to_string(), id.to_string()), read_cache(&dir, id));
        }
        self.db.audit(actor, "thread_summary_set", &format!("{project}/{id} {} bytes", text.len()));
        aaa_common::diagnostic::ignored(
            self.thread_events.send(self.thread_view(&rec)),
            "수신자가 끝난 뒤에도 현재 작업은 마친다",
        );
        self.thread_summary(project, id)
    }

    /// 표지의 「쓴 쪽」: 그 프로젝트 coordinator pane 안의 CLI면 coordinator, 그 밖(사람의 셸·웹)은 사람
    fn summary_writer(&self, project: &str, actor: &str) -> String {
        let pane = actor.strip_prefix("local:").and_then(|a| a.rsplit_once('@')).map(|(_, p)| p);
        let coordinator = pane
            .and_then(|p| self.pane_view_of(p, aaa_proto::DeviceRole::Local))
            .is_some_and(|v| v.coordinator_project.as_deref() == Some(project));
        if coordinator { "coordinator" } else { "사람" }.to_string()
    }
}

fn read_cache(dir: &Path, id: &str) -> MarkCache {
    let task = std::fs::read_to_string(dir.join("threads").join(format!("{id}.task.md")))
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 파일을 읽지 못해 기본값을 쓴다"))
        .unwrap_or_default();
    let total = follow_ups(&task).len() as u32;
    let file = std::fs::read_to_string(summary_path(dir, id))
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .unwrap_or_default();
    let (meta, text) = split_meta(&file);
    let progress = read_progress(dir, id);
    // 보고가 준 목록이 있으면 그것이, 없으면 coordinator 요약의 뼈대가 진행도다(thread_summary와 같다)
    let steps = match &progress {
        Some(p) => count(&p.progress),
        None => parse(text.trim()).map_or(None, |p| count(&p.progress)),
    };
    match effective_meta(meta, progress.as_ref()) {
        Some(m) => MarkCache { at_ms: Some(m.at_ms), seen: m.seen, total, steps },
        None => MarkCache { at_ms: None, seen: 0, total, steps },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn received(report: &str) -> ReportSteps {
        report_progress(report).unwrap().unwrap()
    }

    #[test]
    fn report_progress_requires_a_real_section_and_preserves_order() {
        let report = "[진행 중] 확인\n## Report\n```md\n## 진행\n- [x] 예제\n```\n## 진행\n전체 네 개\n- [X] 완료\n  - 딸린 설명\n- [~] 작업\n- [ ] 남음\n- [-] 안 함\n## Next\n- 다음\n";
        let got = received(report);
        assert_eq!(
            got.steps.iter().map(|s| (s.text.as_str(), s.state)).collect::<Vec<_>>(),
            [
                ("완료", SummaryStepState::Done),
                ("작업", SummaryStepState::Working),
                ("남음", SummaryStepState::Pending)
            ]
        );
        assert_eq!(got.dropped, ["안 함"]);
        assert_eq!(report_progress("## Report\n```md\n## 진행\n- [x] 예제\n```"), Ok(None), "절이 없다");
        for invalid in
            ["## 진행\n- 상태 없음", "## 진행\n- [x] ", "## 진행\n", "## 진행\n- [x] 하나\n## 진행\n- [ ] 둘"]
        {
            assert!(report_progress(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn report_progress_keeps_what_fits_and_says_what_it_cut() {
        let list = |n: usize| format!("## 진행\n{}", (0..n).map(|i| format!("- [ ] 작업 {i}\n")).collect::<String>());
        let full = received(&list(MAX_STEPS));
        assert_eq!((full.steps.len(), full.notes.len()), (MAX_STEPS, 0));
        let over = received(&list(MAX_STEPS + 2));
        assert_eq!(over.steps, full.steps, "넘쳐도 목록을 버리지 않는다");
        assert!(over.notes[0].contains(&format!("{}줄이라 앞 {MAX_STEPS}줄", MAX_STEPS + 2)), "{:?}", over.notes);
        let long = received(&format!("## 진행\n- [ ] {}", "가".repeat(MAX_LINE + 1)));
        assert_eq!(long.steps[0].text.chars().count(), MAX_LINE);
        assert!(long.notes[0].contains("2번 줄"), "{:?}", long.notes);
    }

    /// 보고를 차례로 받은 뒤의 (처음 수, 더한 작업, 뺀 작업)
    fn after(reports: &[&str]) -> (usize, Vec<String>, Vec<String>) {
        let mut last: Option<ReportProgress> = None;
        for report in reports {
            let ReportSteps { mut steps, dropped, .. } = received(&format!("## 진행\n{report}"));
            let dropped = carry(last.as_ref(), &mut steps, &dropped);
            last = Some(ReportProgress { hash: String::new(), at_ms: 0, seen: 0, progress: steps, dropped });
        }
        let p = last.unwrap();
        (
            p.progress.iter().chain(&p.dropped).filter(|s| !s.added).count(),
            p.progress.iter().filter(|s| s.added).map(|s| s.text.clone()).collect(),
            p.dropped.iter().map(|s| s.text.clone()).collect(),
        )
    }

    #[test]
    fn carry_tells_added_and_dropped_work_from_the_first_list() {
        let first = "- [x] 조사\n- [~] 구현\n- [ ] 문서";
        let none = Vec::<String>::new();
        assert_eq!(after(&[first]), (3, none.clone(), none.clone()));
        // 도중에 더하고, 말없이 빼거나 `[-]`로 뺀다
        assert_eq!(
            after(&[first, "- [x] 조사\n- [x] 구현\n- [ ] 시험"]),
            (3, vec!["시험".into()], vec!["문서".into()])
        );
        assert_eq!(after(&[first, "- [x] 조사\n- [x] 구현\n- [-] 문서"]), (3, none.clone(), vec!["문서".into()]));
        // 뺐던 처음 작업이 돌아오면 더한 것이 아니고, 더했다 뺀 것은 처음 수를 바꾸지 않는다
        assert_eq!(after(&[first, "- [x] 조사\n- [x] 구현", first]), (3, none.clone(), none.clone()));
        assert_eq!(after(&[first, &format!("{first}\n- [ ] 시험"), first]), (3, none.clone(), vec!["시험".into()]));
        // 이름 끝 괄호의 상태 말만 바뀐 것은 같은 작업이고, 똑같은 이름이 먼저 짝을 찾는다
        assert_eq!(after(&[first, "- [x] 조사\n- [x] 구현(착지 대기)\n- [ ] 문서"]), (3, none.clone(), none.clone()));
        assert_eq!(
            after(&["- [ ] 대조(가)\n- [ ] 대조(나)", "- [ ] 대조(나)"]),
            (2, none.clone(), vec!["대조(가)".into()])
        );
        // 하나도 이어지지 않으면 새 일의 첫 목록이다
        assert_eq!(after(&[first, "- [~] 다른 일\n- [ ] 또 다른 일"]), (2, none.clone(), none));
    }

    #[test]
    fn old_receipts_without_added_or_dropped_are_read() {
        let old = r#"{"hash":"h","at_ms":1,"seen":0,"progress":[{"text":"조사","state":"done"}]}"#;
        let p: ReportProgress = serde_json::from_str(old).unwrap();
        assert!(!p.progress[0].added && p.dropped.is_empty());
    }

    const T0393: &str = "# 목표
웹 패널 다듬기·Ctrl+Enter steering
처음: 머신 CPU·MEM 표시 시안
## 지금
- Ctrl+Enter는 작업 중에만
- 사이드 패널 좌우 resize
## 정함
- 사용자 15:0x 들여쓰기 8px
- agent 14:11 판정은 host 한 곳
## 바뀜
- ~~사용자 14:0x Ctrl+Enter 없앰~~
- 사용자 14:1x 줄바꿈 빼고 steering만
- coord 12:2x~14:5x 착지 알림 11번
## 끝남
- CPU·MEM 착지 61917aab";

    #[test]
    fn parses_sections_chips_and_strikes() {
        let p = parse(T0393).unwrap();
        assert_eq!(p.goal.as_deref(), Some("웹 패널 다듬기·Ctrl+Enter steering"));
        assert_eq!(p.origin.as_deref(), Some("머신 CPU·MEM 표시 시안"));
        assert_eq!(p.now.len(), 2);
        assert_eq!(p.done, vec!["CPU·MEM 착지 61917aab"]);
        assert_eq!(
            p.decided[1],
            SummaryEntry {
                who: Some("agent".into()),
                at: Some("14:11".into()),
                text: "판정은 host 한 곳".into(),
                dropped: false
            }
        );
        let c = &p.changed;
        assert_eq!(
            c[0],
            SummaryEntry {
                who: Some("사용자".into()),
                at: Some("14:0x".into()),
                text: "Ctrl+Enter 없앰".into(),
                dropped: true
            }
        );
        assert!(!c[1].dropped);
        assert_eq!(c[2].who.as_deref(), Some("coordinator"));
        assert_eq!(c[2].at.as_deref(), Some("12:2x~14:5x"));
    }

    #[test]
    fn entry_without_chip_and_strike_after_chip() {
        assert_eq!(entry("그냥 글"), SummaryEntry { who: None, at: None, text: "그냥 글".into(), dropped: false });
        let e = entry("사용자 14:0x ~~Ctrl+Enter 없앰~~");
        assert!(e.dropped);
        assert_eq!(e.text, "Ctrl+Enter 없앰");
        // 「사용자」 뒤에 시각이 없으면 글로 둔다
        let e = entry("사용자 결정을 기다림");
        assert_eq!((e.who.as_deref(), e.at, e.text.as_str()), (Some("사용자"), None, "결정을 기다림"));
    }

    #[test]
    fn refuses_what_breaks_the_card() {
        assert!(parse("## 지금\n- a").unwrap_err().contains("목표"));
        assert!(parse("# 목표\n하나\n둘").unwrap_err().contains("한 줄"));
        assert!(parse("# 목표\na\n## 메모\n- b").unwrap_err().contains("모르는 머리"));
        assert!(parse("# 목표\na\n## 지금\n그냥 줄").unwrap_err().contains("`- `"));
        assert!(parse(FORMAT).is_ok());
    }

    #[test]
    fn summary_over_a_limit_is_cut_with_a_note() {
        let list = |n: usize| (0..n).map(|i| format!("- {i}\n")).collect::<String>();
        let fits = parse(&format!("# 목표\na\n## 지금\n{}", list(MAX_ITEMS))).unwrap();
        assert_eq!((fits.now.len(), fits.notes.len()), (MAX_ITEMS, 0));
        let over = parse(&format!("# 목표\na\n## 지금\n{}", list(MAX_ITEMS + 1))).unwrap();
        assert_eq!(over.now, fits.now);
        assert!(over.notes[0].contains("`## 지금`이 16줄이라 앞 15줄"), "{:?}", over.notes);
        // 앞의 「누가 시각」은 한 줄 한도에 세지 않는다
        let chip = format!("# 목표\na\n## 정함\n- 사용자 15:0x {}", "가".repeat(MAX_LINE));
        assert!(parse(&chip).unwrap().notes.is_empty());
        let long = parse(&format!("{chip}가")).unwrap();
        assert_eq!(long.decided[0].text.chars().count(), MAX_LINE);
        assert_eq!(long.notes.len(), 1);
        // 전체 한도는 온전한 줄까지 받는다
        let big = parse(&format!("# 목표\na\n## 끝남\n- 앞\n- {}", "가".repeat(MAX_BYTES))).unwrap();
        assert_eq!(big.done, ["앞"]);
        assert!(big.notes[0].contains("바이트"), "{:?}", big.notes);
    }

    #[test]
    fn progress_preserves_the_whole_order_and_validates_states() {
        let text = "# 목표\n휴대폰 표시 다듬기\n## 진행\n- [x] 표시 조건 확인\n- [~] 휴대폰에서만 숨김\n- [ ] PC·휴대폰 확인\n- [X] 기존 설정 보존\n- [ ] 변경 적용·정리\n- [ ] 검증 기록";
        let p = parse(text).unwrap();
        assert_eq!(
            p.progress.iter().map(|s| (s.text.as_str(), s.state)).collect::<Vec<_>>(),
            vec![
                ("표시 조건 확인", SummaryStepState::Done),
                ("휴대폰에서만 숨김", SummaryStepState::Working),
                ("PC·휴대폰 확인", SummaryStepState::Pending),
                ("기존 설정 보존", SummaryStepState::Done),
                ("변경 적용·정리", SummaryStepState::Pending),
                ("검증 기록", SummaryStepState::Pending),
            ]
        );
        for item in ["[?] 모름", "진행 중", "[x]", "[ ]", "[~]", "[x]이름", "[ ]   "] {
            assert!(parse(&format!("# 목표\n표시 확인\n## 진행\n- {item}")).is_err(), "{item}");
        }
        assert!(parse(T0393).unwrap().progress.is_empty(), "옛 요약에 상태를 추측해 넣지 않는다");
    }

    #[test]
    fn meta_round_trips_and_hand_edits_lose_it() {
        let m = Meta { at_ms: 1_792_000_000_000, by: "coordinator".into(), seen: 14 };
        let f = file_text(&m, T0393);
        let (got, text) = split_meta(&f);
        assert_eq!(got, Some(m));
        assert_eq!(text.trim(), T0393);
        assert_eq!(split_meta(T0393), (None, T0393));
        // 칸이 빠진 표지는 표지가 아니다
        assert!(split_meta("<!-- aaa summary at=1 by=x -->\n# 목표").0.is_none());
    }

    #[test]
    fn follow_ups_keep_time_and_complete_text() {
        let task = "# 할 일 제목\n\n본문\n\n## Follow-ups\n\n### 2026-10-19 04:09Z\n\n사용자 결정(13:1x) 「추천대로」\n둘째 줄\n\n### 2026-10-19 04:32Z\n\n착지 순서\n";
        let f = follow_ups(task);
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].text, "사용자 결정(13:1x) 「추천대로」\n둘째 줄");
        let long = "자르지 말고 모두 보일 지시 ".repeat(12);
        assert_eq!(follow_ups(&format!("## Follow-ups\n### 2026-10-19 04:09Z\n{long}"))[0].text, long.trim());
        assert_eq!(f[0].at_ms, aaa_common::util::parse_iso("2026-10-19T04:09:00Z"));
        assert_eq!(f[1].text, "착지 순서");
        assert_eq!(task_line(task).as_deref(), Some("할 일 제목"));
        assert_eq!(task_line("본문만 있다\n").as_deref(), Some("본문만 있다"));
        assert!(follow_ups("# 지시 없음\n").is_empty());
    }

    #[test]
    fn pending_counts_from_the_mark() {
        let c = MarkCache { at_ms: Some(5), seen: 14, total: 16, steps: None };
        assert_eq!(c.mark(), SummaryMark { at_ms: Some(5), pending: 2, steps: None });
        let none = MarkCache { at_ms: None, seen: 0, total: 3, steps: None };
        assert_eq!(none.mark().pending, 3);
    }

    #[test]
    fn decisions_come_from_the_report_section() {
        let r = "[완료] x\n\n## Report\n- 아님\n\n## Decisions\n- herdr도 앱에 보낸다\n- pbcopy 성공만\n\n## Next\n- 병합\n";
        assert_eq!(decisions(r), vec!["herdr도 앱에 보낸다", "pbcopy 성공만"]);
        assert_eq!(aaa_proto::next_lines(r), vec!["병합"]);
    }
}
