//! 목록과 용량은 원장·보관 참조를 프로젝트마다 한 번만 읽고, 사본의 크기는 기억한 것(`library_files`)에서 가져온다.
//! 첨부 원문·해시는 읽지 않으며 live 폴더만 기존 안전한 순회로 현재 크기를 구한다.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aaa_proto::{ArchivedTask, ErrorBody, LibraryReport};

use crate::db::{LibraryCatalog, LibraryReportRow};
use crate::library::safe_rel;
use crate::library_files::{CopyFiles, Present};
use crate::library_publish::{io_error, thread_numbers};
use crate::orch::ThreadRec;
use crate::{Host, orch::internal};

/// 완료 기록의 작업 ID와 보고 본문 경로는 이력이다. library 첨부만 사본을 보호한다.
pub(crate) fn referenced_names(rows: &[ArchivedTask]) -> HashSet<String> {
    let mut names = HashSet::new();
    let mut body = |text: &str| {
        for path in crate::task_attach::refs(text) {
            if let Some((name, _)) = path.strip_prefix("library/").and_then(|p| p.split_once('/')) {
                names.insert(name.to_string());
            }
        }
    };
    for row in rows {
        body(&row.body);
        for h in &row.history {
            if let Some(text) = &h.before {
                body(text);
            }
            if let Some(text) = &h.after {
                body(text);
            }
        }
    }
    names
}

/// 한 프로젝트의 보고서 목록과 용량을 셈하는 자료. 요청마다 새로 읽는 것은 원장과 이름 목록뿐이다.
pub(crate) struct ProjectLibrary {
    pub project: String,
    pub dir: PathBuf,
    pub catalog: LibraryCatalog,
    threads: HashMap<String, serde_json::Result<ThreadRec>>,
    /// 완료 보관의 (thread, 저장소)
    archived_repos: Vec<(String, String)>,
    /// 완료 보관이 첨부로 가리키는 이름. 읽지 못했으면 None이고, 그때는 모든 사본을 보호한다.
    pub referenced: Option<HashSet<String>>,
    /// 정리까지 끝난 thread. 여기 없는 t- 보고는 진행 중이거나 읽지 못한 것이라 보호한다.
    pub resolved: HashSet<String>,
    /// 살아 있는 판 → 그 보고 이름
    pub sources: HashMap<String, String>,
    /// 목록(manifest)이나 사본 폴더가 있는 이름
    pub names: BTreeMap<String, Present>,
    pub files: HashMap<String, Arc<CopyFiles>>,
    /// `library/` 폴더의 이름을 읽지 못한 까닭
    unreadable: Option<ErrorBody>,
}

impl ProjectLibrary {
    pub(crate) fn updated(&self, name: &str) -> u64 {
        self.catalog
            .rows
            .get(name)
            .map_or_else(|| self.files.get(name).and_then(|f| f.manifest_ms).unwrap_or(0), |row| row.updated)
    }

    /// 최신 이름의 보고서 목록에 보이는가(판 번호로 예약한 이름은 보관함에서만 따로 보인다)
    pub(crate) fn listed(&self, name: &str) -> bool {
        safe_rel(name)
            && !self.catalog.reserved.contains(name)
            && self.files.get(name).is_some_and(|f| f.manifest_ms.is_some())
    }

    pub(crate) fn versions(&self, source: &str) -> &[String] {
        self.catalog.versions.get(source).map_or(&[], Vec::as_slice)
    }

    /// 전체 삭제를 막는 값: 진행 중 thread이거나 완료 보관이 이름·판을 가리킨다.
    fn busy(&self, source: &str) -> bool {
        (source.starts_with("t-") && !self.resolved.contains(source))
            || self
                .referenced
                .as_ref()
                .is_none_or(|names| names.contains(source) || self.versions(source).iter().any(|v| names.contains(v)))
    }

    /// 용량을 셀 수 있는가. 한 사본이라도 읽지 못했으면 틀린 합계로 정리하지 않게 실패한다.
    pub(crate) fn countable(&self) -> Result<(), ErrorBody> {
        if let Some(error) = &self.unreadable {
            return Err(error.clone());
        }
        match self.names.keys().find_map(|name| Some((name, self.files.get(name)?.error.as_ref()?))) {
            Some((name, error)) => Err(internal(format!("보고서 사본 {name}을 읽지 못했다: {error}"))),
            None => Ok(()),
        }
    }

    fn history_size(&self, source: &str) -> u64 {
        self.versions(source).iter().filter_map(|id| self.files.get(id)).map(|f| f.version_size()).sum()
    }

