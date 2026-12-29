//! 음성 비서가 바로 부르는 조회(`GET /api/v1/voice/…`). 아무것도 바꾸지 않는다: 「안 봄」, 알림의 「봤다」, 되읽기의
//! 「들은 확인」을 건드리는 함수는 부르지 않는다. 찾기 색인(`records_sync`)과 번호 없는 자료의 첫 번호만 host가 스스로 채운다.
//!
//! 칸은 `pick`으로 고르고 가림은 답이 나가는 곳(`web/voice/read.rs`의 `reply`)에서 한 번 한다. 글을 나누는 답만 자르기 전에 가린다.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use aaa_proto::{
    Connection, ErrorBody, ErrorCode, FrontResponse, QueueState, ThreadGroup, ThreadQuestion, ThreadStatus, ThreadView,
};
use serde_json::{Map, Value, json};

use super::mask::{Mask, pick, sections, slice};
use super::{VoiceError, activity, broken, fail};
use crate::Host;
use crate::library::ViewSource;

/// 조회 주소 전부: (`/health`의 features 이름, 주소). 라우터와 시험이 이 목록을 쓴다
pub(crate) const READS: &[(&str, &str)] = &[
    ("overview", "/overview"),
    ("changes", "/changes"),
    ("reports", "/projects/{project}/reports"),
    ("reports", "/projects/{project}/reports/{id}"),
    ("reports", "/projects/{project}/reports/{id}/text"),
    ("reports", "/projects/{project}/reports/{id}/files/{*path}"),
    ("uploads", "/projects/{project}/uploads/{id}"),
    ("threads", "/projects/{project}/threads"),
    ("threads", "/projects/{project}/threads/{id}"),
    ("thread_messages", "/projects/{project}/threads/{id}/messages"),
    ("tasks", "/projects/{project}/tasks"),
    ("tasks", "/projects/{project}/tasks/{id}"),
    ("tasks", "/projects/{project}/tasks/{id}/log"),
    ("tasks_archive", "/projects/{project}/tasks/archive"),
    ("machines", "/machines"),
    ("models", "/projects/{project}/models"),
    ("questions", "/projects/{project}/questions"),
    ("questions", "/projects/{project}/questions/{id}"),
    ("search", "/projects/{project}/search"),
    ("search", "/projects/{project}/search/{id}"),
    ("landings", "/projects/{project}/landings"),
    ("ci", "/projects/{project}/ci"),
    ("automations", "/projects/{project}/automations"),
    ("automations", "/projects/{project}/automations/{id}/runs"),
    ("inbox", "/projects/{project}/inbox"),
    ("inbox", "/projects/{project}/inbox/{id}"),
    ("deploys", "/deploys"),
];

pub(crate) fn features() -> Vec<&'static str> {
    let mut out: Vec<&str> = READS.iter().map(|(name, _)| *name).collect();
    out.dedup();
    out
}

/// 답 하나의 크기. 목록은 이만큼 차면 나누고 `next`를 준다
const LIST_BYTES: usize = 28 * 1024;
const LIMIT: usize = 20;
const LIMIT_MAX: usize = 50;
/// 글로 읽어 주는 첨부의 상한. 더 큰 것은 파일로 받는다
const TEXT_FILE_MAX: u64 = 4 << 20;
/// 웹 보고서는 그림을 글자로 품어 클 수 있다. 읽을 글은 그 일부다
const PAGE_FILE_MAX: u64 = 32 << 20;

pub(crate) enum Answer {
    Json(Value),
    /// 자리 값이 부를 때마다 다른 답(`/changes`): 판 값을 붙이지 않는다
    News(Value),
    File {
        source: Box<ViewSource>,
        name: String,
    },
}

/// 목록의 (자리로 쓰는 번호, 줄)
type Rows = Vec<(String, Map<String, Value>)>;
/// (제공자, 기간)마다 가장 여유 있는 계정의 값
type Best = BTreeMap<(String, u32), (u32, f64, Option<u64>, u64)>;

/// 부른 주소의 이름 칸과 인자
#[derive(Debug, Default, Clone)]
pub(crate) struct Ask {
    pub path: HashMap<String, String>,
    pub query: HashMap<String, String>,
}

impl Ask {
    pub(super) fn get(&self, key: &str) -> Option<&str> {
        self.query.get(key).map(|v| v.trim()).filter(|v| !v.is_empty())
    }

    /// 모르는 인자는 조용히 무시하지 않는다: 걸러진 줄 알고 읽어 주게 된다
    pub(super) fn only(&self, known: &[&str]) -> Result<(), VoiceError> {
        match self.query.keys().find(|k| !known.contains(&k.as_str())) {
            Some(k) => Err(bad(format!("모르는 인자다: {k}. 쓸 수 있는 것: {}", known.join(", ")))),
            None => Ok(()),
        }
    }

    pub(super) fn one_of<'a>(&'a self, key: &str, words: &[&str]) -> Result<Option<&'a str>, VoiceError> {
        match self.get(key) {
            Some(v) if !words.contains(&v) => Err(bad(format!("`{key}`는 {} 가운데 하나다", words.join(", ")))),
            other => Ok(other),
        }
    }

    pub(super) fn number(&self, key: &str) -> Result<Option<u64>, VoiceError> {
        self.get(key).map(|v| v.parse().map_err(|_| bad(format!("`{key}`는 숫자다")))).transpose()
    }

    pub(super) fn limit(&self) -> Result<usize, VoiceError> {
        Ok(self.number("limit")?.map_or(LIMIT, |n| n.clamp(1, LIMIT_MAX as u64) as usize))
    }

    fn name(&self, key: &str) -> &str {
        self.path.get(key).map_or("", String::as_str)
    }
}

pub(super) fn bad(message: impl Into<String>) -> VoiceError {
    fail(400, "bad_request", message)
}

fn missing(message: impl Into<String>) -> VoiceError {
    fail(404, "not_found", message)
}

fn not_copied() -> VoiceError {
    fail(409, "not_copied", "이 첨부는 host에 사본이 없다(작업한 머신에만 있다)")
}

fn moved() -> VoiceError {
    fail(410, "cursor_expired", "읽는 동안 바뀌었다. `after` 없이 처음부터 읽는다")
}

/// host 함수의 오류를 음성 오류로
pub(super) fn told(e: ErrorBody) -> VoiceError {
    match e.code {
        ErrorCode::BadRequest => bad(e.message),
        ErrorCode::NotFound => missing(e.message),
        ErrorCode::Conflict => fail(409, "ambiguous", e.message),
        ErrorCode::Unavailable | ErrorCode::AgentDisconnected | ErrorCode::Timeout | ErrorCode::UnsupportedVersion => {
            fail(503, "unavailable", e.message)
        }
        _ => broken(e.message),
    }
}

/// 항목마다 이름이 있는 목록을 한 쪽 자른다. `next`는 마지막에 준 항목의 이름이다
pub(super) fn page(ask: &Ask, items: Vec<(String, Value)>) -> Result<Map<String, Value>, VoiceError> {
    let limit = ask.limit()?;
    let start = match ask.get("after") {
        Some(after) => items.iter().position(|(key, _)| key == after).ok_or_else(moved)? + 1,
        None => 0,
    };
    let total = items.len();
    let (mut out, mut last, mut bytes) = (Vec::new(), None, 0);
    for (key, value) in items.into_iter().skip(start) {
        bytes += value.to_string().len();
        if out.len() == limit || (!out.is_empty() && bytes > LIST_BYTES) {
            break;
        }
        out.push(value);
        last = Some(key);
    }
    let next = last.filter(|_| start + out.len() < total);
    let mut map = Map::new();
    map.insert("items".into(), out.into());
    map.insert("total".into(), total.into());
    map.insert("next".into(), next.into());
    Ok(map)
}

