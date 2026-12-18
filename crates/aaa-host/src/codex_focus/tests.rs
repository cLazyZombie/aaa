//! 화면은 Codex 0.179 시험 snapshot(`single_side_chat`·`hide_and_reopen_side_conversation`·`keyboard_pane_widths`)의
//! 배치를 손으로 옮겨 aaa-vt에 그린 것이다. snapshot에는 색·커서가 없어 분할선은 Codex처럼 흐리게, 커서는 시험마다 놓는다.

use super::*;

const SPLIT_COLS: u16 = 100;
const DIVIDER: u16 = 63;
const ROWS: u16 = 18;

/// `(줄, 칸, 글)`을 그리고 커서를 놓는다(없으면 숨긴다). aaa-vt가 만든 `ScreenText`라 빈 칸을 줄여 쓴 `ansi`다.
fn draw(
    cols: u16,
    items: &[(u16, u16, &str)],
    divider: Option<u16>,
    cursor: Option<(u16, u16)>,
) -> aaa_proto::ScreenText {
    let mut vt = aaa_vt::Vt::new(ROWS, cols);
    let mut bytes = String::from("\x1b[2J");
    if let Some(col) = divider {
        for row in 0..ROWS {
            bytes.push_str(&format!("\x1b[{};{}H\x1b[2m│\x1b[m", row + 1, col + 1));
        }
    }
    for (row, col, text) in items {
        bytes.push_str(&format!("\x1b[{};{}H{text}", row + 1, col + 1));
    }
    match cursor {
        Some((row, col)) => bytes.push_str(&format!("\x1b[{};{}H\x1b[?25h", row + 1, col + 1)),
        None => bytes.push_str("\x1b[?25l"),
    }
    vt.feed(bytes.as_bytes());
    vt.text("s")
}

fn split(left: &[(u16, &str)], right: &[(u16, &str)], cursor: Option<(u16, u16)>) -> aaa_proto::ScreenText {
    let mut items: Vec<(u16, u16, &str)> = left.iter().map(|(r, t)| (*r, 0, *t)).collect();
    items.extend(right.iter().map(|(r, t)| (*r, DIVIDER + 1, *t)));
    draw(SPLIT_COLS, &items, Some(DIVIDER), cursor)
}

const LEFT: &[(u16, &str)] = &[
    (0, "parent-24"),
    (2, "parent-25"),
    (4, "parent-26"),
    (14, "› parent draft"),
    (16, "  GPT-6.3-Astra default · Main [default]"),
];
const RIGHT: &[(u16, &str)] = &[
    (0, " Side chat  ×                 +  ›"),
    (2, "child-25"),
    (14, "› child draft"),
    (16, "  GPT-6.3-Astra default"),
];

#[test]
fn side_open_follows_the_visible_cursor() {
    // 본 작업 입력칸 끝(14칸)에 커서: 본 작업이 받는다
    assert_eq!(focus(&split(LEFT, RIGHT, Some((14, 14)))), Focus::Main);
    // 사이드 입력칸 끝: 12-18 사고처럼 글이 사이드로 간다
    assert_eq!(focus(&split(LEFT, RIGHT, Some((14, DIVIDER + 14)))), Focus::Side);
    // 사이드바 목록·문서는 커서를 숨긴다. 남은 자리는 근거가 아니다
    assert_eq!(focus(&split(LEFT, RIGHT, None)), Focus::Unclear);
    // 옛 agent는 커서가 보이는지 알리지 않는다
    let mut old = split(LEFT, RIGHT, Some((14, 14)));
    old.cursor_visible = None;
    assert_eq!(focus(&old), Focus::Unclear);
    // 본 작업 칸이어도 입력 줄 위(대화)면 입력칸이 아니다
    assert_eq!(focus(&split(LEFT, RIGHT, Some((2, 5)))), Focus::Unclear);
    // 분할선 위
    assert_eq!(focus(&split(LEFT, RIGHT, Some((14, DIVIDER)))), Focus::Unclear);
}

#[test]
fn the_chooser_tab_strip_without_tabs_is_still_the_sidebar() {
    let chooser = [(0, "                            +  ›"), (4, " › + New side chat")];
    assert_eq!(focus(&split(LEFT, &chooser, Some((4, DIVIDER + 3)))), Focus::Side);
    assert_eq!(focus(&split(LEFT, &chooser, Some((14, 14)))), Focus::Main);
}

#[test]
fn wide_letters_do_not_move_the_divider() {
    // 한글은 두 칸이다. 글자 번호로 세면 이 줄들의 `│`가 다른 자리에 있다.
    let left = [(0, "한국어 대화 기록"), (2, "작업 진행 중 ··· 확인"), (14, "› "), (16, "  GPT · 메인")];
    let screen = split(&left, RIGHT, Some((14, 2)));
    let line = &screen.lines[0];
    assert_ne!(line.chars().position(|c| c == '│'), Some(usize::from(DIVIDER)));
    assert_eq!(focus(&screen), Focus::Main);
    assert_eq!(focus(&split(&left, RIGHT, Some((14, DIVIDER + 3)))), Focus::Side);
}

