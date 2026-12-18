//! manifest 밖에 남은 파일·폴더도 실제 host 사본 용량과 정리 후보에 포함한다.
//! 판끼리 하드링크로 나눈 파일(t-2923)은 한 번만 센다: 사본마다 파일 식별(FileKey)과 크기를 함께 둔다.
use crate::{Host, library::manifest_path, library_publish::io_error, orch::internal};
use aaa_common::file_space::FileKey;
use aaa_proto::ErrorBody;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::Path,
};

pub(crate) struct LibraryCopy {
    pub project: String,
    pub name: String,
    /// 최신 별칭과 그 불변 판은 함께 정리해 별칭이 옛 r 번호로 돌아가지 않게 한다.
    pub family: String,
    /// 이 사본에 매긴 실제 바이트. 다른 사본과 나눈 파일은 가장 최근 사본 하나에만 센다.
    pub size: u64,
    /// 사본의 파일(식별·크기). 같은 식별은 한 번만 들어 있다.
    pub files: Vec<(FileKey, u64)>,
    pub updated_at_ms: u64,
    pub protected: bool,
    pub archived: bool,
    /// 진행 중 thread의 최신 N판·참조된 판 밖의 과거 판이다(판 수 상한으로 정리).
    pub over_cap: bool,
}

/// 사본 묶음이 실제로 차지하는 바이트(같은 파일은 한 번, `skip`의 파일은 빼고).
pub(crate) fn unique_size<'a>(copies: impl IntoIterator<Item = &'a LibraryCopy>, skip: &HashSet<FileKey>) -> u64 {
    let mut seen = HashSet::new();
    copies
        .into_iter()
        .flat_map(|c| c.files.iter())
        .filter(|(key, _)| !skip.contains(key) && seen.insert(*key))
        .map(|(_, size)| *size)
        .sum()
}

fn disk_files(root: &Path, out: &mut Vec<(FileKey, u64)>) -> std::io::Result<()> {
    let meta = match std::fs::symlink_metadata(root) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.is_file() {
        out.push((aaa_common::file_space::file_key(root)?, meta.len()));
        return Ok(());
    }
    if !meta.is_dir() {
        return Ok(());
    }
    for e in std::fs::read_dir(root)? {
        disk_files(&e?.path(), out)?;
    }
    Ok(())
}

/// 보고 판을 가리키는 것(답한 질문 카드, 자동 결정 카드, 만료·폐기 안 된 공유 링크). 진행 중 thread의 판 수 상한에서 남긴다.
pub(crate) fn referenced_versions(host: &Host, project: &str, now: u64) -> Result<HashSet<String>, ErrorBody> {
    let mut names: HashSet<String> =
        host.db.ask_list(project).map_err(internal)?.into_iter().filter_map(|a| a.report_id).collect();
    // 자동 결정 카드의 「보고서 열기」(묶음 질문 일부만 자동 답했으면 답 기록이 아직 없다). 옛 결정의 판은 답 기록이 이미 넣었다.
    // 원장을 읽지 못하면 이 판만 빼고 판 수 상한은 계속 지킨다.
    match host.auto_decisions_raw(project) {
        Ok(decisions) => names.extend(decisions.into_iter().filter_map(|d| d.report_id)),
        Err(e) => tracing::warn!(project=%project, "판 보호를 위해 자동 결정 원장을 읽지 못했다: {}", e.message),
    }
    names.extend(
        host.db
            .library_links(Some(project))
            .map_err(internal)?
            .into_iter()
            .filter(|l| !l.revoked && l.expires > now)
            .map(|l| l.thread),
    );
    // 열린 할 일 본문이 가리키는 판(웹 「할 일에 추가」는 r 판 문서도 링크한다).
    // 읽지 못하면 할 일 링크만 빼고 판 수 상한은 계속 지킨다(상한이 꺼지면 판이 다시 쌓인다).
    let tasks = match std::fs::read(host.project_dir(project)?.join("TASKS.md")) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(project=%project, "할 일 링크 보호를 위해 TASKS.md를 읽지 못했다: {e} (OS {:?})", e.raw_os_error());
            }
            String::new()
        }
    };
    for path in crate::task_attach::refs(&tasks) {
        if let Some((name, _)) = path.strip_prefix("library/").and_then(|p| p.split_once('/')) {
            names.insert(name.to_string());
        }
    }
    Ok(names)
}

