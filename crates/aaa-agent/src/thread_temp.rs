//! thread가 소유한 임시 공간. 보고·library, harness 계정 홈과 수명이 다르다.
use super::{Agent, threads::ThreadsConfig};
use aaa_proto::{SpawnSpec, ThreadTempTarget};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};

pub(crate) mod artifacts;
mod deployment;
mod harness_cache;
mod legacy;
mod sweep;

static OPERATIONS: std::sync::Mutex<()> = std::sync::Mutex::new(());
const ENV: &str = "AAA_THREAD_TMP";
// Claude의 per-UID 폴더까지 44바이트 안에 들도록 작업 루트 아래를 짧게 쓴다.
const AREA: &str = ".t";
const DATA: &str = "f";

#[derive(Serialize, Deserialize)]
struct Slot {
    cwd: PathBuf,
    root: PathBuf,
    key: String,
    owner: String,
}

fn record(cfg: &ThreadsConfig, run: &str) -> Result<PathBuf> {
    let (project, id) = aaa_proto::account_run_parts(run).context("임시 공간 thread 이름 형식이 아니다")?;
    ensure!(aaa_proto::valid_thread(id), "임시 공간 thread ID 형식이 아니다");
    Ok(cfg
        .state_dir
        .as_deref()
        .context("임시 공간 상태 폴더가 없다")?
        .join("thread-temp")
        .join(project)
        .join(format!("{id}.json")))
}

fn metadata(path: &Path) -> Result<Option<Metadata>> {
    match path.symlink_metadata() {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("임시 경로 확인: {}", path.display())),
    }
}

fn link(m: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        m.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
    }
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}

fn dir(path: &Path) -> Result<Option<Metadata>> {
    let Some(m) = metadata(path)? else { return Ok(None) };
    ensure!(m.is_dir() && !link(&m), "임시 경로가 실제 폴더가 아니다: {}", path.display());
    Ok(Some(m))
}

fn on_work_volume(path: &Path, root: &Path) -> Result<bool> {
    let volume = root.metadata().with_context(|| format!("임시 경로의 작업 루트를 열 수 없다: {}", root.display()))?;
    let Some(m) = dir(path)? else { return Ok(false) };
    ensure!(same_device(&volume, &m), "임시 경로가 작업 볼륨 밖이다: {}", path.display());
    Ok(true)
}

fn slot_path(root: &Path, slot: &Slot) -> Result<PathBuf> {
    ensure!(slot.key.len() == 4 && slot.key.bytes().all(|b| b.is_ascii_hexdigit()), "임시 폴더 키 형식이 아니다");
    let base = root.join(AREA);
    on_work_volume(&base, root)?;
    Ok(base.join(&slot.key))
}

fn set_env(spec: &mut SpawnSpec, path: &Path) -> Result<()> {
    // 기록은 실제 경로 그대로 두고 자식 환경에만 Git Bash·링커가 읽는 표기를 넘긴다.
    let path = crate::work_root::external(path);
    let path = path.to_str().context("임시 폴더 경로를 실행 환경으로 보낼 수 없다")?;
    let names = ["TMPDIR", "TMP", "TEMP", "CLAUDE_CODE_TMPDIR", ENV];
    spec.env.retain(|(key, _)| !names.iter().any(|name| key.eq_ignore_ascii_case(name)));
    spec.env.extend(names.into_iter().map(|key| (key.into(), path.into())));
    Ok(())
}

pub(super) fn managed_run(spec: &SpawnSpec) -> Option<&str> {
    let (project, id) = aaa_proto::account_run_parts(&spec.name)?;
    let env_eq =
        |name: &str, value: &str| spec.env.iter().rev().find(|(key, _)| key == name).is_some_and(|(_, v)| v == value);
    (spec.role.is_some() && aaa_proto::valid_thread(id) && env_eq("AAA_PROJECT", project) && env_eq("AAA_THREAD", id))
        .then_some(spec.name.as_str())
}

