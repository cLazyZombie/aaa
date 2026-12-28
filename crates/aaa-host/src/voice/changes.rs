//! 통화 중에 되풀이해 묻는 소식(`GET /api/v1/voice/changes`).
//!
//! 새 장부를 만들지 않는다. 이미 남는 두 장부(알림함 번호, 흐름 사건 번호)와 시각이 있는 두 기록(닫힌 착지 창, coordinator
//! 화면의 확인창)을 읽는다. 자리 값 하나에 프로젝트마다의 두 번호와 시각을 묶는다.
//!
//! 놓치지 않는 법: 장부의 끝 번호를 먼저 읽고 그 이하만 준다. 자리 값이 없거나 오래됐거나 읽을 수 없으면 `reset`과 함께 지금
//! 할 일을 통째로 주고 그 앞에서 정한 자리 값을 준다. 새 프로젝트는 자리 값의 시각부터 읽는다.

use std::collections::{BTreeMap, HashSet, VecDeque};

use aaa_proto::{FlowEvent, InboxItem, ThreadStatus};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::read::{Ask, bad};
use super::{VoiceError, broken};
use crate::Host;
use crate::db::LandingRow;

/// 이보다 오래된 자리 값은 이어 주지 않고 지금 할 일을 준다. 끝난 알림의 보존 기한(기본 30일)보다 짧아야 한다
const KEEP_MS: u64 = 7 * 24 * 3_600_000;
/// 한 장부에서 한 번에 읽는 수
const FETCH: usize = 200;
const BYTES: usize = 28 * 1024;
/// 시각은 저장보다 조금 먼저 정해진다. 막 저장되는 것을 지나치지 않게 시각으로 아는 기록은 이만큼 뒤에서 멈추고 다음에 준다
const SETTLE_MS: u64 = 5_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Cursor {
    v: u8,
    /// 시각으로만 아는 기록을 읽은 자리
    at: u64,
    /// 프로젝트 → (흐름 사건 번호, 알림함 번호)
    p: BTreeMap<String, (u64, u64)>,
}

impl Cursor {
    fn pack(&self) -> String {
        URL_SAFE_NO_PAD.encode(serde_json::to_vec(self).unwrap())
    }

    fn unpack(text: &str) -> Option<Self> {
        serde_json::from_slice::<Self>(&URL_SAFE_NO_PAD.decode(text).ok()?).ok().filter(|c| c.v == 1)
    }
}

/// 소식 하나
struct News {
    at_ms: u64,
    project: String,
    kind: &'static str,
    /// 중요한 까닭. 없으면 중요하지 않다
    why: Option<&'static str>,
    text: String,
    thread: Option<String>,
    extra: Map<String, Value>,
    /// 여러 프로젝트에 같은 일로 남는 것을 하나로 묶는 열쇠
    same: Option<String>,
}

/// 소식이 오는 줄 하나. 번호(또는 시각)순이다
struct Stream {
    rows: VecDeque<(u64, u64, Option<News>)>,
    /// 다 읽으면 여기까지 본 것이다
    head: u64,
    /// 아직 읽지 않은 줄이 장부에 더 있다
    more: bool,
    at: u64,
}

impl Stream {
    fn new(at: u64, head: u64, rows: Vec<(u64, u64, Option<News>)>) -> Self {
        Stream { more: rows.len() >= FETCH, rows: rows.into(), head, at }
    }

    fn done(&self) -> bool {
        self.rows.is_empty() && !self.more
    }

    fn place(&self) -> u64 {
        if self.done() { self.head.max(self.at) } else { self.at }
    }
}

