//! herdr-projects 0.2.35(`1f05c00`) `src/prompt_box.rs`를 그대로 옮겼다(MIT, Copyright (c) 2026 Elias Stravik).
//! 바꾼 것: 이 머리말, 저장소 rustfmt가 나눈 긴 줄 둘, fixture를 aaa vt로 다시 그려도 같게 읽는지 보는 시험 하나(fixture도 같은 상대 경로
//! `tests/fixtures/prompt_box/`에 그대로 옮겼다). `input_box`가 상자 첫 줄의 번호도 돌려주게 하고, 그 번호로 흐린 글만 있는 입력 줄에
//! 표지를 다는 `mark_dim_box`(t-1940: Claude 다음 입력 예측을 색 없는 글에서 친 글로 오인)를 더했다. Codex 사이드 칸이 열린 화면은
//! 분할선 왼쪽만 읽는다(`kind_lines`, t-3140). 화면은 agent session host가 `ScreenText.ansi`(herdr `agent read --format ansi`와 같은 모양)로 보낸다
//! (plan §8.77). kind는 thread launch의 harness(`claude`·`codex` …)다.
//!
//! Is an agent's input box empty? Read from the pane's screen (`agent read
//! --format ansi`), so it works for every harness without hooks: each
//! supported kind has its own anchor for the box, and text drawn dim, a known
//! placeholder, or a harness-drawn cursor over a placeholder does not count as
//! typed. Anything the check cannot place is `Unknown`, and the ticker treats
//! that like a draft: it never types into a box it cannot see is empty.

/// What the input box holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Draft {
    Empty,
    /// Someone typed text that was not submitted.
    Typed,
    /// No input box was found on the screen (a menu or dialog, a scrolled
    /// view, a layout this binary does not know, an unsupported kind).
    Unknown,
}

/// Placeholders drawn in a normal (not dim) colour, per kind. Only strings
/// nobody types by accident.
fn placeholders(kind: &str) -> &'static [&'static str] {
    match kind {
        "gemini" => &["Type your message or @path/to/file"],
        "opencode" => &["Ask anything…"],
        _ => &[],
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Cell {
    ch: char,
    dim: bool,
    reverse: bool,
    bg: String,
}

type Line = Vec<Cell>;

fn text(line: &[Cell]) -> String {
    line.iter().map(|c| c.ch).collect()
}

/// Screen text with SGR styling into cells. Other escape sequences are
/// skipped; only dim, reverse and the background colour are kept.
fn parse(screen: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut line = Line::new();
    let (mut dim, mut reverse, mut bg) = (false, false, String::new());
    let mut chars = screen.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\u{1b}' => {
                if chars.peek() != Some(&'[') {
                    chars.next();
                    continue;
                }
                chars.next();
                let mut params = String::new();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        last = c;
                        break;
                    }
                    params.push(c);
                }
                if last == 'm' {
                    sgr(&params, &mut dim, &mut reverse, &mut bg);
                }
            }
            '\n' => lines.push(std::mem::take(&mut line)),
            '\r' => {}
            c if c.is_control() => {}
            c => line.push(Cell { ch: c, dim, reverse, bg: bg.clone() }),
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

fn sgr(params: &str, dim: &mut bool, reverse: &mut bool, bg: &mut String) {
    let codes: Vec<&str> = if params.is_empty() { vec!["0"] } else { params.split(';').collect() };
    let mut i = 0;
    while i < codes.len() {
        match codes[i] {
            "0" | "" => {
                *dim = false;
                *reverse = false;
                bg.clear();
            }
            "2" => *dim = true,
            "22" => *dim = false,
            "7" => *reverse = true,
            "27" => *reverse = false,
            "49" => bg.clear(),
            code @ ("38" | "48") => {
                let take = match codes.get(i + 1) {
                    Some(&"5") => 2,
                    Some(&"2") => 4,
                    _ => 0,
                };
                if code == "48" {
                    *bg = codes[i + 1..(i + 1 + take).min(codes.len())].join(";");
                }
                i += take;
            }
            code if code.len() == 2 && code.starts_with('4') => *bg = code.to_string(),
            code if code.len() == 3 && code.starts_with("10") => *bg = code.to_string(),
            _ => {}
        }
        i += 1;
    }
}

/// The cells after the first `glyph` on the line (the anchor itself dropped).
fn after(line: &[Cell], glyph: char) -> Option<Line> {
    let at = line.iter().position(|c| c.ch == glyph)?;
    Some(line[at + 1..].to_vec())
}

fn trimmed_starts(line: &[Cell], prefix: &str) -> bool {
    text(line).trim_start().starts_with(prefix)
}

/// A horizontal rule: a line of box-drawing `─` only.
fn is_rule(line: &[Cell]) -> bool {
    let t = text(line);
    let t = t.trim();
    t.chars().count() >= 10 && t.chars().all(|c| c == '─')
}

/// The top border of Claude Code's input box: a rule that may carry one label.
///
///   - The session name, an agent name or a tmux hint: `──── label ─`.
///   - Effort and fast-mode tags, right-aligned: `──── ultracode  fast mode ─`.
///   - The history position, left-aligned: `─── History 3/12 ────`.
///   - The bottom border never carries a label, so only the top is read this way.
fn is_labelled_rule(line: &[Cell]) -> bool {
    let t = text(line);
    let t = t.trim();
    let dashes = t.chars().filter(|c| *c == '─').count();
    dashes >= 10 && t.starts_with("──") && t.split('─').filter(|s| !s.trim().is_empty()).count() <= 1
}

/// The typed text in a box's cells: non-blank, not dim, and not a
/// harness-drawn cursor sitting on a dim placeholder.
fn typed(cells: &[Cell]) -> String {
    let mut out = String::new();
    for (i, c) in cells.iter().enumerate() {
        if c.dim || c.ch.is_whitespace() {
            out.push(' ');
            continue;
        }
        if c.reverse && cells.get(i + 1).is_some_and(|next| next.dim) {
            out.push(' ');
            continue;
        }
        out.push(c.ch);
    }
    out
}