/// 가린 글을 나눠 준다. 자리 값에 글의 판을 묶어, 읽는 동안 글이 바뀌면 섞지 않고 410을 준다
fn text_page(ask: &Ask, masked: &str) -> Result<Map<String, Value>, VoiceError> {
    let revision = &crate::tasks::sha256(masked)[..12];
    let at = match ask.get("after") {
        None => 0,
        Some(after) => {
            let (rev, at) = after.split_once('.').ok_or_else(|| bad("`after`는 앞 답의 `next`다"))?;
            if rev != revision {
                return Err(moved());
            }
            at.parse().map_err(|_| bad("`after`는 앞 답의 `next`다"))?
        }
    };
    let (part, next) = slice(masked, at).ok_or_else(|| bad("`after`는 앞 답의 `next`다"))?;
    let mut map = Map::new();
    map.insert("text".into(), part.into());
    map.insert("bytes".into(), masked.len().into());
    map.insert("next".into(), next.map(|n| format!("{revision}.{n}")).into());
    Ok(map)
}

/// 가린 글 전체에서 물은 절과 쪽을 준다. 절 목록은 절을 고르기 전 첫 쪽에만 싣는다
fn read_text(ask: &Ask, masked: &str) -> Result<Map<String, Value>, VoiceError> {
    let all = sections(masked);
    let mut out = Map::new();
    let part = match ask.number("section")? {
        None => {
            if ask.get("after").is_none() {
                out.insert("sections".into(), section_list(&all));
            }
            masked
        }
        Some(n) => {
            let s = usize::try_from(n).ok().and_then(|n| all.get(n)).ok_or_else(|| missing("그 절이 없다"))?;
            out.insert("section".into(), n.into());
            out.insert("title".into(), json!(s.title));
            &masked[s.start..s.end]
        }
    };
    out.extend(text_page(ask, part)?);
    Ok(out)
}

fn section_list(all: &[super::mask::Section]) -> Value {
    all.iter().enumerate().map(|(n, s)| json!({ "n": n, "title": s.title, "bytes": s.end - s.start })).collect()
}

fn is_page(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    path.ends_with(".html") || path.ends_with(".htm")
}

/// 보고의 읽을 글(가린 것)과 그것이 든 첨부. 글이 따로 있으면 첨부가 아니다
struct Body {
    title: Option<String>,
    text: String,
    file: Option<String>,
}

/// 답할 것 하나
struct Open {
    id: String,
    row: Map<String, Value>,
    detail: Map<String, Value>,
}

fn has_image(q: &ThreadQuestion) -> bool {
    q.body.iter().chain(q.choices.iter().filter_map(|c| c.body.as_ref())).any(|b| b.contains("!["))
}

/// 질문 글이 가리키는 그림·파일을 이 API의 주소로
fn question_files(project: &str, report: Option<&str>, q: &ThreadQuestion) -> Vec<String> {
    let mut out = Vec::new();
    for body in q.body.iter().chain(q.choices.iter().filter_map(|c| c.body.as_ref())) {
        if let Some(report) = report {
            out.extend(
                crate::asks::library_refs(body)
                    .into_iter()
                    .map(|f| format!("/projects/{project}/reports/{report}/files/{f}")),
            );
        }
        out.extend(crate::answer::upload_refs(body).into_iter().map(|f| format!("/projects/{project}/uploads/{f}")));
    }
    out
}

fn open_question(project: &str, q: &ThreadQuestion, kind: &str, extra: &[(&str, Value)]) -> Option<Open> {
    let id = q.id.clone()?;
    let report = extra.iter().find(|(k, _)| *k == "report_id").and_then(|(_, v)| v.as_str());
    let choice = |keys: &[&str]| -> Vec<Value> {
        q.choices
            .iter()
            .enumerate()
            .map(|(n, c)| {
                let mut v = pick(c, keys);
                v.insert("letter".into(), c.letter_at(n).into());
                Value::Object(v)
            })
            .collect()
    };
    let mut row = Map::from_iter([
        ("id".to_string(), json!(id)),
        ("kind".into(), kind.into()),
        ("state".into(), "open".into()),
        ("text".into(), json!(q.text)),
        ("choices".into(), choice(&["label", "recommended"]).into()),
        ("has_images".into(), has_image(q).into()),
    ]);
    row.extend(extra.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.to_string(), v.clone())));
    let mut detail = row.clone();
    detail.insert("choices".into(), choice(&["label", "recommended", "description", "body"]).into());
    detail.insert("body".into(), json!(q.body));
    detail.insert("ask_after".into(), json!(q.after));
    detail.insert("files".into(), question_files(project, report, q).into());
    Some(Open { id, row, detail })
}

fn brief_row(t: &ThreadView) -> Value {
    let mut row = pick(t, &["id", "title", "group", "stage", "user_wait"]);
    row.insert("group_label".into(), t.group.label().into());
    Value::Object(row)
}

fn open_count(t: &ThreadView) -> usize {
    t.questions
        .as_ref()
        .filter(|q| q.answer.is_none() && t.status != ThreadStatus::Resolved)
        .map_or(0, |q| q.items.len())
}

/// thread 목록 한 줄. 계정·pane·내부 hash는 싣지 않는다
fn thread_row(t: &ThreadView) -> Map<String, Value> {
    let mut row = pick(
        t,
        &[
            "id",
            "title",
            "group",
            "stage",
            "user_wait",
            "machine",
            "profile",
            "report_id",
            "limited_until_ms",
            "created_at_ms",
            "updated_at_ms",
            "automation_title",
        ],
    );
    row.insert("group_label".into(), t.group.label().into());
    row.insert("questions".into(), open_count(t).into());
    if let Some(repo) = &t.repo {
        row.insert("repo".into(), crate::brief_text::repo_leaf(repo).into());
    }
    if let Some(steps) = t.summary.as_ref().and_then(|s| s.steps.as_ref()) {
        row.insert("steps".into(), json!(steps));
    }
    row
}

fn task_matches(q: Option<&str>, words: &[&str]) -> bool {
    q.is_none_or(|q| words.iter().any(|w| w.to_lowercase().contains(&q.to_lowercase())))
}

/// 뒤쪽이 잘린 미리보기의 양 끝 낱말을 뺀다. 가림은 온전한 낱말만 알아본다
fn whole_words(excerpt: &str) -> &str {
    let mut out = excerpt;
    if out.starts_with('…') {
        out = out.split_once(' ').map_or("", |(_, rest)| rest);
    }
    if out.ends_with('…') {
        out = out.rsplit_once(' ').map_or("", |(rest, _)| rest);
    }
    out
}

impl Host {
    pub(crate) fn voice_mask(&self) -> Result<Mask, VoiceError> {
        // 별칭을 모르면 가릴 수 없다: 답하지 않는다
        let accounts = self.accounts.list().map_err(told)?;
        Ok(Mask::new(&accounts.into_iter().map(|a| a.name).collect::<Vec<_>>()))
    }

    /// 조회 하나. `route`는 `READS`의 주소다
    pub(crate) async fn voice_read(self: &Arc<Self>, route: &str, ask: Ask) -> Result<Answer, VoiceError> {
        let project = ask.name("project").to_string();
        if !project.is_empty() {
            self.project_dir(&project).map_err(told)?;
        }
        let id = ask.name("id").to_string();
        let rest = route.strip_prefix("/projects/{project}").unwrap_or(route);
        match rest {
            "/threads/{id}/messages" => return self.voice_conversation(project, &id, ask).await.map(Answer::Json),
            "/reports/{id}" => return self.voice_report(&project, &id, &ask).await.map(Answer::Json),
            "/reports/{id}/text" => return self.voice_report_text(&project, &id, &ask).await.map(Answer::Json),
            "/reports/{id}/files/{*path}" => return self.voice_file(&project, &id, ask).await,
            "/uploads/{id}" => return self.voice_upload(&project, &id, ask).await,
            "/models" => return self.voice_models(&project, &ask).await.map(Answer::Json),
            "/deploys" => return self.voice_deploys(&ask).await.map(Answer::Json),
            _ => {}
        }
        let (host, rest) = (self.clone(), rest.to_string());
        tokio::task::spawn_blocking(move || {
            let h = &host;
            let p = project.as_str();
            Ok(Answer::Json(match rest.as_str() {
                "/changes" => return h.voice_changes(&ask).map(Answer::News),
                "/overview" => h.voice_overview(&ask)?,
                "/machines" => h.voice_machines(&ask)?,
                "/reports" => h.voice_reports(p, &ask)?,
                "/threads" => h.voice_threads(p, &ask)?,
                "/threads/{id}" => h.voice_thread(p, &id, &ask)?,
                "/tasks" => h.voice_tasks(p, &ask)?,
                "/tasks/{id}" => h.voice_task(p, &id, &ask)?,
                "/tasks/{id}/log" => h.voice_task_log(p, &id, &ask)?,
                "/tasks/archive" => h.voice_task_archive(p, &ask)?,
                "/questions" => h.voice_question_list(p, &ask)?,
                "/questions/{id}" => h.voice_question(p, &id, &ask)?,
                "/search" => h.voice_search(p, &ask)?,
                "/search/{id}" => h.voice_record(p, &id, &ask)?,
                "/landings" => h.voice_landings(p, &ask)?,
                "/ci" => h.voice_ci(p, &ask)?,
                "/automations" => h.voice_automations(p, &ask)?,
                "/automations/{id}/runs" => h.voice_automation_runs(p, &id, &ask)?,
                "/inbox" => h.voice_inbox(p, &ask)?,
                "/inbox/{id}" => h.voice_inbox_item(p, &id, &ask)?,
                _ => return Err(missing("그 주소가 없다")),
            }))
        })
        .await
        .map_err(broken)?
    }