impl Host {
    pub(crate) fn library_inventory(&self) -> Result<Vec<LibraryCopy>, ErrorBody> {
        let mut copies = Vec::new();
        // 목록의 busy는 전체 삭제를 막는 값이다. 정리는 참조한 물리 사본만 보호한다.
        let reports = self.library_reports(None, false)?;
        for project in self.projects_all() {
            let p = &project.name;
            let dir = self.project_dir(p)?;
            let catalog = self.db.library_catalog(p).map_err(internal)?;
            let protected_names = self.db.archive_list(p).ok().map(|rows| {
                let mut names = crate::library_catalog::referenced_names(&rows);
                for (source, versions) in &catalog.versions {
                    if names.contains(source) || versions.iter().any(|id| names.contains(id)) {
                        // 이름 참조의 최신 결과와 명시한 r 판을 남기고 최신 별칭의 되돌림도 막는다.
                        names.insert(source.clone());
                        names.extend(versions.first().cloned());
                    }
                }
                names
            });
            let cap = self.library_version_cap();
            // 읽지 못하면 예전처럼 진행 중 thread의 판을 모두 남긴다.
            let referenced = referenced_versions(self, p, aaa_common::util::now_ms())
                .inspect_err(|error| aaa_common::diagnostic::observe(error, "참조를 못 읽어 판을 모두 남긴다"))
                .ok();
            let mut active_sources = HashMap::new();
            let mut names = BTreeSet::new();
            for e in std::fs::read_dir(dir.join("threads")).map_err(io_error)? {
                let e = e.map_err(io_error)?;
                if let Some(name) = e.file_name().to_str().and_then(|s| s.strip_suffix(".files.json")) {
                    names.insert(name.to_string());
                }
            }
            let root = dir.join("library");
            if root.exists() {
                for e in std::fs::read_dir(&root).map_err(io_error)? {
                    names.insert(e.map_err(io_error)?.file_name().to_string_lossy().into_owned());
                }
            }
            let aliases = names.clone();
            for name in names {
                if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
                    continue;
                }
                let target = self.db.report_target(p, &name).map_err(internal)?;
                let source = target.as_ref().map_or(name.as_str(), |v| v.source.as_str());
                let parent = reports.iter().find(|r| &r.project == p && r.name == source && !r.archived);
                let row = catalog.rows.get(&name);
                // live 등록은 외부 원본이다. 불변 판은 실제 host 사본으로 계속 센다.
                if row.is_some_and(|r| r.live.is_some()) {
                    continue;
                }
                let mut files = Vec::new();
                disk_files(&root.join(&name), &mut files).map_err(io_error)?;
                if catalog.reserved.contains(&name) {
                    disk_files(&dir.join("threads").join(format!("{name}.md")), &mut files).map_err(io_error)?;
                }
                let mut seen = HashSet::new();
                files.retain(|(key, _)| seen.insert(*key));
                let updated = row.map(|r| r.updated).or_else(|| parent.map(|r| r.updated_at_ms)).unwrap_or_else(|| {
                    let path =
                        if manifest_path(&dir, &name).exists() { manifest_path(&dir, &name) } else { root.join(&name) };
                    std::fs::metadata(path)
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map_or(0, |t| t.as_millis() as u64)
                });
                // 일하는 수집의 임시 폴더와 출처를 알 수 없는 thread는 보호한다. 숨은 사본도 용량에서 빼지 않는다.
                let active = source.starts_with("t-")
                    && *active_sources
                        .entry(source.to_string())
                        .or_insert_with(|| self.load(p, source).map_or(true, |r| r.protects_report_copy()));
                let latest = target.is_none() || catalog.versions.get(source).and_then(|v| v.first()) == Some(&name);
                // 진행 중 thread는 최신 사본, 최신 N판, 답한 질문·공유 링크가 가리키는 판만 보호한다(t-2923 q-7645).
                let position = catalog.versions.get(source).and_then(|v| v.iter().position(|id| id == &name));
                let thread_keeps = target.is_none()
                    || cap == 0
                    || position.is_none_or(|i| (i as u64) < cap)
                    || referenced.as_ref().is_none_or(|names| names.contains(&name));
                let protected = protected_names.as_ref().is_none_or(|names| names.contains(&name))
                    || name.starts_with('.')
                    || catalog.rows.get(source).is_some_and(|r| r.live.is_some())
                    || (active && thread_keeps);
                let family =
                    if target.is_some() && latest && aliases.contains(source) && !catalog.archived.contains(&name) {
                        source.to_string()
                    } else {
                        name.clone()
                    };
                copies.push(LibraryCopy {
                    family,
                    project: p.clone(),
                    archived: catalog.archived.contains(&name),
                    name,
                    size: 0,
                    files,
                    updated_at_ms: updated,
                    protected,
                    over_cap: active && !thread_keeps,
                });
            }
        }
        // 나눈 파일은 가장 최근 사본에 센다. 오래된 판부터 지우면 그 판에만 있던 바이트가 풀린다.
        let mut owner: HashMap<FileKey, usize> = HashMap::new();
        for (i, copy) in copies.iter().enumerate() {
            for (key, _) in &copy.files {
                owner
                    .entry(*key)
                    .and_modify(|o| {
                        let other = &copies[*o];
                        if (copy.updated_at_ms, &copy.name) > (other.updated_at_ms, &other.name) {
                            *o = i;
                        }
                    })
                    .or_insert(i);
            }
        }
        let mut sizes = vec![0u64; copies.len()];
        for (i, copy) in copies.iter().enumerate() {
            for (key, size) in &copy.files {
                if owner.get(key) == Some(&i) {
                    sizes[i] = sizes[i].saturating_add(*size);
                }
            }
        }
        for (copy, size) in copies.iter_mut().zip(sizes) {
            copy.size = size;
        }
        Ok(copies)
    }
}
