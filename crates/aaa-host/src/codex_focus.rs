//! Codex 화면에서 본 작업 입력칸에 초점이 있는지 가린다(t-3140).
//!
//! Codex 0.179(`codex-rs/tui/src/app/side_pane.rs`·`sidebar.rs`)는 사이드 대화(⌃/)를 화면 폭 100칸 이상이면 본 작업
//! 오른쪽 칸에, 좁거나 확대하면 화면 전체에 그린다. 오른쪽 칸 맨 위 줄은 탭 줄(`Side chat ×  …  +  ›`)이고, 두 칸 사이
//! 한 칸에는 모든 줄에 `│`를 그린다. 초점이 있는 입력칸만 터미널 커서를 갖고(다른 칸은 커서를 잡지 않고 그린다), 사이드바의
//! 목록·문서는 커서를 숨긴다. 사이드 대화에 초점이 있으면 친 글과 Enter가 사이드 입력칸으로 간다(12-18 t-3118).

use aaa_vt::GridCell;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Focus {
    /// 사이드 칸이 없거나, 있어도 본 작업 입력칸이 커서를 가졌다
    Main,
    /// 사이드 대화(또는 사이드바 목록)에 초점이 있다
    Side,
    /// 사이드 칸이 보이는데 어느 칸에 초점이 있는지 가리지 못했다
    Unclear,
}

impl Focus {
    /// 메시지 보낸 쪽에 알릴 까닭. 본 작업이면 없다.
    pub(crate) fn refusal(self) -> Option<&'static str> {
        match self {
            Focus::Main => None,
            Focus::Side => Some("사이드 대화에 초점이 있다"),
            Focus::Unclear => Some("사이드 대화가 열려 본 작업 입력칸의 초점을 확인하지 못했다"),
        }
    }
}

/// 두 칸 사이의 세로 분할선
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Split {
    /// 분할선의 칸 번호
    pub(crate) col: usize,
    /// 분할선이 시작하는 줄(그 오른쪽이 사이드 칸의 탭 줄이다)
    pub(crate) top: usize,
}

/// 분할선은 맨 아래 줄(입력칸 아래 상태 줄)까지 이어진 이만큼 이상의 세로 `│`다. 대화 속 표의 세로줄은 입력칸까지 내려오지 않는다.
const MIN_SPLIT_ROWS: usize = 5;

pub(crate) fn focus(screen: &aaa_proto::ScreenText) -> Focus {
    let grid = aaa_vt::screen_grid(&screen.ansi);
    let splits = splits(&grid);
    let Some(split) = splits.first().copied() else {
        return if full_screen_side(&grid) { Focus::Side } else { Focus::Main };
    };
    // 알아보는 나눔은 「본 작업 | 사이드바」 하나뿐이다. 그 밖(Command Center 등)은 어느 칸이 본 작업인지 모른다.
    if splits.len() != 1 || !tab_strip(&grid[split.top][split.col + 1..]) {
        return Focus::Unclear;
    }
    // 숨긴 커서의 자리는 마지막으로 그린 칸이다. 옛 agent는 보이는지 알리지 않는다.
    if screen.cursor_visible != Some(true) {
        return Focus::Unclear;
    }
    let (row, col) = (usize::from(screen.cursor_row), usize::from(screen.cursor_col));
    if col > split.col {
        return Focus::Side;
    }
    if col == split.col || row < split.top {
        return Focus::Unclear;
    }
    // 커서가 본 작업 칸의 마지막 입력 줄(`›`)이거나 그 아래(여러 줄 글)에 있어야 한다.
    match last_prompt(&grid, split.top, Some(split.col)) {
        Some(prompt) if row >= prompt => Focus::Main,
        _ => Focus::Unclear,
    }
}

/// 본 작업 칸의 오른쪽 끝(분할선 칸). 사이드 칸이 없으면 없다. 본 작업 입력칸만 읽을 때 쓴다.
pub(crate) fn main_pane_end(grid: &[Vec<GridCell>]) -> Option<usize> {
    match splits(grid)[..] {
        [split] if tab_strip(&grid[split.top][split.col + 1..]) => Some(split.col),
        _ => None,
    }
}

pub(crate) fn splits(grid: &[Vec<GridCell>]) -> Vec<Split> {
    let Some(last) = grid.len().checked_sub(1) else { return Vec::new() };
    let cols = grid[last].len();
    (1..cols.saturating_sub(1))
        .filter_map(|col| {
            let top = (0..=last).rev().take_while(|&r| grid[r][col].text == "│").last()?;
            (last - top + 1 >= MIN_SPLIT_ROWS).then_some(Split { col, top })
        })
        .collect()
}

/// 좁은 화면·확대: 사이드 대화가 분할선 없이 화면 전체를 쓴다. 맨 위 탭 줄, 입력칸 아래 「Side from … to switch」,
/// 빈 사이드 입력칸의 안내 글 가운데 하나로 안다. 대화 본문에 같은 글이 있어도 입력칸 아래·맨 위 줄만 본다.
fn full_screen_side(grid: &[Vec<GridCell>]) -> bool {
    if grid.first().is_some_and(|row| tab_strip(row)) {
        return true;
    }
    let Some(prompt) = last_prompt(grid, 0, None) else { return false };
    let composer = text(&grid[prompt]);
    if composer.trim_start().trim_start_matches('›').trim_start().starts_with("Ask a follow-up question") {
        return true;
    }
    grid[prompt + 1..].iter().any(|row| {
        let t = text(row);
        t.contains("Side from ") && t.contains(" to switch")
    })
}

/// 사이드 칸 탭 줄: 오른쪽 끝이 「새 탭 `+`」과 「넘김 `›`」이다(`app/sidebar_tab_strip.rs`).
fn tab_strip(row: &[GridCell]) -> bool {
    text(row).trim_end().strip_suffix('›').map(str::trim_end).is_some_and(|t| t.ends_with('+'))
}

/// `top`줄부터 아래에서 마지막 입력 줄(`›`로 시작). `end`가 있으면 그 칸 앞까지만 본다.
fn last_prompt(grid: &[Vec<GridCell>], top: usize, end: Option<usize>) -> Option<usize> {
    (top..grid.len()).rev().find(|&r| {
        let row = &grid[r];
        text(&row[..end.unwrap_or(row.len()).min(row.len())]).trim_start().starts_with('›')
    })
}

/// 칸들의 글. 빈 칸은 공백, 넓은 글자의 뒤 칸은 뺀다.
pub(crate) fn text(row: &[GridCell]) -> String {
    row.iter().filter(|c| !c.wide_tail).map(|c| if c.text.is_empty() { " " } else { c.text.as_str() }).collect()
}

#[cfg(test)]
mod tests;
