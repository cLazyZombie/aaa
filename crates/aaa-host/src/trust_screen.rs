//! herdr-projects 0.2.35(`1f05c00`) `src/trust_screen.rs`를 옮겼다(MIT, Copyright (c) 2026 Elias Stravik).
//! 바꾼 것: 이 머리말, 화면을 herdr에서 읽던 `showing`을 뺀 것(aaa host가 agent에서 `ScreenText.ansi`를 받아 `detect`에
//! 넘긴다), 거절 문구 `refusal`을 aaa 명령 이름의 한국어로 옮긴 것(plan §8.77).
//!
//! Is an agent's pane showing a trust screen: a "trust this folder?" dialog,
//! a restricted-folder chooser, or a hooks or settings review? Such an answer
//! is saved by the harness for every later session in that folder, so text is
//! never typed into one: a brief or prompt ending in Enter would pick the
//! preselected "trust" option. Herdr does not always report these screens as
//! `blocked` (a new harness screen may read as `idle`), so the screen itself
//! is read right before any prompt is sent.

use std::sync::Arc;
use std::time::Duration;

use aaa_proto::{AgentActivity, AgentRequest, AgentResponse, B64, Role, ScreenText, ThreadKind, ThreadStatus};
use tokio::time::Instant;

use crate::orch::ThreadRec;
use crate::prompt_box::{self, Draft};
use crate::{AgentConn, Host};

pub(crate) const AGY_WORKSPACE_QUESTION: &str = "Do you trust the contents of this project?";
const AGY_WORKSPACE_DESCRIPTION: &str = "Antigravity CLI requires permission to read, edit, and execute files here.";
const AGY_WORKSPACE_FOOTER: &str = "↑/↓ Navigate · enter Confirm";
const AGY_STARTUP_WINDOW: Duration = Duration::from_secs(30);

/// Lines that only a trust screen draws, from the harnesses' own strings.
const PHRASES: &[&str] = &[
    // Claude Code
    "Quick safety check: Is this a project you created or one you trust",
    "Do you trust the files in this folder?",
    "Yes, I trust this folder",
    "Yes, I trust these settings",
    // Codex
    "Trust this folder?",
    "Do you trust the contents of this directory?",
    "Hooks need review",
    "Trust all and continue",
    "Your trust decision will be saved",
    // Gemini CLI and Qwen Code
    "Do you trust this folder?",
    // Antigravity CLI
    AGY_WORKSPACE_QUESTION,
    // Cursor
    "Workspace Trust Required",
    // Copilot CLI
    "Confirm folder trust",
];

/// The trust-screen line on `screen` (`agent read --format ansi`), or `None`.
/// A screen whose input box is visible and empty is the agent's prompt, and a
/// phrase on it is only transcript text (an agent quoting a dialog); menus,
/// dialogs and unknown layouts have no empty box.
pub fn detect(kind: &str, screen: &str) -> Option<&'static str> {
    if prompt_box::check(kind, screen) == Draft::Empty {
        return None;
    }
    let plain = plain_text(screen);
    PHRASES.iter().copied().find(|phrase| plain.contains(phrase))
}

