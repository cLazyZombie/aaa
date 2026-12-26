//! 보고 판 저장 공간(t-2923). 바뀌지 않은 파일은 앞 판에 하드링크하고(rsync `--link-dest`·rsnapshot 방식),
//! 보관함 볼륨의 여유를 쓰기 전에 본다. 판 폴더는 불변이라 링크한 파일을 제자리에서 고치는 경로가 없다.
//! 판 폴더 구조와 읽는 쪽(웹 `/v/`·CLI cat·manifest)은 그대로 일반 파일을 연다.
use std::io::{Read, Seek};
use std::path::{Path, PathBuf};

use aaa_proto::{ErrorBody, ErrorCode, LibraryCompaction, LibraryFile, LibrarySkip};

use crate::library::{manifest_path, safe_rel};
use crate::library_publish::io_error;
use crate::{Host, err, orch::internal};

const MIB: u64 = 1024 * 1024;
/// 새 판이 대조할 앞 판 수. 같은 경로 파일이 바로 앞 판에 없을 때(빠진 판·옮긴 판) 조금 더 뒤를 본다.
const LINK_CANDIDATES: usize = 3;

/// `input`(앞 `size` 바이트)과 같은 내용의 파일이 후보 판의 같은 경로에 있으면 `dest`에 하드링크한다.
/// 링크하지 못하면(다른 볼륨·링크 수 한도·파일 시스템) false를 돌려 호출자가 복사한다. 돌아올 때 `input`은 처음 위치다.
pub(crate) fn link_previous(
    candidates: &[PathBuf],
    rel: &str,
    input: &mut std::fs::File,
    size: u64,
    dest: &Path,
) -> std::io::Result<bool> {
    for dir in candidates {
        let candidate = dir.join(rel);
        let Ok(meta) = std::fs::symlink_metadata(&candidate) else {
            continue;
        };
        if !meta.is_file() || meta.len() != size {
            continue;
        }
        input.rewind()?;
        let same = aaa_common::file_space::same_bytes(input, size, &candidate)?;
        input.rewind()?;
        if !same {
            continue;
        }
        match std::fs::hard_link(&candidate, dest) {
            Ok(()) => return Ok(true),
            Err(e) => {
                tracing::warn!(path=%rel, "보고 판 하드링크 실패, 복사한다: {e} (OS {:?})", e.raw_os_error());
                return Ok(false);
            }
        }
    }
    Ok(false)
}

/// 판 파일은 다른 판과 inode를 나눌 수 있다. 같은 이름에 다시 쓸 때는 제자리에서 자르지 않고 이름만 뗀다.
pub(crate) fn unlink_existing(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// 판 폴더 안의 일반 파일(상대 경로). symlink·특수 파일은 세지 않는다.
fn version_files(root: &Path) -> std::io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut dirs = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, prefix)) = dirs.pop() {
        for e in std::fs::read_dir(&dir)? {
            let e = e?;
            let Some(name) = e.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let rel = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            let kind = e.file_type()?;
            if kind.is_dir() {
                dirs.push((e.path(), rel));
            } else if kind.is_file() {
                out.push(rel);
            }
        }
    }
    out.sort();
    Ok(out)
}