/// 알림함 항목의 (갈래, 중요한 까닭)
fn sort_inbox(kind: &str, event: &str) -> (&'static str, Option<&'static str>) {
    match (kind, event) {
        ("thread-state", "report needs user") => ("report", Some("답하거나 볼 보고")),
        ("thread-state", "new report") => ("report", Some("새 보고")),
        ("thread-state", "waiting on you" | "blocked on a prompt") => ("thread", Some("사람을 기다린다")),
        ("thread-state", "pane closed" | "agent gone" | "thread stalled" | "not launched" | "brief not delivered") => {
            ("thread", Some("멈췄거나 오류"))
        }
        ("thread-state", "thread resumed") => ("thread", Some("다시 움직인다")),
        ("thread-state", "question corrected") => ("question", None),
        ("thread-state", _) => ("thread", None),
        ("post", "post request for user") => ("question", Some("사용자에게 묻는 것")),
        ("post", "post completed") => ("report", Some("맡긴 일 완료")),
        ("post", _) => ("post", None),
        ("report-copy-failed" | "question-report-rejected", _) => ("report", Some("보고를 받지 못했다")),
        ("task" | "task-followup", "task needs check") => ("task", Some("사람이 확인할 할 일")),
        ("task-start", _) => ("task", Some("시작하지 못했다")),
        ("session", "restore failed") => ("thread", Some("멈췄거나 오류")),
        ("session", _) => ("machine", Some("작업 세션이 끝났다")),
        ("outage", "recovered") | ("health", "ok") | ("host-health", "recovered") => ("machine", Some("회복")),
        ("outage", "failing") => ("machine", Some("조회가 계속 실패한다")),
        ("outage" | "health" | "host-health" | "system", _) => ("machine", Some("머신 이상")),
        ("library-space", _) => ("machine", Some("디스크가 모자란다")),
        ("rollout", _) => ("deploy", Some("배포 결과")),
        ("deploy_proposal", _) => ("deploy", None),
        ("account", "회복") => ("account", Some("회복")),
        ("account" | "agy-login", _) => ("account", Some("계정 인증 이상")),
        ("usage", "usage reset") => ("account", Some("사용량이 다시 찼다")),
        ("usage", _) => ("account", None),
        ("routine-approval", _) | ("automation", "needs approval") => ("automation", Some("사람의 승인이 필요하다")),
        ("routine" | "automation" | "automation-memory", _) => ("automation", None),
        ("config-error", _) => ("system", Some("설정을 읽지 못한다")),
        _ => ("other", None),
    }
}

/// post 알림 「보낸 이 종류: 「번호 제목 aaa:question/…」」에서 읽을 제목과 앞에 붙은 번호
fn post_title(summary: &str) -> Option<(Vec<String>, String)> {
    let title = summary.split_once('「')?.1.trim_end_matches('」');
    let mut ids = Vec::new();
    let words = title.split_whitespace().filter(|w| !w.starts_with("aaa:question/")).skip_while(|w| {
        let id = ['r', 'q', 't', 'd'].into_iter().find_map(|p| aaa_proto::canonical_short_id(w, p));
        ids.extend(id.clone());
        id.is_some()
    });
    let title = words.collect::<Vec<_>>().join(" ");
    Some((ids, title)).filter(|(_, title)| !title.is_empty())
}

/// 알림 요약 머리의 `r-0001 q-0002 …`에서 보고 번호를 읽는다
fn report_of(summary: &str) -> Option<String> {
    summary.split(' ').next().and_then(|w| aaa_proto::canonical_short_id(w, 'r'))
}

impl Host {
    fn news_title(&self, project: &str, thread: &str) -> Option<String> {
        self.load(project, thread).ok().map(|r| r.title)
    }

    fn pushed_since(&self, w: &LandingRow) -> bool {
        let repo = crate::brief_text::repo_leaf(&w.repo);
        self.db.main_pushed(&w.project, &w.thread, repo, w.issued_ms).unwrap_or(false)
    }

    /// 마지막 착지(창이 없던 thread면 그 저장소의 push)를 올라온 커밋의 소식이 이미 말했나
    fn landing_told(&self, rec: &crate::orch::ThreadRec, project: &str, thread: &str) -> bool {
        match (self.db.landing_last(project, thread), rec.repo.as_deref()) {
            (Ok(Some(w)), _) => self.pushed_since(&w),
            (_, Some(repo)) => {
                let repo = crate::brief_text::repo_leaf(repo);
                self.db.main_pushed(project, thread, repo, 0).unwrap_or(false)
            }
            _ => false,
        }
    }