/// The input box's first line index and cells, one entry per line, or `None`
/// when it is not on the screen.
fn input_box(kind: &str, lines: &[Line]) -> Option<(usize, Vec<Line>)> {
    let last =
        |pred: &dyn Fn(usize, &Line) -> bool| lines.iter().enumerate().rev().find(|(i, l)| pred(*i, l)).map(|(i, _)| i);
    match kind {
        // `❯` right under the top border, continued until the next rule.
        "claude" => {
            let at = last(&|i, l| trimmed_starts(l, "❯") && i > 0 && is_labelled_rule(&lines[i - 1]))?;
            let end = (at + 1..lines.len()).find(|&i| is_rule(&lines[i]))?;
            let mut rows = vec![after(&lines[at], '❯')?];
            rows.extend(lines[at + 1..end].iter().cloned());
            Some((at, rows))
        }
        "codex" => last(&|_, l| trimmed_starts(l, "›")).and_then(|at| Some((at, vec![after(&lines[at], '›')?]))),
        // agy가 빈 편집기에 그린 실행 모드 안내는 친 글이 아니다.
        "agy" => {
            agy_box(lines).ok().map(|(at, rows, mode_hint)| (at, if mode_hint { vec![Line::new()] } else { rows }))
        }
        "cursor" => last(&|_, l| trimmed_starts(l, "→")).and_then(|at| Some((at, vec![after(&lines[at], '→')?]))),
        // `│ > ` (or `!` shell mode, `*` yolo mode) in a bordered box.
        "gemini" => {
            let at = last(&|_, l| {
                let t = text(l);
                let t = t.trim_start();
                t.starts_with('│') && matches!(t['│'.len_utf8()..].trim_start().chars().next(), Some('>' | '!' | '*'))
            })?;
            let end = (at + 1..lines.len()).find(|&i| trimmed_starts(&lines[i], "╰"))?;
            let mut rows = Vec::new();
            for (n, line) in lines[at..end].iter().enumerate() {
                let mut row = after(line, '│')?;
                if let Some(close) = row.iter().rposition(|c| c.ch == '│') {
                    row.truncate(close);
                }
                if n == 0 {
                    let prompt = row.iter().position(|c| matches!(c.ch, '>' | '!' | '*'))?;
                    row.drain(..=prompt);
                }
                rows.push(row);
            }
            Some((at, rows))
        }
        // The `┃` lines above the box's `╹▀▀▀` bottom, less the last one (the
        // mode and model line); only cells on the box's own background count,
        // so the session sidebar to its right is left out.
        "opencode" => {
            let bottom = last(&|_, l| trimmed_starts(l, "╹"))?;
            let top = (0..bottom).rev().take_while(|&i| trimmed_starts(&lines[i], "┃")).last()?;
            if bottom - top < 2 {
                return None;
            }
            let rows = lines[top..bottom - 1]
                .iter()
                .map(|line| {
                    let row = after(line, '┃').unwrap_or_default();
                    let bg = row.first().map(|c| c.bg.clone()).unwrap_or_default();
                    row.into_iter().take_while(|c| c.bg == bg).collect()
                })
                .collect();
            Some((top, rows))
        }
        // The editor between the last two rules.
        "pi" => {
            let bottom = last(&|_, l| is_rule(l))?;
            let top = (0..bottom).rev().find(|&i| is_rule(&lines[i]))?;
            Some((top + 1, lines[top + 1..bottom].to_vec()))
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgyPromptError {
    NoVisibleRows,
    MissingFooter,
    MissingBottomBorder,
    UnrecognizedFooter,
    MissingPrompt,
    BlankWithoutShortcuts,
}

impl AgyPromptError {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::NoVisibleRows => "no_visible_rows",
            Self::MissingFooter => "missing_footer",
            Self::MissingBottomBorder => "missing_bottom_border",
            Self::UnrecognizedFooter => "unrecognized_footer",
            Self::MissingPrompt => "missing_prompt",
            Self::BlankWithoutShortcuts => "blank_without_shortcuts",
        }
    }
}

fn agy_bottom_rule(line: &[Cell]) -> bool {
    if is_rule(line) {
        return true;
    }
    // agy 1.5.30부터 컨텍스트 사용률을 편집기 아래 테두리에 그린다.
    let row = text(line);
    let row = row.trim_end();
    let label = row.trim_matches('─');
    row.starts_with('─')
        && row.ends_with('─')
        && row.chars().count() - label.chars().count() >= 10
        && label
            .strip_prefix(" ctx ")
            .and_then(|s| s.strip_suffix("% "))
            .is_some_and(|percent| (1..=3).contains(&percent.len()) && percent.bytes().all(|b| b.is_ascii_digit()))
}

/// 편집기의 첫 행 번호, 행들, 그 행이 빈 편집기의 실행 모드 안내인지.
// 슬래시 목록·사용량 창은 상자 아래에 별도 줄을 그린다. 글이 있으면 단축키 대신 모델을 표시한다.
fn agy_box(lines: &[Line]) -> Result<(usize, Vec<Line>, bool), AgyPromptError> {
    use AgyPromptError::*;
    let filled = || {
        (0..lines.len()).rev().filter(|&i| {
            let row = text(&lines[i]);
            !row.trim().is_empty() && !agy_task_row(row.trim_start())
        })
    };
    let mut filled = filled();
    let footer = filled.next().ok_or(NoVisibleRows)?;
    if agy_bottom_rule(&lines[footer]) {
        return Err(MissingFooter);
    }
    let model_hint = |hint: &str| hint.starts_with("  ") && hint.contains(" · ") && !hint.contains("esc");
    let hint = text(&lines[footer]);
    let before_footer = filled.next().ok_or(MissingBottomBorder)?;
    let (bottom, shortcuts) = if agy_bottom_rule(&lines[before_footer]) {
        (before_footer, hint.trim_start().starts_with("? for shortcuts"))
    } else {
        // agy 1.5.25는 다시 그리는 동안 우측 모델을 끝 칸에서 다음 줄로 감기도 한다.
        // 상자 바로 뒤에서 실제 너비를 채운 두 줄만 한 상태줄로 읽는다.
        let bottom = before_footer.checked_sub(1).ok_or(MissingBottomBorder)?;
        let first = text(&lines[before_footer]);
        if footer != before_footer + 1
            || !agy_bottom_rule(&lines[bottom])
            || first.chars().count() != lines[bottom].len()
        {
            return Err(MissingBottomBorder);
        }
        if !model_hint(&format!("{first}{hint}")) {
            return Err(UnrecognizedFooter);
        }
        (bottom, false)
    };
    if bottom == before_footer && !shortcuts && !model_hint(&hint) {
        return Err(UnrecognizedFooter);
    }
    // 본문 안의 가로줄을 윗 테두리로 읽지 않는다.
    let at = (1..bottom)
        .rev()
        .find(|&i| {
            is_rule(&lines[i - 1])
                && matches!(text(&lines[i]).strip_prefix('>'), Some(rest) if rest.is_empty() || rest.starts_with(' '))
        })
        .ok_or(MissingPrompt)?;
    // 작업 패널이 별도 테두리를 쓰면, 작업 줄 위의 가로줄이 실제 편집기 아래 테두리다.
    let footer_rule = text(&lines[bottom]);
    let mut end = bottom;
    let mut has_tasks = false;
    for i in (at + 1..bottom).rev() {
        let row = text(&lines[i]);
        if row.trim().is_empty() {
            continue;
        }
        if agy_task_row(row.trim_start()) {
            has_tasks = true;
            continue;
        }
        if has_tasks
            && row.starts_with('─')
            && row.trim_end().chars().count() == footer_rule.trim_end().chars().count()
            && agy_bottom_rule(&lines[i])
        {
            end = i;
        }
        break;
    }
    let mut rows = vec![lines[at][1..].to_vec()];
    // 편집기의 이어지는 행은 두 칸 들여쓴다. 왼쪽 끝에 그린 작업 패널만 분리한다.
    let editor_bottom = end;
    for i in (at + 1..editor_bottom).rev() {
        let row = text(&lines[i]);
        if agy_task_row(&row) {
            end = i;
        } else if !row.trim().is_empty() {
            break;
        }
    }
    rows.extend(lines[at + 1..end].iter().cloned());
    if !shortcuts && rows.iter().all(|row| typed(row).trim().is_empty()) {
        return Err(BlankWithoutShortcuts);
    }
    // 같은 글을 직접 치거나 붙여넣으면 단축키 안내가 사라진다. 두 표지가 함께 있어야 빈 편집기의 안내다.
    let mode_hint = shortcuts && agy_mode_hint(text(&lines[at - 1]).trim_end().chars().count(), &rows);
    Ok((at, rows, mode_hint))
}

/// 편집기에 실행 모드 안내 한 줄만 있나. 본문 폭(전체 열에서 3을 뺀 값, `AgyDraft::compare`와 같다)을 넘는 안내는 끝 세 칸을
/// `...`로 바꿔 그린다(t-3455, 9~120열 실측). 폭에서 셈한 모양과 정확히 같을 때만 안내로 본다.
fn agy_mode_hint(cols: usize, rows: &[Line]) -> bool {
    let [first, rest @ ..] = rows else { return false };
    let width = cols.saturating_sub(3);
    let first = text(first);
    let shown = first.strip_prefix(' ').unwrap_or(&first).trim_end();
    rest.iter().all(|row| text(row).trim().is_empty())
        && AGY_MODE_HINTS.iter().any(|hint| {
            if hint.len() <= width {
                shown == *hint
            } else {
                shown.strip_suffix("...").is_some_and(|head| head == &hint[..width.saturating_sub(3)])
            }
        })
}

fn agy_task_row(row: &str) -> bool {
    let Some((time, description)) = row.strip_prefix("● [").and_then(|rest| rest.split_once("] ")) else {
        return false;
    };
    let &[h1, h2, b':', m1, m2, b':', s1, s2] = time.as_bytes() else { return false };
    [h1, h2, m1, m2, s1, s2].iter().all(u8::is_ascii_digit)
        && description.trim_end().strip_suffix(" running").is_some_and(|name| !name.trim().is_empty())
}

/// 상태 사건과 화면 그리기는 별개다. 지금 화면의 생성 표지도 입력 전·재개 판정에 쓴다.
pub(crate) fn agy_generating(screen: &aaa_proto::ScreenText, draft: Option<&AgyDraft>) -> bool {
    let visible = screen.lines.iter().rev().map(|row| row.trim()).filter(|row| !row.is_empty() && !agy_task_row(row));
    let working_footer = visible.clone().next().is_some_and(|row| {
        let hint = row.trim_start_matches('─').trim_start();
        hint == "esc to cancel" || hint.starts_with("esc to cancel · ")
    });
    if working_footer {
        return true;
    }
    let spinner = |row: &str| {
        let state = row.trim_start_matches(|ch| matches!(ch, '\u{2801}'..='\u{28ff}')).trim_start();
        state.len() < row.len() && (state.starts_with("Generating...") || state.starts_with("Generating…"))
    };
    if let Some(draft) = draft {
        // 편집기 위의 스피너만 본다. 초안이나 위쪽 기록에 같은 글이 있을 수 있다.
        screen.lines[..draft.screen_start - 1]
            .iter()
            .rev()
            .map(|row| row.trim())
            .find(|row| !row.is_empty())
            .is_some_and(spinner)
    } else {
        visible.take(12).any(spinner)
    }
}

/// 맨 아래 상태줄이 빈 편집기의 단축키 안내다. agy는 편집기에 글이 있으면 이 안내 대신 모델을 표시한다.
/// 편집기 상자를 읽지 못할 때 화면 다시 그리기를 요청해도 되는지만 가린다. 빈 편집기의 증거로 쓰지 않는다.
pub(crate) fn agy_idle_footer(screen: &aaa_proto::ScreenText) -> bool {
    screen
        .lines
        .iter()
        .rev()
        .map(|row| row.trim())
        .find(|row| !row.is_empty() && !agy_task_row(row))
        .is_some_and(|row| row.starts_with("? for shortcuts"))
}

const AGY_MODE_HINTS: &[&str] = &[
    "Auto mode: edits & safe commands auto-approved (shift+tab to cycle)",
    "Plan mode: research & plan only (shift+tab to cycle)",
    "Accept-edits mode: file edits auto-approved (shift+tab to cycle)",
];

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct AgyDraft {
    pub(crate) screen_start: usize,
    pub(crate) mode_hint: bool,
    pub(crate) above: usize,
    pub(crate) below: usize,
    pub(crate) rows: Vec<String>,
}

impl AgyDraft {
    pub(crate) fn read(screen: &aaa_proto::ScreenText) -> Option<Self> {
        Self::inspect(screen).ok()
    }

    pub(crate) fn inspect(screen: &aaa_proto::ScreenText) -> Result<Self, AgyPromptError> {
        // ANSI 사본은 빈 칸을 커서 이동으로 인코딩한다. 화면 사본의 줄에는 편집기 들여쓰기와 칸 위치가 남는다.
        let lines = screen.lines.join("\n");
        let (screen_start, rows, mode_hint) = agy_box(&parse(&lines))?;
        let mut rows: Vec<_> = rows.iter().map(|row| typed(row)).collect();
        let above = rows.first().and_then(|row| agy_hidden_rows(row, '↑')).unwrap_or(0);
        let below = rows.last().and_then(|row| agy_hidden_rows(row, '↓')).unwrap_or(0);
        if above > 0 {
            rows.remove(0);
        }
        if below > 0 {
            rows.pop();
        }
        // 한 칸은 프롬프트 기호 뒤, 나머지 행은 그 아래 두 칸을 상자가 들여 쓴다.
        let rows: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let indent = if i == 0 && above == 0 { " " } else { "  " };
                row.strip_prefix(indent).unwrap_or(row).trim_end().to_owned()
            })
            .collect();
        Ok(Self { screen_start, mode_hint, above, below, rows })
    }

    pub(crate) fn empty(&self) -> bool {
        self.above == 0 && self.below == 0 && (self.mode_hint || self.rows.iter().all(String::is_empty))
    }

    pub(crate) fn collapsed(&self) -> bool {
        Self::folded(&self.rows)
    }

    /// 붙여넣은 글 대신 그린 요약(`[Pasted text #1 +8 lines]`)이 있나. 좁은 화면에서는 요약이 여러 행에 걸치므로 이어서 본다.
    pub(crate) fn folded<'a>(rows: impl IntoIterator<Item = &'a String>) -> bool {
        let joined: String = rows.into_iter().flat_map(|row| row.chars()).filter(|ch| !ch.is_whitespace()).collect();
        joined.split("[Pastedtext#").skip(1).any(|part| {
            let Some((hint, _)) = part.split_once(']') else { return false };
            let size = hint.trim_start_matches(|ch: char| ch.is_ascii_digit());
            let unit = size.strip_prefix('+').unwrap_or(size).trim_start_matches(|ch: char| ch.is_ascii_digit());
            // 줄 수에는 `+`가 붙고 글자 수에는 붙지 않는다. 글자 수는 공백을 빼면 번호와 이어진다.
            size.len() < hint.len()
                && match unit {
                    "line" | "lines" => size.starts_with('+') && unit.len() + 1 < size.len(),
                    "char" | "chars" => !size.starts_with('+'),
                    _ => false,
                }
        })
    }

    pub(crate) fn end(&self) -> usize {
        self.above + self.rows.len()
    }

    /// 편집기 안 커서의 절대 행 번호(가려진 위쪽 행 포함). 커서가 보이는 본문 행 밖이면 없다.
    pub(crate) fn cursor(&self, screen: &aaa_proto::ScreenText) -> Option<usize> {
        let first = self.screen_start + usize::from(self.above > 0);
        let at = usize::from(screen.cursor_row).checked_sub(first)?;
        (at < self.rows.len()).then_some(self.above + at)
    }

    /// 편집기의 행 전체가 원문과 같은지 본다. 다르면 처음 달라진 자리만 알린다. 각 행 안의 공백과 모든 문자는 그대로 대조한다.
    ///
    /// 화면 줄바꿈 자리의 공백만 화면 모양으로 셈한다: agy는 행의 남은 칸까지는 공백을 숨기고, 넘친 공백은 다음 행 앞에 그린다.
    /// 넘친 공백 뒤가 개행이면 그 행은 비어 보인다. 본문 폭은 전체 열에서 들여쓰기 두 칸과 끝 한 칸을 뺀 값이다(t-3449 실측).
    pub(crate) fn compare<'a>(
        rows: impl IntoIterator<Item = &'a String>,
        text: &str,
        cols: u16,
    ) -> Result<(), AgyDiff> {
        let width = usize::from(cols).saturating_sub(3);
        let mut rest = text.trim_end();
        let mut count = 0;
        for (row_number, row) in rows.into_iter().enumerate() {
            count = row_number + 1;
            let differs = |kind| Err(AgyDiff { row: row_number, kind });
            if rest.is_empty() {
                return differs("extra");
            }
            let Some(left) = rest.strip_prefix(row.as_str()) else { return differs(agy_diff_kind(row, rest)) };
            let after_spaces = left.trim_start_matches(' ');
            let spaces = left.len() - after_spaces.len();
            let after = after_spaces.trim_start_matches([' ', '\r']);
            if after.is_empty() {
                rest = after;
                continue;
            }
            let hidden = if spaces == 0 { 0 } else { width.saturating_sub(aaa_vt::text_width(row)).min(spaces) };
            if hidden < spaces {
                rest = &left[hidden..];
            } else if let Some(next) = after.strip_prefix('\n') {
                rest = next;
            } else {
                // 빈 행이 개행 없이 끝나는 것은 공백 뒤의 낱말이 그 행에 들어가지 않을 때뿐이다.
                let word = after.split([' ', '\r', '\n']).next().unwrap_or_default();
                if row.is_empty() && (spaces == 0 || spaces + aaa_vt::text_width(word) <= width) {
                    return differs("newline");
                }
                rest = after;
            }
        }
        if rest.is_empty() { Ok(()) } else { Err(AgyDiff { row: count, kind: "missing" }) }
    }
}