impl Host {
    /// 진행 중 thread가 남길 최신 판 수(0이면 모두). 설정을 못 읽으면 기존처럼 모두 남긴다.
    pub(crate) fn library_version_cap(&self) -> u64 {
        self.profile_config()
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "설정을 못 읽어 판을 모두 남긴다"))
            .map_or(0, |c| c.projects.library_thread_versions)
    }

    fn library_free_bytes(&self, path: &Path) -> std::io::Result<u64> {
        #[cfg(test)]
        if let Some(free) = *self.library_free_override.lock().unwrap() {
            return Ok(free);
        }
        aaa_common::file_space::available_bytes(path)
    }

    /// 정지선 아래면 `Unavailable`을 돌려 새 사본을 쓰지 않게 한다.
    pub(crate) fn library_space_check(&self, project: &str) -> Result<(), ErrorBody> {
        match self.library_space_stop(project) {
            Some(message) => Err(err(ErrorCode::Unavailable, message)),
            None => Ok(()),
        }
    }

    /// 정지선 아래면 그 문구. 여유를 재지 못하거나 상태를 읽고 쓰지 못하면 쓰기를 막지 않고 로그만 남긴다.
    pub(crate) fn library_space_stop(&self, project: &str) -> Option<String> {
        self.library_space_level(project)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "여유 판정 실패는 쓰기를 막지 않는다"))
            .ok()
            .flatten()
    }

    /// 보관함 볼륨의 여유를 본다. 경고선·정지선 아래로 내려갈 때 프로젝트 inbox에 한 번 알리고(회복 뒤 다시 내려가면 다시),
    /// 정지선 아래면 그 문구를 돌려준다.
    fn library_space_level(&self, project: &str) -> Result<Option<String>, ErrorBody> {
        let dir = self.project_dir(project)?;
        let cfg = self.profile_config().unwrap_or_else(|error| {
            aaa_common::diagnostic::observe(&error, "설정을 못 읽어 시작할 때 읽은 여유 기준을 쓴다");
            self.cfg.clone()
        });
        let warn = cfg.projects.library_free_warn_mb.saturating_mul(MIB);
        let stop = cfg.projects.library_free_stop_mb.saturating_mul(MIB);
        if warn == 0 && stop == 0 {
            return Ok(None);
        }
        let free = match self.library_free_bytes(&dir) {
            Ok(free) => free,
            Err(e) => {
                tracing::warn!(project=%project, "보관함 여유 공간을 재지 못했다: {e} (OS {:?})", e.raw_os_error());
                return Ok(None);
            }
        };
        let level: u8 = if stop > 0 && free < stop {
            2
        } else if warn > 0 && free < warn {
            1
        } else {
            0
        };
        // 알림 기록을 읽고 쓰지 못해도 잰 판정은 그대로 돌려준다(정지선 아래면 쓰기를 막는다).
        if let Err(error) = self.library_space_note(project, level, free, warn, stop) {
            aaa_common::diagnostic::observe(&error, "여유 알림 기록 실패는 판정을 바꾸지 않는다");
        }
        Ok((level == 2).then(|| format!("보관함 디스크 여유 {}MiB가 정지선 {}MiB 아래다", free / MIB, stop / MIB)))
    }

    /// 수준이 오를 때 inbox에 한 번 알리고 지금 수준을 기록한다.
    fn library_space_note(&self, project: &str, level: u8, free: u64, warn: u64, stop: u64) -> Result<(), ErrorBody> {
        let key = format!("library_space_low:{project}");
        let before = self.db.meta(&key).map_err(internal)?.and_then(|v| v.parse::<u8>().ok()).unwrap_or(0);
        if level > before {
            let summary = if level == 2 {
                format!(
                    "보관함 디스크 여유 {}MiB가 정지선 {}MiB 아래라 새 보고 판·첨부 사본을 쓰지 않는다. 여유가 생기면 다음 회수에 다시 쓴다",
                    free / MIB,
                    stop / MIB
                )
            } else {
                format!(
                    "보관함 디스크 여유 {}MiB가 경고선 {}MiB 아래다. aaa library prune --dry-run으로 정리 후보를 본다",
                    free / MIB,
                    warn / MIB
                )
            };
            self.inbox_add(
                project,
                "library-space",
                "host",
                if level == 2 { "space-stop" } else { "space-low" },
                &summary,
            );
        }
        if level != before {
            if level == 0 {
                self.db.del_meta(&key).map_err(internal)?;
            } else {
                self.db.set_meta(&key, &level.to_string()).map_err(internal)?;
            }
        }
        Ok(())
    }

    /// 같은 보고의 판 폴더 중 대조할 앞 판(최신부터, 실제로 있는 것만).
    pub(crate) fn link_candidates(&self, project: &str, source: &str) -> Vec<PathBuf> {
        let Ok(dir) = self.project_dir(project) else {
            return Vec::new();
        };
        self.db
            .report_ids(project, source)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "앞 판을 못 읽어 복사한다"))
            .unwrap_or_default()
            .into_iter()
            .map(|v| dir.join("library").join(v.id))
            .filter(|p| p.is_dir())
            .take(LINK_CANDIDATES)
            .collect()
    }

    /// 기존 판을 오래된 것부터 차례로 앞 판과 대조해, 바이트가 같은 같은 경로 파일을 앞 판의 파일에 하드링크한다.
    /// 추가 공간 없이 돈다(임시 이름에 링크한 뒤 rename). 판 하나씩 library_ops를 잡아 정리와 겹치지 않는다.
    pub(crate) fn library_compact(&self, project: Option<&str>, dry_run: bool) -> Result<LibraryCompaction, ErrorBody> {
        let projects = match project {
            Some(p) => {
                self.project_dir(p)?;
                vec![p.to_string()]
            }
            None => self.projects_all().into_iter().map(|p| p.name).collect(),
        };
        let mut out = LibraryCompaction { dry_run, ..Default::default() };
        for p in projects {
            let dir = self.project_dir(&p)?;
            let catalog = self.db.library_catalog(&p).map_err(internal)?;
            let mut sources: Vec<_> = catalog.versions.into_iter().collect();
            sources.sort_by(|a, b| aaa_proto::cmp_short_ids(&a.0, &b.0));
            for (_, versions) in sources {
                let mut previous: Option<PathBuf> = None;
                for id in versions.iter().rev() {
                    let _lock = self.library_ops.lock().unwrap();
                    // 잠금을 기다리는 사이 정리된 판은 건너뛴다.
                    if self.db.report_target(&p, id).map_err(internal)?.is_none() {
                        continue;
                    }
                    let root = dir.join("library").join(id);
                    if !root.is_dir() {
                        continue;
                    }
                    out.versions += 1;
                    // 크기는 그대로여도 파일 식별이 바뀐다.
                    let _change = (!dry_run).then(|| self.library_change(&p, [id.as_str()]));
                    if let Some(prev) = previous.as_ref().filter(|prev| prev.is_dir()) {
                        compact_version(&root, prev, dry_run, &mut out).map_err(|e| {
                            aaa_common::diagnostic::context(
                                e,
                                err(ErrorCode::Unavailable, format!("보고 판 {p}/{id} 중복 제거 실패")),
                            )
                        })?;
                    }
                    previous = Some(root);
                }
            }
            if !dry_run && out.linked_files > 0 {
                self.db.audit("host", "library_compact", &p);
            }
        }
        tracing::info!(
            "보고 판 중복 제거{}: 판 {}개 · 링크 {}개 {}B · 이미 공유 {}개",
            if dry_run { "(미리 보기)" } else { "" },
            out.versions,
            out.linked_files,
            out.linked_bytes,
            out.shared_files
        );
        Ok(out)
    }

    /// 보관함 밖으로 옮긴 판(`<source>/r-NNNN/…`)을 번호 순서로 되돌린다. 원장에 살아 있고(ready·삭제 안 됨),
    /// manifest(`threads/r-NNNN.files.json`)가 있고, 보관함에 그 판이 없을 때만 되돌린다. manifest의 파일만,
    /// manifest 크기와 같을 때만 가져오며 가까운 판과 같은 파일은 하드링크한다. 원본 폴더는 지우거나 고치지 않는다.
    pub(crate) fn library_restore(
        &self,
        project: &str,
        source: &str,
        dry_run: bool,
    ) -> Result<LibraryCompaction, ErrorBody> {
        let dir = self.project_dir(project)?;
        let source = std::fs::canonicalize(source).map_err(io_error)?;
        if !std::fs::symlink_metadata(&source).map_err(io_error)?.is_dir() {
            return Err(err(ErrorCode::BadRequest, "되돌릴 판 폴더가 아니다"));
        }
        let library = dir.join("library");
        if source.starts_with(std::fs::canonicalize(&library).unwrap_or_else(|_| library.clone())) {
            return Err(err(ErrorCode::BadRequest, "보관함 안의 폴더는 되돌릴 대상이 아니다"));
        }
        // 되돌리기는 한 번에 하나다. 그래서 남은 임시 폴더는 앞서 끊긴 되돌리기의 것이라 지워도 된다(host 재시작 등).
        static RUNNING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let Ok(_running) = RUNNING.try_lock() else {
            return Err(err(ErrorCode::Conflict, "다른 판 되돌리기가 돌고 있다"));
        };
        if !dry_run && library.is_dir() {
            for e in std::fs::read_dir(&library).map_err(io_error)? {
                let e = e.map_err(io_error)?;
                if e.file_name().to_str().is_some_and(|n| n.starts_with(".restore-"))
                    && e.file_type().map_err(io_error)?.is_dir()
                {
                    std::fs::remove_dir_all(e.path()).map_err(io_error)?;
                }
            }
        }
        let mut ids = Vec::new();
        for e in std::fs::read_dir(&source).map_err(io_error)? {
            let e = e.map_err(io_error)?;
            let name = e.file_name().to_string_lossy().into_owned();
            match crate::report_ids::number(&name) {
                Some(n) if e.file_type().map_err(io_error)?.is_dir() => ids.push((n, name)),
                _ => {}
            }
        }
        ids.sort();
        let mut out = LibraryCompaction { dry_run, ..Default::default() };
        let mut stopped: Option<String> = None;
        for (_, id) in ids {
            if let Some(reason) = &stopped {
                out.skipped.push(LibrarySkip { name: id, reason: reason.clone() });
                continue;
            }
            let _lock = self.library_ops.lock().unwrap();
            let Some(target) = self.db.report_target(project, &id).map_err(internal)? else {
                out.skipped.push(LibrarySkip { name: id, reason: "원장에 살아 있는 판이 아니다".into() });
                continue;
            };
            if library.join(&id).exists() {
                out.skipped.push(LibrarySkip { name: id, reason: "보관함에 이미 있다".into() });
                continue;
            }
            if !manifest_path(&dir, &id).is_file() {
                out.skipped.push(LibrarySkip { name: id, reason: "판 목록(manifest)이 없다".into() });
                continue;
            }
            if !dry_run && let Err(e) = self.library_space_check(project) {
                let reason = format!("되돌리기를 멈췄다: {}", e.message);
                out.skipped.push(LibrarySkip { name: id, reason: reason.clone() });
                stopped = Some(reason);
                continue;
            }
            let files: Vec<LibraryFile> = match std::fs::read(manifest_path(&dir, &id))
                .map_err(|e| e.to_string())
                .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
            {
                Ok(files) => files,
                Err(e) => {
                    out.skipped.push(LibrarySkip {
                        name: id, reason: format!("판 목록(manifest)을 읽지 못했다: {e}")
                    });
                    continue;
                }
            };
            let candidates = self.restore_neighbors(project, &target.source, &id);
            let staging = format!(".restore-{id}-{}", aaa_common::util::new_id());
            let _change = (!dry_run).then(|| self.library_change(project, [id.as_str(), &staging]));
            match restore_version(&source.join(&id), &library, &staging, &id, &files, &candidates, dry_run) {
                Ok((linked, linked_bytes, copied)) => {
                    out.versions += 1;
                    out.linked_files += linked;
                    out.linked_bytes += linked_bytes;
                    out.copied_bytes += copied;
                    out.restored.push(id.clone());
                    if !dry_run {
                        self.db.audit("host", "library_restore", &format!("{project}/{id}"));
                    }
                }
                Err(e) => out.skipped.push(LibrarySkip { name: id, reason: e.message }),
            }
        }
        if !dry_run && !out.restored.is_empty() {
            self.reports_bump();
        }
        tracing::info!(
            "보고 판 되돌리기{}: {}개 · 복사 {}B · 링크 {}개 {}B · 건너뜀 {}개",
            if dry_run { "(미리 보기)" } else { "" },
            out.restored.len(),
            out.copied_bytes,
            out.linked_files,
            out.linked_bytes,
            out.skipped.len()
        );
        Ok(out)
    }

    /// 되돌릴 판과 가장 가까운 번호의 판(아래 먼저, 다음 위)으로 같은 보고의 보관함에 있는 것.
    fn restore_neighbors(&self, project: &str, source: &str, id: &str) -> Vec<PathBuf> {
        let Ok(dir) = self.project_dir(project) else {
            return Vec::new();
        };
        let n = crate::report_ids::number(id).unwrap_or(0);
        let present: Vec<(u64, PathBuf)> = self
            .db
            .report_ids(project, source)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| {
                let path = dir.join("library").join(&v.id);
                Some((crate::report_ids::number(&v.id)?, path)).filter(|(_, p)| p.is_dir())
            })
            .collect();
        let below = present.iter().filter(|(m, _)| *m < n).max_by_key(|(m, _)| *m);
        let above = present.iter().filter(|(m, _)| *m > n).min_by_key(|(m, _)| *m);
        below.into_iter().chain(above).map(|(_, p)| p.clone()).collect()
    }
}

