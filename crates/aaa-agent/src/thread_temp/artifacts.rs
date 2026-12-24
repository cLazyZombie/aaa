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
/// 촬영·검증 실행기가 끝날 때까지 쥐는 잠금. 회수·정리는 이 잠금을 얻지 못하면 그 산출물을 건드리지 않는다.
const LOCK: &str = "run.lock";
/// 한 작업 칸에 동시에 둘 수 있는 등록 산출물 수.
const LIMIT: usize = 256;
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

/// 실행기가 쥔 잠금. 정상이든 실패든 실행기가 끝나면 잠금 파일도 지운다(갑자기 죽어 남은 파일은 회수가 지운다).
struct RunLock {
    file: Option<fs::File>,
    path: PathBuf,
}

impl Drop for RunLock {
    fn drop(&mut self) {
        drop(self.file.take());
        if let Err(e) = fs::remove_file(&self.path)
            && e.kind() != io::ErrorKind::NotFound
        {
            eprintln!("산출물 실행 잠금 정리 보류: {e}");
        }
    }
}

/// 실행 중인 산출물이면 `None`. 잠금 파일이 없으면(옛 판·끝난 실행) 빈 잠금을 돌려준다.
fn hold(path: &Path) -> Result<Option<Option<fs::File>>> {
    let file = match fs::File::open(path.join(LOCK)) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Some(None)),
        Err(e) => return Err(e).context("산출물 실행 잠금 확인"),
    };
    match file.try_lock() {
        Ok(()) => Ok(Some(Some(file))),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(e).context("산출물 실행 잠금 확인"),
    }
}

fn thread_data() -> Result<(PathBuf, String)> {
    let data = std::env::var_os(ENV).map(PathBuf::from).context("작업 세션의 AAA_THREAD_TMP가 필요하다")?;
    let owner = slot_owner(&data)?;
    // 환경의 표기는 자식용이다. 지울 때는 agent처럼 실제 경로를 써야 Windows의 `nul` 같은 이름도 다룬다.
    Ok((data.canonicalize()?, owner))
}