/// 초안과 원문이 처음 달라진 행(0부터)과 종류. 본문은 담지 않는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AgyDiff {
    pub(crate) row: usize,
    /// `newline`·`space`·`char`는 그 자리의 글자 종류, `extra`는 원문보다 행이 많음, `missing`은 원문이 남음
    pub(crate) kind: &'static str,
}

fn agy_diff_kind(row: &str, text: &str) -> &'static str {
    let mut text = text.chars();
    let first = row.chars().map(|shown| (shown, text.next())).find(|&(shown, sent)| sent != Some(shown));
    match first {
        Some((_, None)) => "extra",
        Some((_, Some('\r' | '\n'))) => "newline",
        Some((shown, Some(sent))) if shown.is_whitespace() || sent.is_whitespace() => "space",
        _ => "char",
    }
}

fn agy_hidden_rows(row: &str, arrow: char) -> Option<usize> {
    let (count, label) = row.trim().strip_prefix(arrow)?.trim_start().split_once(' ')?;
    let count = count.parse::<u16>().ok()?;
    (matches!(label, "more line" | "more lines") && count > 0).then_some(usize::from(count))
}

/// Codex가 사이드 칸을 열었으면(t-3140) 분할선 왼쪽 본 작업 칸만 읽는다. 한 줄에 두 입력칸(`› 본 작업 … │› 사이드`)이 함께
/// 있어 사이드에 남은 글을 본 작업 입력칸의 글로 읽었다. 칸 자리는 화면을 다시 놓아 센다(줄여 쓴 빈 칸·넓은 글자).
///
/// agy는 편집기 들여쓰기와 폭으로 안내 글을 가르므로 줄여 쓴 빈 칸을 되살려 읽는다(t-3455).
fn kind_lines(kind: &str, screen: &str) -> Vec<Line> {
    if kind == "agy" {
        return aaa_vt::screen_grid(screen)
            .iter()
            .map(|row| {
                let end = row.iter().rposition(|c| !c.text.trim().is_empty()).map_or(0, |last| last + 1);
                grid_line(&row[..end])
            })
            .collect();
    }
    if kind == "codex" {
        let grid = aaa_vt::screen_grid(screen);
        if let Some(end) = crate::codex_focus::main_pane_end(&grid) {
            return grid.iter().map(|row| grid_line(&row[..end])).collect();
        }
    }
    parse(screen)
}