    fn news_inbox(&self, i: &InboxItem) -> Option<News> {
        // 이것들은 있던 항목을 고쳐 새 번호가 생기지 않을 수 있다. 흐름 사건에서 읽는다
        if matches!(i.item_kind.as_str(), "ci" | "git")
            || matches!(i.event.as_str(), "message not delivered" | "message accepted late")
        {
            return None;
        }
        let (mut kind, mut why) = sort_inbox(&i.item_kind, &i.event);
        let thread = aaa_proto::canonical_short_id(&i.subject, 't');
        let mut extra = Map::from_iter([("id".to_string(), json!(i.display_id()))]);
        let mut read = format!("/projects/{}/inbox/{}", i.project, i.display_id());
        let mut text = i.summary.clone();
        if let Some(t) = &thread {
            let title = self.news_title(&i.project, t);
            if kind == "report"
                && let Some(report) = report_of(&i.summary)
            {
                read = format!("/projects/{}/reports/{report}", i.project);
                extra.insert("report_id".into(), report.into());
                let what = if i.event == "report needs user" {
                    "확인이 필요한 새 보고가 왔다"
                } else {
                    "새 보고가 왔다"
                };
                text = format!("{}: {what}", title.as_deref().unwrap_or(t));
            } else if i.item_kind == "thread-state" {
                read = format!("/projects/{}/threads/{t}", i.project);
            }
            if i.event == "resolved"
                && let Ok(rec) = self.load(&i.project, t)
                && rec.task_clean.merged_main.is_some()
                // main에 올라온 커밋 소식이 이미 말했다
                && !self.landing_told(&rec, &i.project, t)
            {
                (kind, why) = ("landing", Some("main에 들어갔다"));
                text = format!("{}: main에 들어갔고 thread를 끝냈다", rec.title);
            }
            extra.insert("title".into(), json!(title));
        } else if i.item_kind == "post"
            && let Some((ids, title)) = post_title(&i.summary)
        {
            text = if kind == "question" { format!("coordinator가 묻는다: {title}") } else { title };
            if let Some(q) = ids.iter().find(|id| id.starts_with("q-")) {
                read = format!("/projects/{}/questions/{q}", i.project);
                extra.insert("question_id".into(), json!(q));
            } else if let Some(r) = ids.iter().find(|id| id.starts_with("r-")) {
                read = format!("/projects/{}/reports/{r}", i.project);
                extra.insert("report_id".into(), json!(r));
            }
        }
        extra.insert("read".into(), read.into());
        extra.insert("event".into(), json!(i.event));
        let shared = matches!(kind, "machine" | "account" | "system") && thread.is_none();
        Some(News {
            at_ms: i.created_at_ms,
            project: i.project.clone(),
            kind,
            why,
            same: shared.then(|| [&i.item_kind, &i.subject, &i.event, &i.summary].map(String::as_str).join("\n")),
            text,
            thread,
            extra,
        })
    }