    fn source_thread(&self, name: &str, row: Option<&LibraryReportRow>) -> Option<String> {
        row.and_then(|r| r.from_thread.clone())
            .or_else(|| thread_numbers(name).into_iter().find(|t| self.catalog.threads.contains_key(t)))
    }
}

/// `threads/*.files.json`과 `library/`의 이름. 파일은 열지 않는다.
fn copy_names(dir: &Path) -> Result<(BTreeMap<String, Present>, Option<ErrorBody>), ErrorBody> {
    let mut names: BTreeMap<String, Present> = BTreeMap::new();
    for e in std::fs::read_dir(dir.join("threads")).map_err(io_error)? {
        let e = e.map_err(io_error)?;
        if let Some(name) = e.file_name().to_str().and_then(|s| s.strip_suffix(".files.json")) {
            names.entry(name.to_string()).or_default().manifest = true;
        }
    }
    let root = dir.join("library");
    // 목록은 manifest만으로 보일 수 있다. 사본 폴더를 읽지 못한 것은 용량을 셀 때 실패로 알린다.
    let unreadable = match root.exists().then(|| std::fs::read_dir(&root)) {
        None => None,
        Some(Err(e)) => Some(io_error(e)),
        Some(Ok(entries)) => {
            let mut failed = None;
            for e in entries {
                match e {
                    Ok(e) => names.entry(e.file_name().to_string_lossy().into_owned()).or_default().dir = true,
                    Err(e) => failed = Some(io_error(e)),
                }
            }
            failed
        }
    };
    names.retain(|name, _| !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\']));
    Ok((names, unreadable))
}

pub(crate) fn thread_records(threads: &HashMap<String, String>) -> HashMap<String, serde_json::Result<ThreadRec>> {
    threads.iter().map(|(id, json)| (id.clone(), serde_json::from_str(json))).collect()
}

impl Host {
    /// 사본을 모두 디스크에서 다시 읽어 기억을 고친다. 오래 걸리므로 `library_ops` 밖에서 부른다.
    /// 그 뒤 잠금 안에서는 그사이 바뀐 사본만 다시 읽는다.
    pub(crate) fn library_rescan(&self) -> Result<(), ErrorBody> {
        for (project, dir) in self.project_directories() {
            let (names, _) = copy_names(&dir)?;
            self.library_files.read(&project, &dir, &names.iter().map(|(n, p)| (n.as_str(), *p)).collect(), true);
        }
        Ok(())
    }

    pub(crate) fn project_library(&self, project: &str) -> Result<ProjectLibrary, ErrorBody> {
        let dir = self.project_dir(project)?;
        // 이름을 원장보다 먼저 읽는다. 회수는 `library_ops` 없이 판을 만들므로, 반대로 읽으면 그사이 생긴 판이 원장에 없는 사본으로 보여
        // 보호에서 빠진다.
        let (names, unreadable) = copy_names(&dir)?;
        #[cfg(test)]
        if let Some(hook) = self.library_files.after_names.lock().unwrap().take() {
            hook();
        }
        let catalog = self.db.library_catalog(project).map_err(internal)?;
        // 보관을 읽지 못하면 예전 protected_copy처럼 모두 보호한다.
        let unread = |error: &anyhow::Error| {
            aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
        };
        let referenced =
            self.db.archive_with_library(project).inspect_err(unread).ok().as_deref().map(referenced_names);
        let archived_repos = self.db.archive_repos(project).inspect_err(unread).unwrap_or_default();
        let threads = thread_records(&catalog.threads);
        let resolved = threads
            .iter()
            .filter_map(|(id, rec)| {
                let rec = rec
                    .as_ref()
                    .inspect_err(|error| {
                        aaa_common::diagnostic::observe(*error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                    })
                    .ok()?;
                (aaa_proto::valid_thread(id) && !rec.protects_report_copy()).then(|| id.clone())
            })
            .collect();
        let sources: HashMap<_, _> = catalog
            .versions
            .iter()
            .flat_map(|(source, ids)| ids.iter().map(move |id| (id.clone(), source.clone())))
            .collect();
        let wanted = sources
            .keys()
            .map(|n| (n.as_str(), Present::default()))
            .chain(names.iter().map(|(n, p)| (n.as_str(), *p)))
            .collect();
        let files = self.library_files.read(project, &dir, &wanted, false);
        Ok(ProjectLibrary {
            project: project.to_string(),
            dir,
            catalog,
            threads,
            archived_repos,
            referenced,
            resolved,
            sources,
            names,
            files,
            unreadable,
        })
    }

    pub(crate) fn project_libraries(&self) -> Result<Vec<ProjectLibrary>, ErrorBody> {
        self.project_directories().into_iter().map(|(project, _)| self.project_library(&project)).collect()
    }

    pub(crate) fn library_reports(&self, project: Option<&str>, reveal: bool) -> Result<Vec<LibraryReport>, ErrorBody> {
        let libraries = match project {
            Some(p) => vec![self.project_library(p)?],
            None => self.project_libraries()?,
        };
        let mut reports = Vec::new();
        for library in &libraries {
            reports.extend(self.project_reports(library, reveal)?);
        }
        reports.sort_by(|a, b| {
            b.updated_at_ms
                .cmp(&a.updated_at_ms)
                .then_with(|| a.project.cmp(&b.project))
                .then_with(|| aaa_proto::cmp_short_ids(&a.name, &b.name))
        });
        Ok(reports)
    }

    pub(crate) fn project_reports(
        &self,
        library: &ProjectLibrary,
        reveal: bool,
    ) -> Result<Vec<LibraryReport>, ErrorBody> {
        let ProjectLibrary { project, dir, catalog, .. } = library;
        let repos = report_repos(dir, &library.threads, &library.archived_repos)?;
        let mut links = HashMap::new();
        if reveal {
            // DB는 최신 순서다. 폐기된 최신 링크도 그대로 보인다.
            for link in self.db.library_links(Some(project)).unwrap_or_default() {
                links.entry(link.thread.clone()).or_insert(link);
            }
        }
        let view = |name: &str, source: &str, archived: bool| {
            let row = catalog.rows.get(name);
            let live = row.is_some_and(|r| r.live.is_some());
            let (size, problem) = if live {
                match self.report_manifest(dir, project, name) {
                    Ok(files) => {
                        (files.iter().filter(|f| !f.on_agent && safe_rel(&f.path)).map(|f| f.size).sum(), None)
                    }
                    Err(e) => (0, Some(e.message)),
                }
            } else {
                (library.files.get(name).map_or(0, |f| f.listed_safe), None)
            };
            let versions = library.versions(source).to_vec();
            let report_id = if archived { Some(name.to_string()) } else { versions.first().cloned() };
            let from_thread = library.source_thread(name, row);
            LibraryReport {
                repo: from_thread.as_ref().and_then(|id| repos.get(id)).cloned(),
                archived,
                project: project.clone(),
                name: name.into(),
                link: links.get(name).cloned().map(|r| self.link_view_summary(r, size, report_id.clone())),
                report_id,
                versions,
                history_size: library.history_size(source),
                size,
                updated_at_ms: library.updated(name),
                live,
                problem,
                to_user: row.is_some_and(|r| r.to_user),
                title: row.and_then(|r| r.title.clone()),
                unseen: row.is_some_and(|r| r.unseen()),
                busy: library.busy(source),
                from_thread,
            }
        };
        let mut reports: Vec<_> =
            library.names.keys().filter(|name| library.listed(name)).map(|name| view(name, name, false)).collect();
        // 보관한 특정 판은 최신 이름과 별도로 표시한다. 최신 이름을 정리한 뒤에도 남는다.
        reports.extend(
            catalog.archived.iter().filter_map(|id| library.sources.get(id).map(|source| view(id, source, true))),
        );
        Ok(reports)
    }
}

/// 목록 전체에 한 번만 읽는다. 이미 끝난 thread도 원장에 남아 있어 필터에 포함한다.
pub(crate) fn report_repos(
    dir: &Path,
    threads: &HashMap<String, serde_json::Result<ThreadRec>>,
    archived: &[(String, String)],
) -> Result<HashMap<String, String>, ErrorBody> {
    let text = match std::fs::read_to_string(dir.join("TASKS.md")) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(internal(format!("보고서 저장소: TASKS.md 읽기 실패: {error}"))),
    };
    let mut repos = HashMap::new();
    for (id, rec) in threads {
        let rec = rec.as_ref().map_err(internal)?;
        if let Some(name) = rec.repo.as_deref().and_then(crate::task_repo::repo_name) {
            repos.insert(id.clone(), name.to_string());
        }
    }
    // 보관된 할 일 다음 활성 할 일의 명시된 칸을 우선한다. 칸이 비면 실제 thread 저장소를 유지한다.
    repos.extend(archived.iter().cloned());
    for task in &crate::tasks::parse_board(&text).1 {
        if let (Some(thread), Some(repo)) = (&task.thread, &task.repo) {
            repos.insert(thread.clone(), repo.clone());
        }
    }
    Ok(repos)
}