fn grid_line(row: &[aaa_vt::GridCell]) -> Line {
    row.iter()
        .filter(|c| !c.wide_tail)
        .map(|c| Cell { ch: c.text.chars().next().unwrap_or(' '), dim: c.dim, reverse: c.inverse, bg: String::new() })
        .collect()
}

/// 입력창에 누가 쓰던 글이 있나. 읽을 수 없는 입력창(모르는 harness)은 없는 것으로 본다.
pub(crate) fn has_draft(kind: &str, screen: &aaa_proto::ScreenText) -> bool {
    if kind == "agy" {
        AgyDraft::read(screen).is_some_and(|d| !d.empty())
    } else {
        check(kind, &screen.ansi) == Draft::Typed
    }
}

/// Reads the input box of an agent of `kind` from its screen, as `agent read
/// --source visible --format ansi` prints it.
pub fn check(kind: &str, screen: &str) -> Draft {
    match box_text(kind, screen) {
        None => Draft::Unknown,
        Some(text) if text.is_empty() => Draft::Empty,
        Some(_) => Draft::Typed,
    }
}

/// The text typed in the input box, its lines joined by spaces (empty for an
/// empty box), or `None` when the box is not on the screen.
pub fn box_text(kind: &str, screen: &str) -> Option<String> {
    let lines = kind_lines(kind, screen);
    let (_, rows) = input_box(kind, &lines)?;
    let typed: Vec<String> = rows.iter().map(|row| typed(row).trim().to_string()).filter(|t| !t.is_empty()).collect();
    match typed.as_slice() {
        [only] if placeholders(kind).iter().any(|p| only.starts_with(p)) => Some(String::new()),
        _ => Some(typed.join(" ")),
    }
}