fn register(work: Work) -> Result<(PathBuf, Artifact, RunLock)> {
    let (data, owner) = thread_data()?;
    // 구판은 슬롯 직계의 모르는 항목을 발견하면 슬롯 전체를 남긴다.
    let guard = data.parent().context("전용 임시 폴더의 부모가 없다")?.join(GUARD);
    crate::journal::write(&guard, &owner)?;
    let area = data.join(AREA);
    if !on_work_volume(&area, &data)? {
        aaa_common::util::ensure_private_dir(&area)?;
    }
    on_work_volume(&area, &data)?;
    ensure!(
        fs::read_dir(&area)?.take(LIMIT).count() < LIMIT,
        "미정리 산출물 {LIMIT}개 상한: `aaa artifact list`로 상태를 보고, 「보고 대기」는 report.md를 갱신하고 \
         필요 없는 것은 `aaa artifact discard --stale`로 정리한다"
    );
    let path = area.join(new_id());
    fs::create_dir(&path).context("산출물 전용 폴더 생성 실패")?;
    // 기록보다 잠금을 먼저 둔다: 기록이 보이는 산출물은 실행이 끝날 때까지 잠겨 있다.
    let lock = path.join(LOCK);
    let file = fs::File::create_new(&lock).context("산출물 실행 잠금 생성 실패")?;
    let run = RunLock { file: Some(file), path: lock };
    run.file.as_ref().context("산출물 실행 잠금이 없다")?.try_lock().context("산출물 실행 잠금을 얻지 못했다")?;
    let artifact = Artifact { owner, work, status: None };
    crate::journal::write(&path.join(NOTE), &artifact)?;
    // 이 경로는 Git 인자와 자식 환경으로 나간다.
    Ok((crate::work_root::external(&path).to_path_buf(), artifact, run))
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
    let (path, mut artifact, _run) = register(Work::Capture { output: output.into(), sha256: None, delivered: false })?;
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
    let (path, mut artifact, _run) =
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
    if let Err(e) = path.canonicalize().map_err(Into::into).and_then(|path| reclaim_verify(&path, &artifact.work)) {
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
    let Some(held) = hold(path)? else {
        return Ok(Some(status(name, path, RUNNING.into(), None)));
    };
    let attempt = now_ms();
    if let Err(e) = reclaim(path, &artifact, expired).and_then(|()| finish_removal(path, held)) {
        let remaining = status(name, path, format!("{e:#}"), Some(attempt));
        artifact.status = Some(remaining.clone());
        crate::journal::write(&journal, &artifact)?;
        return Ok(Some(remaining));
    }
    Ok(None)
}

const RUNNING: &str = "실행 중";

/// 원본을 지운 산출물 폴더의 기록·잠금·폴더를 지운다. 기록이 남아 있는 동안은 다시 시도할 수 있다.
fn finish_removal(path: &Path, held: Option<fs::File>) -> Result<()> {
    for entry in fs::read_dir(path)? {
        let name = entry?.file_name();
        ensure!(name == NOTE || name == LOCK, "산출물 폴더에 등록하지 않은 자료가 있다");
    }
    fs::remove_file(path.join(NOTE))?;
    // Windows는 열린 파일이 든 폴더를 지우지 못한다. 잠금을 놓은 뒤 지운다.
    drop(held);
    match fs::remove_file(path.join(LOCK)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
        _ => {}
    }
    fs::remove_dir(path)?;
    Ok(())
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
            // 작업 세션의 `aaa artifact discard`가 그사이 지운 산출물이다.
            Err(_) if metadata(&path)?.is_none() => {}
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

/// 작업 세션이 자기 칸의 등록 산출물을 볼 때의 한 줄.
#[derive(Serialize)]
pub struct ArtifactEntry {
    pub id: String,
    /// `capture`·`verify`·`unknown`
    pub kind: &'static str,
    /// 촬영은 library 상대 경로, 검증은 커밋
    pub target: String,
    pub state: &'static str,
    /// `aaa artifact discard --stale`이 지우는 것
    pub stale: bool,
    pub bytes: Option<u64>,
    pub created_at_ms: Option<u64>,
    /// 지난 회수 시도가 막힌 까닭
    pub reason: Option<String>,
    pub path: PathBuf,
}

/// `aaa artifact list`의 결과
#[derive(Serialize)]
pub struct ArtifactList {
    pub count: usize,
    pub limit: usize,
    pub entries: Vec<ArtifactEntry>,
}

pub const STATE_RUNNING: &str = RUNNING;
/// library의 결과가 기록과 같다: report.md를 갱신하면 host가 회수한다.
pub const STATE_PENDING: &str = "보고 대기";

fn created(id: &str) -> Option<u64> {
    ulid::Ulid::from_string(id).ok().map(|id| id.timestamp_ms())
}

fn classify(path: &Path, id: &str, owner: &str, library: Option<&Path>) -> ArtifactEntry {
    let mut entry = ArtifactEntry {
        id: id.into(),
        kind: "unknown",
        target: String::new(),
        state: "기록 없음",
        stale: false,
        bytes: size(path).ok(),
        created_at_ms: created(id),
        reason: None,
        path: crate::work_root::external(path).into(),
    };
    if !valid_id(id) {
        entry.state = "등록 이름 아님";
        return entry;
    }
    let running = !matches!(hold(path), Ok(Some(_)));
    let artifact = match crate::journal::read::<Artifact>(&path.join(NOTE)) {
        Ok(Some(artifact)) if artifact.owner == owner => artifact,
        Ok(Some(_)) => {
            entry.state = "소유자 다름";
            return entry;
        }
        Ok(None) => {
            // 등록은 잠금을 쥔 뒤 기록을 쓴다. 기록 없이 잠긴 폴더는 막 등록하는 중이다.
            if running {
                entry.state = RUNNING;
            }
            return entry;
        }
        Err(e) => {
            entry.state = "기록 읽기 실패";
            entry.reason = Some(format!("{e:#}"));
            return entry;
        }
    };
    entry.reason = artifact.status.map(|s| s.reason);
    entry.state = match artifact.work {
        Work::Capture { output, sha256, .. } => {
            entry.kind = "capture";
            let file = library.map(|dir| dir.join(&output));
            entry.target = output;
            match sha256 {
                _ if running => RUNNING,
                None => "결과 없음",
                Some(sha) => match file.as_deref().map(|file| (file, file.symlink_metadata())) {
                    Some((file, Ok(m))) if m.is_file() && !link(&m) => {
                        if sha256_file(file).is_ok_and(|digest| digest == sha) {
                            STATE_PENDING
                        } else {
                            "library 결과 바뀜"
                        }
                    }
                    _ => "library 결과 없음",
                },
            }
        }
        Work::Verify { commit, done, .. } => {
            entry.kind = "verify";
            entry.target = commit;
            match done {
                _ if running => RUNNING,
                true => "검증 성공·회수 막힘",
                false => "검증 실패",
            }
        }
    };
    entry.stale = !matches!(entry.state, RUNNING | STATE_PENDING);
    entry
}

fn library_dir() -> Option<PathBuf> {
    std::env::var_os("AAA_THREAD_WORK_DIR").map(|dir| PathBuf::from(dir).join("library"))
}

/// `aaa artifact list`: 이 작업 칸의 등록 산출물. host에 묻지 않고 기록과 작업 library만 본다.
pub fn list_artifacts() -> Result<ArtifactList> {
    let (data, owner) = thread_data()?;
    list_in(&data, &owner, library_dir().as_deref())
}

fn list_in(data: &Path, owner: &str, library: Option<&Path>) -> Result<ArtifactList> {
    let area = data.join(AREA);
    let mut entries = Vec::new();
    if dir(&area)?.is_some() {
        for item in fs::read_dir(&area)? {
            let item = item?;
            let id = item.file_name().to_string_lossy().into_owned();
            entries.push(classify(&item.path(), &id, owner, library));
        }
    }
    entries.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(ArtifactList { count: entries.len(), limit: LIMIT, entries })
}

/// 정리 결과 한 줄. `error`가 없으면 지웠다.
#[derive(Serialize)]
pub struct Discarded {
    pub id: String,
    pub target: String,
    pub error: Option<String>,
}

fn discard_one(path: &Path, owner: &str, data: &Path) -> Result<()> {
    let held = hold(path)?.context("실행 중이다")?;
    match crate::journal::read::<Artifact>(&path.join(NOTE))? {
        Some(artifact) => {
            ensure!(artifact.owner == owner, "산출물 소유자가 다르다");
            // 기한이 지난 회수와 같다: 원본·실패 checkout을 지우고 library는 건드리지 않는다.
            reclaim(path, &artifact, true)?;
            finish_removal(path, held)
        }
        None => {
            drop(held);
            discard_unknown(path, data)
        }
    }
}

/// `aaa artifact discard`: 지정한 산출물(또는 `--stale` 후보 전부)을 지운다. 실행 중인 것은 남긴다.
pub fn discard_artifacts(ids: &[String], stale: bool) -> Result<Vec<Discarded>> {
    let (data, owner) = thread_data()?;
    discard_in(&data, &owner, library_dir().as_deref(), ids, stale)
}

fn discard_in(data: &Path, owner: &str, library: Option<&Path>, ids: &[String], stale: bool) -> Result<Vec<Discarded>> {
    ensure!(stale == ids.is_empty(), "지울 산출물 ID나 --stale 중 하나만 준다");
    let area = data.join(AREA);
    let entries = list_in(data, owner, library)?.entries;
    let targets: Vec<(String, String)> = if stale {
        entries.into_iter().filter(|e| e.stale).map(|e| (e.id, e.target)).collect()
    } else {
        ids.iter()
            .map(|id| {
                let entry = entries.iter().find(|e| e.id == *id);
                ensure!(entry.is_some(), "등록 산출물이 아니다: {id}");
                Ok((id.clone(), entry.map(|e| e.target.clone()).unwrap_or_default()))
            })
            .collect::<Result<_>>()?
    };
    let mut out = Vec::new();
    for (id, target) in targets {
        ensure!(valid_id(&id), "등록된 산출물 이름이 아니다: {id}");
        let path = area.join(&id);
        let error = discard_one(&path, owner, data).err().map(|e| format!("{e:#}"));
        out.push(Discarded { id, target, error });
    }
    Ok(out)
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

    /// 실험실 칸: `prepare`로 만든 전용 임시 폴더와 그 소유자.
    fn lab(base: &Path) -> (ThreadsConfig, PathBuf, PathBuf, String) {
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
        let owner: String = crate::journal::read(&data.parent().unwrap().join(".owner")).unwrap().unwrap();
        (cfg, cwd, data, owner)
    }

    fn capture_at(area: &Path, owner: &str, output: &str, sha256: Option<String>) -> PathBuf {
        let path = add(area, owner, Work::Capture { output: output.into(), sha256, delivered: false });
        fs::create_dir_all(path.join(RAW)).unwrap();
        fs::write(path.join(RAW).join("0001.ppm"), "frame").unwrap();
        path
    }

    fn locked(path: &Path) -> fs::File {
        let file = fs::File::create(path.join(LOCK)).unwrap();
        file.try_lock().unwrap();
        file
    }

    /// close만 하면 다른 시험이 fork한 자식이 exec 전까지 공유 잠금을 붙잡는다. 명시적으로 풀어 바로 끝난 상태로 만든다.
    fn released(file: fs::File) {
        file.unlock().unwrap();
    }

    #[test]
    fn thread_lists_and_discards_its_artifacts_but_keeps_running_ones_and_library() {
        let base = std::env::temp_dir().join(format!("aaa-art-discard-{}", new_id()));
        let (_, _, data, owner) = lab(&base);
        let area = data.join(AREA);
        fs::create_dir_all(&area).unwrap();
        let library = base.join("library");
        fs::create_dir_all(&library).unwrap();
        fs::write(library.join("pending.png"), "pending").unwrap();
        fs::write(library.join("changed.png"), "new").unwrap();
        let pending_sha = sha256_file(&library.join("pending.png")).unwrap();
        let old_sha = Some("0".repeat(64));
        let failed = capture_at(&area, &owner, "failed.png", None);
        let pending = capture_at(&area, &owner, "pending.png", Some(pending_sha));
        let changed = capture_at(&area, &owner, "changed.png", old_sha.clone());
        let gone = capture_at(&area, &owner, "gone.png", old_sha);
        let running = capture_at(&area, &owner, "running.png", None);
        let lock = locked(&running);
        let verify = add(&area, &owner, Work::Verify { git_dir: base.join("none"), commit: "abc".into(), done: false });
        let id = |path: &Path| path.file_name().unwrap().to_str().unwrap().to_owned();

        let listed = list_in(&data, &owner, Some(&library)).unwrap();
        assert_eq!((listed.count, listed.limit), (6, LIMIT));
        let state = |path: &Path| {
            let row = listed.entries.iter().find(|e| e.id == id(path)).unwrap();
            (row.state, row.stale)
        };
        assert_eq!(state(&failed), ("결과 없음", true));
        assert_eq!(state(&pending), (STATE_PENDING, false));
        assert_eq!(state(&changed), ("library 결과 바뀜", true));
        assert_eq!(state(&gone), ("library 결과 없음", true));
        assert_eq!(state(&running), (RUNNING, false));
        assert_eq!(state(&verify), ("검증 실패", true));

        // 실행 중인 것은 ID로 골라도 남긴다
        let kept = discard_in(&data, &owner, Some(&library), &[id(&running)], false).unwrap();
        assert!(kept[0].error.as_deref().is_some_and(|e| e.contains("실행 중")), "{:?}", kept[0].error);
        assert!(discard_in(&data, &owner, Some(&library), &["01MISSING0000000000000000X".into()], false).is_err());
        assert!(discard_in(&data, &owner, Some(&library), &[], false).is_err());

        let done = discard_in(&data, &owner, Some(&library), &[], true).unwrap();
        assert_eq!(done.len(), 4);
        assert!(done.iter().all(|row| row.error.is_none()), "{:?}", done.iter().map(|r| &r.error).collect::<Vec<_>>());
        let mut left: Vec<_> = fs::read_dir(&area).unwrap().map(|e| e.unwrap().path()).collect();
        left.sort();
        let mut want = vec![pending.clone(), running.clone()];
        want.sort();
        assert_eq!(left, want);
        assert!(pending.join(RAW).join("0001.ppm").is_file() && running.join(RAW).join("0001.ppm").is_file());
        // library 결과 파일은 그대로다
        assert_eq!(fs::read_to_string(library.join("pending.png")).unwrap(), "pending");
        assert_eq!(fs::read_to_string(library.join("changed.png")).unwrap(), "new");

        // 끝난 실행(잠금 파일만 남음)과 「보고 대기」는 ID로 지울 수 있다
        released(lock);
        let done = discard_in(&data, &owner, Some(&library), &[id(&running), id(&pending)], false).unwrap();
        assert!(done.iter().all(|row| row.error.is_none()));
        assert_eq!(fs::read_dir(&area).unwrap().count(), 0);
        assert!(library.join("pending.png").is_file());
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn host_reclaim_skips_locked_artifacts_and_removes_stale_locks() {
        let base = std::env::temp_dir().join(format!("aaa-art-lock-{}", new_id()));
        let (cfg, cwd, data, owner) = lab(&base);
        let area = data.join(AREA);
        fs::create_dir_all(&area).unwrap();
        // 성공 기록이 있고 checkout이 없는 검증: 잠금만 없으면 바로 회수된다
        let done = add(&area, &owner, Work::Verify { git_dir: base.join("none"), commit: "abc".into(), done: true });
        let lock = locked(&done);
        let agent = Agent::new(base.join("state"), "m".into(), "mac-a".into(), true, None).unwrap();
        agent.configure_threads(cfg);
        let check = ArtifactCheck {
            target: ThreadTempTarget {
                run: "demo/t-0001".into(),
                cwd: cwd.to_str().unwrap().into(),
                claude_session: None,
                include_legacy: false,
            },
            copies: Vec::new(),
            protected_worktree: None,
            clean_slot: false,
            resolved: false,
            prune_account: false,
            expired: false,
        };
        let (remaining, _, _) = agent.check_thread_artifacts(&check).unwrap();
        assert_eq!(remaining.iter().map(|r| r.reason.as_str()).collect::<Vec<_>>(), [RUNNING]);
        assert!(done.join(NOTE).is_file());
        // 실행기가 죽어 잠금 파일만 남았다
        released(lock);
        let (remaining, _, _) = agent.check_thread_artifacts(&check).unwrap();
        assert!(remaining.is_empty(), "{remaining:?}");
        assert!(!done.exists());
        fs::remove_dir_all(base).unwrap();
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

// 필요: Git은 `\\?\` 인자로 worktree를 만들지 못한다(t-3421). 보통 꼴로 만든 checkout을 기록의 실제 경로로 회수하고,
// 그 표기로만 지워지는 `nul` 파일이 있어도 정리가 끝난다.
#[cfg(all(test, windows))]
#[test]
fn windows_worktree_made_with_a_plain_path_is_reclaimed_by_its_real_path() {
    let base = std::env::temp_dir().join(format!("aaa-art-win-{}", new_id()));
    let repo = base.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let run = |args: &[&str]| git(&repo, &args.iter().map(std::ffi::OsStr::new).collect::<Vec<_>>()).unwrap();
    run(&["init", "-q", "-b", "main"]);
    fs::write(repo.join("a.txt"), "a").unwrap();
    run(&["add", "."]);
    run(&["-c", "user.name=Demo", "-c", "user.email=demo@example.com", "commit", "-qm", "a"]);
    let commit = revision(&repo, "HEAD").unwrap();
    let repo_dir = git_dir(&repo).unwrap();
    for expired in [false, true] {
        let path = base.join(if expired { "expired" } else { "done" });
        fs::create_dir(&path).unwrap();
        let real = path.canonicalize().unwrap();
        assert!(real.to_str().unwrap().starts_with(r"\\?\"));
        let source = crate::work_root::external(&real).join(SOURCE);
        run(&["worktree", "add", "-q", "--detach", source.to_str().unwrap(), "HEAD"]);
        if expired {
            fs::write(source.join("a.txt"), "changed").unwrap();
        }
        let work = Work::Verify { git_dir: repo_dir.clone(), commit: commit.clone(), done: !expired };
        reclaim(&real, &Artifact { owner: "owner".into(), work, status: None }, expired).unwrap();
        assert!(!source.exists());
        assert_eq!(
            String::from_utf8(run(&["worktree", "list", "--porcelain"])).unwrap().matches("worktree ").count(),
            1
        );
    }
    let capture = base.join("capture");
    fs::create_dir_all(capture.join(RAW)).unwrap();
    let real = capture.canonicalize().unwrap();
    fs::write(real.join(RAW).join("nul"), "raw").unwrap();
    // `aaa artifact list --json`의 경로는 작업 세션이 도구에 넘긴다.
    let listed = classify(&real, "id", "owner", None).path;
    assert!(!listed.to_str().unwrap().starts_with(r"\\?\"), "{}", listed.display());
    let work = Work::Capture { output: "a.png".into(), sha256: None, delivered: false };
    reclaim(&real, &Artifact { owner: "owner".into(), work, status: None }, false).unwrap();
    assert!(!capture.join(RAW).exists());
    fs::remove_dir_all(base).unwrap();
}
