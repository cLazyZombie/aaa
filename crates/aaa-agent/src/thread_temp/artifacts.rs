//! 새 작업이 명시적으로 등록한 원본과 검증 공간의 수명.
use super::*;
use aaa_common::{
    child_process::StdCommandExt as _,
    util::{new_id, now_ms, sha256_file},
};
use aaa_proto::{ArtifactCheck, ArtifactCopy, ArtifactStatus};
use std::{ffi::OsString, io, process::Command};

const AREA: &str = ".aaa-artifacts";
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
    ArtifactStatus { name, reason, bytes: size(path).ok(), attempted_at_ms: attempted }
}

fn reclaim(path: &Path, artifact: &Artifact) -> Result<()> {
    match &artifact.work {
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
    if let Some(reason) = blocked {
        return Ok(Some(status(name, path, reason.into(), None)));
    }
    let attempt = now_ms();
    let removed = reclaim(path, &artifact).and_then(|()| {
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
            artifact_status(&path, owner, copies, needs)
        };
        match check() {
            Ok(Some(entry)) => remaining.push(entry),
            Ok(None) => {}
            Err(e) => remaining.push(status("산출물".into(), &path, format!("{e:#}"), Some(now_ms()))),
        }
    }
    Ok(remaining)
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
                let entries = inspect_slot(&path, &slot.owner, &check.copies, &mut needs)?;
                let blocked = !entries.is_empty();
                remaining.extend(entries);
                if check.clean_slot {
                    ensure!(!running, "임시 공간을 쓰는 세션이 실행 중이다");
                    if blocked {
                        remaining.push(status(
                            "전용 임시 공간".into(),
                            &path,
                            "등록 산출물이 남아 있다".into(),
                            Some(attempt),
                        ));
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
                }),
            }
        }
        needs.truncate(256);
        Ok((remaining, removed, needs))
    }
}
