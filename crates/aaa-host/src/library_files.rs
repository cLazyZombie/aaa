//! 보고서 사본마다 디스크에서 읽은 것(파일 식별·크기, 목록 합계)을 기억한다(t-3499).
//! 보호·보관·판 순서처럼 원장에서 나오는 판정은 기억하지 않는다. 그 값은 thread·할 일·링크가 바뀌면 사본이 그대로여도 달라진다.
//!
//! 사본을 바꾸는 쪽은 `library_change`의 표지를 들고 바꾼다. 표지는 그 사본을 읽던 것이 끝나기를 기다린 뒤 생기고, 표지가 있는
//! 동안 온 물음은 파일을 열지 않고 바뀌기 전 값을 받는다(Windows는 안의 파일이 열려 있으면 폴더 이름을 바꾸지 못한다).
//! 표지가 사라질 때 그 사본의 기억을 버려 다음 셈이 다시 읽는다. 읽는 쪽은 아무것도 기다리지 않으므로 서로 막히지 않는다.
//! 회수는 `library_ops` 없이 사본을 바꾸므로 이 약속은 그 잠금에 기대지 않는다.
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use aaa_common::file_space::FileKey;
use aaa_proto::LibraryFile;

use crate::Host;
use crate::library::{manifest_path, safe_rel};

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct CopyFiles {
    /// `library/<이름>` 아래의 파일. 같은 식별은 한 번만 들어 있다.
    pub disk: Vec<(FileKey, u64)>,
    /// `threads/<r 판>.md`. 예약한 판의 본문은 그 판의 용량이다.
    pub report: Option<(FileKey, u64)>,
    /// 목록(manifest)에서 agent에 남긴 것을 뺀 합계
    pub listed: u64,
    /// 그중 안전한 상대 경로만의 합계
    pub listed_safe: u64,
    pub manifest_ms: Option<u64>,
    pub dir_ms: Option<u64>,
    /// 디스크를 읽지 못한 까닭. 목록은 이 사본을 그대로 보이고, 용량과 정리는 틀린 크기로 셈하지 않고 실패한다. 기억하지 않는다.
    pub error: Option<String>,
}

impl CopyFiles {
    /// 보존 판 하나의 크기(목록 합계와 본문)
    pub(crate) fn version_size(&self) -> u64 {
        self.listed.saturating_add(self.report.map_or(0, |(_, size)| size))
    }
}

/// 방금 읽은 이름 목록에서 그 사본의 manifest와 폴더가 있었는가. 기억과 다르면 aaa 밖에서 생기거나 없어진 것이라 다시 읽는다.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Present {
    pub manifest: bool,
    pub dir: bool,
}

#[derive(Default)]
struct Slot {
    epoch: u64,
    files: Option<Arc<CopyFiles>>,
}

#[derive(Default)]
struct Project {
    /// 기억이 없는 이름의 세대. 기억을 버릴 때마다 올려, 그 전에 시작한 읽기가 나중에 들어오지 못하게 한다.
    floor: u64,
    slots: HashMap<String, Slot>,
    /// 지금 바꾸는 사본과 표지 수
    changing: HashMap<String, usize>,
    /// 프로젝트 폴더를 통째로 옮기는 중
    moving: usize,
    /// 지금 디스크에서 읽는 사본과 읽는 수
    reading: HashMap<String, usize>,
}

impl Project {
    fn epoch(&self, name: &str) -> u64 {
        self.slots.get(name).map_or(self.floor, |s| s.epoch)
    }

    fn remembered(&self, name: &str) -> Option<&Arc<CopyFiles>> {
        self.slots.get(name)?.files.as_ref()
    }
}

fn count_down(counts: &mut HashMap<String, usize>, name: &str) {
    if let Some(n) = counts.get_mut(name) {
        *n -= 1;
        if *n == 0 {
            counts.remove(name);
        }
    }
}

#[derive(Default)]
struct Memory {
    clock: u64,
    projects: HashMap<String, Project>,
}

#[cfg(test)]
type ScanHook = Box<dyn FnOnce() + Send>;

#[derive(Default)]
pub(crate) struct LibraryFiles {
    memory: Mutex<Memory>,
    read_done: Condvar,
    /// 디스크에서 실제로 읽은 사본 수(시험이 다시 읽지 않았음을 본다)
    #[cfg(test)]
    pub(crate) reads: std::sync::atomic::AtomicU64,
    /// 다음 사본을 디스크에서 읽고 기억하기 전에 한 번 부른다
    #[cfg(test)]
    pub(crate) after_scan: Mutex<Option<ScanHook>>,
    /// 이름 목록을 읽고 원장을 읽기 전에 한 번 부른다
    #[cfg(test)]
    pub(crate) after_names: Mutex<Option<ScanHook>>,
}