/// 입력 줄의 흐린 글 표지(t-1940). 색을 뺀 글에서는 흐린 글이 친 글처럼 보인다.
pub const DIM_MARK: &str = "[흐린 글·입력 아님]";

/// 색을 뺀 화면 글 `text`에서, 입력창에 친 글 없이 흐린 글(Claude 다음 입력 예측·placeholder)만 있는 입력 줄에 `DIM_MARK`를
/// 단다. `ansi`는 같은 화면을 같은 자리에서 읽은 색 있는 글(`ReadFormat::Ansi`, 줄 수가 같다)이다. 입력 줄 표지 글자가 있는
/// harness(Claude `❯`·Codex `›`·Cursor `→`)만 보고, 두 글의 그 줄이 맞지 않거나 친 글이 섞였으면 그대로 돌려준다.
pub fn mark_dim_box(kind: &str, text: &str, ansi: &str) -> String {
    let glyph = match kind {
        "claude" => '❯',
        "codex" => '›',
        "cursor" => '→',
        _ => return text.to_string(),
    };
    let lines = kind_lines(kind, ansi);
    let Some((at, rows)) = input_box(kind, &lines) else { return text.to_string() };
    if rows.iter().any(|row| !typed(row).trim().is_empty()) {
        return text.to_string();
    }
    // 흐린 칸과 흐린 글 위의 커서 칸(`typed`가 빈칸으로 치는 것)
    let first = &rows[0];
    let dim: String = first
        .iter()
        .enumerate()
        .filter(|(i, c)| c.dim || (c.reverse && first.get(i + 1).is_some_and(|next| next.dim)))
        .map(|(_, c)| c.ch)
        .filter(|ch| !ch.is_whitespace())
        .collect();
    if dim.is_empty() {
        return text.to_string();
    }
    let mut out: Vec<String> = text.split('\n').map(str::to_string).collect();
    let Some(row) = out.get_mut(at) else { return text.to_string() };
    let Some(pos) = row.find(glyph) else { return text.to_string() };
    let rest = &row[pos + glyph.len_utf8()..];
    if rest.chars().filter(|ch| !ch.is_whitespace()).collect::<String>() != dim {
        return text.to_string();
    }
    *row = format!("{}{glyph} {DIM_MARK} {}", &row[..pos], rest.trim());
    out.join("\n")
}

/// True for the kinds whose input box this module can find.
pub fn knows(kind: &str) -> bool {
    matches!(kind, "claude" | "codex" | "agy" | "cursor" | "gemini" | "opencode" | "pi")
}

