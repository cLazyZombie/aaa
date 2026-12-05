//! 새 workspace의 Git checkout을 선택한 머신에 준비한 뒤 프로젝트 설정에 더한다.
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
    time::Duration,
};

use aaa_proto::{AgentRequest, AgentResponse, ErrorBody, ProjectStatus, REPO_CLONE_FEATURE, REPO_CLONE_TIMEOUT};
use serde::{Deserialize, Serialize};

use crate::{
    Host,
    orch::{PROJECT_TOML, internal, write_atomic},
    project::{ProjectSettings, Repo},
    task_repo::repo_name,
};

const KIND: &str = "repo-clone";
const RETRY: Duration = Duration::from_secs(300);

type Registry = BTreeMap<String, Option<Pending>>;

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Pending {
    source: Option<Source>,
    // 수동으로 등록한 경로도 포함한다. 나중에 사용자가 뺀 경로를 다시 등록하지 않는다.
    registered: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Source {
    machine: String,
    path: String,
}

struct Target {
    key: String,
    root: String,
    machine: Option<String>,
}

fn key(project: &str) -> String {
    format!("{KIND}:{project}")
}

fn repo_groups(repos: &[Repo]) -> BTreeMap<&str, Vec<&Repo>> {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for repo in repos {
        if let Some(name) = repo_name(&repo.path) {
            groups.entry(name).or_default().push(repo);
        }
    }
    groups
}

impl Host {
    /// 머신을 지정하지 않은 Git 감시는 자동 복제로 사본이 늘어도 원본 위치를 사용한다.
    pub(crate) fn repo_clone_source(&self, project: &str, repo: &str) -> Option<(String, String)> {
        let name = repo_name(repo)?;
        let saved = self.db.meta(&key(project)).ok().flatten()?;
        let mut registry: Registry = serde_json::from_str(&saved).ok()?;
        let source = registry.remove(name).flatten()?.source?;
        Some((source.machine, source.path))
    }

    fn clone_settings(file: &Path) -> Result<(String, ProjectSettings), ErrorBody> {
        let text = match std::fs::read_to_string(file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(internal(e)),
        };
        let table = text.parse().map_err(|e: toml::de::Error| internal(e.message()))?;
        Ok((text, ProjectSettings::from_table(&table)))
    }

    /// 호출부가 프로젝트 설정 잠금을 잡은 상태에서 새로 생긴 이름만 기록한다.
    fn clone_observe(&self, project: &str, repos: &[Repo]) -> Result<Registry, ErrorBody> {
        let groups = repo_groups(repos);
        let saved = self.db.meta(&key(project)).map_err(internal)?;
        let mut registry: Registry = match &saved {
            Some(text) => serde_json::from_str(text).map_err(internal)?,
            None => groups.keys().map(|name| (name.to_string(), None)).collect(),
        };
        registry.retain(|name, _| groups.contains_key(name.as_str()));
        for (name, rows) in groups {
            let Some(pending) = registry.entry(name.to_owned()).or_insert_with(|| Some(Pending::default())) else {
                continue;
            };
            let resolved: Vec<_> = rows.iter().filter_map(|r| self.clone_source(r)).collect();
            pending.registered.extend(resolved.iter().map(|s| s.machine.clone()));
            if pending.source.as_ref().is_none_or(|s| !resolved.contains(s)) {
                pending.source = match (rows.len(), resolved.as_slice()) {
                    (1, [only]) => Some(only.clone()),
                    _ => None,
                };
            }
        }
        self.save_clone_registry(project, saved.as_deref(), &registry)?;
        Ok(registry)
    }

    fn save_clone_registry(&self, project: &str, old: Option<&str>, registry: &Registry) -> Result<(), ErrorBody> {
        let encoded = serde_json::to_string(registry).map_err(internal)?;
        if old != Some(&encoded) {
            self.db.set_meta(&key(project), &encoded).map_err(internal)?;
        }
        Ok(())
    }

    fn clone_source(&self, repo: &Repo) -> Option<Source> {
        let machine = self.resolve_machine(repo.machine.as_deref()).ok()?;
        Some(Source { machine, path: repo.path.clone() })
    }

    /// CLI·웹 설정 변경 직전에도 관측해 첫 tick 전에 추가한 저장소를 놓치지 않는다.
    pub(crate) fn repo_clone_before_edit(&self, project: &str, path: &Path) -> Result<(), ErrorBody> {
        if !self.cfg.projects.repo_clone_roots.is_empty() {
            self.clone_observe(project, &Self::clone_settings(path)?.1.repos)?;
        }
        Ok(())
    }

    pub(crate) fn repo_clone_baseline(&self) {
        if !self.cfg.projects.repo_clone_roots.is_empty() {
            let _guard = PROJECT_TOML.lock().unwrap();
            for (project, dir) in self.project_directories() {
                if let Err(e) = self.repo_clone_before_edit(&project, &aaa_config::project_settings_file(&dir)) {
                    tracing::warn!(%project, "저장소 복제 기준을 읽지 못했다: {}", e.message);
                }
            }
        }
    }

    pub(crate) fn repo_clone_tick(self: &Arc<Self>, project: &str) {
        if self.cfg.projects.repo_clone_roots.is_empty() || !self.watch_claim(KIND, project, Duration::ZERO) {
            return;
        }
        let h = self.clone();
        let p = project.to_owned();
        tokio::spawn(async move {
            let task = {
                let h = h.clone();
                let p = p.clone();
                tokio::spawn(async move { h.repo_clone_pass(&p).await })
            };
            match task.await {
                Ok(Ok(())) => h.inbox_finish_where(&p, |i| i.item_kind == KIND && i.event == "복제 설정 오류"),
                Ok(Err(e)) => h.inbox_once(&p, KIND, "저장소", "복제 설정 오류", &e.message),
                Err(e) => tracing::error!(project = %p, "저장소 자동 등록 작업 실패: {e}"),
            }
            h.watch_finished(KIND, &p);
        });
    }

    async fn repo_clone_pass(self: &Arc<Self>, project: &str) -> Result<(), ErrorBody> {
        let dir = self.project_dir(project)?;
        let registry = {
            let _guard = PROJECT_TOML.lock().unwrap();
            self.clone_observe(project, &Self::clone_settings(&aaa_config::project_settings_file(&dir))?.1.repos)?
        };
        // 머신 하나에서 한 번에 한 저장소를 받는다. 다른 머신의 큰 clone을 기다리지 않는다.
        let mut destinations = BTreeMap::<_, Target>::new();
        for (key, root) in &self.cfg.projects.repo_clone_roots {
            let machine = self.resolve_machine(Some(key)).ok();
            let id = (machine.is_none(), machine.as_deref().unwrap_or(key).to_owned());
            let target = Target { key: key.clone(), root: root.clone(), machine };
            // 같은 기기를 이름과 ID로 적었으면 이름이 바뀌어도 남는 ID 설정이 우선이다.
            if id.1 == *key {
                destinations.insert(id, target);
            } else {
                destinations.entry(id).or_insert(target);
            }
        }
        let mut jobs = tokio::task::JoinSet::new();
        let mut active = BTreeSet::new();
        for (_, target) in destinations {
            let plans: Vec<_> = registry
                .iter()
                .filter_map(|(name, pending)| {
                    let pending = pending.as_ref()?;
                    if target.machine.as_ref().is_some_and(|mid| pending.registered.contains(mid)) {
                        return None;
                    }
                    Some((name.clone(), pending.source.clone()))
                })
                .collect();
            if plans.is_empty() {
                continue;
            }
            active.extend(plans.iter().map(|(name, _)| format!("{name} @{}", target.key)));
            let h = self.clone();
            let project = project.to_owned();
            jobs.spawn(async move {
                for (name, source) in plans {
                    h.repo_clone_one(&project, &name, source.as_ref(), &target).await;
                }
            });
        }
        for notice in self.db.inbox_list(Some(project), false).map_err(internal)? {
            if notice.item_kind == KIND
                && matches!(notice.event.as_str(), "복제 대기" | "복제 중" | "복제 실패")
                && !active.contains(&notice.subject)
            {
                self.clone_notice(project, &notice.subject, "복제 중단", "현재 설정에서 복제할 항목이 빠졌다");
            }
        }
        while let Some(result) = jobs.join_next().await {
            result.map_err(internal)?;
        }
        Ok(())
    }

    fn clone_notice(&self, project: &str, subject: &str, event: &str, detail: &str) {
        let detail: String = detail.chars().take(300).collect();
        if self
            .db
            .inbox_latest(Some(project), KIND, subject)
            .is_ok_and(|last| last.is_some_and(|i| i.event == event && i.summary == detail))
        {
            return;
        }
        self.inbox_finish_where(project, |i| i.item_kind == KIND && i.subject == subject);
        self.inbox_add(project, KIND, subject, event, &detail);
        self.flow_project(project, "repo_clone", Some(subject.into()), event);
    }

    fn clone_conn(&self, machine: Option<&str>) -> Result<crate::AgentConn, &'static str> {
        let mid = machine.ok_or("등록된 머신을 기다린다")?;
        let conn = self.conn_of(mid).ok_or("머신 연결을 기다린다")?;
        if !self.machine_feature(mid, REPO_CLONE_FEATURE) {
            return Err("저장소 복제를 지원하는 agent 업데이트를 기다린다");
        }
        Ok(conn)
    }

    async fn repo_clone_one(&self, project: &str, name: &str, source: Option<&Source>, target: &Target) {
        let subject = format!("{name} @{}", target.key);
        let Some(source) = source else {
            self.clone_notice(project, &subject, "복제 대기", "등록한 원본 checkout을 하나로 확인할 수 없다");
            return;
        };
        let connections = self
            .clone_conn(Some(&source.machine))
            .and_then(|from| self.clone_conn(target.machine.as_deref()).map(|to| (from, to)));
        let (from, to) = match connections {
            Ok(connections) => connections,
            Err(reason) => {
                self.clone_notice(project, &subject, "복제 대기", reason);
                return;
            }
        };
        let retry_key = format!("{project}/{subject}");
        if !self.watch_claim(KIND, &retry_key, RETRY) {
            return;
        }
        self.clone_notice(project, &subject, "복제 중", "원본 Git origin을 확인하고 지정한 머신에 받는 중이다");
        let result = async {
            if !self.repo_clone_needed(project, name, source, target)? {
                return Ok(false);
            }
            let response = from.request(AgentRequest::RepoOrigin { path: source.path.clone() }).await?;
            let AgentResponse::RepoOrigin { origin } = response else {
                return Err(internal("Git origin 응답이 아니다"));
            };
            if !self.repo_clone_needed(project, name, source, target)? {
                return Ok(false);
            }
            let response = to
                .request_timeout(
                    AgentRequest::RepoClone { root: target.root.clone(), name: name.into(), origin },
                    REPO_CLONE_TIMEOUT,
                )
                .await?;
            let AgentResponse::RepoCloned { path } = response else {
                return Err(internal("저장소 복제 응답이 아니다"));
            };
            self.repo_clone_register(project, name, source, target, &path)
        }
        .await;
        match result {
            Ok(true) => self.clone_notice(project, &subject, "복제 완료", "프로젝트 저장소에 등록했다"),
            Ok(false) => {
                self.clone_notice(project, &subject, "복제 중단", "등록하는 동안 프로젝트 또는 저장소 설정이 바뀌었다")
            }
            Err(e) => self.clone_notice(project, &subject, "복제 실패", &e.message),
        }
        self.watch_finished(KIND, &retry_key);
    }

    fn repo_clone_needed(
        &self,
        project: &str,
        name: &str,
        source: &Source,
        target: &Target,
    ) -> Result<bool, ErrorBody> {
        let Some(mid) = target.machine.as_deref() else { return Ok(false) };
        let _guard = PROJECT_TOML.lock().unwrap();
        let dir = self.project_dir(project)?;
        if !self.project_status(project).is_active() || self.resolve_machine(Some(&target.key)).as_deref() != Ok(mid) {
            return Ok(false);
        }
        let (_, settings) = Self::clone_settings(&aaa_config::project_settings_file(&dir))?;
        let registry = self.clone_observe(project, &settings.repos)?;
        Ok(registry
            .get(name)
            .and_then(Option::as_ref)
            .is_some_and(|p| p.source.as_ref() == Some(source) && !p.registered.contains(mid)))
    }

    fn repo_clone_register(
        &self,
        project: &str,
        name: &str,
        source: &Source,
        target: &Target,
        path: &str,
    ) -> Result<bool, ErrorBody> {
        if repo_name(path) != Some(name)
            || path.starts_with("~/")
            || aaa_config::work_root::validate(path, false).is_err()
        {
            return Err(internal("agent가 돌려준 저장소 경로가 올바르지 않다"));
        }
        let Some(mid) = target.machine.as_deref() else { return Ok(false) };
        let _guard = PROJECT_TOML.lock().unwrap();
        let dir = self.project_dir(project)?;
        if self.project_status(project) != ProjectStatus::Active
            || self.resolve_machine(Some(&target.key)).as_deref() != Ok(mid)
        {
            return Ok(false);
        }
        let file = aaa_config::project_settings_file(&dir);
        let (text, settings) = Self::clone_settings(&file)?;
        let Some(original) = settings.repos.iter().find(|r| self.clone_source(r).as_ref() == Some(source)) else {
            return Ok(false);
        };
        let mut registry = self.clone_observe(project, &settings.repos)?;
        let Some(pending) = registry.get_mut(name).and_then(Option::as_mut) else { return Ok(false) };
        if pending.source.as_ref() != Some(source) {
            return Ok(false);
        }
        if settings.repos.iter().any(|r| {
            repo_name(&r.path) == Some(name) && self.resolve_machine(r.machine.as_deref()).as_deref() == Ok(mid)
        }) {
            return Ok(true);
        }
        if pending.registered.contains(mid) {
            return Ok(false);
        }
        let copy = Repo { path: path.to_owned(), machine: Some(self.machine_name(mid)) };
        let edited = crate::project::copy_repo_in(&text, original, &copy, crate::project::repos_table(&file))
            .map_err(internal)?;
        if file != aaa_config::project_settings_file(&dir) || std::fs::read_to_string(&file).map_err(internal)? != text
        {
            return Ok(false);
        }
        write_atomic(&file, edited.as_bytes()).map_err(internal)?;
        pending.registered.insert(mid.to_owned());
        self.save_clone_registry(project, None, &registry)?;
        self.db.audit("repo-clone", "project_set", &format!("{project} repos.add={path}@{}", self.machine_name(mid)));
        let _ = self.task_events.send((project.into(), "repo-clone".into()));
        self.tick_wake.notify_one();
        Ok(true)
    }
}