    fn news_flow_item(&self, e: &FlowEvent) -> Option<News> {
        let repo = e.repo.as_deref().map(crate::brief_text::repo_leaf);
        let place = repo.unwrap_or("저장소");
        let p = &e.project;
        let mut extra = Map::from_iter([("event".to_string(), json!(e.kind)), ("repo".into(), json!(repo))]);
        let (kind, why, text, read) = match e.kind.as_str() {
            "thread_started" => {
                let t = e.thread.as_deref()?;
                let title = self.news_title(p, t);
                extra.insert("title".into(), json!(title));
                let text = format!("{}: 새 thread가 시작했다", title.as_deref().unwrap_or(t));
                ("thread", None, text, format!("/projects/{p}/threads/{t}"))
            }
            "message_unknown" | "message_accepted_late" => {
                let t = e.thread.as_deref()?;
                let late = e.kind == "message_accepted_late";
                // 나중에 전달이 확인된 것은 오류가 아니다. 확인된 소식이 뒤따른다
                let settled = e.evidence.as_deref().is_some_and(|id| self.db.message_accepted(p, id).unwrap_or(false));
                let (why, what) = match (late, settled) {
                    (true, _) => (Some("회복"), "보낸 말이 늦게 전달됐다"),
                    (_, true) => (None, "보낸 말이 전달됐는지 바로는 확인하지 못했다"),
                    _ => (Some("멈췄거나 오류"), "보낸 말이 전달됐는지 확인하지 못했다"),
                };
                let title = self.news_title(p, t);
                extra.insert("title".into(), json!(title));
                let text = format!("{}: {what}", title.as_deref().unwrap_or(t));
                ("thread", why, text, format!("/projects/{p}/threads/{t}"))
            }
            "deployment_finished" => {
                let id = e.evidence.as_deref().filter(|v| !v.is_empty()).unwrap_or(&e.detail);
                let text = format!("배포 작업이 끝났다: {}", id.get(..8).unwrap_or(id));
                ("deploy", Some("배포 결과"), text, format!("/deploys?project={p}"))
            }
            kind if kind.starts_with("ci_") => {
                let sha = e.detail.split(' ').next().unwrap_or_default();
                let sha = sha.get(..8).unwrap_or(sha);
                // host가 꺼져 있던 동안의 옛 결과를 따라잡은 것은 지금 일이 아니다
                let old = e.detail.contains("따라잡기");
                let (why, what) = match kind {
                    "ci_failed" => (Some("CI 실패"), "CI가 실패했다"),
                    "ci_stuck" => (Some("CI 실패"), "CI가 끝나지 않고 멈춰 있다"),
                    "ci_fixed" => (Some("CI 회복"), "CI가 다시 통과했다"),
                    "ci_passed" => (None, "CI가 통과했다"),
                    "ci_query_recovered" => (Some("회복"), "CI 조회가 다시 된다"),
                    _ => (None, "CI 소식"),
                };
                let text = if kind.contains("_query_") { what.into() } else { format!("{place} {sha}: {what}") };
                ("ci", why.filter(|_| !old), text, format!("/projects/{p}/ci"))
            }
            kind if kind.starts_with("git_") => {
                let v: Value = serde_json::from_str(&e.detail).unwrap_or_default();
                let branch = v["branch"].as_str().unwrap_or_default();
                let commits = v["change"]["commits"].as_array().map_or(&[][..], Vec::as_slice);
                let owners: Vec<&str> =
                    v["owners"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                let main = matches!(branch, "main" | "master");
                extra.insert("branch".into(), json!(branch));
                extra.insert("commits".into(), commits.len().into());
                extra.insert("threads".into(), json!(owners));
                let (why, what) = match kind {
                    "git_pushed" => (main.then_some("main에 들어갔다"), "새 커밋이 올라왔다"),
                    "git_forced" => (main.then_some("main을 덮어썼다"), "커밋을 덮어썼다"),
                    "git_deleted" => (main.then_some("main이 지워졌다"), "branch가 지워졌다"),
                    "git_query_recovered" => (Some("회복"), "저장소 조회가 다시 된다"),
                    _ => (None, "저장소 소식"),
                };
                let kind = if main { "landing" } else { "git" };
                let mut text = format!("{place} {branch}: {what}");
                if let Some(last) = commits.first().and_then(|c| c["subject"].as_str()).filter(|s| !s.is_empty()) {
                    text += &format!(" ({last})");
                }
                (kind, why, text, format!("/projects/{p}/landings"))
            }
            _ => return None,
        };
        extra.insert("read".into(), read.into());
        Some(News { at_ms: e.at_ms, project: p.clone(), kind, why, text, thread: e.thread.clone(), extra, same: None })
    }

    /// 창이 닫힌 것만으로 성공이라고 하지 않는다. main에 들어간 것은 올라온 커밋이나 끝난 thread의 소식이 말하고,
    /// 그 소식이 있으면 창이 닫힌 일은 중요하지 않다
    fn news_landing(&self, w: &LandingRow) -> News {
        let rec = self.load(&w.project, &w.thread).ok();
        let title = rec.as_ref().map(|r| r.title.clone());
        let merged = rec.as_ref().and_then(|r| r.task_clean.merged_main.clone());
        let ended = rec.as_ref().is_some_and(|r| r.status == ThreadStatus::Resolved);
        let told = (merged.is_some() && ended) || self.pushed_since(w);
        News {
            at_ms: w.closed_ms.unwrap_or_default(),
            project: w.project.clone(),
            kind: "landing",
            why: (!told).then_some("착지 창이 닫혔다"),
            text: format!("{}: 착지 창이 닫혔다. 결과는 보고에 있다", title.as_deref().unwrap_or(&w.thread)),
            thread: Some(w.thread.clone()),
            extra: Map::from_iter([
                ("title".to_string(), json!(title)),
                ("repo".into(), json!(crate::brief_text::repo_leaf(&w.repo))),
                ("merged".into(), json!(merged)),
                ("read".into(), format!("/projects/{}/landings", w.project).into()),
            ]),
            same: None,
        }
    }

    /// 시각으로만 아는 기록: 닫힌 착지 창과 thread가 아닌 화면(coordinator)의 확인창
    fn news_timed(&self, after: u64, names: &HashSet<&String>) -> Result<Stream, VoiceError> {
        let until = aaa_common::util::now_ms().saturating_sub(SETTLE_MS).max(after);
        let landings = self.db.landing_closed_between(after, until).map_err(broken)?;
        let mut rows: Vec<News> =
            landings.iter().filter(|w| names.contains(&w.project)).map(|w| self.news_landing(w)).collect();
        for q in self.questions(false) {
            if q.thread.is_some() || q.created_at_ms <= after || q.created_at_ms > until {
                continue;
            }
            let Some(project) = self.question_project(&q).filter(|p| names.contains(p)) else { continue };
            let text = q.menu.as_ref().map_or(&q.text, |m| &m.question);
            let id = q.short_id.as_ref().unwrap_or(&q.id);
            rows.push(News {
                at_ms: q.created_at_ms,
                kind: "question",
                why: Some("coordinator 화면이 답을 기다린다"),
                text: format!("coordinator가 묻는다: {text}"),
                thread: None,
                extra: Map::from_iter([
                    ("id".to_string(), json!(id)),
                    ("read".into(), format!("/projects/{project}/questions/{id}").into()),
                ]),
                project,
                same: None,
            });
        }
        rows.sort_by_key(|n| n.at_ms);
        let rows = rows.into_iter().map(|n| (n.at_ms, n.at_ms, Some(n))).collect();
        // 모두 읽은 것이다: 수가 많아도 장부에 남은 것은 없다
        Ok(Stream { rows, head: until, more: false, at: after })
    }

    pub(super) fn voice_changes(&self, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["after", "since_ms", "important", "limit"])?;
        let important = ask.one_of("important", &["1"])?.is_some();
        let limit = ask.limit()?;
        let names: Vec<String> = self.active_projects().into_iter().map(|p| p.name).collect();
        let now = aaa_common::util::now_ms();
        let known = match (ask.get("after"), ask.number("since_ms")?) {
            (Some(_), Some(_)) => return Err(bad("`after`와 `since_ms` 가운데 하나만 쓴다")),
            (None, None) => Err("처음이다"),
            (None, Some(at)) => Ok(Cursor { v: 1, at, p: BTreeMap::new() }),
            (Some(text), None) => Cursor::unpack(text).ok_or("자리 값을 읽을 수 없다"),
        };
        let known = known.and_then(|c| match () {
            _ if now.saturating_sub(c.at) > KEEP_MS => Err("자리 값이 7일보다 오래됐다"),
            _ if c.at > now + 60_000 => Err("자리 값이 지금보다 뒤다"),
            _ => Ok(c),
        });
        let mut cursor = match known {
            Ok(cursor) => cursor,
            Err(why) => {
                // 자리를 먼저 정하고 지금 상태를 읽는다: 그 사이의 일은 두 번 보일 수 있어도 빠지지 않는다
                let mut fresh = Cursor { v: 1, at: now.saturating_sub(SETTLE_MS), p: BTreeMap::new() };
                for name in &names {
                    fresh.p.insert(name.clone(), self.db.news_heads(name).map_err(broken)?);
                }
                return Ok(json!({
                    "changed": true, "reset": true, "reason": why,
                    "now": self.voice_summary(&names)?, "items": [], "more": false, "next": fresh.pack(),
                }));
            }
        };
        // 잠깐 멈춘 프로젝트의 자리는 둔다. 다시 켜면 그 앞의 소식부터 잇는다
        let kept: HashSet<String> = self.project_directories().into_iter().map(|(name, _)| name).collect();
        cursor.p.retain(|name, _| kept.contains(name));
        for name in &names {
            let heads = self.db.news_heads(name).map_err(broken)?;
            // 처음 보는 프로젝트, 또는 되돌린 DB라 번호가 줄었으면 시각으로 찾는다
            let lost = cursor.p.get(name).is_none_or(|(flow, inbox)| *flow > heads.0 || *inbox > heads.1);
            if lost {
                cursor.p.insert(name.clone(), self.db.news_marks_at(name, cursor.at).map_err(broken)?);
            }
        }
        let (mut items, mut bytes): (Vec<News>, usize) = (Vec::new(), 0);
        // 소식이 되지 않는 줄만 가득하면 다음 묶음을 이어 읽는다
        let more = loop {
            let full = self.news_round(&names, &mut cursor, important, limit, &mut items, &mut bytes)?;
            match full {
                Round::Done => break false,
                Round::Full => break true,
                Round::Again if !items.is_empty() => break true,
                Round::Again => {}
            }
        };
        if items.is_empty() {
            return Ok(json!({ "changed": false, "next": cursor.pack() }));
        }
        items.sort_by_key(|n| n.at_ms);
        let items = grouped(items);
        Ok(json!({
            "changed": true,
            "important": items.iter().filter(|n| n["important"] == true).count(),
            "items": items,
            "more": more,
            "next": cursor.pack(),
        }))
    }