pub(super) fn prepare(cfg: &ThreadsConfig, spec: &mut SpawnSpec, inspect_disk: bool) -> Result<()> {
    let Some(run) = managed_run(spec) else { return Ok(()) };
    let _ops = OPERATIONS.lock().unwrap();
    let _lease = cfg.lease()?;
    let cwd = Path::new(spec.cwd.as_deref().context("thread 실행 폴더가 없다")?);
    let root = cfg.root_for_path(cwd)?.context("thread 실행 폴더의 등록된 작업 루트가 없다")?;
    root.check(cwd)?;
    if inspect_disk {
        let separate = crate::work_root::check_temp_disk(&root.real_path);
        if let Err(e) = &separate {
            // 별도 디스크가 없는 머신도 등록된 작업 루트의 전용 폴더에서 시작한다.
            tracing::debug!(error = %e, "thread 임시 폴더에 현재 작업 루트 사용");
        }
        #[cfg(unix)]
        if separate.is_ok() {
            check_claude_path(spec, &root.real_path)?;
        }
    }
    let journal = record(cfg, run)?;
    let mut slots: Vec<Slot> = crate::journal::read(&journal)?.unwrap_or_default();
    let cwd = cwd.to_path_buf();
    let root_path = root.real_path;
    let slot = if let Some(i) = slots.iter().position(|s| s.cwd == cwd && s.root == root_path) {
        &slots[i]
    } else {
        let base = root_path.join(AREA);
        on_work_volume(&base, &root_path)?;
        // 짧은 이름은 충돌할 수 있다. 예약된 경로를 재사용하지 않고 별도 소유 토큰도 대조한다.
        let mut key = None;
        for _ in 0..128 {
            let next = hex::encode(rand::random::<[u8; 2]>());
            if metadata(&base.join(&next))?.is_none() && !slots.iter().any(|slot| slot.key == next) {
                key = Some(next);
                break;
            }
        }
        slots.push(Slot {
            cwd,
            root: root_path,
            key: key.context("짧은 임시 폴더 키를 확보하지 못했다")?,
            owner: aaa_common::util::new_id(),
        });
        crate::journal::write(&journal, &slots)?;
        slots.last().unwrap()
    };
    let path = slot_path(&slot.root, slot)?;
    let data = path.join(DATA);
    let parent = path.parent().context("임시 폴더의 부모가 없다")?;
    if !on_work_volume(parent, &slot.root)? {
        aaa_common::util::ensure_private_dir(parent)?;
    }
    if !on_work_volume(&path, &slot.root)? {
        fs::create_dir(&path).with_context(|| format!("thread 전용 임시 폴더 생성: {}", path.display()))?;
    }
    let owner = path.join(".owner");
    if metadata(&owner)?.is_none() && fs::read_dir(&path)?.next().is_none() {
        // 준비 기록을 먼저 쓴 뒤 빈 폴더에서 중단된 경우에도 같은 자리를 완성한다.
        aaa_common::util::ensure_private_dir(&path)?;
        crate::journal::write(&owner, &slot.owner)?;
    }
    ensure!(
        crate::journal::read::<String>(&owner)?.as_ref() == Some(&slot.owner),
        "등록된 임시 폴더의 소유를 확인할 수 없다: {}",
        path.display()
    );
    if !on_work_volume(&data, &slot.root)? {
        aaa_common::util::ensure_private_dir(&data)?;
    }
    set_env(spec, &data)
}

#[cfg(unix)]
fn check_claude_path(spec: &SpawnSpec, root: &Path) -> Result<()> {
    if spec.harness.as_deref() != Some("claude") {
        return Ok(());
    }
    // SAFETY: geteuid는 인자 없이 실행 사용자의 번호만 읽는다.
    let uid = unsafe { libc::geteuid() };
    let example = root.join(AREA).join("0000").join(DATA).join(format!("claude-{uid}"));
    ensure!(
        example.as_os_str().as_encoded_bytes().len() <= 44,
        "Claude가 시스템 임시 폴더로 대체하는 긴 경로다. 더 짧은 작업 루트가 필요하다: {}",
        root.display()
    );
    Ok(())
}