/// 사본을 바꾸는 동안 든다. 성공·실패·panic 어느 쪽으로 끝나도 그 사본을 다시 읽게 한다.
#[must_use = "사본을 다 바꿀 때까지 들고 있어야 한다"]
pub(crate) struct CopyChange<'a> {
    files: &'a LibraryFiles,
    project: String,
    /// None이면 프로젝트 폴더 전체
    names: Option<Vec<String>>,
}

impl Drop for CopyChange<'_> {
    fn drop(&mut self) {
        let mut memory = self.files.lock();
        memory.clock += 1;
        let epoch = memory.clock;
        let project = memory.projects.entry(std::mem::take(&mut self.project)).or_default();
        match self.names.take() {
            Some(names) => {
                for name in names {
                    count_down(&mut project.changing, &name);
                    project.slots.insert(name, Slot { epoch, files: None });
                }
            }
            None => {
                project.moving -= 1;
                project.floor = epoch;
                project.slots.clear();
            }
        }
    }
}

/// 읽다가 panic해도 바꾸려는 쪽이 영영 기다리지 않게 한다.
struct Reading<'a> {
    files: &'a LibraryFiles,
    project: &'a str,
    name: &'a str,
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        if let Some(project) = self.files.lock().projects.get_mut(self.project) {
            count_down(&mut project.reading, self.name);
        }
        self.files.read_done.notify_all();
    }
}