    /// 모든 줄을 시각순으로 섞어 한 묶음 읽고, 줄마다 읽은 자리를 `cursor`에 적는다
    fn news_round(
        &self,
        names: &[String],
        cursor: &mut Cursor,
        important: bool,
        limit: usize,
        items: &mut Vec<News>,
        bytes: &mut usize,
    ) -> Result<Round, VoiceError> {
        let mut streams = vec![self.news_timed(cursor.at, &names.iter().collect())?];
        for name in names {
            let (flow, inbox) = cursor.p[name];
            let heads = self.db.news_heads(name).map_err(broken)?;
            let rows = self.db.news_flow(name, flow, heads.0, FETCH).map_err(broken)?;
            let rows = rows.iter().map(|e| (e.seq, e.at_ms, self.news_flow_item(e))).collect();
            streams.push(Stream::new(flow, heads.0, rows));
            let rows = self.db.news_inbox(name, inbox, heads.1, FETCH).map_err(broken)?;
            let rows = rows.iter().map(|(n, i)| (*n, i.created_at_ms, self.news_inbox(i))).collect();
            streams.push(Stream::new(inbox, heads.1, rows));
        }
        let mut full = false;
        while let Some(at) = streams
            .iter()
            .enumerate()
            .filter_map(|(n, s)| s.rows.front().map(|(_, at, _)| (*at, n)))
            .min()
            .map(|(_, n)| n)
        {
            let stream = &mut streams[at];
            let news = stream.rows[0].2.as_ref().filter(|n| !important || n.why.is_some());
            let size = news.map_or(0, |n| n.text.len() + 400);
            // 시각만 아는 줄에서 같은 시각의 둘째 것을 남기면 다음에 건너뛴다
            let tied = at == 0 && stream.rows[0].0 == stream.at && !items.is_empty();
            if news.is_some() && !tied && (items.len() >= limit || (!items.is_empty() && *bytes + size > BYTES)) {
                full = true;
                break;
            }
            let wanted = news.is_some();
            let (place, _, news) = stream.rows.pop_front().unwrap();
            stream.at = place;
            if wanted {
                *bytes += size;
                items.extend(news);
            }
        }
        cursor.at = streams[0].place();
        for (name, pair) in names.iter().zip(streams[1..].chunks(2)) {
            cursor.p.insert(name.clone(), (pair[0].place(), pair[1].place()));
        }
        Ok(match (full, streams.iter().all(Stream::done)) {
            (true, _) => Round::Full,
            (_, true) => Round::Done,
            _ => Round::Again,
        })
    }
}

enum Round {
    /// 모두 읽었다
    Done,
    /// 답이 찼다
    Full,
    /// 장부에 더 있다
    Again,
}

/// 같은 일이 프로젝트마다 남은 것(머신·계정)을 한 줄로 묶는다
fn grouped(items: Vec<News>) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for n in items {
        if let Some(at) = n.same.as_ref().and_then(|key| seen.get(key)) {
            let projects = out[*at]["projects"].as_array_mut().unwrap();
            if !projects.iter().any(|p| *p == n.project) {
                projects.push(n.project.into());
            }
            continue;
        }
        if let Some(key) = n.same {
            seen.insert(key, out.len());
        }
        let mut row = Map::from_iter([
            ("at_ms".to_string(), json!(n.at_ms)),
            ("projects".into(), json!([n.project])),
            ("kind".into(), n.kind.into()),
            ("important".into(), n.why.is_some().into()),
            ("why".into(), json!(n.why)),
            ("text".into(), n.text.into()),
            ("thread".into(), json!(n.thread)),
        ]);
        row.extend(n.extra);
        row.retain(|_, v| !v.is_null());
        out.push(Value::Object(row));
    }
    out
}