impl Agent {
    pub(super) fn clean_thread_temp(&self, target: &ThreadTempTarget) -> Result<u64> {
        let _ops = OPERATIONS.lock().unwrap();
        let cfg = self.threads_cfg.lock().unwrap().clone();
        let _lease = cfg.lease()?;
        let journal = record(&cfg, &target.run)?;
        let cwd = Path::new(&target.cwd);
        ensure!(
            !self.sessions().iter().any(
                |s| s.state.is_running() && (s.name == target.run || s.cwd.as_deref() == Some(target.cwd.as_str()))
            ),
            "임시 폴더를 쓰는 세션이 아직 실행 중이다"
        );
        let mut slots: Vec<Slot> = crate::journal::read(&journal)?.unwrap_or_default();
        let mut removed = 0;
        for slot in slots.iter().filter(|slot| slot.cwd == cwd) {
            let root = cfg.root_for_path(&slot.root)?.context("임시 폴더의 등록된 작업 루트가 없다")?;
            root.check(&slot.root)?;
            ensure!(root.real_path == slot.root, "등록된 임시 폴더의 작업 루트가 달라졌다");
            let path = slot_path(&slot.root, slot)?;
            if on_work_volume(&path, &slot.root)? {
                removed += u64::from(remove_slot(&path, &slot.owner)?);
            }
        }
        if slots.iter().any(|slot| slot.cwd == cwd) {
            slots.retain(|slot| slot.cwd != cwd);
            crate::journal::write(&journal, &slots)?;
        }
        drop(_lease);
        drop(_ops);
        // 실험실은 관리 폴더만 사용한다. 호스트의 공유 임시 영역을 보지 않는다.
        if target.include_legacy && std::env::var_os("AAA_TEST_BUILTINS").is_none() {
            let _lease = cfg.lease()?;
            removed += legacy::clean(self, &cfg, target)?;
        }
        Ok(removed)
    }
}

fn remove_slot(path: &Path, token: &str) -> Result<bool> {
    let Some(meta) = dir(path)? else { return Ok(false) };
    let owner = path.join(".owner");
    let data = path.join(DATA);
    if metadata(&owner)?.is_some() {
        ensure!(
            crate::journal::read::<String>(&owner)?.as_deref() == Some(token),
            "등록된 임시 폴더의 소유를 확인할 수 없다: {}",
            path.display()
        );
        let guard = path.join(artifacts::GUARD);
        let guarded = metadata(&guard)?.is_some();
        if guarded {
            ensure!(
                crate::journal::read::<String>(&guard)?.as_deref() == Some(token),
                "산출물 보호 표지의 소유자가 다르다"
            );
        }
        for entry in fs::read_dir(path)? {
            let name = entry?.file_name();
            ensure!(
                name == ".owner" || name == DATA || name == artifacts::GUARD,
                "전용 임시 폴더에 등록되지 않은 항목이 있다"
            );
        }
        if let Some(data_meta) = dir(&data)? {
            ensure!(same_device(&meta, &data_meta), "전용 임시 폴더 아래 다른 볼륨이 마운트되어 있다");
            artifacts::ensure_empty(&data)?;
            check_tree(&data, &meta)?;
            unused(path)?;
            // 실패 후 다시 이어갈 수 있도록 소유 표지는 자료 제거가 끝날 때까지 둔다.
            fs::remove_dir_all(&data).with_context(|| format!("thread 임시 폴더 정리: {}", data.display()))?;
        }
        if guarded {
            fs::remove_file(guard)?;
        }
        fs::remove_file(&owner)?;
    }
    // 준비 또는 삭제가 소유 표지 없이 중단된 경우에는 빈 폴더만 완료 처리한다.
    fs::remove_dir(path).with_context(|| format!("빈 thread 임시 폴더 정리: {}", path.display()))?;
    Ok(true)
}