    // ───────────── 전체 요약 ─────────────

    fn voice_overview(&self, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["project"])?;
        let mut names: Vec<String> = self.active_projects().into_iter().map(|p| p.name).collect();
        if let Some(only) = ask.get("project") {
            self.project_dir(only).map_err(told)?;
            names = vec![only.to_string()];
        }
        self.voice_summary(&names)
    }

    /// 프로젝트마다 지금 상태와 사람이 볼 것. `/changes`의 처음 답도 이것이다
    pub(super) fn voice_summary(&self, names: &[String]) -> Result<Value, VoiceError> {
        let mut projects = Vec::new();
        let mut says = Vec::new();
        for name in names {
            let (value, say) = self.voice_project(name)?;
            projects.push(value);
            says.push(if names.len() > 1 { format!("{name}: {say}") } else { say });
        }
        let say = if says.is_empty() { "진행 중인 프로젝트가 없다.".to_string() } else { says.join(" ") };
        Ok(json!({ "projects": projects, "trouble": self.voice_trouble(names)?, "say": say }))
    }

    /// 지금 이상한 것: 끊기거나 점검에 걸린 머신, 실패 중인 CI, 마지막 배포의 실패
    fn voice_trouble(&self, names: &[String]) -> Result<Vec<String>, VoiceError> {
        let mut out = Vec::new();
        for m in self.machine_views() {
            if m.connection != Connection::Connected {
                out.push(format!("머신 {}: 연결 끊김", m.name));
            } else if !m.problems.is_empty() {
                out.push(format!("머신 {}: {}", m.name, crate::health::texts(&m.problems)));
            }
        }
        for name in names {
            for ci in self.ci_states(name).map_err(told)?.iter().filter(|c| c["failing"] == true) {
                let text = |key: &str| ci[key].as_str().unwrap_or("저장소").to_string();
                out.push(format!("{name}: {} {} CI 실패", text("repo"), text("branch")));
            }
            let last = self.rollouts_of(name).map_err(told)?.into_iter().max_by_key(|r| r.created_ms);
            if let Some(error) = last.and_then(|r| r.error) {
                out.push(format!("{name}: 마지막 배포 실패: {error}"));
            }
        }
        Ok(out)
    }

    fn voice_project(&self, project: &str) -> Result<(Value, String), VoiceError> {
        const SHOWN: usize = 10;
        let coordinator = self.voice_coordinator(project)?;
        let threads: Vec<ThreadView> =
            self.unfinished_threads_of(project).map_err(told)?.into_iter().filter(|t| t.design.is_none()).collect();
        let of = |group: ThreadGroup| -> Vec<&ThreadView> { threads.iter().filter(|t| t.group == group).collect() };
        let groups: BTreeMap<String, usize> = threads.iter().fold(BTreeMap::new(), |mut m, t| {
            *m.entry(json!(t.group).as_str().unwrap_or_default().to_string()).or_default() += 1;
            m
        });
        let (waiting, review, working) =
            (of(ThreadGroup::WaitingOnYou), of(ThreadGroup::ReadyForReview), of(ThreadGroup::Working));
        let rows = |list: &[&ThreadView]| list.iter().take(SHOWN).map(|t| brief_row(t)).collect::<Vec<_>>();
        let unseen: Vec<Value> = self
            .library_reports(Some(project), false)
            .map_err(told)?
            .iter()
            .filter(|r| r.to_user && r.unseen)
            .map(|r| Value::Object(pick(r, &["report_id", "name", "title", "updated_at_ms", "from_thread"])))
            .collect();
        let questions = self.voice_open_questions(project)?;
        let (_, tasks) = self.voice_task_rows(project)?;
        let say = format!(
            "작업 중 {}개, 확인 필요 {}개, 검토 대기 {}개. 안 본 보고 {}개, 답할 질문 {}개, 기다리는 예약 {}개{}.",
            working.len(),
            waiting.len(),
            review.len(),
            unseen.len(),
            questions.len(),
            tasks["reserved_waiting"],
            match tasks["reserved_check"].as_u64().unwrap_or(0) {
                0 => String::new(),
                n => format!(", 멈춘 예약 {n}개"),
            }
        );
        let value = json!({
            "project": project,
            "coordinator": coordinator.as_ref().map_or("off", activity),
            "threads": groups,
            "waiting": rows(&waiting),
            "review": rows(&review),
            "working": rows(&working),
            "unseen_reports": unseen.len(),
            "reports": unseen.into_iter().take(SHOWN).collect::<Vec<_>>(),
            "open_questions": questions.len(),
            "questions": questions.iter().take(SHOWN).map(|q| json!({
                "id": q.id, "text": q.row["text"], "thread": q.row.get("thread"),
            })).collect::<Vec<_>>(),
            "tasks": tasks,
        });
        Ok((value, say))
    }

    // ───────────── 보고서 ─────────────

    fn voice_reports(&self, project: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["view", "thread", "since_ms", "limit", "after"])?;
        let view = ask.one_of("view", &["unseen", "to_user", "all"])?.unwrap_or("to_user");
        let since = ask.number("since_ms")?.unwrap_or(0);
        let thread = ask.get("thread").map(|t| aaa_proto::canonical_short_id(t, 't').unwrap_or_else(|| t.into()));
        let items = self
            .library_reports(Some(project), false)
            .map_err(told)?
            .iter()
            .filter(|r| match view {
                "all" => true,
                "unseen" => r.to_user && r.unseen,
                // 한 thread의 보고를 물으면 사용자에게 낸 것이 아니어도 준다
                _ => r.to_user || thread.is_some(),
            })
            .filter(|r| r.updated_at_ms >= since)
            .filter(|r| thread.as_ref().is_none_or(|t| r.from_thread.as_ref() == Some(t) || r.name == *t))
            .map(|r| {
                let mut row = pick(
                    r,
                    &["report_id", "name", "title", "updated_at_ms", "to_user", "unseen", "size", "repo", "archived"],
                );
                row.insert("thread".into(), json!(r.from_thread));
                row.insert("versions".into(), r.versions.len().into());
                (r.report_id.clone().unwrap_or_else(|| r.name.clone()), Value::Object(row))
            })
            .collect();
        Ok(Value::Object(page(ask, items)?))
    }

    /// (보고서 글과 파일, 정식 이름). `T-31`처럼 자릿수가 다른 번호도 받는다
    fn voice_library(&self, project: &str, id: &str) -> Result<(aaa_proto::LibraryView, String), VoiceError> {
        let lower = id.to_ascii_lowercase();
        let name = ['t', 'r']
            .into_iter()
            .find_map(|p| aaa_proto::canonical_short_id(&lower, p))
            .unwrap_or_else(|| id.to_string());
        let view = self.library_peek(project, &name).map_err(told)?;
        Ok((view, name))
    }

    async fn voice_library_of(
        self: &Arc<Self>,
        project: &str,
        id: &str,
    ) -> Result<(aaa_proto::LibraryView, String), VoiceError> {
        let (host, project, id) = (self.clone(), project.to_string(), id.to_string());
        tokio::task::spawn_blocking(move || host.voice_library(&project, &id)).await.map_err(broken)?
    }

    /// 보고의 글. Markdown 보고가 없으면 웹 화면(`index.html`, 없으면 하나뿐인 HTML·Markdown)에서 글을 뽑는다
    async fn voice_body(
        self: &Arc<Self>,
        project: &str,
        view: &aaa_proto::LibraryView,
        name: &str,
    ) -> Result<Option<Body>, VoiceError> {
        if let Some(text) = &view.report {
            return Ok(Some(Body { title: None, text: self.voice_mask()?.text(text), file: None }));
        }
        let readable = |path: &str| is_page(path) || path.to_ascii_lowercase().ends_with(".md");
        let mut found = view.files.iter().filter(|f| readable(&f.path));
        let file = match view.files.iter().find(|f| f.path == "index.html") {
            Some(file) => file,
            None => match (found.next(), found.next()) {
                (Some(file), None) => file,
                _ => return Ok(None),
            },
        };
        if file.on_agent {
            return Err(not_copied());
        }
        // 최신 판을 이름으로 물었어도 방금 본 그 판을 읽는다
        let id = view.report_id.as_deref().unwrap_or(name);
        let source = self.library_source(project, id, &file.path).await.map_err(told)?;
        let (title, text) = self.voice_read_file(source, &file.path).await?;
        Ok(Some(Body { title, text, file: Some(file.path.clone()) }))
    }

    async fn voice_report(self: &Arc<Self>, project: &str, id: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&[])?;
        let (view, name) = self.voice_library_of(project, id).await?;
        if view.report.is_none() && view.files.is_empty() {
            return Err(missing("아직 회수한 보고가 없다"));
        }
        let (body, unread) = match self.voice_body(project, &view, &name).await {
            Ok(body) => (body, "읽을 글이 없다. 내용은 첨부에 있다"),
            Err(e) if e.code == "not_copied" => (None, "본문의 사본이 host에 없다. 작업한 머신에만 있다"),
            // 읽을 수 없을 만큼 크거나 글이 아니어도 첨부 목록은 준다
            Err(e) if e.code == "bad_request" => (None, "본문을 글로 읽지 못했다. 내용은 첨부에 있다"),
            Err(e) => return Err(e),
        };
        let body = body.unwrap_or(Body { title: None, text: String::new(), file: None });
        let (host, project) = (self.clone(), project.to_string());
        tokio::task::spawn_blocking(move || host.voice_report_view(&project, view, name, body, unread))
            .await
            .map_err(broken)?
    }

    fn voice_report_view(
        &self,
        project: &str,
        view: aaa_proto::LibraryView,
        name: String,
        body: Body,
        unread: &str,
    ) -> Result<Value, VoiceError> {
        let latest = view.report_id.is_none() || view.versions.first() == view.report_id.as_ref();
        let listed = self.library_reports(Some(project), false).map_err(told)?;
        let row = listed
            .iter()
            .find(|r| r.name == name || (latest && r.report_id.is_some() && r.report_id == view.report_id))
            .or_else(|| listed.iter().find(|r| view.report_id.as_ref().is_some_and(|id| r.versions.contains(id))));
        let questions = match (&view.from_thread, latest) {
            (Some(t), true) => self.load(project, t).map(|r| open_count(&self.thread_view(&r))).unwrap_or(0),
            _ => 0,
        };
        let named = row.map(|r| r.name.clone()).unwrap_or(name);
        let title = row.and_then(|r| r.title.clone()).or(body.title);
        let mut say = match super::mask::lead(&body.text) {
            lead if lead.is_empty() => format!("「{}」 보고다. {unread}.", title.as_deref().unwrap_or(&named)),
            lead => lead,
        };
        if questions > 0 {
            say += &format!(" 답할 질문이 {questions}개 있다.");
        }
        Ok(json!({
            "report_id": view.report_id,
            "name": named,
            "thread": view.from_thread,
            "latest": latest,
            "versions": view.versions,
            "title": title,
            "updated_at_ms": row.filter(|_| latest).map(|r| r.updated_at_ms),
            "to_user": row.is_some_and(|r| r.to_user),
            "unseen": latest && row.is_some_and(|r| r.unseen),
            "marker": crate::report_mark::marker(&body.text),
            "say": say,
            "text_from": body.file,
            "sections": section_list(&sections(&body.text)),
            "questions": questions,
            "files": view.files.iter().map(|f| {
                let mut row = pick(f, &["path", "kind", "mime", "size"]);
                row.insert("available".into(), (!f.on_agent).into());
                Value::Object(row)
            }).collect::<Vec<_>>(),
        }))
    }

    async fn voice_report_text(self: &Arc<Self>, project: &str, id: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["section", "after"])?;
        let (view, name) = self.voice_library_of(project, id).await?;
        let body = self.voice_body(project, &view, &name).await?;
        let body = body.ok_or_else(|| missing("이 보고서에는 글이 없다. 첨부 목록을 본다"))?;
        let mut out = read_text(ask, &body.text)?;
        out.insert("report_id".into(), json!(view.report_id));
        out.insert("text_from".into(), json!(body.file));
        Ok(Value::Object(out))
    }

    async fn voice_file(self: &Arc<Self>, project: &str, id: &str, ask: Ask) -> Result<Answer, VoiceError> {
        ask.only(&["as", "section", "after"])?;
        let path = ask.name("path").to_string();
        let (view, name) = self.voice_library_of(project, id).await?;
        if name.starts_with("t-") {
            // 최신 판은 읽는 동안 바뀔 수 있다
            return Err(bad(format!(
                "첨부는 판 번호로 받는다: {}",
                view.report_id.as_deref().unwrap_or("보고가 없다")
            )));
        }
        let file = view.files.iter().find(|f| f.path == path).ok_or_else(|| missing("첨부 목록에 없는 경로다"))?;
        if file.on_agent {
            return Err(not_copied());
        }
        let source = self.library_source(project, &name, &path).await.map_err(told)?;
        self.voice_bytes(source, path, &ask).await
    }

    async fn voice_upload(self: &Arc<Self>, project: &str, id: &str, ask: Ask) -> Result<Answer, VoiceError> {
        ask.only(&["as", "section", "after"])?;
        let path = self.task_file_path(project, id).map_err(told)?;
        let source = crate::library::local_source(&path).map_err(|_| missing("첨부가 없다"))?;
        self.voice_bytes(source, id.to_string(), &ask).await
    }

    /// 파일을 그대로 주거나(`as` 없음), 글로 나눠 준다(`as=text`). 글은 가리고, 그대로 주는 bytes는 원본이다
    async fn voice_bytes(self: &Arc<Self>, source: ViewSource, name: String, ask: &Ask) -> Result<Answer, VoiceError> {
        if ask.one_of("as", &["text"])?.is_none() {
            if ask.get("after").or(ask.get("section")).is_some() {
                return Err(bad("`after`와 `section`은 `as=text`와 함께 쓴다. 파일은 Range 머리로 나눠 받는다"));
            }
            return Ok(Answer::File { source: Box::new(source), name });
        }
        let (_, text) = self.voice_read_file(source, &name).await?;
        let mut out = read_text(ask, &text)?;
        out.insert("path".into(), json!(name));
        Ok(Answer::Json(Value::Object(out)))
    }

    /// (HTML의 제목, 가린 글). HTML은 태그·스타일·스크립트를 뺀다. 태그로 끊긴 이메일도 이어진 뒤에 가린다
    async fn voice_read_file(
        self: &Arc<Self>,
        source: ViewSource,
        name: &str,
    ) -> Result<(Option<String>, String), VoiceError> {
        use futures_util::StreamExt;
        let (size, page) = (source.size(), is_page(name));
        if size > if page { PAGE_FILE_MAX } else { TEXT_FILE_MAX } {
            return Err(bad(format!("글로 읽어 주기에는 크다({size}바이트). `as=text` 없이 파일로 받는다")));
        }
        let mut stream = source.open(0, size).await.map_err(told)?;
        let mut data = Vec::new();
        while let Some(chunk) = stream.next().await {
            data.extend(chunk.map_err(|e| fail(503, "unavailable", format!("파일을 읽지 못했다: {e}")))?);
        }
        let host = self.clone();
        tokio::task::spawn_blocking(move || {
            let text = String::from_utf8(data).map_err(|_| bad("글 파일이 아니다. `as=text` 없이 파일로 받는다"))?;
            let mask = host.voice_mask()?;
            let (title, text) = if page { super::page::read(&text) } else { (None, text) };
            Ok((title.map(|t| mask.text(&t)), mask.text(&text)))
        })
        .await
        .map_err(broken)?
    }

    // ───────────── thread ─────────────

    fn voice_threads(&self, project: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["group", "q", "limit", "after"])?;
        const GROUPS: &[&str] = &["waiting_on_you", "ready_for_review", "working", "idle", "parked", "resolved"];
        let group = ask.one_of("group", GROUPS)?;
        let named = |t: &ThreadView| task_matches(ask.get("q"), &[&t.title, &t.id]);
        if group == Some("resolved") {
            // 끝난 것은 수천 개다. 찾는 낱말이 있으면 맞는 것이 찰 때까지 쪽을 넘긴다
            let limit = ask.limit()?;
            let mut query = aaa_proto::ThreadListQuery {
                status: Some(ThreadStatus::Resolved),
                after: ask.get("after").map(str::to_string),
                limit: Some(limit as u32),
                ..Default::default()
            };
            let mut items = Vec::new();
            loop {
                let FrontResponse::Threads { threads, next_after } =
                    self.threads_page(Some(project), None, &query).map_err(told)?
                else {
                    return Err(broken("thread 목록 응답이 아니다"));
                };
                items.extend(threads.iter().filter(|t| named(t)).map(|t| Value::Object(thread_row(t))));
                query.after = next_after;
                if query.after.is_none() || items.len() >= limit {
                    break;
                }
            }
            return Ok(json!({ "items": items, "next": query.after }));
        }
        let mut threads: Vec<ThreadView> = self
            .unfinished_threads_of(project)
            .map_err(told)?
            .into_iter()
            .filter(|t| group.is_none_or(|g| json!(t.group) == g) && named(t))
            .collect();
        threads.sort_by_key(|t| (t.group.rank(), std::cmp::Reverse(t.updated_at_ms)));
        let items = threads.iter().map(|t| (t.id.clone(), Value::Object(thread_row(t)))).collect();
        Ok(Value::Object(page(ask, items)?))
    }

    fn voice_thread(&self, project: &str, id: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&[])?;
        let id = aaa_proto::canonical_short_id(&id.to_ascii_lowercase(), 't')
            .ok_or_else(|| bad("thread 번호는 t-0031 꼴이다"))?;
        let t = self.thread_show(project, &id).map_err(told)?;
        let s = self.thread_summary(project, &id).map_err(told)?;
        let mut out = thread_row(&t);
        out.extend(pick(&t, &["branch", "work_dir", "thread_kind", "brief", "report_attention", "auto_mode", "holds"]));
        out.extend(pick(&t, &["error", "warnings", "speed"]));
        // `next`는 어느 답에서나 이어 읽을 자리다
        out.insert("next_steps".into(), json!(t.next));
        if let Some(repo) = &t.repo {
            out.insert("repo_path".into(), json!(repo));
        }
        out.insert("activity".into(), json!(t.agent.as_ref().map(|a| a.activity)));
        out.insert(
            "park".into(),
            json!(t.park.as_ref().map(|p| pick(p, &["note", "parked_at_ms", "requested_at_ms"]))),
        );
        out.insert(
            "followups".into(),
            t.followups.iter().map(|f| Value::Object(pick(f, &["line", "reason", "task"]))).collect(),
        );
        out.extend(pick(
            &s,
            &["goal", "origin", "progress", "now", "decided", "changed", "done", "decisions", "dropped", "pending"],
        ));
        out.insert("pending_lines".into(), json!(s.pending_lines));
        out.insert("summary_at_ms".into(), json!(s.at_ms));
        let mut say = format!("{}, {}.", t.title, t.group.label());
        if let Some(stage) = t.stage {
            say += &format!(" {}이다.", stage.label());
        }
        if let Some(n) = t.summary.as_ref().and_then(|s| s.steps.as_ref()) {
            say += &format!(" {}단계 중 {}단계를 끝냈다.", n.total, n.done);
        }
        if let Some(now) = s.now.first() {
            say += &format!(" 지금: {now}.");
        }
        match open_count(&t) {
            0 => {}
            n => say += &format!(" 답할 질문이 {n}개 있다."),
        }
        if t.limited_until_ms.is_some() {
            say += " 사용량 한도를 기다린다.";
        }
        if let Some(e) = &t.error {
            say += &format!(" 오류: {}", super::mask::lead(&self.voice_mask()?.text(e)));
        }
        out.insert("say".into(), say.into());
        Ok(Value::Object(out))
    }

    // ───────────── 할 일 ─────────────

    /// 끝나지 않은 할 일의 (번호, 줄)과 묶음별 수. 예약이 앞에 순서대로 온다
    fn voice_task_rows(&self, project: &str) -> Result<(Rows, Value), VoiceError> {
        let board = self.task_board_read(project).map_err(told)?;
        let live: HashMap<&str, &aaa_proto::TaskReservation> = board
            .queue
            .iter()
            .filter(|q| !matches!(q.state, QueueState::Finished | QueueState::Cancelled))
            .map(|q| (q.task_id.as_str(), q))
            .collect();
        let mut waiting: Vec<_> = live.values().filter(|q| q.state == QueueState::Queued).collect();
        waiting.sort_by_key(|q| q.position);
        let order: HashMap<&str, usize> =
            waiting.iter().enumerate().map(|(n, q)| (q.task_id.as_str(), n + 1)).collect();
        let running: HashSet<String> = self.unfinished_recs(Some(project)).into_iter().map(|r| r.id).collect();
        let mut counts = BTreeMap::from(
            ["manual", "manual_running", "reserved_waiting", "reserved_check", "reserved_running"].map(|k| (k, 0u32)),
        );
        let mut rows = Vec::new();
        for t in board.tasks.iter().filter(|t| !t.done) {
            let q = t.id.as_deref().and_then(|id| live.get(id));
            let mut row = pick(t, &["short_id", "title", "list", "profile", "machine", "repo", "thread", "problems"]);
            let started = t.thread.as_ref().is_some_and(|t| running.contains(t));
            let (start, state, count) = match q.map(|q| q.state) {
                None if started => ("manual", "running", "manual_running"),
                None => ("manual", "not_started", "manual"),
                Some(QueueState::Check) => ("reserved", "check", "reserved_check"),
                Some(QueueState::Starting) => ("reserved", "starting", "reserved_running"),
                Some(QueueState::Running) => ("reserved", "running", "reserved_running"),
                Some(_) => ("reserved", "queued", "reserved_waiting"),
            };
            *counts.get_mut(count).unwrap() += 1;
            row.insert("start".into(), start.into());
            row.insert("state".into(), state.into());
            let mut at = (2, 0);
            if let Some(q) = q {
                row.extend(pick(q, &["profile", "machine", "model", "effort", "position", "reason", "created_ms"]));
                row.insert("after_all_short_ids".into(), json!(q.predecessor_labels()));
                let order = order.get(q.task_id.as_str()).copied();
                row.insert("order".into(), json!(order));
                at = order.map_or((1, 0), |n| (0, n));
            }
            if let Some(why) = &t.attention {
                row.insert("attention".into(), json!(why));
            }
            let key = t.short_id.clone().unwrap_or_else(|| format!("line-{}", t.line));
            rows.push((at, key, row));
        }
        rows.sort_by_key(|(at, _, _)| *at);
        Ok((rows.into_iter().map(|(_, key, row)| (key, row)).collect(), json!(counts)))
    }

    fn voice_tasks(&self, project: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["start", "state", "list", "q", "limit", "after"])?;
        let start = ask.one_of("start", &["manual", "reserved"])?;
        let state = ask.one_of("state", &["not_started", "queued", "check", "starting", "running"])?;
        let (rows, counts) = self.voice_task_rows(project)?;
        let items = rows
            .into_iter()
            .filter(|(id, r)| {
                start.is_none_or(|v| r["start"] == v)
                    && state.is_none_or(|v| r["state"] == v)
                    && ask.get("list").is_none_or(|v| r.get("list").is_some_and(|l| l == v))
                    && task_matches(ask.get("q"), &[r["title"].as_str().unwrap_or_default(), id])
            })
            .map(|(id, r)| (id, Value::Object(r)))
            .collect();
        let mut out = page(ask, items)?;
        out.insert("counts".into(), counts);
        Ok(Value::Object(out))
    }

    fn voice_task(&self, project: &str, id: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&[])?;
        let id = aaa_proto::canonical_short_id(&id.to_ascii_lowercase(), 'd')
            .ok_or_else(|| bad("할 일 번호는 d-0101 꼴이다"))?;
        let notes = |lines: &[String]| lines.join("\n");
        let files = |text: &str| -> Vec<Value> {
            crate::answer::upload_refs(text)
                .into_iter()
                .map(|name| json!({ "name": name, "url": format!("/projects/{project}/uploads/{name}") }))
                .collect()
        };
        if let Some((_, mut row)) = self.voice_task_rows(project)?.0.into_iter().find(|(key, _)| *key == id) {
            let board = self.task_board_read(project).map_err(told)?;
            let task = board.tasks.iter().find(|t| t.short_id.as_ref() == Some(&id));
            let text = task.map(|t| notes(&t.notes)).unwrap_or_default();
            row.insert("attachments".into(), files(&text).into());
            row.insert("review_profile".into(), json!(task.and_then(|t| t.review.as_ref()?.profile.clone())));
            row.insert("notes".into(), text.into());
            return Ok(Value::Object(row));
        }
        let long = self.db.task_long_id(project, &id).map_err(broken)?;
        let done = long.map(|long| self.db.archive_get(project, &long)).transpose().map_err(broken)?.flatten();
        let done = done.ok_or_else(|| missing(format!("그 할 일이 없다: {id}")))?;
        let mut row = pick(&done.task, &["title", "list", "profile", "machine", "repo", "thread"]);
        let text = notes(&done.task.notes);
        row.extend(pick(&done, &["reason", "report", "completed_ms"]));
        row.insert("short_id".into(), json!(id));
        row.insert("state".into(), "done".into());
        row.insert("attachments".into(), files(&text).into());
        row.insert("notes".into(), text.into());
        Ok(Value::Object(row))
    }

    fn voice_task_log(&self, project: &str, id: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["limit", "after"])?;
        let id = aaa_proto::canonical_short_id(&id.to_ascii_lowercase(), 'd')
            .ok_or_else(|| bad("할 일 번호는 d-0101 꼴이다"))?;
        let before = ask.number("after")?.map(|n| i64::try_from(n).unwrap_or(i64::MAX));
        let FrontResponse::TaskLog { entries, next, .. } =
            self.task_log(project, before, Some(ask.limit()? as u32), None, Some(&id)).map_err(told)?
        else {
            return Err(broken("할 일 기록 응답이 아니다"));
        };
        let items: Vec<Value> = entries
            .iter()
            .map(|e| Value::Object(pick(e, &["at_ms", "action", "list", "from_list", "title", "thread"])))
            .collect();
        Ok(json!({ "items": items, "next": next.map(|n| n.to_string()) }))
    }

    fn voice_task_archive(&self, project: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["q", "since_ms", "limit", "after"])?;
        let query = aaa_proto::TaskArchiveQuery {
            search: ask.get("q").map(|q| aaa_proto::TaskHistorySearch { query: q.into(), repo: None }),
            since_ms: ask.number("since_ms")?,
            after: ask.get("after").map(str::to_string),
            limit: Some(ask.limit()? as u32),
            ..Default::default()
        };
        let FrontResponse::TaskArchive { entries, next, .. } =
            self.task_archive_page(project, Some(query)).map_err(told)?
        else {
            return Err(broken("완료 보관 응답이 아니다"));
        };
        let items: Vec<Value> = entries
            .iter()
            .map(|e| {
                let mut row = pick(&e.task, &["short_id", "title", "list", "profile", "machine", "repo", "thread"]);
                row.extend(pick(e, &["reason", "report", "started_ms", "completed_ms"]));
                Value::Object(row)
            })
            .collect();
        Ok(json!({ "items": items, "next": next }))
    }

    // ───────────── 머신·모델 ─────────────

    fn voice_machines(&self, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["project", "workspace"])?;
        let project = ask.get("project");
        if let Some(p) = project {
            self.project_dir(p).map_err(told)?;
        } else if ask.get("workspace").is_some() {
            return Err(bad("`workspace`는 `project`와 함께 쓴다"));
        }
        // 막는 까닭은 예약이 머신을 고를 때의 판정 그대로다
        let (available, blocked, _) = self.auto_worker_machine_order(project.unwrap_or_default(), None);
        let usage = self.machine_slot_usage();
        let mut items = Vec::new();
        for m in self.machine_views() {
            let (open, limit) = usage.get(&m.id).copied().unwrap_or_default();
            let mut why: Vec<String> = Vec::new();
            if m.connection != Connection::Connected {
                why.push("연결 끊김".into());
            }
            why.extend(m.problems.iter().map(|p| format!("점검 이상: {}", p.text)));
            if m.weight == Some(0) {
                why.push("비중 0".into());
            }
            why.extend(blocked.iter().filter_map(|b| b.strip_prefix(&format!("{} ", m.name))).map(str::to_string));
            let mut row = pick(
                &m,
                &["name", "connection", "os", "arch", "software", "software_differs", "last_seen_ms", "weight"],
            );
            row.insert("host".into(), m.local.into());
            row.insert(
                "slots".into(),
                json!({ "open": open, "limit": limit, "free": limit.map(|n| n.saturating_sub(open)) }),
            );
            row.insert(
                "reservation".into(),
                json!(m.reservation.as_ref().map(|r| pick(r, &["project", "holder", "note", "until_ms"]))),
            );
            row.insert("problems".into(), m.problems.iter().map(|p| p.text.clone()).collect());
            if let Some(h) = &m.health {
                let keys = [
                    "disk_free_bytes",
                    "disk_total_bytes",
                    "load_x100",
                    "cpus",
                    "cpu_pct",
                    "mem_used_bytes",
                    "mem_total_bytes",
                    "on_ac",
                    "warnings",
                ];
                row.insert("health".into(), Value::Object(pick(h, &keys)));
            }
            if let Some(p) = project {
                let rows = self.workspace_access_view(p, &m.name).map_err(told)?.workspaces;
                if let Some(want) = ask.get("workspace") {
                    let row = rows.iter().find(|r| r.workspace == want);
                    let row = row.ok_or_else(|| missing(format!("그 workspace가 없다: {want}")))?;
                    if !row.enabled {
                        why.push(format!("{want} 자동 배정 꺼짐"));
                    }
                }
                row.insert(
                    "workspaces".into(),
                    rows.iter().map(|r| Value::Object(pick(r, &["workspace", "enabled", "paths"]))).collect(),
                );
            }
            row.insert("auto_assign".into(), (why.is_empty() && available.contains(&m.name)).into());
            row.insert("blocked".into(), json!(why));
            items.push(Value::Object(row));
        }
        Ok(json!({ "items": items }))
    }

    async fn voice_models(self: &Arc<Self>, project: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["machine"])?;
        if let Some(name) = ask.get("machine")
            && !self.machine_views().iter().any(|m| m.name == name)
        {
            return Err(missing(format!("머신이 없다: {name}")));
        }
        let choices = self.assignable(project).await;
        let cfg = self.profile_config().map_err(told)?;
        let default = self.default_thread_profile(project);
        let safety = self.safety(project);
        let names: std::collections::BTreeSet<&String> = cfg
            .profiles
            .keys()
            .filter(|n| safety.profile_allowed(n))
            .chain(choices.iter().flat_map(|c| &c.profiles))
            .collect();
        let mut items = Vec::new();
        for name in names {
            let machines: Vec<&str> =
                choices.iter().filter(|c| c.profiles.contains(name)).map(|c| c.machine.as_str()).collect();
            if ask.get("machine").is_some_and(|m| !machines.contains(&m)) {
                continue;
            }
            // 정의가 없는 이름은 설치된 기본 harness다
            let p = cfg.profiles.get(name);
            let harness = p.map_or(name.as_str(), |p| p.harness.as_str());
            let model = p.map(|p| p.model.as_str()).filter(|m| !m.is_empty());
            items.push(json!({
                "name": name,
                "harness": harness,
                "model": model,
                "effort": p.map(|p| p.effort.as_str()).filter(|e| !e.is_empty()),
                "description": p.map(|p| p.description.as_str()).filter(|d| !d.is_empty()),
                "default": *name == default,
                "enabled": model.is_none_or(|m| !aaa_config::models::disabled_of(&cfg, harness).iter().any(|d| d == m)),
                "machines": machines,
            }));
        }
        let unknown: Vec<&str> = choices.iter().filter(|c| !c.connected).map(|c| c.machine.as_str()).collect();
        Ok(json!({ "items": items, "quota": self.voice_quota()?, "unknown_machines": unknown }))
    }

    /// 제공자·기간마다 가장 여유 있는 계정의 남은 비율. 계정 이름은 싣지 않는다
    fn voice_quota(&self) -> Result<Vec<Value>, VoiceError> {
        let mut best = Best::new();
        for account in self.quota_saved().map_err(told)? {
            for w in account.windows.iter().filter(|w| w.window.scope.is_none() && w.problem.is_none()) {
                let Some(mins) = w.window.duration_mins else { continue };
                let left = (100.0_f64 - w.window.used_percent).clamp(0.0, 100.0);
                let at = (w.window.resets_at_ms, w.window.observed_at_ms);
                let row = best.entry((account.harness.clone(), mins)).or_insert((0, -1.0, None, 0));
                row.0 += 1;
                if left > row.1 {
                    *row = (row.0, left, at.0, at.1);
                }
            }
        }
        Ok(best
            .into_iter()
            .map(|((harness, mins), (accounts, left, resets, seen))| {
                json!({ "harness": harness, "duration_mins": mins, "accounts": accounts,
                        "best_left_percent": left.round() as u32, "resets_at_ms": resets, "observed_at_ms": seen })
            })
            .collect())
    }

    // ───────────── 질문 ─────────────

    /// 확인창이 뜬 화면의 프로젝트. coordinator 창의 것은 창의 소속으로 안다
    pub(super) fn question_project(&self, q: &aaa_proto::QuestionView) -> Option<String> {
        q.project
            .clone()
            .or_else(|| self.pane_view_of(&q.pane, aaa_proto::DeviceRole::Local).and_then(|v| v.coordinator_project))
    }

    /// 지금 답할 것: 보고의 질문, coordinator가 물은 것, 화면에 뜬 확인창
    fn voice_open_questions(&self, project: &str) -> Result<Vec<Open>, VoiceError> {
        let mut out: Vec<Open> = Vec::new();
        for t in self.unfinished_threads_of(project).map_err(told)? {
            let Some(q) = t.questions.as_ref().filter(|q| q.answer.is_none()) else { continue };
            let picked = |n: usize| {
                q.draft.as_ref().is_some_and(|d| {
                    d.picks.get(n).is_some_and(Option::is_some) || d.comments.get(n).is_some_and(Option::is_some)
                })
            };
            let extra = [("thread", json!(t.id)), ("title", json!(t.title)), ("report_id", json!(t.report_id))];
            for (n, item) in q.items.iter().enumerate() {
                if let Some(mut open) = open_question(project, item, "report", &extra) {
                    if picked(n) {
                        // 묶음의 다른 질문이 남아 아직 보내지 않은 답이다
                        for map in [&mut open.row, &mut open.detail] {
                            map.insert("state".into(), "partly_answered".into());
                        }
                    }
                    out.push(open);
                }
            }
        }
        for r in self.user_requests(project).map_err(told)? {
            let extra = [("title", json!(r.title)), ("asked_ms", json!(r.created_ms))];
            match (&r.questions, &r.question_id) {
                (Some(q), _) if !q.items.is_empty() => {
                    out.extend(q.items.iter().filter_map(|item| open_question(project, item, "request", &extra)));
                }
                // 열린 보고 질문을 가리키는 알림은 그 질문 하나로 본다
                (_, Some(id)) if !out.iter().any(|o| o.id == *id) => {
                    let plain = ThreadQuestion {
                        source_number: None,
                        after: None,
                        id: Some(id.clone()),
                        text: r.title.clone(),
                        choices: Vec::new(),
                        body: Some(r.body.clone()),
                    };
                    out.extend(open_question(project, &plain, "request", &extra));
                }
                _ => {}
            }
        }
        for q in self.questions(false) {
            let of = self.question_project(&q);
            if of.as_deref() != Some(project) {
                continue;
            }
            let options: Vec<Value> = match &q.menu {
                Some(m) => m.options.iter().map(|o| Value::Object(pick(o, &["label", "description"]))).collect(),
                None => q.options.iter().map(|o| json!({ "label": o })).collect(),
            };
            let id = q.short_id.clone().unwrap_or_else(|| q.id.clone());
            let row = Map::from_iter([
                ("id".to_string(), json!(id)),
                ("kind".into(), "prompt".into()),
                ("state".into(), "open".into()),
                ("thread".into(), json!(q.thread)),
                ("machine".into(), json!(q.machine)),
                ("text".into(), json!(q.menu.as_ref().map_or(&q.text, |m| &m.question))),
                ("choices".into(), options.into()),
                ("has_images".into(), false.into()),
                ("asked_ms".into(), json!(q.created_at_ms)),
            ]);
            let mut detail = row.clone();
            detail.insert("body".into(), json!(q.menu.as_ref().and_then(|m| m.body.clone())));
            out.push(Open { id, row, detail });
        }
        Ok(out)
    }

    fn voice_answered(&self, project: &str) -> Result<Vec<(String, Value)>, VoiceError> {
        Ok(self
            .db
            .ask_index(project)
            .map_err(broken)?
            .iter()
            .map(|a| {
                let mut row = pick(a, &["title", "summary", "done_ms", "kind"]);
                row.insert("id".into(), json!(a.question_id.as_ref().or(a.question_ids.first())));
                row.insert("ids".into(), json!(a.question_ids));
                row.insert("state".into(), "answered".into());
                row.insert("answer".into(), json!(a.answer_summary));
                (a.id.clone(), Value::Object(row))
            })
            .collect())
    }

    fn voice_question_list(&self, project: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["state", "limit", "after"])?;
        let items = if ask.one_of("state", &["open", "answered"])? == Some("answered") {
            self.voice_answered(project)?
        } else {
            self.voice_open_questions(project)?.into_iter().map(|q| (q.id, Value::Object(q.row))).collect()
        };
        Ok(Value::Object(page(ask, items)?))
    }

    fn voice_question(&self, project: &str, id: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&[])?;
        let id = aaa_proto::canonical_short_id(&id.to_ascii_lowercase(), 'q').unwrap_or_else(|| id.to_string());
        if let Some(q) = self.voice_open_questions(project)?.into_iter().find(|q| q.id == id) {
            return Ok(Value::Object(q.detail));
        }
        self.voice_answered(project)?
            .into_iter()
            .map(|(_, v)| v)
            .find(|v| v["id"] == id || v["ids"].as_array().is_some_and(|ids| ids.iter().any(|x| *x == id)))
            .ok_or_else(|| missing(format!("그 질문이 없다: {id}")))
    }

    // ───────────── 기록 찾기 ─────────────

    fn voice_search(&self, project: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["q", "kind", "limit", "after"])?;
        let kind = ask.one_of("kind", &["report", "question", "task"])?;
        let found = self
            .records_search(aaa_proto::RecordSearchQuery {
                query: ask.get("q").ok_or_else(|| bad("`q`에 찾을 낱말을 쓴다"))?.into(),
                project: Some(project.into()),
                kind: kind.map(|k| serde_json::from_value(json!(k))).transpose().map_err(broken)?,
                after: ask.get("after").map(str::to_string),
                limit: Some(ask.limit()? as u32),
            })
            .map_err(told)?;
        let mask = self.voice_mask()?;
        let items: Vec<Value> = found
            .hits
            .iter()
            .map(|h| {
                let mut row = pick(h, &["key", "kind", "id", "title", "at_ms", "report_id"]);
                row.insert("excerpt".into(), whole_words(&mask.text(&h.excerpt)).into());
                Value::Object(row)
            })
            .collect();
        Ok(json!({ "items": items, "next": found.next }))
    }

    fn voice_record(&self, project: &str, key: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["after"])?;
        let doc = self.records_open(project, key).map_err(told)?;
        let mut out = pick(&doc.hit, &["key", "kind", "id", "title", "at_ms", "report_id"]);
        out.extend(text_page(ask, &self.voice_mask()?.text(&doc.body))?);
        Ok(Value::Object(out))
    }

    // ───────────── 착지·CI ─────────────

    fn voice_landings(&self, project: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&[])?;
        let (open, closed) = self.db.landing_list(project, 10).map_err(broken)?;
        let row = |w: &crate::db::LandingRow| {
            let rec = self.load(project, &w.thread).ok();
            json!({
                "thread": w.thread,
                "title": rec.as_ref().map(|r| r.title.clone()),
                "repo": w.repo,
                "candidate": w.candidate,
                "base_commit": w.base,
                "issued_ms": w.issued_ms,
                "closed_ms": w.closed_ms,
                "merged": rec.as_ref().and_then(|r| r.task_clean.merged_main.clone()),
            })
        };
        let ready: Vec<Value> = self
            .unfinished_threads_of(project)
            .map_err(told)?
            .iter()
            .filter(|t| t.stage == Some(aaa_proto::ThreadStage::MergeReady))
            .map(brief_row)
            .collect();
        Ok(json!({
            "open": open.iter().map(row).collect::<Vec<_>>(),
            "ready": ready,
            "recent": closed.iter().map(row).collect::<Vec<_>>(),
        }))
    }

    fn voice_ci(&self, project: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&[])?;
        let items = self.ci_states(project).map_err(told)?;
        let failing = items.iter().filter(|i| i["failing"] == true).count();
        let say = match (items.len(), failing) {
            (0, _) => "CI를 감시하는 자동화가 없다.".to_string(),
            (_, 0) => "감시하는 branch의 CI에 실패가 없다.".to_string(),
            (_, n) => format!("CI가 실패한 branch가 {n}개다."),
        };
        Ok(json!({ "items": items, "say": say }))
    }

    // ───────────── 자동화·알림함·배포 ─────────────

    fn voice_automations(&self, project: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["limit", "after"])?;
        let run = |r: &Option<aaa_proto::RoutineRun>| {
            json!(r.as_ref().map(|r| pick(r, &["at_ms", "status", "detail", "thread"])))
        };
        let items = self
            .routines(project)
            .map_err(told)?
            .iter()
            .map(|r| {
                let mut row = pick(
                    r,
                    &[
                        "short_id",
                        "name",
                        "title",
                        "trigger",
                        "action",
                        "schedule",
                        "machine",
                        "enabled",
                        "approved",
                        "start_approved",
                        "command_approval_reason",
                        "last_run_ms",
                        "next_run_ms",
                        "today",
                        "max_per_day",
                        "skipped",
                        "no_coordinator",
                        "error",
                    ],
                );
                row.insert("last_result".into(), run(&r.last_result));
                row.insert("last_skip".into(), run(&r.last_skip));
                (r.name.clone(), Value::Object(row))
            })
            .collect();
        Ok(Value::Object(page(ask, items)?))
    }

    fn voice_automation_runs(&self, project: &str, id: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["limit", "after"])?;
        let all = self.routines(project).map_err(told)?;
        let rule = all.iter().find(|r| r.name == id || r.short_id.as_deref() == Some(id));
        // 지운 규칙의 옛 실행도 이름으로 본다
        let name = rule.map_or(id, |r| r.name.as_str());
        let (runs, older) = self.db.automation_executions(project, Some(name), ask.get("after")).map_err(broken)?;
        if runs.is_empty() && rule.is_none() {
            return Err(missing(format!("그 자동화가 없다: {id}")));
        }
        let limit = ask.limit()?;
        let more = runs.len() > limit;
        let items: Vec<Value> = runs
            .iter()
            .take(limit)
            .map(|r| {
                Value::Object(pick(
                    r,
                    &[
                        "id",
                        "created_at_ms",
                        "updated_at_ms",
                        "state",
                        "stage",
                        "reason",
                        "thread",
                        "repo",
                        "task",
                        "report",
                        "outcome",
                    ],
                ))
            })
            .collect();
        let next = if more { runs.get(limit - 1).map(|r| r.id.clone()) } else { older };
        Ok(json!({ "name": name, "items": items, "next": next }))
    }

    fn voice_inbox(&self, project: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["all", "limit", "after"])?;
        let all = ask.one_of("all", &["1"])?.is_some();
        let mut items = self.inbox_items(project, all).map_err(told)?;
        items.sort_by_key(|i| std::cmp::Reverse(i.created_at_ms));
        let items = items.iter().map(|i| (i.display_id().to_string(), Value::Object(inbox_row(i)))).collect();
        Ok(Value::Object(page(ask, items)?))
    }

    fn voice_inbox_item(&self, project: &str, id: &str, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["after"])?;
        let items = self.inbox_items(project, true).map_err(told)?;
        let item =
            items.iter().find(|i| i.display_id() == id).ok_or_else(|| missing(format!("그 알림이 없다: {id}")))?;
        let mut out = inbox_row(item);
        out.extend(text_page(ask, &self.voice_mask()?.text(&item.body))?);
        Ok(Value::Object(out))
    }

    async fn voice_deploys(self: &Arc<Self>, ask: &Ask) -> Result<Value, VoiceError> {
        ask.only(&["project"])?;
        let names: Vec<String> = match ask.get("project") {
            Some(p) => {
                self.project_dir(p).map_err(told)?;
                vec![p.into()]
            }
            None => self.active_projects().into_iter().map(|p| p.name).collect(),
        };
        let (mut rollouts, mut jobs) = (Vec::new(), Vec::new());
        for name in &names {
            for r in self.rollouts_of(name).map_err(told)? {
                let mut row =
                    pick(&r, &["id", "state", "version", "commit", "restart", "error", "created_ms", "updated_ms"]);
                row.insert("project".into(), json!(name));
                row.insert(
                    "steps".into(),
                    r.steps
                        .iter()
                        .map(|s| Value::Object(pick(s, &["machine", "phase", "completed", "started_ms"])))
                        .collect(),
                );
                rollouts.push(Value::Object(row));
            }
            for j in self.deployment_jobs_of(name).await.map_err(told)? {
                let mut row = pick(&j, &["id", "machine", "work", "state", "error", "created_ms", "updated_ms"]);
                row.insert("project".into(), json!(name));
                jobs.push(Value::Object(row));
            }
        }
        Ok(json!({ "rollouts": rollouts, "jobs": jobs }))
    }
}

/// 알림 한 줄. 대상이 계정 별칭이나 안에서 쓰는 머신 번호인 것은 싣지 않는다
fn inbox_row(i: &aaa_proto::InboxItem) -> Map<String, Value> {
    let mut row = pick(i, &["event", "summary", "seen", "done", "created_at_ms", "done_at_ms"]);
    row.insert("id".into(), json!(i.display_id()));
    row.insert("kind".into(), json!(i.item_kind));
    if !matches!(i.item_kind.as_str(), "account" | "agy-login") {
        row.insert("subject".into(), json!(i.subject));
    }
    row
}