impl LibraryFiles {
    /// 이 잠금 안에서는 파일을 읽지 않는다.
    fn lock(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn change(&self, project: &str, names: Option<Vec<String>>) -> CopyChange<'_> {
        let mut memory = self.lock();
        let known = memory.projects.entry(project.to_string()).or_default();
        match &names {
            Some(names) => {
                for name in names {
                    *known.changing.entry(name.clone()).or_default() += 1;
                }
            }
            None => known.moving += 1,
        }
        // 새 읽기는 위 표지를 보고 시작하지 않는다. 이미 시작한 사본 하나씩의 읽기만 끝나면 된다.
        let busy = |memory: &Memory| {
            memory.projects.get(project).is_some_and(|known| match &names {
                Some(names) => names.iter().any(|name| known.reading.contains_key(name)),
                None => !known.reading.is_empty(),
            })
        };
        while busy(&memory) {
            memory = self.read_done.wait(memory).unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        drop(memory);
        CopyChange { files: self, project: project.to_string(), names }
    }

    /// 지금 있는 사본(`names`)의 파일. 기억한 것은 그대로 쓰고 바뀐 것만 읽는다. `fresh`면 기억을 쓰지 않고 다시 읽는다.
    pub(crate) fn read(
        &self,
        project: &str,
        dir: &Path,
        names: &HashMap<&str, Present>,
        fresh: bool,
    ) -> HashMap<String, Arc<CopyFiles>> {
        {
            let mut memory = self.lock();
            memory.clock += 1;
            let clock = memory.clock;
            let known = memory.projects.entry(project.to_string()).or_default();
            let before = known.slots.len();
            known.slots.retain(|name, _| names.contains_key(name.as_str()));
            if known.slots.len() != before {
                known.floor = clock;
            }
        }
        names.iter().map(|(name, present)| (name.to_string(), self.copy(project, dir, name, *present, fresh))).collect()
    }

    fn copy(&self, project: &str, dir: &Path, name: &str, present: Present, fresh: bool) -> Arc<CopyFiles> {
        let epoch = {
            let mut memory = self.lock();
            let known = memory.projects.entry(project.to_string()).or_default();
            let remembered = known.remembered(name);
            if known.moving > 0 {
                // 폴더와 원장이 어긋나 있을 수 있다. 용량과 정리는 이 사이의 값으로 셈하지 않는다.
                return Arc::new(CopyFiles {
                    error: Some("프로젝트 폴더를 옮기는 중이다".into()),
                    ..Default::default()
                });
            }
            if known.changing.contains_key(name) {
                if let Some(files) = remembered {
                    return files.clone();
                }
                drop(memory);
                // 바꾸는 중이라 폴더는 열지 않는다. 목록에서 사라져 보이지 않게 manifest만 읽고 기억하지 않는다.
                return Arc::new(listed_files(dir, name));
            }
            if let Some(files) = remembered.filter(|files| {
                !fresh && files.manifest_ms.is_some() == present.manifest && files.dir_ms.is_some() == present.dir
            }) {
                return files.clone();
            }
            *known.reading.entry(name.to_string()).or_default() += 1;
            known.epoch(name)
        };
        let _reading = Reading { files: self, project, name };
        let files = Arc::new(self.scan(dir, name));
        let mut memory = self.lock();
        let known = memory.projects.entry(project.to_string()).or_default();
        // 숨은 이름은 받는 중인 임시 폴더다. 표지 없이 자라므로 기억하지 않는다.
        if !name.starts_with('.') && known.epoch(name) == epoch {
            // 읽지 못했으면 옛 기억도 버린다. 남겨 두면 정리가 오류를 모르고 옛 크기로 고른다.
            let files = files.error.is_none().then(|| files.clone());
            known.slots.insert(name.to_string(), Slot { epoch, files });
        }
        drop(memory);
        files
    }

    /// 프로젝트의 기억을 모두 버린다(시험이 처음부터 다시 세게 한다).
    #[cfg(test)]
    pub(crate) fn forget(&self, project: &str) {
        drop(self.change(project, None));
    }

    fn scan(&self, dir: &Path, name: &str) -> CopyFiles {
        #[cfg(test)]
        self.reads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = dir.join("library").join(name);
        let mut disk = Vec::new();
        let mut read = disk_files(&root, &mut disk);
        let mut report = Vec::new();
        if crate::report_ids::number(name).is_some() {
            read = read.and(disk_files(&dir.join("threads").join(format!("{name}.md")), &mut report));
        }
        let mut seen: HashSet<_> = report.iter().map(|(key, _)| *key).collect();
        disk.retain(|(key, _)| seen.insert(*key));
        let files = CopyFiles {
            disk,
            report: report.pop(),
            dir_ms: modified_ms(&root),
            error: read.err().map(|e| e.to_string()),
            ..listed_files(dir, name)
        };
        #[cfg(test)]
        if let Some(hook) = self.after_scan.lock().unwrap().take() {
            hook();
        }
        files
    }
}

/// 사본 폴더를 열지 않고 manifest에서 아는 것
fn listed_files(dir: &Path, name: &str) -> CopyFiles {
    let manifest = manifest_path(dir, name);
    let listed: Vec<LibraryFile> = std::fs::read(&manifest)
        .ok()
        .and_then(|bytes| {
            serde_json::from_slice(&bytes)
                .inspect_err(|error| aaa_common::diagnostic::observe(error, "목록을 읽지 못해 빈 목록으로 센다"))
                .ok()
        })
        .unwrap_or_default();
    let sum =
        |safe: bool| listed.iter().filter(|f| !f.on_agent && (!safe || safe_rel(&f.path))).map(|f| f.size).sum::<u64>();
    CopyFiles { listed: sum(false), listed_safe: sum(true), manifest_ms: modified_ms(&manifest), ..Default::default() }
}

fn modified_ms(path: &Path) -> Option<u64> {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok()?;
    Some(modified.duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_millis() as u64))
}

/// symlink는 세지 않는다. 읽는 사이 없어진 것은 없는 것으로 센다(지우기·교체는 표지로 다시 읽게 한다).
fn disk_files(path: &Path, out: &mut Vec<(FileKey, u64)>) -> std::io::Result<()> {
    let gone = |e: std::io::Error| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) };
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) => return gone(e),
    };
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.is_file() {
        match aaa_common::file_space::file_key(path) {
            Ok(key) => out.push((key, meta.len())),
            Err(e) => return gone(e),
        }
    } else if meta.is_dir() {
        let entries = match std::fs::read_dir(path) {
            Ok(entries) => entries,
            Err(e) => return gone(e),
        };
        for entry in entries {
            disk_files(&entry?.path(), out)?;
        }
    }
    Ok(())
}

impl Host {
    /// 사본 폴더·목록·판 본문과 그 임시 폴더를 바꾸기 전에 부르고, 다 바꿀 때까지 든다.
    pub(crate) fn library_change<N: Into<String>>(
        &self,
        project: &str,
        names: impl IntoIterator<Item = N>,
    ) -> CopyChange<'_> {
        self.library_files.change(project, Some(names.into_iter().map(Into::into).collect()))
    }

    /// 프로젝트 폴더를 통째로 옮기는 동안 든다.
    pub(crate) fn library_move(&self, project: &str) -> CopyChange<'_> {
        self.library_files.change(project, None)
    }
}

#[cfg(test)]
pub(crate) mod tests;