/// The screen's text with escape sequences dropped and runs of spaces joined,
/// so a phrase drawn with styled or padded words still matches.
fn plain_text(screen: &str) -> String {
    let mut out = String::new();
    let mut chars = screen.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if ('\u{40}'..='\u{7e}').contains(&c) {
                        break;
                    }
                }
            } else {
                chars.next();
            }
            continue;
        }
        if ch == '\n' {
            out.push('\n');
        } else if ch.is_whitespace() || ch.is_control() {
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Who answers trust screens in thread panes (`trust_screens`).
pub const COORDINATOR: &str = "coordinator";
pub const USER: &str = "user";

/// 이 모양의 선택 창에서만 경로와 선택된 항목을 읽는다. 화면에서 접힌 경로는 맞추어 보지 않는다.
fn agy_workspace(screen: &ScreenText) -> Option<(&str, bool)> {
    let mut bottom = screen.lines.iter().enumerate().rev().filter_map(|(row, line)| {
        let line = line.trim_start();
        (!line.is_empty()).then_some((row, line))
    });
    let (row, mut footer) = bottom.next()?;
    if footer != AGY_WORKSPACE_FOOTER
        && screen.lines[row].starts_with("  ")
        && footer.rsplit_once(" · ").is_some_and(|(model, effort)| {
            !model.is_empty() && matches!(effort, "low" | "medium" | "high" | "xhigh" | "max")
        })
    {
        // agy 1.5.25는 신뢰 창 단축키 바로 아래에 모델과 effort를 오른쪽에 그린다.
        let (footer_row, text) = bottom.next()?;
        if footer_row + 1 != row {
            return None;
        }
        footer = text;
    }
    let [(_, no), (_, yes), (_, mut title)] = [bottom.next()?, bottom.next()?, bottom.next()?];
    if title == AGY_WORKSPACE_DESCRIPTION {
        title = bottom.next()?.1;
    }
    if footer != AGY_WORKSPACE_FOOTER || title != AGY_WORKSPACE_QUESTION {
        return None;
    }
    let yes_selected = match (yes, no) {
        ("> Yes, I trust this folder", "No, exit") => true,
        ("Yes, I trust this folder", "> No, exit") => false,
        _ => return None,
    };
    let (row, path) = bottom.next()?;
    // lines는 줄 끝 공백을 뺀다. 실제 폴더 이름 끝의 공백도 사라지므로 ANSI 행과 함께 확인한다.
    if prompt_box::plain(&screen.ansi).lines().nth(row)?.trim_start() != path {
        return None;
    }
    let path = if let Some(path) = path.strip_prefix("Accessing workspace: ") {
        path
    } else if bottom.next()?.1 == "Accessing workspace:" {
        path
    } else {
        return None;
    };
    Some((path, yes_selected))
}

fn managed_agy(rec: &ThreadRec) -> bool {
    rec.launch_sent
        && rec.role == Role::Worker
        && matches!(rec.kind, ThreadKind::Worktree | ThreadKind::Dir)
        && rec.launch.as_ref().is_some_and(|launch| launch.harness == "agy")
}

impl Host {
    fn can_auto_agy_trust(&self, rec: &ThreadRec) -> bool {
        managed_agy(rec)
            && self.trust_screens(&rec.project) == COORDINATOR
            && self.machine_feature(&rec.machine_id, aaa_proto::SCREEN_INPUT_FEATURE)
    }

    /// brief와 감지 사건이 같은 agy 신뢰 창을 따로 열지 않도록 한다.
    pub(crate) fn agy_trust_by_detector(&self, rec: &ThreadRec, screen: &ScreenText) -> bool {
        self.can_auto_agy_trust(rec) && agy_workspace(screen).is_some()
    }

    async fn agy_workspace_matches(&self, rec: &ThreadRec, pane: &str, path: &str) -> bool {
        let Some(cwd) = &rec.cwd else { return false };
        if path == cwd {
            return true;
        }
        // /tmp 같은 실행 경로 별칭은 실행 머신에서만 해석한다. 화면에서 읽은 경로는 바꾸지 않는다.
        if !self.machine_feature(&rec.machine_id, aaa_proto::SCREEN_INPUT_FEATURE) {
            return false;
        }
        let Ok(conn) = self.live_conn(&rec.machine_id) else { return false };
        matches!(
            conn.request(AgentRequest::Cwd { session: pane.into(), spawned_from: Some(cwd.clone()) }).await,
            Ok(AgentResponse::Cwd { cwd: Some(actual) }) if path == actual
        )
    }

    /// 첫 감지가 spawn 응답보다 먼저 와도 기동 중인 thread의 정책으로 판정한다.
    pub(crate) fn route_agy_trust_question(self: &Arc<Self>, mid: &str, pane: &str, kind: &str, text: &str) -> bool {
        if kind != "trust" || text != AGY_WORKSPACE_QUESTION {
            return false;
        }
        let rec = self.thread_of_pane(pane).or_else(|| {
            let name = {
                let inner = self.inner.lock().unwrap();
                let p = inner.panes.get(pane)?;
                (p.machine_id == mid && p.info.role == Some(Role::Worker) && p.info.harness.as_deref() == Some("agy"))
                    .then(|| p.info.name.clone())?
            };
            let (project, thread) = aaa_proto::account_run_parts(&name)?;
            self.load(project, thread).ok().filter(|rec| rec.status == ThreadStatus::Starting)
        });
        let Some(rec) = rec.filter(|rec| self.can_auto_agy_trust(rec)) else {
            return false;
        };
        let (host, mid, pane) = (self.clone(), mid.to_string(), pane.to_string());
        tokio::spawn(async move {
            let screen = host.screen(&mid, &pane).await;
            if let Some(screen) = &screen {
                if detect("agy", &screen.ansi).is_none() {
                    return;
                }
                if let Some((path, _)) = agy_workspace(screen)
                    && host.agy_workspace_matches(&rec, &pane, path).await
                    && host.trust_screens(&rec.project) == COORDINATOR
                {
                    return;
                }
            }
            if !host.pane_agent(&pane).is_some_and(|a| {
                a.activity == AgentActivity::Question && a.message.as_deref() == Some(AGY_WORKSPACE_QUESTION)
            }) {
                return;
            }
            let q = host.ask(&pane, "trust", AGY_WORKSPACE_QUESTION.into());
            if q.menu.is_none() {
                host.read_menu(q.id, pane);
            }
        });
        true
    }

    /// 새로 띄운 pane 하나에서만 작업 폴더의 신뢰 창을 찾는다.
    pub(crate) fn start_agy_trust(self: &Arc<Self>, rec: &ThreadRec, pane: &str) {
        if !self.can_auto_agy_trust(rec) {
            return;
        }
        let (Ok(conn), Ok(events)) = (self.live_conn(&rec.machine_id), self.pane_events(pane)) else { return };
        let stamp = conn.input_stamp(pane);
        let (host, rec, pane) = (self.clone(), rec.clone(), pane.to_string());
        tokio::spawn(async move {
            let deadline = Instant::now() + AGY_STARTUP_WINDOW;
            let mut events = Some(events);
            while Instant::now() < deadline && conn.input_stamp_current(&pane, &stamp) {
                if let Ok(AgentResponse::Screen(screen)) =
                    conn.request(AgentRequest::Screen { session: pane.clone() }).await
                {
                    if prompt_box::check("agy", &screen.ansi) != Draft::Unknown
                        || host
                            .pane_agent(&pane)
                            .is_some_and(|a| matches!(a.activity, AgentActivity::Working | AgentActivity::Exited))
                    {
                        break;
                    }
                    if let Some((path, selected)) = agy_workspace(&screen) {
                        if selected && host.agy_workspace_matches(&rec, &pane, path).await {
                            host.confirm_agy_trust(&rec, &pane, &conn, screen, &stamp).await;
                        }
                        break;
                    }
                }
                crate::text::pane_change(&mut events, deadline.min(Instant::now() + Duration::from_millis(250))).await;
            }
        });
    }

    async fn confirm_agy_trust(&self, rec: &ThreadRec, pane: &str, conn: &AgentConn, screen: ScreenText, stamp: &str) {
        let watch = conn.watch_input(pane, true);
        let current = self.load(&rec.project, &rec.id).is_ok_and(|r| {
            managed_agy(&r)
                && r.status == ThreadStatus::Open
                && r.pane.as_deref() == Some(pane)
                && r.machine_id == rec.machine_id
                && r.cwd == rec.cwd
        });
        if !current || !conn.input_stamp_current(pane, stamp) || self.trust_screens(&rec.project) != COORDINATOR {
            return;
        }
        let input = AgentRequest::ScreenInput { session: pane.into(), ansi: screen.ansi, data: B64(vec![b'\r']) };
        match conn.request_watched(input, crate::agent_conn::REQUEST_TIMEOUT, Some(&watch), true).await {
            Ok(Some(AgentResponse::Done)) => {
                self.db.audit("host", "agy_workspace_trusted", &format!("{}/{} pane={pane}", rec.project, rec.id));
                self.flow(rec, "agy_workspace_trusted", None, "agy 작업 폴더 신뢰 창에 자동으로 Yes를 보냈다");
            }
            Err(e) => tracing::info!(thread = %rec.id, code = ?e.code, "agy 신뢰 키 전송을 확인하지 못했다"),
            _ => {}
        }
    }
}

/// 신뢰 창에 글·키를 보내려 할 때의 거절 문구
pub fn refusal(project: &str, id: &str, pane: &str, phrase: &str, by_user: bool) -> String {
    let who = if by_user {
        "trust_screens = user: 사용자만 그 pane에서 답한다. 채팅으로 사용자에게 알린다".to_string()
    } else {
        format!("먼저 답한다(`aaa thread read {project} {id}`로 보고 `aaa thread keys {project} {id}`로 답한다)")
    };
    format!(
        "trust_screen: {id}의 pane {pane}에 신뢰 창(\"{phrase}\")이 떠 있다. 거기에는 아무것도 입력하지 않는다. {who}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agy_requires_the_exact_menu_at_the_bottom_of_the_screen() {
        let legacy = format!(
            "Accessing workspace: /example/work\n{AGY_WORKSPACE_QUESTION}\n> Yes, I trust this folder\n  No, exit\n{AGY_WORKSPACE_FOOTER}"
        );
        let read = |ansi: String| {
            let screen = ScreenText {
                session: "test".into(),
                cols: 120,
                rows: 32,
                lines: ansi.lines().map(str::to_string).collect(),
                cursor_row: 0,
                cursor_col: 0,
                cursor_visible: None,
                ansi,
            };
            agy_workspace(&screen).map(|(path, selected)| (path.to_string(), selected))
        };
        assert_eq!(read(legacy.clone()), Some(("/example/work".into(), true)));
        assert_eq!(read(format!("{legacy}\n       Gemini 4 Neon · high")), Some(("/example/work".into(), true)));
        assert_eq!(read(format!("{legacy}\n\n       Gemini 4 Neon · high")), None);
        assert_eq!(read(format!("{legacy}\n       Press Enter to continue")), None);
    }

    #[test]
    fn each_harness_trust_screen_is_recognized() {
        let claude = "╭────╮\n│ Accessing workspace:\n│ Quick safety check: Is this a project you created or one you trust? (Like your own code)\n│ \u{1b}[1m❯\u{1b}[0m 1. Yes, I trust this folder\n│   2. No, exit\n╰────╯\n";
        assert!(detect("claude", claude).is_some());
        let codex_folder = "  Trust this folder? Codex can read, edit, and run files here.\n\u{1b}[1m›\u{1b}[0m 1. Trust and continue\n  2. Open restricted\n";
        assert_eq!(detect("codex", codex_folder), Some("Trust this folder?"));
        let codex_hooks =
            "  Hooks need review\n  1 hook is new or changed.\n› 1. Review hooks\n  2. Trust all and continue\n";
        assert_eq!(detect("codex", codex_hooks), Some("Hooks need review"));
        let old_codex =
            "  Do you trust the contents of this directory?\n\u{1b}[1m›\u{1b}[0m 1. Yes, continue\n  2. No, quit\n";
        assert!(detect("codex", old_codex).is_some());
        assert!(detect("gemini", "│ Do you trust this folder?\n│ ● 1. Trust folder (demo)\n").is_some());
        assert!(detect("copilot", "Confirm folder trust\n❯ 1. Yes\n").is_some());
        // Styling between words does not hide it.
        assert!(detect("kiro", "Hooks \u{1b}[1mneed\u{1b}[0m   review\n").is_some());
    }

    #[test]
    fn ordinary_screens_and_quoted_phrases_are_not_trust_screens() {
        let rule = "─".repeat(40);
        // A transcript quoting the dialog above an empty input box.
        let quoted = format!("the dialog said \"Do you trust the files in this folder?\"\n{rule}\n❯ \n{rule}\n");
        assert_eq!(detect("claude", &quoted), None);
        assert_eq!(detect("codex", "  Welcome to Codex\n› 1. Sign in with ChatGPT\n"), None);
        assert_eq!(detect("claude", "Allow this edit?\n❯ 1. Yes\n  2. No\n"), None);
        assert_eq!(detect("claude", ""), None);
    }
}
