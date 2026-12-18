//! 새 작업이 명시적으로 등록한 원본과 검증 공간의 수명.
use super::*;
use aaa_common::{
    child_process::StdCommandExt as _,
    util::{new_id, now_ms, sha256_file},
};
use aaa_proto::{ArtifactCheck, ArtifactCopy, ArtifactStatus};
use std::{ffi::OsString, io, process::Command};

pub(super) const AREA: &str = ".aaa-artifacts";
const NOTE: &str = "record.json";
pub(super) const GUARD: &str = ".artifact-guard";
const RAW: &str = "raw";
const DELIVERY: &str = "delivery";
const SOURCE: &str = "source";
const TARGET: &str = "target";

#[derive(Serialize, Deserialize)]
struct Artifact {
    owner: String,
    #[serde(flatten)]
    work: Work,
    status: Option<ArtifactStatus>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Work {
    Capture { output: String, sha256: Option<String>, delivered: bool },
    Verify { git_dir: PathBuf, commit: String, done: bool },
}

fn valid_id(id: &str) -> bool {
    id.len() == 26 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn slot_owner(data: &Path) -> Result<String> {
    ensure!(data.is_absolute() && data.file_name().is_some_and(|name| name == DATA), "전용 임시 폴더가 필요하다");
    let parent = data.parent().context("전용 임시 폴더의 부모가 없다")?;
    dir(parent)?.context("전용 임시 폴더의 부모가 없다")?;
    dir(data)?.context("전용 임시 폴더가 없다")?;
    crate::journal::read::<String>(&parent.join(".owner"))?.context("전용 임시 폴더 소유 기록이 없다")
}

fn register(work: Work) -> Result<(PathBuf, Artifact)> {
    let data = std::env::var_os(ENV).map(PathBuf::from).context("작업 세션의 AAA_THREAD_TMP가 필요하다")?;
    let owner = slot_owner(&data)?;
    // 구판은 슬롯 직계의 모르는 항목을 발견하면 슬롯 전체를 남긴다.
    let guard = data.parent().context("전용 임시 폴더의 부모가 없다")?.join(GUARD);
    crate::journal::write(&guard, &owner)?;
    let area = data.join(AREA);
    if !on_work_volume(&area, &data)? {
        aaa_common::util::ensure_private_dir(&area)?;
    }
    on_work_volume(&area, &data)?;
    ensure!(fs::read_dir(&area)?.take(256).count() < 256, "미정리 산출물 256개 상한");
    let path = area.join(new_id());
    fs::create_dir(&path).context("산출물 전용 폴더 생성 실패")?;
    let artifact = Artifact { owner, work, status: None };
    crate::journal::write(&path.join(NOTE), &artifact)?;
    Ok((path, artifact))
}

fn library_path(work_dir: &Path, output: &str) -> Result<PathBuf> {
    ensure!(
        !output.is_empty()
            && output.len() <= 1024
            && !output.contains(['\\', ':'])
            && output
                .split('/')
                .all(|part| !part.is_empty() && !part.starts_with('.') && !part.chars().any(char::is_control)),
        "library 공개 파일의 상대 경로가 필요하다"
    );
    dir(work_dir)?.context("작업 자료 폴더가 없다")?;
    let mut path = work_dir.join("library");
    if dir(&path)?.is_none() {
        fs::create_dir(&path)?;
    }
    let mut parts = output.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        if parts.peek().is_some() && dir(&path)?.is_none() {
            fs::create_dir(&path)?;
        }
    }
    Ok(path)
}

pub fn capture(output: &str, command: &[OsString]) -> Result<()> {
    let work_dir = std::env::var_os("AAA_THREAD_WORK_DIR").map(PathBuf::from).context("작업 자료 경로가 없다")?;
    let destination = library_path(&work_dir, output)?;
    ensure!(metadata(&destination)?.is_none(), "기존 결과 파일은 덮어쓸 수 없다");
    let (path, mut artifact) = register(Work::Capture { output: output.into(), sha256: None, delivered: false })?;
    let raw = path.join(RAW);
    let delivery = path.join(DELIVERY);
    let result = delivery.join(destination.file_name().context("결과 파일 이름이 없다")?);
    fs::create_dir(&raw)?;
    fs::create_dir(&delivery)?;
    let (exe, args) = command.split_first().context("촬영·프로파일 명령이 필요하다")?;
    let status = Command::new(exe)
        .args(args)
        .env("AAA_ARTIFACT_RAW", &raw)
        .env("AAA_ARTIFACT_OUTPUT", &result)
        .status_guarded()
        .context("촬영·프로파일 명령 실행 실패")?;
    ensure!(status.success(), "촬영·프로파일 명령 종료: {status}");
    let meta = result.symlink_metadata().context("AAA_ARTIFACT_OUTPUT 결과 파일이 없다")?;
    ensure!(meta.is_file() && !link(&meta) && meta.len() > 0, "결과는 비어 있지 않은 일반 파일이어야 한다");
    unused(&result)?;
    let parent = destination.parent().context("library 파일의 부모가 없다")?;
    let tmp = parent.join(format!(".{}.tmp", new_id()));
    let copy = (|| -> Result<()> {
        let mut to = fs::File::create_new(&tmp)?;
        io::copy(&mut fs::File::open(&result)?, &mut to)?;
        to.sync_all()?;
        let digest = sha256_file(&tmp)?;
        ensure!(digest == sha256_file(&result)?, "결과 파일을 복사하는 중 바뀌었다");
        artifact.work = Work::Capture { output: output.into(), sha256: Some(digest), delivered: false };
        crate::journal::write(&path.join(NOTE), &artifact)?;
        // 새 이름만 공개한다. 경합으로 같은 이름이 생겨도 기존 파일을 건드리지 않는다.
        fs::hard_link(&tmp, &destination).context("library 결과 파일 게시 실패")?;
        Ok(())
    })();
    if tmp.is_file() {
        fs::remove_file(tmp).context("library 파일 쓰기 임시 사본 제거 실패")?;
    }
    copy?;
    println!("library/{output}");
    Ok(())
}

fn git(cwd: &Path, args: &[&std::ffi::OsStr]) -> Result<Vec<u8>> {
    let out = Command::new("git").current_dir(cwd).args(args).capture_output()?;
    ensure!(out.status.success(), "git {}: {}", args[0].to_string_lossy(), String::from_utf8_lossy(&out.stderr).trim());
    Ok(out.stdout)
}

fn revision(cwd: &Path, rev: &str) -> Result<String> {
    let out = git(cwd, &["rev-parse".as_ref(), "--verify".as_ref(), "--end-of-options".as_ref(), rev.as_ref()])?;
    Ok(String::from_utf8(out)?.trim().to_owned())
}

fn git_dir(cwd: &Path) -> Result<PathBuf> {
    let out = git(cwd, &["rev-parse".as_ref(), "--path-format=absolute".as_ref(), "--git-common-dir".as_ref()])?;
    Ok(Path::new(std::str::from_utf8(&out)?.trim()).canonicalize()?)
}

pub fn verify_workspace(rev: &str, command: &[OsString], json: bool) -> Result<std::process::ExitStatus> {
    let cwd = std::env::current_dir()?;
    let commit = revision(&cwd, &format!("{rev}^{{commit}}"))?;
    let git_dir = git_dir(&cwd)?;
    let (path, mut artifact) =
        register(Work::Verify { git_dir: git_dir.clone(), commit: commit.clone(), done: false })?;
    let source = path.join(SOURCE);
    git(&cwd, &["worktree".as_ref(), "add".as_ref(), "--detach".as_ref(), source.as_os_str(), commit.as_ref()])?;
    let mut verify = Command::new(std::env::current_exe()?);
    if json {
        verify.arg("--json");
    }
    let status = verify
        .args(["verify", "--"])
        .args(command)
        .current_dir(&source)
        .env("CARGO_TARGET_DIR", source.join(TARGET))
        .env("PYTHONDONTWRITEBYTECODE", "1")
        .status_guarded()
        .context("검증 명령 실행 실패")?;
    if !status.success() {
        eprintln!("검증 명령 종료: {status} · 기록 보존 {}", source.display());
        return Ok(status);
    }
    keep_verification_logs(&cwd, &path)?;
    if let Err(e) = reclaim_verify(&path, &artifact.work) {
        eprintln!("검증 공간 정리 보류: {e:#}");
    }
    artifact.work = Work::Verify { git_dir, commit, done: true };
    crate::journal::write(&path.join(NOTE), &artifact)?;
    Ok(status)
}

fn keep_verification_logs(cwd: &Path, path: &Path) -> Result<()> {
    let source = path.join(SOURCE).join(TARGET);
    if dir(&source)?.is_none() {
        return Ok(());
    }
    let mut destination = cwd.to_path_buf();
    for part in
        [std::ffi::OsStr::new(TARGET), "aaa-verification".as_ref(), path.file_name().context("검증 산출물 ID가 없다")?]
    {
        destination.push(part);
        if dir(&destination)?.is_none() {
            fs::create_dir(&destination)?;
        }
    }
    for name in ["verification", "ci-local"] {
        let logs = source.join(name);
        if dir(&logs)?.is_some() {
            let to = destination.join(name);
            ensure!(metadata(&to)?.is_none(), "검증 기록 보관 위치가 이미 있다");
            fs::rename(&logs, &to).with_context(|| format!("검증 기록 보존: {}", logs.display()))?;
            eprintln!("검증 기록 {}", to.display());
        }
    }
    Ok(())
}

fn remove_tree(path: &Path, base: &Metadata) -> Result<()> {
    if let Some(meta) = dir(path)? {
        ensure!(same_device(base, &meta), "산출물 아래 다른 볼륨이 있다");
        check_tree(path, base)?;
        unused(path)?;
        fs::remove_dir_all(path)?;
    }
    Ok(())
}

fn reclaim_verify(path: &Path, work: &Work) -> Result<()> {
    let Work::Verify { git_dir: repo, commit, .. } = work else { bail!("검증 공간 기록이 아니다") };
    let source = path.join(SOURCE);
    let base = dir(path)?.context("검증 공간이 없다")?;
    let Some(meta) = dir(&source)? else { return Ok(()) };
    ensure!(same_device(&base, &meta) && git_dir(&source)? == *repo, "검증 checkout의 저장소·볼륨이 바뀌었다");
    ensure!(revision(&source, "HEAD")? == *commit, "검증 checkout의 커밋이 바뀌었다");
    let status =
        git(&source, &["status".as_ref(), "--porcelain=v1".as_ref(), "--ignored=matching".as_ref(), "-z".as_ref()])?;
    ensure!(
        status
            .split(|b| *b == 0)
            .filter(|row| !row.is_empty())
            .all(|row| { matches!(row, b"!! target/" | b"!! web/node_modules/" | b"!! web/dist/") }),
        "검증 checkout에 바뀐 소스 또는 등록하지 않은 자료가 있다"
    );
    remove_tree(&source.join(TARGET), &base)?;
    unused(&source)?;
    git(repo, &["worktree".as_ref(), "remove".as_ref(), source.as_os_str()])?;
    Ok(())
}

pub(super) fn size(path: &Path) -> Result<u64> {
    let Some(base) = metadata(path)? else { return Ok(0) };
    let mut bytes = 0u64;
    let mut pending = vec![path.to_path_buf()];
    while let Some(item) = pending.pop() {
        let m = item.symlink_metadata()?;
        if link(&m) || !same_device(&base, &m) {
            continue;
        }
        if m.is_dir() {
            for e in fs::read_dir(item)? {
                pending.push(e?.path());
            }
        } else if m.is_file() {
            bytes = bytes.saturating_add(m.len());
        }
    }
    Ok(bytes)
}

fn status(name: String, path: &Path, reason: String, attempted: Option<u64>) -> ArtifactStatus {
    ArtifactStatus { name, reason, bytes: size(path).ok(), attempted_at_ms: attempted, expires_at_ms: None }
}

/// 기한이 지난 검증 checkout은 바뀐 소스·실패 기록이 있어도 지운다. 저장소의 이 worktree 기록만 함께 지운다.
fn discard_verify(path: &Path, repo: &Path) -> Result<()> {
    let source = path.join(SOURCE);
    let base = dir(path)?.context("검증 공간이 없다")?;
    let Some(meta) = dir(&source)? else { return Ok(()) };
    ensure!(same_device(&base, &meta), "검증 checkout 아래 다른 볼륨이 있다");
    check_tree(&source, &base)?;
    unused(&source)?;
    let admin = worktree_admin(repo, &source);
    // 저장소가 없거나 옮겨졌으면 git 없이 폴더와 이 checkout의 기록만 지운다.
    let removed = repo.is_dir()
        && git(
            repo,
            &["worktree".as_ref(), "remove".as_ref(), "--force".as_ref(), "--force".as_ref(), source.as_os_str()],
        )
        .is_ok();
    if !removed {
        remove_tree(&source, &base)?;
        if let Some(admin) = admin {
            fs::remove_dir_all(&admin).with_context(|| format!("검증 worktree 기록 정리: {}", admin.display()))?;
        }
    }
    Ok(())
}

/// `source/.git`이 가리키는 저장소 안 기록 폴더. 그 기록도 이 checkout을 가리킬 때만 돌려준다.
fn worktree_admin(repo: &Path, source: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(source.join(".git")).ok()?;
    let admin = Path::new(text.strip_prefix("gitdir:")?.trim()).canonicalize().ok()?;
    let back = fs::read_to_string(admin.join("gitdir")).ok()?;
    let points_back = Path::new(back.trim()).canonicalize().ok()? == source.join(".git").canonicalize().ok()?;
    (admin.parent()? == repo.join("worktrees") && points_back).then_some(admin)
}

fn reclaim(path: &Path, artifact: &Artifact, expired: bool) -> Result<()> {
    match &artifact.work {
        // 완료 기록 뒤 회수가 막힌 checkout(허용 밖 무시 파일 등)도 기한이 지나면 지운다.
        Work::Verify { git_dir, .. } if expired => discard_verify(path, git_dir)?,
        Work::Verify { .. } => reclaim_verify(path, &artifact.work)?,
        Work::Capture { .. } => {
            let base = dir(path)?.context("촬영 공간이 없다")?;
            remove_tree(&path.join(RAW), &base)?;
            remove_tree(&path.join(DELIVERY), &base)?;
        }
    }
    Ok(())
}

fn artifact_status(
    path: &Path,
    owner: &str,
    copies: &[ArtifactCopy],
    needs: &mut Vec<ArtifactCopy>,
    expired: bool,
) -> Result<Option<ArtifactStatus>> {
    let journal = path.join(NOTE);
    let mut artifact = crate::journal::read::<Artifact>(&journal)?.context("산출물 생성 기록이 없다")?;
    ensure!(artifact.owner == owner, "산출물 소유자가 다르다");
    let (name, blocked) = match &mut artifact.work {
        Work::Capture { output, sha256, delivered } => {
            if !*delivered
                && sha256.as_ref().is_some_and(|sha| copies.iter().any(|c| c.path == *output && c.sha256 == *sha))
            {
                *delivered = true;
                crate::journal::write(&journal, &artifact)?;
            }
            let Work::Capture { output, sha256, delivered } = &artifact.work else { unreachable!() };
            if !delivered && let Some(sha256) = sha256 {
                needs.push(ArtifactCopy { path: output.clone(), sha256: sha256.clone() });
            }
            (format!("촬영·프로파일 · {output}"), (!*delivered).then_some("최종 전달물 사본 미확인"))
        }
        Work::Verify { done, .. } => ("검증 공간".into(), (!*done).then_some("검증 완료 기록 미확인")),
    };
    if let Some(reason) = blocked
        && !expired
    {
        return Ok(Some(status(name, path, reason.into(), None)));
    }
    let attempt = now_ms();
    let removed = reclaim(path, &artifact, expired).and_then(|()| {
        for entry in fs::read_dir(path)? {
            ensure!(entry?.file_name() == NOTE, "산출물 폴더에 등록하지 않은 자료가 있다");
        }
        Ok(())
    });
    if let Err(e) = removed {
        let remaining = status(name, path, format!("{e:#}"), Some(attempt));
        artifact.status = Some(remaining.clone());
        crate::journal::write(&journal, &artifact)?;
        return Ok(Some(remaining));
    }
    fs::remove_file(journal)?;
    fs::remove_dir(path)?;
    Ok(None)
}

pub(super) fn inspect_slot(
    slot: &Path,
    owner: &str,
    copies: &[ArtifactCopy],
    needs: &mut Vec<ArtifactCopy>,
    expired: bool,
) -> Result<Vec<ArtifactStatus>> {
    let data = slot.join(DATA);
    let area = data.join(AREA);
    if dir(&data)?.is_none() || !on_work_volume(&area, slot)? {
        return Ok(Vec::new());
    }
    ensure!(slot_owner(&data)? == owner, "임시 공간 소유자가 다르다");
    let mut remaining = Vec::new();
    for item in fs::read_dir(&area)? {
        let item = item?;
        let path = item.path();
        let mut check = || -> Result<Option<ArtifactStatus>> {
            ensure!(item.file_name().to_str().is_some_and(valid_id), "등록된 산출물 이름이 아니다");
            ensure!(on_work_volume(&path, slot)?, "등록된 산출물 폴더가 없다");
            artifact_status(&path, owner, copies, needs, expired)
        };
        match check() {
            Ok(Some(entry)) => remaining.push(entry),
            Ok(None) => {}
            // 기한이 지나면 소유를 확인한 칸 안의 읽을 수 없는 산출물 폴더도 지운다.
            Err(_) if expired && discard_unknown(&path, slot).is_ok() => {}
            Err(e) => remaining.push(status("산출물".into(), &path, format!("{e:#}"), Some(now_ms()))),
        }
    }
    Ok(remaining)
}

fn discard_unknown(path: &Path, slot: &Path) -> Result<()> {
    let base = dir(slot)?.context("전용 임시 폴더가 없다")?;
    let meta = path.symlink_metadata()?;
    ensure!(same_device(&base, &meta), "산출물 아래 다른 볼륨이 있다");
    if meta.is_dir() && !link(&meta) {
        return remove_tree(path, &base);
    }
    if !link(&meta) {
        unused(path)?;
    }
    Ok(super::remove_entry(path, &meta)?)
}

pub(super) fn ensure_empty(data: &Path) -> Result<()> {
    let area = data.join(AREA);
    if on_work_volume(&area, data)? {
        ensure!(fs::read_dir(area)?.next().is_none(), "등록 산출물이 남아 있다");
    }
    Ok(())
}

impl Agent {
    pub(crate) fn check_thread_artifacts(
        &self,
        check: &ArtifactCheck,
    ) -> Result<(Vec<ArtifactStatus>, u64, Vec<ArtifactCopy>)> {
        let _ops = OPERATIONS.lock().unwrap();
        let cfg = self.threads_cfg.lock().unwrap().clone();
        let _lease = cfg.lease()?;
        let target = &check.target;
        let cwd = Path::new(&target.cwd);
        let journal = record(&cfg, &target.run)?;
        let mut slots: Vec<Slot> = crate::journal::read(&journal)?.unwrap_or_default();
        let running = self
            .sessions()
            .iter()
            .any(|s| s.state.is_running() && (s.name == target.run || s.cwd.as_deref() == Some(target.cwd.as_str())));
        let mut remaining = Vec::new();
        let mut removed = 0;
        let mut needs = Vec::new();
        slots.retain(|slot| {
            if slot.cwd != cwd {
                return true;
            }
            let attempt = now_ms();
            let mut measured = None;
            let mut operation = || -> Result<bool> {
                let root = cfg.root_for_path(&slot.root)?.context("등록된 임시 공간 작업 루트가 없다")?;
                root.check(&slot.root)?;
                ensure!(root.real_path == slot.root, "등록된 임시 공간 작업 루트가 바뀌었다");
                let path = slot_path(&slot.root, slot)?;
                if !on_work_volume(&path, &slot.root)? {
                    return Ok(check.clean_slot);
                }
                measured = Some(path.clone());
                let expired = check.expired && check.clean_slot && !running;
                let entries = inspect_slot(&path, &slot.owner, &check.copies, &mut needs, expired)?;
                let blocked = !entries.is_empty();
                remaining.extend(entries);
                if check.clean_slot {
                    ensure!(!running, "임시 공간을 쓰는 세션이 실행 중이다");
                    if blocked {
                        let reason = match super::trim_slot(&path, &slot.owner) {
                            Ok(()) => "등록 산출물이 남아 있다".into(),
                            Err(e) => format!("등록 산출물이 남아 있다 · 나머지 자료 정리 실패: {e:#}"),
                        };
                        remaining.push(status("전용 임시 공간".into(), &path, reason, Some(attempt)));
                        return Ok(false);
                    }
                    remove_slot(&path, &slot.owner)?;
                    return Ok(true);
                }
                if check.resolved && !blocked {
                    remaining.push(status("전용 임시 공간".into(), &path, "마지막 사본 미확인".into(), None));
                }
                Ok(false)
            };
            match operation() {
                Ok(true) => {
                    removed += 1;
                    false
                }
                Ok(false) => true,
                Err(e) => {
                    remaining.push(ArtifactStatus {
                        name: "전용 임시 공간".into(),
                        reason: format!("{e:#}"),
                        bytes: measured.as_deref().and_then(|path| size(path).ok()),
                        attempted_at_ms: Some(attempt),
                        expires_at_ms: None,
                    });
                    true
                }
            }
        });
        if removed > 0 {
            crate::journal::write(&journal, &slots)?;
        }
        if let Some(reason) = &check.protected_worktree {
            let root = cfg.root_for_path(cwd)?.context("보존 worktree가 등록된 작업 루트 밖이다")?;
            root.check(cwd)?;
            if dir(cwd)?.is_some() {
                let build = cwd.join(TARGET);
                let tag = build.join("CACHEDIR.TAG");
                if dir(&build).is_ok_and(|m| m.is_some())
                    && metadata(&tag).is_ok_and(|m| m.is_some_and(|m| m.is_file() && !link(&m) && m.len() <= 4096))
                    && fs::read(&tag)
                        .is_ok_and(|bytes| bytes.starts_with(b"Signature: 8a477f597d28d172789f06886806bc55"))
                {
                    remaining.push(status("빌드 산출물 후보".into(), &build, "분리 회수 후보".into(), None));
                }
                remaining.push(status("작업 폴더".into(), cwd, reason.clone(), None));
            }
        }
        if check.prune_account && check.resolved && !running {
            match super::harness_cache::prune(&self.state, &target.run) {
                Ok(rows) => remaining.extend(rows),
                Err(e) => remaining.push(ArtifactStatus {
                    name: "격리 홈 캐시".into(),
                    reason: format!("{e:#}"),
                    bytes: None,
                    attempted_at_ms: Some(now_ms()),
                    expires_at_ms: None,
                }),
            }
        }
        needs.truncate(256);
        Ok((remaining, removed, needs))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use aaa_proto::ThreadTempTarget;

    fn sh_git(cwd: &Path, args: &[&str]) {
        let out = Command::new("git").current_dir(cwd).args(args).capture_output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    fn add(area: &Path, owner: &str, work: Work) -> PathBuf {
        let path = area.join(new_id());
        fs::create_dir_all(&path).unwrap();
        crate::journal::write(&path.join(NOTE), &Artifact { owner: owner.into(), work, status: None }).unwrap();
        path
    }

    #[test]
    fn resolved_slot_drops_links_and_unregistered_data_and_expiry_drops_unconfirmed_artifacts() {
        let base = std::env::temp_dir().join(format!("aaa-art-expire-{}", new_id()));
        let root = base.join("work");
        let cwd = root.join("demo").join("t-0001");
        fs::create_dir_all(&cwd).unwrap();
        let cfg = ThreadsConfig { work_root: root, state_dir: Some(base.join("state")), ..Default::default() };
        let mut spec = SpawnSpec {
            name: "demo/t-0001".into(),
            argv: Vec::new(),
            cwd: Some(cwd.to_str().unwrap().into()),
            env: vec![("AAA_PROJECT".into(), "demo".into()), ("AAA_THREAD".into(), "t-0001".into())],
            cols: 80,
            rows: 24,
            role: Some(aaa_proto::Role::Worker),
            harness: Some("custom".into()),
            profile: None,
            resolved_profile: None,
        };
        prepare(&cfg, &mut spec, false).unwrap();
        let data = PathBuf::from(&spec.env.iter().find(|(k, _)| k == ENV).unwrap().1);
        let slot = data.parent().unwrap().to_path_buf();
        let owner: String = crate::journal::read(&slot.join(".owner")).unwrap().unwrap();
        // Claude 하위 agent 출력처럼 칸 밖 기록을 가리키는 링크와 일반 자료
        let transcript = base.join("agent.jsonl");
        fs::write(&transcript, "keep").unwrap();
        let tasks = data.join("claude-501/session/tasks");
        fs::create_dir_all(&tasks).unwrap();
        std::os::unix::fs::symlink(&transcript, tasks.join("a1.output")).unwrap();
        std::os::unix::fs::symlink(&base, data.join("dir-link")).unwrap();
        fs::write(data.join("frames.bin"), "frames").unwrap();
        let fifo = Command::new("mkfifo").arg(data.join("pipe")).status().unwrap();
        assert!(fifo.success());
        // 사본을 확인하지 못한 촬영과 실패한 검증 checkout
        let area = data.join(AREA);
        let capture = add(
            &area,
            &owner,
            Work::Capture { output: "draft.png".into(), sha256: Some("00".into()), delivered: false },
        );
        fs::create_dir_all(capture.join(RAW)).unwrap();
        fs::write(capture.join(RAW).join("0001.ppm"), "raw").unwrap();
        let repo = base.join("repo");
        fs::create_dir_all(&repo).unwrap();
        sh_git(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("a.txt"), "a").unwrap();
        sh_git(&repo, &["add", "."]);
        sh_git(&repo, &["-c", "user.name=Demo", "-c", "user.email=demo@example.com", "commit", "-qm", "a"]);
        let git_dir = repo.join(".git").canonicalize().unwrap();
        let verify = add(&area, &owner, Work::Verify { git_dir: git_dir.clone(), commit: "HEAD".into(), done: false });
        let source = verify.join(SOURCE);
        sh_git(&repo, &["worktree", "add", "-q", "--detach", source.to_str().unwrap(), "HEAD"]);
        fs::write(source.join("a.txt"), "changed").unwrap();
        // 완료 기록 뒤 허용 밖 무시 파일로 회수가 막힌 checkout
        fs::write(repo.join(".gitignore"), ".pytest_cache/\n").unwrap();
        let done = add(&area, &owner, Work::Verify { git_dir: git_dir.clone(), commit: "HEAD".into(), done: true });
        let done_source = done.join(SOURCE);
        sh_git(&repo, &["worktree", "add", "-q", "--detach", done_source.to_str().unwrap(), "HEAD"]);
        fs::create_dir_all(done_source.join(".pytest_cache")).unwrap();
        fs::write(done_source.join(".pytest_cache/v"), "cache").unwrap();
        fs::write(base.join("state-check"), "").unwrap();

        let agent = Agent::new(base.join("state"), "m".into(), "mac-a".into(), true, None).unwrap();
        agent.configure_threads(cfg);
        let mut check = ArtifactCheck {
            target: ThreadTempTarget {
                run: "demo/t-0001".into(),
                cwd: cwd.to_str().unwrap().into(),
                claude_session: None,
                include_legacy: false,
            },
            copies: Vec::new(),
            protected_worktree: None,
            clean_slot: true,
            resolved: true,
            prune_account: false,
            expired: false,
        };
        let (remaining, removed, _) = agent.check_thread_artifacts(&check).unwrap();
        assert_eq!(removed, 0);
        let reasons: Vec<_> = remaining.iter().map(|r| r.reason.as_str()).collect();
        assert!(reasons.contains(&"최종 전달물 사본 미확인"), "{reasons:?}");
        assert!(reasons.contains(&"검증 완료 기록 미확인"), "{reasons:?}");
        assert!(reasons.contains(&"등록 산출물이 남아 있다"), "{reasons:?}");
        // 남은 산출물 폴더만 두고 링크·일반 자료는 지운다. 링크가 가리키던 것은 남는다.
        let left: Vec<_> = fs::read_dir(&data).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, [std::ffi::OsString::from(AREA)]);
        assert_eq!(fs::read_to_string(&transcript).unwrap(), "keep");
        assert!(base.join("state-check").is_file());
        assert!(capture.join(RAW).join("0001.ppm").is_file());
        assert!(done_source.join(".pytest_cache/v").is_file());

        check.expired = true;
        let (remaining, removed, _) = agent.check_thread_artifacts(&check).unwrap();
        assert_eq!((remaining, removed), (Vec::new(), 1));
        assert!(!slot.exists());
        assert_eq!(fs::read_to_string(&transcript).unwrap(), "keep");
        assert_eq!(fs::read_to_string(repo.join("a.txt")).unwrap(), "a");
        let list = String::from_utf8(
            Command::new("git").current_dir(&repo).args(["worktree", "list", "--porcelain"]).output().unwrap().stdout,
        )
        .unwrap();
        assert_eq!(list.matches("worktree ").count(), 1, "{list}");
        fs::remove_dir_all(base).unwrap();
    }
}