fn compact_version(root: &Path, prev: &Path, dry_run: bool, out: &mut LibraryCompaction) -> std::io::Result<()> {
    for rel in version_files(root)? {
        let path = root.join(&rel);
        let candidate = prev.join(&rel);
        let Ok(meta) = std::fs::symlink_metadata(&candidate) else {
            continue;
        };
        let size = std::fs::symlink_metadata(&path)?.len();
        if !meta.is_file() || meta.len() != size {
            continue;
        }
        if aaa_common::file_space::file_key(&path)? == aaa_common::file_space::file_key(&candidate)? {
            out.shared_files += 1;
            continue;
        }
        let mut input = std::fs::File::open(&path)?;
        if !aaa_common::file_space::same_bytes(&mut input, size, &candidate)? {
            continue;
        }
        drop(input);
        if !dry_run {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
            let temp = path.with_file_name(format!(".{name}.link-{}", aaa_common::util::new_id()));
            if let Err(e) = std::fs::hard_link(&candidate, &temp) {
                // 링크 수 한도 등: 이 파일은 그대로 두고 다음 파일로 간다.
                tracing::warn!(path=%path.display(), "중복 제거 하드링크 실패, 원본을 둔다: {e} (OS {:?})", e.raw_os_error());
                continue;
            }
            if let Err(e) = std::fs::rename(&temp, &path) {
                // 열린 파일 등으로 못 바꾸면 원본을 그대로 두고 다음 파일로 간다.
                tracing::warn!(path=%path.display(), "중복 제거 교체 실패, 원본을 둔다: {e} (OS {:?})", e.raw_os_error());
                std::fs::remove_file(&temp)?;
                continue;
            }
        }
        out.linked_files += 1;
        out.linked_bytes += size;
    }
    Ok(())
}

