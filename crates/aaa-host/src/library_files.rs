//! 보고서 사본마다 디스크에서 읽은 것(파일 식별·크기, 목록 합계)을 기억한다(t-3499).
//! 보호·보관·판 순서처럼 원장에서 나오는 판정은 기억하지 않는다. 그 값은 thread·할 일·링크가 바뀌면 사본이 그대로여도 달라진다.
//!
//! 사본을 바꾸는 쪽은 `library_change`의 표지를 들고 바꾼다. 표지가 사라질 때 그 사본의 세대가 올라 다음 셈이 다시 읽는다.
//! 읽는 동안 세대가 오른 결과는 돌려주기만 하고 기억하지 않는다. 회수는 `library_ops` 없이 사본을 바꾸므로 그 잠금에 기대지 않는다.
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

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
}

impl Project {
    fn epoch(&self, name: &str) -> u64 {
        self.slots.get(name).map_or(self.floor, |s| s.epoch)
    }
}

#[derive(Default)]
struct Memory {
    clock: u64,
    projects: HashMap<String, Project>,
}

#[derive(Default)]
pub(crate) struct LibraryFiles {
    memory: Mutex<Memory>,
    /// 디스크에서 실제로 읽은 사본 수(시험이 다시 읽지 않았음을 본다)
    #[cfg(test)]
    pub(crate) reads: std::sync::atomic::AtomicU64,
}

/// 사본을 바꾸는 동안 든다. 성공·실패·panic 어느 쪽으로 끝나도 그 사본을 다시 읽게 한다.
#[must_use = "사본을 다 바꿀 때까지 들고 있어야 한다"]
pub(crate) struct CopyChange<'a> {
    files: &'a LibraryFiles,
    project: String,
    names: Vec<String>,
}

impl Drop for CopyChange<'_> {
    fn drop(&mut self) {
        let mut memory = self.files.lock();
        memory.clock += 1;
        let epoch = memory.clock;
        let project = memory.projects.entry(std::mem::take(&mut self.project)).or_default();
        for name in self.names.drain(..) {
            project.slots.insert(name, Slot { epoch, files: None });
        }
    }
}

impl LibraryFiles {
    /// 이 잠금 안에서는 파일을 읽지 않는다.
    fn lock(&self) -> MutexGuard<'_, Memory> {
        self.memory.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 프로젝트 폴더 자체가 옮겨졌다.
    pub(crate) fn forget(&self, project: &str) {
        let mut memory = self.lock();
        memory.clock += 1;
        let floor = memory.clock;
        memory.projects.insert(project.to_string(), Project { floor, slots: HashMap::new() });
    }

    /// 지금 있는 사본(`names`)의 파일. 기억한 것은 그대로 쓰고 바뀐 것만 읽는다. `fresh`면 기억을 쓰지 않고 모두 다시 읽는다.
    pub(crate) fn read(
        &self,
        project: &str,
        dir: &Path,
        names: &HashSet<&str>,
        fresh: bool,
    ) -> HashMap<String, Arc<CopyFiles>> {
        let mut out = HashMap::with_capacity(names.len());
        let mut missing = Vec::new();
        {
            let mut memory = self.lock();
            let clock = memory.clock + 1;
            let known = memory.projects.entry(project.to_string()).or_default();
            let before = known.slots.len();
            known.slots.retain(|name, _| names.contains(name.as_str()));
            if known.slots.len() != before {
                known.floor = clock;
            }
            for name in names {
                match known.slots.get(*name).and_then(|s| s.files.as_ref()).filter(|_| !fresh) {
                    Some(files) => {
                        out.insert(name.to_string(), files.clone());
                    }
                    None => missing.push((*name, known.epoch(name))),
                }
            }
            memory.clock = clock;
        }
        let mut found = Vec::with_capacity(missing.len());
        for (name, epoch) in missing {
            found.push((name, epoch, Arc::new(self.scan(dir, name))));
        }
        let mut memory = self.lock();
        let known = memory.projects.entry(project.to_string()).or_default();
        for (name, epoch, files) in found {
            // 숨은 이름은 쓰는 중인 임시 폴더다. 표지 없이 자라므로 기억하지 않는다.
            if !name.starts_with('.') && files.error.is_none() && known.epoch(name) == epoch {
                known.slots.insert(name.to_string(), Slot { epoch, files: Some(files.clone()) });
            }
            out.insert(name.to_string(), files);
        }
        out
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
        let manifest = manifest_path(dir, name);
        let listed: Vec<LibraryFile> = std::fs::read(&manifest)
            .ok()
            .and_then(|bytes| {
                serde_json::from_slice(&bytes)
                    .inspect_err(|error| aaa_common::diagnostic::observe(error, "목록을 읽지 못해 빈 목록으로 센다"))
                    .ok()
            })
            .unwrap_or_default();
        let sum = |safe: bool| {
            listed.iter().filter(|f| !f.on_agent && (!safe || safe_rel(&f.path))).map(|f| f.size).sum::<u64>()
        };
        CopyFiles {
            disk,
            report: report.pop(),
            listed: sum(false),
            listed_safe: sum(true),
            manifest_ms: modified_ms(&manifest),
            dir_ms: modified_ms(&root),
            error: read.err().map(|e| e.to_string()),
        }
    }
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
    /// 사본 폴더·목록·판 본문을 바꾸기 전에 부르고, 다 바꿀 때까지 든다.
    pub(crate) fn library_change<N: Into<String>>(
        &self,
        project: &str,
        names: impl IntoIterator<Item = N>,
    ) -> CopyChange<'_> {
        CopyChange {
            files: &self.library_files,
            project: project.to_string(),
            names: names.into_iter().map(Into::into).collect(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