/// The screen's plain text, styling dropped.
pub fn plain(screen: &str) -> String {
    parse(screen).iter().map(|line| text(line)).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_uses_the_current_shortcuts_footer_and_bordered_prompt() {
        let rule = "─".repeat(20);
        let screen = |input| format!("오래된 대화\n{rule}\n> {input}\n{rule}\n? for shortcuts Gemini 3.8 Flash\n");
        assert_eq!(check("agy", &screen("")), Draft::Empty);
        assert_eq!(box_text("agy", &screen("first\n  second")).as_deref(), Some("first second"));
        let typing = |input| screen(input).replace("? for shortcuts Gemini 3.8 Flash", "     Gemini 3.8 Flash · low");
        assert_eq!(box_text("agy", &typing("first")).as_deref(), Some("first"));
        assert_eq!(check("agy", &typing("")), Draft::Unknown);
        assert_eq!(
            check(
                "agy",
                &screen("/").replace("? for shortcuts", "↑/↓ Navigate · enter Select · tab Complete\n? for shortcuts")
            ),
            Draft::Unknown
        );
        assert_eq!(check("agy", &screen("").replace("? for shortcuts", "esc to cancel")), Draft::Unknown);
    }

    #[test]
    fn agy_reads_the_context_divider_in_a_200_by_66_screen() {
        let top = "─".repeat(200);
        let bottom = format!("{}\x1b[2m ctx 0% \x1b[m──", "─".repeat(190));
        let screen = |input: &str, divider: &str, footer: &str| {
            let mut vt = aaa_vt::Vt::new(66, 200);
            vt.feed(format!("{top}\r\n>{input}\r\n{divider}\r\n{footer}").as_bytes());
            vt.text("s")
        };
        let shortcuts = format!("? for shortcuts{}Sample Model · high", " ".repeat(166));
        let idle = screen("", &bottom, &shortcuts);
        assert!(AgyDraft::read(&idle).unwrap().empty());
        assert_eq!(check("agy", &idle.ansi), Draft::Empty);
        let draft = screen(" 사람이 쓰던 글\r\n  둘째 줄", &bottom, "    Sample Model · high");
        assert_eq!(AgyDraft::read(&draft).unwrap().rows, ["사람이 쓰던 글", "둘째 줄"]);
        let invalid = bottom.replace("ctx 0%", "unknown");
        assert_eq!(AgyDraft::inspect(&screen("", &invalid, &shortcuts)), Err(AgyPromptError::MissingBottomBorder));
        let modal = screen("", &bottom, "↑/↓ Navigate · tab Amend · f full diff");
        assert_eq!(AgyDraft::inspect(&modal), Err(AgyPromptError::UnrecognizedFooter));
    }

    #[test]
    fn agy_distinguishes_unreadable_screen_shapes() {
        let rule = "─".repeat(20);
        for (screen, error) in [
            ("\n".into(), AgyPromptError::NoVisibleRows),
            (format!("{rule}\n>\n{rule}"), AgyPromptError::MissingFooter),
            (format!("{rule}\n다른 창\n{rule}\n? for shortcuts"), AgyPromptError::MissingPrompt),
            (format!("{rule}\n>\n{rule}\n  Sample Model · high"), AgyPromptError::BlankWithoutShortcuts),
        ] {
            assert_eq!(agy_box(&parse(&screen)), Err(error));
        }
    }

    #[test]
    fn agy_keeps_draft_rows_and_excludes_background_tasks() {
        let rule = "─".repeat(50);
        let timer = "● [15:19:26] 1h 6m timer running";
        let command = "● [20:10:34] SAMPLE_RENDER=1 render running";
        let footer = "? for shortcuts · 2 tasks";
        for screen in [
            format!("{rule}\n>\n{timer}\n{command}\n\n{rule}\n{footer}"),
            format!("{rule}\n>\n{rule}\n{timer}\n{footer}\n{command}"),
        ] {
            assert_eq!(check("agy", &screen), Draft::Empty, "{screen}");
        }
        let screen = format!("{rule}\n> first\n  {timer}\n{command}\n{rule}\n    Gemini 4 Neon · high");
        assert_eq!(box_text("agy", &screen).as_deref(), Some(format!("first {timer}").as_str()));
        let screen = format!("{rule}\n> {timer}\n{command}\n{rule}\n{footer}");
        assert_eq!(box_text("agy", &screen).as_deref(), Some(timer));
        let screen = format!("{rule}\n> /\n{rule}\n↑/↓ Navigate · enter Select · tab Complete\n{footer}\n{command}");
        assert_eq!(check("agy", &screen), Draft::Unknown);
    }

    #[test]
    fn agy_reads_the_editor_above_a_separately_bordered_task_panel() {
        let rule = "─".repeat(120);
        let task = "  ● [13:08:44] SAMPLE_RENDER=1 render running";
        let footer = "? for shortcuts    Gemini 4 Neon · high · 1 task(s) · /tasks";
        let screen = |input| format!("{rule}\n>{input}\n{rule}\n{task}\n{rule}\n{footer}");
        assert_eq!(check("agy", &screen("")), Draft::Empty);
        let typed = screen(" first\n  second").replace(footer, "    Gemini 4 Neon · high · 1 task(s) · /tasks");
        assert_eq!(box_text("agy", &typed).as_deref(), Some("first second"));
        // 들여쓴 가로줄과 작업 모양의 글은 편집기 안에서 직접 입력할 수 있다.
        let draft = format!("{rule}\n> first\n  {rule}\n{task}\n{rule}\n{footer}");
        assert!(box_text("agy", &draft).unwrap().ends_with(task.trim()));
    }

    #[test]
    fn agy_reads_wrapped_model_status_and_distinguishes_hidden_draft_rows() {
        let rule = "─".repeat(20);
        let screen = format!("{rule}\n> ↑ 2 more lines\n  third line\n{rule}\n              Gemini\n 4 Neon · high");
        let draft = AgyDraft::read(&aaa_proto::ScreenText {
            session: "s".into(),
            cols: 20,
            rows: 24,
            lines: screen.lines().map(str::to_owned).collect(),
            cursor_row: 0,
            cursor_col: 0,
            cursor_visible: None,
            ansi: screen,
        })
        .unwrap();
        assert_eq!(draft.above, 2);
        assert_eq!(draft.below, 0);
        assert_eq!(draft.rows, ["third line"]);
        assert_eq!(
            AgyDraft::compare(&draft.rows, "first\nsecond\nthird line", 20),
            Err(AgyDiff { row: 0, kind: "char" })
        );
    }

    #[test]
    fn agy_mode_hint_requires_the_shortcuts_footer() {
        let rule = "─".repeat(80);
        for hint in AGY_MODE_HINTS {
            for (footer, empty) in [("? for shortcuts", true), ("    plan · Gemini 4 Neon · high", false)] {
                let screen = format!("{rule}\n> {hint}\n{rule}\n{footer}");
                let draft = AgyDraft::read(&aaa_proto::ScreenText {
                    session: "s".into(),
                    cols: 80,
                    rows: 24,
                    lines: screen.lines().map(str::to_owned).collect(),
                    cursor_row: 0,
                    cursor_col: 0,
                    cursor_visible: None,
                    ansi: screen,
                })
                .unwrap();
                assert_eq!(draft.empty(), empty);
            }
        }
    }

    /// 실제 agy 1.6.4에서 뜬 화면(t-3455)이다. 편집기 위의 배너만 지어낸 글로 바꿨다. 색 있는 글로 읽는 판정과 화면 줄로 읽는
    /// 판정이 같아야 한다. 같은 자료로 aaa-agent의 쉼 판정도 본다.
    #[test]
    fn agy_tells_the_mode_hint_of_every_size_from_a_draft() {
        let screens: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/prompt_box/agy-screens.json")).unwrap();
        let mut wrong = Vec::new();
        for case in screens.as_array().unwrap() {
            let size = |key: &str| case[key].as_u64().unwrap() as u16;
            let mut vt = aaa_vt::Vt::new(size("rows"), size("cols"));
            vt.feed(case["ansi"].as_str().unwrap().trim_end_matches('\n').replace('\n', "\r\n").as_bytes());
            let screen = vt.text("s");
            let lines: Vec<String> = serde_json::from_value(case["lines"].clone()).unwrap();
            assert_eq!(screen.lines[..lines.len()], lines, "{}", case["name"]);
            let from_lines = match AgyDraft::read(&screen) {
                None => Draft::Unknown,
                Some(draft) if draft.empty() => Draft::Empty,
                Some(_) => Draft::Typed,
            };
            let want = match case["want"].as_str().unwrap() {
                "empty" => Draft::Empty,
                "typed" => Draft::Typed,
                "unknown" => Draft::Unknown,
                other => panic!("{other}"),
            };
            let got = (from_lines, check("agy", &screen.ansi));
            if got != (want, want) {
                wrong.push(format!("{}: want {want:?}, got {got:?}", case["name"]));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// 실제 agy 1.6.4의 44열 화면에서 읽은 행이다(본문 폭 41칸, t-3449). 40자 커밋 이름 뒤의 문장부호가 행을 꽉 채운다.
    #[test]
    fn agy_counts_spaces_that_overflow_a_full_row() {
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let full = format!("{sha}.");
        let compare = |rows: &[&str], text: &str| {
            let rows: Vec<String> = rows.iter().map(|row| (*row).to_owned()).collect();
            AgyDraft::compare(&rows, text, 44)
        };
        for (rows, text) in [
            (vec![sha, "뒤"], format!("{sha} 뒤")),
            (vec![sha, " 뒤"], format!("{sha}  뒤")),
            (vec![sha, "", "", "뒤"], format!("{sha}  \n\n뒤")),
            (vec![&full, "뒤"], format!("{full}\n뒤")),
            (vec![&full, " 뒤"], format!("{full} 뒤")),
            (vec![&full, "", "뒤"], format!("{full} \n뒤")),
            (vec![&full, "1   뒤"], format!("{full}1   뒤")),
            (vec!["가가가가가가가가가가가가가가가가가가가가", "뒤"], format!("{} 뒤", "가".repeat(20))),
            (vec!["", sha], format!("     {sha}")),
        ] {
            // 앞 줄이 있어야 줄 앞의 공백이 본문에 남는다
            let rows: Vec<&str> = std::iter::once("앞").chain(rows).collect();
            assert_eq!(compare(&rows, &format!("앞\n{text}")), Ok(()), "{text:?}");
        }
        let diff = |row, kind| Err(AgyDiff { row, kind });
        for (rows, text, want) in [
            // 넘친 공백의 수, 개행과 공백의 뒤바뀜, 빠진 글자는 같은 것으로 보지 않는다
            (vec![&full, "뒤"], format!("{full} 뒤"), diff(1, "space")),
            (vec![&full, "  뒤"], format!("{full} 뒤"), diff(1, "space")),
            (vec!["가", "", "뒤"], "가 \n뒤".into(), diff(1, "newline")),
            (vec!["가", "", "뒤"], "가\n  뒤".into(), diff(1, "newline")),
            (vec!["가 나", "다"], "가\n나\n다".into(), diff(0, "newline")),
            (vec!["가나"], "가·나".into(), diff(0, "char")),
            (vec!["a    b"], "a\tb".into(), diff(0, "space")),
            (vec!["가", "나"], "가\n나\n다".into(), diff(2, "missing")),
            (vec!["가", "나", ""], "가\n나".into(), diff(2, "extra")),
        ] {
            assert_eq!(compare(&rows, &text), want, "{text:?}");
        }
    }

    #[test]
    fn agy_distinguishes_paste_summaries_from_other_text() {
        let mut draft = AgyDraft { screen_start: 7, mode_hint: false, above: 0, below: 0, rows: Vec::new() };
        for (row, collapsed) in [
            ("[Pasted text #1 1261 chars]", true),
            ("first [Pasted text #2 +27 lines] last", true),
            ("[Pasted text #]로 시작하는 표지", false),
            ("예제 [Pasted text #1의 구조]를 기록", false),
        ] {
            draft.rows = vec![row.into()];
            assert_eq!(draft.collapsed(), collapsed, "{row}");
        }
        // 좁은 화면에서는 요약이 낱말 가운데서도 다음 행으로 넘어간다(44열 실측)
        for rows in [
            ["crates/aaa-host/src/harness/input.r[Paste", "d text #5 +8", "lines]"],
            ["커밋은 — —[Pasted text #11 +8", "lines]/harness/input.rs", "끝"],
        ] {
            draft.rows = rows.map(str::to_owned).into();
            assert!(draft.collapsed(), "{rows:?}");
        }
    }

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/tests/fixtures/prompt_box/{name}.ansi", env!("CARGO_MANIFEST_DIR")))
            .unwrap()
    }

    /// aaa 화면은 session host의 vt가 다시 그린 `ScreenText.ansi`다. 참고 fixture(herdr `agent read --format ansi`)를
    /// vt에 먹여 다시 그려도 같은 판정이 나와야 한다(aaa에서 더한 시험, plan §8.77).
    #[test]
    fn the_session_hosts_redrawn_screen_reads_the_same() {
        for kind in ["claude", "codex", "cursor", "gemini", "opencode", "pi"] {
            for (name, want) in [("empty", Draft::Empty), ("draft", Draft::Typed)] {
                let raw = fixture(&format!("{kind}-{name}"));
                let rows = raw.lines().count().max(1) as u16;
                let cols = raw.lines().map(|l| plain(l).chars().count()).max().unwrap_or(80).max(80) as u16;
                let mut vt = aaa_vt::Vt::new(rows, cols);
                vt.feed(raw.replace('\n', "\r\n").trim_end_matches(['\r', '\n']).as_bytes());
                let ansi = vt.text("s").ansi;
                assert_eq!(check(kind, &ansi), want, "{kind}-{name}\n{ansi}");
            }
        }
    }

    #[test]
    fn every_supported_kind_tells_an_empty_box_from_a_draft() {
        for kind in ["claude", "codex", "cursor", "gemini", "opencode", "pi"] {
            assert_eq!(check(kind, &fixture(&format!("{kind}-empty"))), Draft::Empty, "{kind} empty");
            assert_eq!(check(kind, &fixture(&format!("{kind}-draft"))), Draft::Typed, "{kind} draft");
        }
        assert_eq!(check("claude", &fixture("claude-empty-after-turn")), Draft::Empty);
        assert_eq!(check("opencode", &fixture("opencode-empty-session")), Draft::Empty);
    }

    #[test]
    fn the_top_border_may_carry_one_label() {
        // Captured from Claude Code 2.1.300 started with `--name hp-demo-t-0001`.
        assert_eq!(check("claude", &fixture("claude-named-session-draft")), Draft::Typed);
        assert_eq!(check("claude", &fixture("claude-named-session-empty")), Draft::Empty);
        let d = |n: usize| "─".repeat(n);
        let cases = [
            // Shapes Claude Code draws.
            ("no label", d(70), true),
            ("session name", format!("{} hp-demo-t-0001 ─", d(52)), true),
            ("session name reaching the pane's edge", format!("{} polish-release-notes", d(54)), true),
            ("agent name", format!("{} @reviewer ─", d(58)), true),
            ("label with spaces", format!("{} View teammates: `tmux -L claude-swarm a` ─", d(27)), true),
            ("fast-mode tag and session name", format!("{} fast mode  hp-demo-t-0001 ─", d(41)), true),
            ("effort and fast-mode tags", format!("{} ultracode  fast mode /fast ─", d(42)), true),
            ("history position, left-aligned", format!("─── History 3/12 {}", d(53)), true),
            ("dim label", format!("─── \u{1b}[2mHistory\u{1b}[22m {}", d(58)), true),
            ("coloured border", format!("\u{1b}[38;5;135m{} hp-demo-t-0001 ─\u{1b}[39m", d(52)), true),
            ("indented", format!("  {} hp-demo-t-0001 ─", d(50)), true),
            ("non-Latin label", format!("{} Архитектура трёхслойной системы ──", d(40)), true),
            // Lines that only resemble a border.
            ("two labels", format!("{} a {} b {}", d(10), d(10), d(10)), false),
            ("text before the dashes", format!("note {}", d(60)), false),
            ("prose between two dashes", "─ a note about the box ─".to_string(), false),
            ("fewer than ten dashes", "───── short ─".to_string(), false),
            ("other box-drawing characters", format!("╭{}╮", d(60)), false),
            // Claude Code truncates a label to the pane's width less three, which can leave no dashes before it.
            ("label filling a narrow pane", format!(" {} ─", "a-very-long-session-name-that-fills-it"), false),
        ];
        for (name, top, want) in cases {
            assert_eq!(is_labelled_rule(&parse(&top).remove(0)), want, "{name}: {top}");
            let (empty, typed) = if want { (Draft::Empty, Draft::Typed) } else { (Draft::Unknown, Draft::Unknown) };
            assert_eq!(check("claude", &format!("{top}\n❯ \n{}\n", d(70))), empty, "{name}, empty box");
            assert_eq!(check("claude", &format!("{top}\n❯ hello\n{}\n", d(70))), typed, "{name}, typed box");
        }
    }

    #[test]
    fn a_labelled_box_is_read_like_a_plain_one() {
        let plain = "─".repeat(40);
        for top in [
            format!("{} Архитектура трёхслойной системы ──", "─".repeat(60)),
            format!("── Session name {}", "─".repeat(30)),
        ] {
            // Claude Code draws a no-break space after `❯`.
            assert_eq!(check("claude", &format!("{top}\n❯\u{a0}\n{plain}\n")), Draft::Empty, "{top}");
            assert_eq!(
                check("claude", &format!("{top}\n❯\u{a0}\u{1b}[7m \u{1b}[0m\n{plain}\n")),
                Draft::Empty,
                "{top}"
            );
            assert_eq!(
                check("claude", &format!("{top}\n❯ \u{1b}[2mTry \"fix lint\"\u{1b}[0m\n{plain}\n")),
                Draft::Empty,
                "{top}"
            );
            assert_eq!(
                check("claude", &format!("{top}\n❯\u{a0}привет, проверь тесты\n{plain}\n")),
                Draft::Typed,
                "{top}"
            );
            assert_eq!(check("claude", &format!("{top}\n❯\u{a0}\n  вторая строка\n{plain}\n")), Draft::Typed, "{top}");
            // A transcript `❯` above the box is still not the box.
            assert_eq!(
                check("claude", &format!("❯ an earlier prompt\n\n{top}\n❯\u{a0}\n{plain}\n")),
                Draft::Empty,
                "{top}"
            );
            assert_eq!(check("claude", &format!("❯ an earlier prompt\n{top}\n")), Draft::Unknown, "{top}");
        }
    }

    #[test]
    fn only_the_top_border_may_carry_a_label() {
        let d = |n: usize| "─".repeat(n);
        let labelled = format!("{} hp-demo-t-0001 ─", d(52));
        // A labelled line does not close the box: it runs on to the plain rule.
        let open = format!("{labelled}\n❯ \n{labelled}\n");
        assert_eq!(check("claude", &open), Draft::Unknown);
        let runs_on = format!("{labelled}\n❯ \n{labelled}\n{}\n", d(70));
        assert_eq!(check("claude", &runs_on), Draft::Typed);
        // Pi's editor sits between two plain rules; a labelled line is not one of them.
        let pi = format!("{}\n{labelled}\n{}\n", d(70), d(70));
        assert_eq!(check("pi", &pi), Draft::Typed);
    }

    #[test]
    fn a_screen_without_the_box_or_an_unknown_kind_is_unknown() {
        assert_eq!(check("copilot", &fixture("claude-empty")), Draft::Unknown);
        assert_eq!(check("claude", "some output\nno box here\n"), Draft::Unknown);
        assert_eq!(check("codex", &fixture("claude-empty")), Draft::Unknown);
    }

    #[test]
    fn menus_and_multi_line_drafts_count_as_typed() {
        // Codex's trust menu uses the same `›` for its selection.
        let menu =
            "  Do you trust the contents of this directory?\n\u{1b}[1m›\u{1b}[0m 1. Yes, continue\n  2. No, quit\n";
        assert_eq!(check("codex", menu), Draft::Typed);
        let rule = "─".repeat(40);
        let multi = format!("{rule}\n❯ \n  second line typed\n{rule}\n");
        assert_eq!(check("claude", &multi), Draft::Typed);
        let placeholder = format!("{rule}\n❯ \u{1b}[2mTry \"fix lint\"\u{1b}[0m\n{rule}\n");
        assert_eq!(check("claude", &placeholder), Draft::Empty);
        // A transcript line with `❯` that is not under a rule is not the box.
        let transcript = format!("❯ an earlier prompt\n\n{rule}\n❯ \n{rule}\n");
        assert_eq!(check("claude", &transcript), Draft::Empty);
    }

    /// Claude Code 2.1.326이 턴 끝에 그리는 다음 입력 예측(t-1940 운영 화면의 꼴: 회색 줄 사이 `❯`, NBSP, SGR 2 글). 글은 지어냈다.
    fn claude_suggestion(box_line: &str) -> String {
        let rule = format!("\u{1b}[38;2;136;136;136m{}\u{1b}[m", "─".repeat(60));
        format!(
            "\u{1b}[38;2;153;153;153m✻\u{1b}[m Baked for 1m 2s\u{1b}[m\n\u{1b}[m\n{rule}\n{box_line}\n{rule}\n  \u{1b}[38;2;153;153;153mstatus\u{1b}[m\n"
        )
    }

    #[test]
    fn a_predicted_next_prompt_is_an_empty_box_and_is_marked_in_plain_text() {
        let screen = claude_suggestion("❯\u{a0}\u{1b}[2m바뀐 것을 올려\u{1b}[m");
        assert_eq!(check("claude", &screen), Draft::Empty);
        assert_eq!(box_text("claude", &screen).as_deref(), Some(""));
        let text = "✻ Baked for 1m 2s\n\n────\n❯\u{a0}바뀐 것을 올려\n────\n  status\n";
        let marked = mark_dim_box("claude", text, &screen);
        assert_eq!(marked.lines().nth(3), Some("❯ [흐린 글·입력 아님] 바뀐 것을 올려"), "{marked}");
        assert_eq!(marked.lines().count(), text.lines().count());
        // 친 글은 표지가 없다
        let typed = claude_suggestion("❯\u{a0}바뀐 것을 올려");
        assert_eq!(check("claude", &typed), Draft::Typed);
        assert_eq!(mark_dim_box("claude", text, &typed), text);
        // 두 글의 그 줄이 맞지 않으면(다른 때 읽음) 고치지 않는다
        let other = text.replace("올려", "내려");
        assert_eq!(mark_dim_box("claude", &other, &screen), other);
        // 빈 입력창, 입력창이 없는 화면, 모르는 harness도 그대로다
        let empty = claude_suggestion("❯\u{a0}");
        assert_eq!(mark_dim_box("claude", text, &empty), text);
        assert_eq!(mark_dim_box("claude", "no box\n", "no box\n"), "no box\n");
        assert_eq!(mark_dim_box("gemini", text, &screen), text);
        // Codex의 흐린 placeholder도 같다
        let codex = "\u{1b}[1m›\u{1b}[0m \u{1b}[2mAsk Codex to do anything\u{1b}[0m\n";
        assert_eq!(
            mark_dim_box("codex", "› Ask Codex to do anything\n", codex),
            "› [흐린 글·입력 아님] Ask Codex to do anything\n"
        );
    }

    #[test]
    fn a_real_character_under_a_cursor_is_typed() {
        // One typed character with the harness cursor on it is text, while a
        // cursor on a dim placeholder is not.
        let rule = "─".repeat(40);
        assert_eq!(check("pi", &format!("{rule}\n\u{1b}[7mx\u{1b}[0m   \n{rule}\n")), Draft::Typed);
        assert_eq!(
            check("cursor", "  \u{1b}[2m→ \u{1b}[0m\u{1b}[7mP\u{1b}[0m\u{1b}[2mlan, search\u{1b}[0m\n"),
            Draft::Empty
        );
    }
}