/// 남은 등록 산출물만 두고 칸의 나머지 자료를 지운다. 작은 산출물 하나가 칸 전체를 붙잡지 않게 한다.
fn trim_slot(path: &Path, token: &str) -> Result<()> {
    let meta = dir(path)?.context("전용 임시 폴더가 없다")?;
    ensure!(
        crate::journal::read::<String>(&path.join(".owner"))?.as_deref() == Some(token),
        "등록된 임시 폴더의 소유를 확인할 수 없다: {}",
        path.display()
    );
    let data = path.join(DATA);
    let Some(data_meta) = dir(&data)? else { return Ok(()) };
    ensure!(same_device(&meta, &data_meta), "전용 임시 폴더 아래 다른 볼륨이 마운트되어 있다");
    let mut items = Vec::new();
    for entry in fs::read_dir(&data)? {
        let entry = entry?;
        if entry.file_name() != artifacts::AREA {
            let item = entry.path();
            let m = item.symlink_metadata()?;
            ensure!(same_device(&meta, &m), "임시 폴더 아래 다른 볼륨이 있다: {}", item.display());
            if m.is_dir() && !link(&m) {
                check_tree(&item, &meta)?;
            }
            #[cfg(windows)]
            if m.is_file() && !link(&m) {
                windows_exclusive(&item)?;
            }
            items.push((item, m));
        }
    }
    if items.is_empty() {
        return Ok(());
    }
    unused(&data)?;
    for (item, m) in items {
        remove_entry(&item, &m).with_context(|| format!("thread 임시 자료 정리: {}", item.display()))?;
    }
    Ok(())
}

/// 항목 하나를 지운다. 실제 폴더만 아래까지 지우고, 링크(Windows 폴더 링크·junction 포함)·파일·socket 등은 그 자체만 지운다.
fn remove_entry(path: &Path, m: &Metadata) -> std::io::Result<()> {
    if m.is_dir() && !link(m) {
        return fs::remove_dir_all(path);
    }
    match fs::remove_file(path) {
        #[cfg(windows)]
        Err(e) if link(m) => fs::remove_dir(path).map_err(|_| e),
        result => result,
    }
}

fn check_tree(path: &Path, base: &Metadata) -> Result<()> {
    let mut pending = vec![path.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let path = entry.path();
            let m = path.symlink_metadata()?;
            ensure!(same_device(base, &m), "임시 폴더 아래 다른 볼륨이 있다: {}", path.display());
            // Claude 하위 agent 출력처럼 칸 밖을 가리키는 링크는 따라가지 않는다. 지울 때도 링크 자체만 지운다.
            if link(&m) {
                continue;
            }
            #[cfg(windows)]
            if m.is_file() {
                windows_exclusive(&path)?;
            }
            if m.is_dir() {
                pending.push(path);
            }
        }
    }
    Ok(())
}

#[cfg(unix)]
fn same_device(a: &Metadata, b: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    a.dev() == b.dev()
}

#[cfg(not(unix))]
fn same_device(_: &Metadata, _: &Metadata) -> bool {
    // Windows에서 다른 볼륨으로 통하는 디렉터리 경계는 reparse point 검사에서 거부한다.
    true
}

#[cfg(unix)]
fn unused(path: &Path) -> Result<()> {
    use aaa_common::child_process::StdCommandExt as _;
    let exe = if cfg!(target_os = "macos") { "/usr/sbin/lsof" } else { "lsof" };
    let flag = if path.is_dir() { "+D" } else { "--" };
    let out = std::process::Command::new(exe)
        .args(["-nP", "-F", "p", flag])
        .arg(path)
        .capture_output()
        .with_context(|| format!("임시 파일 열린 핸들 확인: {}", path.display()))?;
    if out.status.code() == Some(1) && out.stdout.is_empty() && out.stderr.is_empty() {
        return Ok(());
    }
    if !out.stdout.is_empty() {
        bail!("프로세스가 임시 파일을 쓰고 있다: {}", path.display());
    }
    bail!(
        "임시 파일 열린 핸들 확인 실패: {} ({}): {}",
        path.display(),
        out.status,
        String::from_utf8_lossy(&out.stderr).trim()
    )
}

#[cfg(windows)]
fn windows_exclusive(path: &Path) -> Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .custom_flags(0x0020_0000)
        .open(path)
        .with_context(|| format!("잠긴 임시 파일 확인: {}", path.display()))
}

#[cfg(windows)]
fn unused(_: &Path) -> Result<()> {
    // 파일별 공유 모드 확인은 check_tree에서, 기존 프레임은 삭제할 파일 handle에서 한다.
    Ok(())
}