#[test]
fn unknown_splits_are_unclear() {
    // 오른쪽 맨 위가 탭 줄이 아니다(Command Center 오른쪽의 본 작업 등)
    let right = [(0, "parent-24"), (14, "› parent draft")];
    assert_eq!(focus(&split(&[(14, "  task list")], &right, Some((14, DIVIDER + 14)))), Focus::Unclear);
    assert_eq!(main_pane_end(&aaa_vt::screen_grid(&split(&[], &right, None).ansi)), None);
    // 분할선이 둘
    let mut items = vec![(0, 0, "a"), (0, 31, "b"), (0, DIVIDER + 1, " Side chat ×   +  ›"), (14, 0, "› x")];
    items.push((14, DIVIDER + 1, "› y"));
    let mut vt = aaa_vt::Vt::new(ROWS, SPLIT_COLS);
    let mut bytes = String::new();
    for row in 0..ROWS {
        bytes.push_str(&format!("\x1b[{};31H│\x1b[{};{}H│", row + 1, row + 1, DIVIDER + 1));
    }
    for (row, col, text) in items {
        bytes.push_str(&format!("\x1b[{};{}H{text}", row + 1, col + 1));
    }
    bytes.push_str("\x1b[15;4H");
    vt.feed(bytes.as_bytes());
    assert_eq!(focus(&vt.text("s")), Focus::Unclear);
}

#[test]
fn narrow_side_uses_the_whole_screen_and_is_held() {
    // 99칸: 분할선 없이 사이드가 화면을 쓴다(hide_and_reopen_side_conversation 「99 columns, reopened」)
    let side = [
        (0, " Side chat            ×                                                                      +  ›"),
        (2, "child-25"),
        (13, "› child draft"),
        (15, "  GPT-6.3-Astra default · Agent"),
        (16, "  Side from main thread · ⌃/ to switch · ⌃c to close"),
    ];
    let with = |rows: &[(u16, &str)]| {
        let items: Vec<_> = rows.iter().map(|(r, t)| (*r, 0, *t)).collect();
        draw(99, &items, None, Some((13, 13)))
    };
    assert_eq!(focus(&with(&side)), Focus::Side);
    // 탭 줄이 화면 밖으로 밀렸어도 입력칸 아래 안내로 안다(키 이름은 설정마다 다르다)
    let mut no_tabs = side[1..].to_vec();
    no_tabs[3].1 = "  tab to queue message · esc to interrupt · Side from main thread · ctrl+/ to switch";
    assert_eq!(focus(&with(&no_tabs)), Focus::Side);
    // 빈 사이드 입력칸의 안내 글
    assert_eq!(focus(&with(&[(13, "› Ask a follow-up question"), (15, "  GPT")])), Focus::Side);
}

#[test]
fn narrow_and_plain_screens_still_send() {
    // 99칸 본 작업: 사이드는 숨고 오른쪽 위에 다시 열기 표지만 있다
    let hidden = [
        (0, "                                                                                                 ‹"),
        (1, "parent-24"),
        (13, "› parent draft"),
        (15, "  GPT-6.3-Astra default · Main [default]"),
        (16, "  New activity · esc latest"),
    ];
    let items: Vec<_> = hidden.iter().map(|(r, t)| (*r, 0, *t)).collect();
    assert_eq!(focus(&draw(99, &items, None, Some((13, 14)))), Focus::Main);
    // 사이드를 연 적 없는 넓은 화면, 커서를 숨겨도 그대로다
    let plain = [(3, "• 작업 중"), (14, "› Ask Codex to do anything"), (16, "  ? for shortcuts · ctrl+/ for side")];
    let items: Vec<_> = plain.iter().map(|(r, t)| (*r, 0, *t)).collect();
    assert_eq!(focus(&draw(SPLIT_COLS, &items, None, None)), Focus::Main);
    // 대화 속 표의 세로줄과 사이드 안내 글은 입력칸까지 내려오지 않는다
    let mut table: Vec<(u16, u16, &str)> = (1..12).map(|r| (r, 0, "│ 칸 │ 값       │")).collect();
    table.push((0, 0, " 탭 줄 예: Side chat ×  +  ›는 대화 글이다"));
    table.push((12, 0, "Side from main thread · ⌃/ to switch 는 대화 글이다"));
    table.push((14, 0, "› "));
    table.push((16, 0, "  gpt default"));
    let screen = draw(SPLIT_COLS, &table, None, Some((14, 2)));
    assert!(splits(&aaa_vt::screen_grid(&screen.ansi)).is_empty());
    assert_eq!(focus(&screen), Focus::Main);
}

#[test]
fn the_main_draft_check_reads_only_the_main_pane() {
    // 12-18 18:25:52: 본 작업 입력칸은 비었고 오른쪽 사이드 입력칸에 coordinator 글이 남았다
    let left = [(0, "• Working (3m 12s · esc to interrupt)"), (14, "› "), (16, "  gpt default · Main [default]")];
    let right = [(0, " Side chat  ×      +  ›"), (14, "› coordinator: 착지 창을 연다"), (16, "  gpt default")];
    let screen = split(&left, &right, Some((14, 2)));
    assert_eq!(crate::prompt_box::check("codex", &screen.ansi), crate::prompt_box::Draft::Empty);
    assert_eq!(focus(&screen), Focus::Main);
    let left = [(14, "› 사람이 쓰던 글"), (16, "  gpt default")];
    let typed = split(&left, &right, Some((14, 10)));
    assert_eq!(crate::prompt_box::box_text("codex", &typed.ansi).as_deref(), Some("사람이 쓰던 글"));
    // 사이드 칸이 없으면 예전처럼 줄 전체를 읽는다
    assert_eq!(crate::prompt_box::check("codex", "› 사람이 쓰던 글\n"), crate::prompt_box::Draft::Typed);
}
