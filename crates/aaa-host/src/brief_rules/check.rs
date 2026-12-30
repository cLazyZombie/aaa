//! 시작 판정만 수행한다. 작업 생성·식별 번호 발급·사본 쓰기·알림은 하지 않는다.
use super::*;
use crate::{Host, coord::TaskStartText, tasks};
use aaa_proto::{ErrorBody, TaskView};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Default)]
pub struct RulesCheck {
    pub cap: usize,
    pub errors: Vec<String>,
    pub rows: Vec<Row>,
    pub task: Option<String>,
    pub why: Option<String>,
    pub preview: Option<Row>,
}

#[derive(Serialize, Deserialize)]
pub struct Row {
    pub repo: Option<String>,
    pub phase: String,
    pub chars: usize,
    pub selected: BTreeMap<String, usize>,
    pub reference: Vec<String>,
    pub no_phase: Vec<String>,
    pub overflow: BTreeMap<String, usize>,
    pub duplicate: Vec<String>,
}

impl Host {
    pub(crate) fn rules_check(&self, project: &str, id: Option<&str>) -> Result<RulesCheck, ErrorBody> {
        let dir = self.project_dir(project)?;
        let mut check =
            RulesCheck { cap: self.cfg.projects.brief_memory_chars, task: id.map(str::to_owned), ..Default::default() };
        let load = || -> Result<Option<TaskView>> {
            let Some(id) = id else { return Ok(None) };
            let key = self.db.task_long_id(project, id)?.context("등록된 할 일 ID가 필요하다")?;
            let text = std::fs::read_to_string(dir.join("TASKS.md")).context("TASKS.md 읽기 실패")?;
            let task = tasks::parse(&text)
                .into_iter()
                .find(|t| t.id.as_deref() == Some(&key))
                .context("TASKS.md에 없는 할 일이다")?;
            Ok(Some(task))
        };
        let task = match load() {
            Ok(t) => t,
            Err(e) => {
                check.errors.push(format!("{e:#}"));
                None
            }
        };
        if let Err(e) = check.scan(&dir, task.as_ref()) {
            check.errors.push(format!("{e:#}"));
        }
        Ok(check)
    }
}

impl RulesCheck {
    fn scan(&mut self, dir: &Path, task: Option<&TaskView>) -> Result<()> {
        let instructions = std::fs::read_to_string(dir.join("PROJECT.md")).context("PROJECT.md 읽기 실패")?;
        let files = memory(dir)?;
        let mut sizes = BTreeMap::new();
        let mut unscoped = BTreeSet::new();
        let mut invalid = false;
        for (name, text) in &files {
            match parse(text) {
                Ok((meta, body)) => {
                    sizes.insert(name.clone(), body.chars().count());
                    if meta.phases.is_empty() && meta.paths.is_empty() && !meta.required {
                        unscoped.insert(name.clone());
                    }
                }
                Err(e) => {
                    self.errors.push(format!("memory/{name}: {e:#}"));
                    invalid = true;
                }
            }
        }
        for name in required(&instructions)? {
            if !files.iter().any(|(file, _)| file == name) {
                self.errors.push(format!("필수 memory 파일 없음: {name}"));
                invalid = true;
            }
        }
        if invalid {
            return Ok(());
        }
        let settings = crate::project::ProjectSettings::load(dir);
        let repos: BTreeSet<_> = settings.repos.iter().map(|r| crate::brief_text::repo_leaf(&r.path)).collect();
        let cap = self.cap;
        let row = |repo: Option<&str>, text: &str, stage: &str| -> Result<Row> {
            // 헤더와 경로 등은 memory 선별에 쓰이지 않는다. 실제 plan과 같은 순서·분류·상한을 적용한다.
            let p = plan_for(
                BriefInput {
                    project: "",
                    title: "",
                    goal: "",
                    repos: &[],
                    uploads_path: "",
                    remote: false,
                    machine: "",
                    repo,
                    attachments: 0,
                    guide: THREAD_GUIDE,
                    instructions: &instructions,
                    memory_index: "",
                    memory_files: &files,
                    memory_cap: cap,
                    task: text,
                    restart: false,
                    summary: "",
                    auto_mode: false,
                },
                true,
                stage,
            )?;
            let mut row = Row {
                repo: repo.map(str::to_owned),
                phase: p.phase,
                chars: p.memory_chars,
                selected: p
                    .selected
                    .into_iter()
                    .map(|n| {
                        let len = sizes[&n];
                        (n, len)
                    })
                    .collect(),
                reference: vec![],
                no_phase: vec![],
                overflow: BTreeMap::new(),
                duplicate: vec![],
            };
            for (name, reason) in p.reasons {
                match reason.as_str() {
                    "reference" if sizes[&name] > 0 => {
                        if unscoped.contains(&name) {
                            row.no_phase.push(name.clone());
                        }
                        row.reference.push(name);
                    }
                    "duplicate" => row.duplicate.push(name),
                    "overflow" => {
                        row.overflow.insert(name.clone(), sizes[&name]);
                    }
                    _ => {}
                }
            }
            Ok(row)
        };
        for repo in std::iter::once(None).chain(repos.into_iter().map(Some)) {
            for stage in PHASES {
                match row(repo, "", stage) {
                    Ok(r) => self.rows.push(r),
                    Err(e) => self.errors.push(format!("{} {stage}: {e:#}", repo.unwrap_or(tasks::REPO_DIR))),
                }
            }
        }
        if let Some(t) = task {
            let mut start = crate::orch::StartArgs::default();
            TaskStartText { title: String::new(), task: String::new() }.apply(&mut start, t);
            let (stage, why) = phase(&start.task, "")?;
            self.why = Some(why);
            self.preview = Some(row(t.repo.as_deref().filter(|r| *r != tasks::REPO_DIR), &start.task, stage)?);
        }
        Ok(())
    }
}