/// (링크한 파일 수, 링크 바이트, 복사 바이트). 실패하면 임시 폴더를 지우고 보관함을 바꾸지 않는다.
fn restore_version(
    from: &Path,
    library: &Path,
    staging: &str,
    id: &str,
    files: &[LibraryFile],
    candidates: &[PathBuf],
    dry_run: bool,
) -> Result<(u32, u64, u64), ErrorBody> {
    let from = std::fs::canonicalize(from).map_err(io_error)?;
    let staging = library.join(staging);
    if !dry_run {
        std::fs::create_dir_all(&staging).map_err(io_error)?;
    }
    let result = (|| {
        let (mut linked, mut linked_bytes, mut copied) = (0u32, 0u64, 0u64);
        for f in files.iter().filter(|f| !f.on_agent) {
            if !safe_rel(&f.path) {
                return Err(internal("판 목록의 파일 경로가 안전하지 않다"));
            }
            let (mut input, size) = crate::library_publish::live_file(&from, &f.path)
                .map_err(|e| err(e.code, format!("{}: {}", f.path, e.message)))?;
            if size != f.size {
                return Err(err(
                    ErrorCode::Conflict,
                    format!("{}: 크기가 판 목록과 다르다({size}B, 목록 {}B)", f.path, f.size),
                ));
            }
            let dest = staging.join(&f.path);
            if dry_run {
                let same = candidates.iter().any(|dir| {
                    let candidate = dir.join(&f.path);
                    input.rewind().is_ok()
                        && std::fs::symlink_metadata(&candidate).is_ok_and(|m| m.is_file() && m.len() == size)
                        && aaa_common::file_space::same_bytes(&mut input, size, &candidate).unwrap_or(false)
                });
                if same {
                    linked += 1;
                    linked_bytes += size;
                } else {
                    copied += size;
                }
                continue;
            }
            std::fs::create_dir_all(dest.parent().unwrap()).map_err(io_error)?;
            if link_previous(candidates, &f.path, &mut input, size, &dest).map_err(io_error)? {
                linked += 1;
                linked_bytes += size;
                continue;
            }
            // 같은 이름이 이미 있으면(대소문자만 다른 경로 등) 앞 판과 나눈 inode일 수 있다: 자르지 않고 이름만 뗀다.
            unlink_existing(&dest).map_err(io_error)?;
            let mut output = std::fs::File::create(&dest).map_err(io_error)?;
            let n = std::io::copy(&mut (&mut input).take(size.saturating_add(1)), &mut output).map_err(io_error)?;
            if n != size {
                return Err(err(ErrorCode::Conflict, format!("{}: 복사 중 크기가 바뀌었다", f.path)));
            }
            output.sync_all().map_err(io_error)?;
            copied += size;
        }
        if !dry_run {
            std::fs::rename(&staging, library.join(id)).map_err(io_error)?;
        }
        Ok((linked, linked_bytes, copied))
    })();
    if result.is_err() && staging.exists() {
        aaa_common::diagnostic::ignored(
            std::fs::remove_dir_all(&staging),
            "임시 폴더 정리 실패는 원래 오류를 덮지 않는다",
        );
    }
    result
}

#[cfg(test)]
mod tests;