#[cfg(all(test, any(target_os = "macos", windows)))]
#[test]
fn thread_temp_routes_new_sessions_and_keeps_the_slot_while_in_use() {
    let base = std::env::temp_dir().join(format!("aaa-temp-{}", aaa_common::util::new_id()));
    let root = base.join("work");
    let cwd = root.join("demo").join("t-0001");
    fs::create_dir_all(&cwd).unwrap();
    let cfg = ThreadsConfig { work_root: root, state_dir: Some(base.join("state")), ..Default::default() };
    let mut spec = SpawnSpec {
        name: "demo/t-0001".into(),
        argv: Vec::new(),
        cwd: Some(cwd.to_str().unwrap().into()),
        env: vec![
            ("AAA_PROJECT".into(), "demo".into()),
            ("AAA_THREAD".into(), "t-0001".into()),
            ("temp".into(), "old".into()),
        ],
        cols: 120,
        rows: 32,
        role: Some(aaa_proto::Role::Worker),
        harness: Some("custom".into()),
        profile: None,
        resolved_profile: None,
    };
    // 시스템 디스크의 격리된 시험 폴더에서도 일반 기동 경로로 전용 위치를 얻는다.
    prepare(&cfg, &mut spec, true).unwrap();
    let value = |key: &str| spec.env.iter().find(|(k, _)| k == key).unwrap().1.as_str();
    let tmp = Path::new(value(ENV));
    assert!(tmp.starts_with(crate::work_root::external(&cfg.work_root.canonicalize().unwrap())));
    for name in ["TMPDIR", "TMP", "TEMP", "CLAUDE_CODE_TMPDIR"] {
        assert_eq!(value(name), value(ENV));
    }
    assert!(!spec.env.iter().any(|(key, _)| key == "temp"));
    let slot = tmp.parent().unwrap();
    let content = tmp.join("data.ppm");
    fs::write(&content, "fixture").unwrap();
    let owner: String = crate::journal::read(&slot.join(".owner")).unwrap().unwrap();
    let open = fs::File::open(&content).unwrap();
    assert!(remove_slot(slot, &owner).is_err());
    assert!(content.is_file());
    assert!(slot.join(".owner").is_file());
    drop(open);
    assert!(remove_slot(slot, &owner).unwrap());
    assert!(!slot.exists());
    fs::remove_dir_all(base).unwrap();
}

// 필요: 고치기 전 기록(Windows는 `\\?\` 꼴 root)의 칸을 재시작이 다시 쓰고, 정리가 산 칸·이웃 칸을 지우지 않는다(t-3421).
#[cfg(all(test, any(target_os = "macos", windows)))]
#[test]
fn thread_temp_reuses_recorded_slots_and_hands_children_a_plain_path() {
    let base = std::env::temp_dir().join(format!("aaa-temp-old-{}", aaa_common::util::new_id()));
    let root = base.join("work");
    let state = base.join("state");
    fs::create_dir_all(&root).unwrap();
    let real = root.canonicalize().unwrap();
    #[cfg(windows)]
    assert!(real.to_str().unwrap().starts_with(r"\\?\"));
    let cfg = ThreadsConfig { work_root: root.clone(), state_dir: Some(state.clone()), ..Default::default() };
    let mut temps = Vec::new();
    for (id, key) in [("t-0001", "0a01"), ("t-0002", "0a02")] {
        let run = format!("demo/{id}");
        let cwd = root.join("demo").join(id);
        fs::create_dir_all(&cwd).unwrap();
        let slot = Slot { cwd: cwd.clone(), root: real.clone(), key: key.into(), owner: format!("owner-{id}") };
        let path = real.join(AREA).join(key);
        aaa_common::util::ensure_private_dir(&path.join(DATA)).unwrap();
        crate::journal::write(&path.join(".owner"), &slot.owner).unwrap();
        fs::write(path.join(DATA).join("keep.txt"), id).unwrap();
        let journal = record(&cfg, &run).unwrap();
        aaa_common::util::ensure_private_dir(journal.parent().unwrap()).unwrap();
        crate::journal::write(&journal, &vec![slot]).unwrap();
        let mut spec = SpawnSpec {
            name: run.clone(),
            argv: Vec::new(),
            cwd: Some(cwd.to_str().unwrap().into()),
            env: vec![("AAA_PROJECT".into(), "demo".into()), ("AAA_THREAD".into(), id.into())],
            cols: 80,
            rows: 24,
            role: Some(aaa_proto::Role::Worker),
            harness: Some("custom".into()),
            profile: None,
            resolved_profile: None,
        };
        prepare(&cfg, &mut spec, false).unwrap();
        let tmp = spec.env.iter().find(|(k, _)| k == ENV).unwrap().1.clone();
        assert!(!tmp.starts_with(r"\\?\"), "{tmp}");
        assert_eq!(Path::new(&tmp).canonicalize().unwrap(), path.join(DATA).canonicalize().unwrap());
        let slots: Vec<Slot> = crate::journal::read(&journal).unwrap().unwrap();
        assert_eq!(slots.iter().map(|s| (&s.root, s.key.as_str())).collect::<Vec<_>>(), [(&real, key)]);
        temps.push((run, cwd, PathBuf::from(tmp)));
    }
    let agent = Agent::new(state, "m".into(), "win-a".into(), true, None).unwrap();
    agent.configure_threads(cfg);
    let sweep = aaa_proto::ThreadTempSweep {
        known: temps.iter().map(|(run, ..)| run.clone()).collect(),
        open: vec![temps[1].0.clone()],
        apply: true,
        min_idle_ms: 0,
    };
    let swept = agent.sweep_thread_temp(&sweep).unwrap();
    assert_eq!(swept.len(), 2);
    assert!(swept.iter().all(|s| !s.removed && s.state != aaa_proto::TempSlotState::Orphan));
    let target = ThreadTempTarget {
        run: temps[0].0.clone(),
        cwd: temps[0].1.to_str().unwrap().into(),
        claude_session: None,
        include_legacy: false,
    };
    assert_eq!(agent.clean_thread_temp(&target).unwrap(), 1);
    assert!(!temps[0].2.parent().unwrap().exists());
    assert_eq!(fs::read_to_string(temps[1].2.join("keep.txt")).unwrap(), "t-0002");
    drop(agent);
    fs::remove_dir_all(base).unwrap();
}

#[cfg(all(test, windows))]
#[test]
fn thread_temp_windows_removes_junctions_without_touching_their_targets() {
    let base = std::env::temp_dir().join(format!("aaa-temp-junction-{}", aaa_common::util::new_id()));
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
    prepare(&cfg, &mut spec, true).unwrap();
    let data = PathBuf::from(&spec.env.iter().find(|(k, _)| k == ENV).unwrap().1);
    let slot = data.parent().unwrap().to_path_buf();
    let owner: String = crate::journal::read(&slot.join(".owner")).unwrap().unwrap();
    // 칸 밖 폴더를 가리키는 junction: 지울 때 그 안을 지우지 않는다
    let outside = base.join("transcripts");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("agent.jsonl"), "keep").unwrap();
    let junction = |at: &Path| {
        let status =
            std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(at).arg(&outside).status().unwrap();
        assert!(status.success());
    };
    fs::create_dir_all(data.join("tasks")).unwrap();
    junction(&data.join("tasks").join("nested"));
    junction(&data.join("top"));
    fs::write(data.join("frames.bin"), "frames").unwrap();
    // 등록 산출물이 남은 칸은 그 폴더만 남긴다
    fs::create_dir_all(data.join(artifacts::AREA).join("held")).unwrap();
    trim_slot(&slot, &owner).unwrap();
    let left: Vec<_> = fs::read_dir(&data).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left, [std::ffi::OsString::from(artifacts::AREA)]);
    assert_eq!(fs::read_to_string(outside.join("agent.jsonl")).unwrap(), "keep");
    fs::remove_dir_all(data.join(artifacts::AREA)).unwrap();
    junction(&data.join("again"));
    assert!(remove_slot(&slot, &owner).unwrap());
    assert!(!slot.exists());
    assert_eq!(fs::read_to_string(outside.join("agent.jsonl")).unwrap(), "keep");
    fs::remove_dir_all(base).unwrap();
}
