//! 등록된 배포 후보만 보존 판정과 회수 대상으로 삼는다.
use super::*;
use aaa_common::util::{now_ms, sha256_file};
use aaa_proto::{ArtifactStatus, DeployArtifactPins};
use std::time::Instant;

const RETENTION_MS: u64 = 14 * 24 * 60 * 60 * 1000;
const MANIFEST: &str = "retention.json";
const REGISTRY: &str = "deploy-artifacts";

#[derive(Debug, PartialEq, Eq, Deserialize)]
struct Candidate {
    deployment_id: String,
    commit: String,
    sha256: String,
    created_at_ms: u64,
    preserve: bool,
    files: std::collections::BTreeMap<String, Option<String>>,
}

#[derive(Deserialize)]
struct Entry {
    path: PathBuf,
    #[serde(flatten)]
    candidate: Candidate,
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn excluded(candidate: &Candidate, pins: &DeployArtifactPins, now: u64) -> Option<&'static str> {
    if candidate.preserve {
        Some("수동 보존")
    } else if pins.sha256.contains(&candidate.sha256)
        || pins.versions.iter().any(|pin| candidate.commit.starts_with(pin))
    {
        Some("현재판·롤백판·운영 세션 판")
    } else if !pins.deployed.contains(&candidate.sha256) && now.saturating_sub(candidate.created_at_ms) < RETENTION_MS {
        Some("생성 후 14일 보존")
    } else if !pins.complete {
        Some("배포판 보존 목록 미확인")
    } else {
        None
    }
}

fn check_candidate(entry: &Entry, path: &Path, staged: bool) -> Result<()> {
    let base = dir(path)?.context("배포 후보 폴더가 없다")?;
    let mut pending = vec![path.to_path_buf()];
    let mut seen = 0;
    while let Some(parent) = pending.pop() {
        for file in fs::read_dir(parent)? {
            let item = file?.path();
            let key = item
                .strip_prefix(path)?
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            if key == MANIFEST {
                continue;
            }
            let meta = item.symlink_metadata()?;
            ensure!(!link(&meta) && same_device(&base, &meta), "배포 후보의 링크·볼륨 경계");
            let expected = entry.candidate.files.get(&key).context("배포 후보에 등록되지 않은 자료가 있다")?;
            match expected {
                Some(hash) => {
                    ensure!(meta.is_file() && sha256_file(&item)? == *hash, "배포 후보 내용이 바뀌었다: {key}");
                }
                None => {
                    ensure!(meta.is_dir(), "배포 후보 폴더 형식이 바뀌었다: {key}");
                    pending.push(item);
                }
            }
            seen += 1;
        }
    }
    ensure!(staged || seen == entry.candidate.files.len(), "배포 산출물이 등록 내용과 다르다");
    unused(path)?;
    Ok(())
}

fn inspect(entry: Entry, pins: &DeployArtifactPins, now: u64, deadline: Instant) -> Result<Option<ArtifactStatus>> {
    let path = &entry.path;
    let parent = path.parent().context("배포 후보 부모가 없다")?;
    ensure!(path.is_absolute() && parent.canonicalize()? == parent, "배포 후보 부모 경로가 바뀌었다");
    let quarantine = parent.join(format!(".aaa-reclaim-{}", entry.candidate.deployment_id));
    let staged = dir(&quarantine)?.is_some();
    if staged {
        ensure!(metadata(path)?.is_none(), "배포 후보와 회수 중 폴더가 함께 있다");
    } else if dir(path)?.is_none() {
        return Ok(None);
    }
    let active_path = if staged { &quarantine } else { path };
    let label = format!("배포 {}", entry.candidate.deployment_id);
    let row = |reason, attempted_at_ms| ArtifactStatus {
        name: label.clone(),
        reason,
        bytes: artifacts::size(active_path).ok(),
        attempted_at_ms,
        expires_at_ms: None,
    };
    let mut candidate = entry.candidate;
    if let Some(marker) = crate::journal::read::<Candidate>(&active_path.join(MANIFEST))? {
        candidate.preserve = marker.preserve;
        ensure!(candidate == marker, "배포 후보 보존 표지가 등록 기록과 다르다");
    } else {
        ensure!(staged && fs::read_dir(active_path)?.next().is_none(), "배포 후보 보존 표지가 없다");
        fs::remove_dir(active_path)?;
        return Ok(None);
    }
    if let Some(reason) = excluded(&candidate, pins, now) {
        return Ok(Some(row(reason.into(), None)));
    }
    let entry = Entry { path: path.clone(), candidate };
    let cleanup = (|| -> Result<()> {
        check_candidate(&entry, active_path, staged)?;
        ensure!(Instant::now() < deadline, "회수 요청 유효 시간이 지났다");
        if !staged {
            fs::rename(active_path, &quarantine)?;
        }
        // 표지를 마지막에 지워 도중에 멈춰도 이 기록으로 이어갈 수 있다.
        for name in ["aaa", "aaa.dSYM", "provenance.json", MANIFEST] {
            let item = quarantine.join(name);
            if let Some(meta) = metadata(&item)? {
                if meta.is_dir() {
                    fs::remove_dir_all(&item)?;
                } else {
                    fs::remove_file(&item)?;
                }
            }
        }
        fs::remove_dir(&quarantine)?;
        Ok(())
    })();
    Ok(cleanup.err().map(|e| {
        let mut status = row(format!("{e:#}"), Some(now));
        if quarantine.is_dir() {
            status.bytes = artifacts::size(&quarantine).ok();
        }
        status
    }))
}

fn sweep(
    registry: &Path,
    pins: &DeployArtifactPins,
    now: u64,
    deadline: Instant,
) -> Result<(u64, Vec<ArtifactStatus>)> {
    let mut remaining = Vec::new();
    let mut removed = 0;
    if dir(registry)?.is_none() {
        return Ok((removed, remaining));
    }
    for journal in fs::read_dir(registry)? {
        ensure!(Instant::now() < deadline, "회수 요청 유효 시간이 지났다");
        let journal = journal?.path();
        let Some(id) = journal.file_stem().and_then(|s| s.to_str()) else { continue };
        if journal.extension().is_none_or(|s| s != "json") || !hex(id, 32) {
            continue;
        }
        let Some(entry) = crate::journal::read::<Entry>(&journal)? else { continue };
        ensure!(
            entry.candidate.deployment_id == id
                && hex(&entry.candidate.commit, 40)
                && hex(&entry.candidate.sha256, 64)
                && entry.candidate.files.get("aaa").and_then(Option::as_deref) == Some(entry.candidate.sha256.as_str()),
            "배포 후보 등록 기록의 ID·해시가 다르다"
        );
        match inspect(entry, pins, now, deadline) {
            Ok(Some(row)) => remaining.push(row),
            Ok(None) => {
                fs::remove_file(&journal)?;
                removed += 1;
            }
            Err(e) => remaining.push(ArtifactStatus {
                name: format!("배포 {id}"),
                reason: format!("{e:#}"),
                bytes: None,
                attempted_at_ms: Some(now),
                expires_at_ms: None,
            }),
        }
    }
    Ok((removed, remaining))
}

fn version_pin(software: &str) -> Option<String> {
    let (_, v) = software.trim_end_matches(".exe").rsplit_once('+')?;
    hex(v, 12).then(|| v.to_ascii_lowercase())
}

impl Agent {
    pub(crate) fn deploy_artifact_inventory(&self) -> Result<DeployArtifactPins> {
        self.deployments.artifact_idle(|| self.collect_deploy_pins())
    }

    fn collect_deploy_pins(&self) -> Result<DeployArtifactPins> {
        let mut pins = DeployArtifactPins { complete: true, ..Default::default() };
        let running = self.deployments.runtime_identity();
        pins.sha256.push(running.sha256);
        pins.sha256.push(sha256_file(&self.exe)?);
        pins.versions.extend(version_pin(&running.software));
        let old = self.exe.parent().context("실행 파일 부모가 없다")?.join(".aaa-old");
        if dir(&old)?.is_some() {
            for item in fs::read_dir(old)? {
                let item = item?;
                let Some(name) = item.file_name().to_str().filter(|n| n.starts_with("aaa-")).map(str::to_owned) else {
                    continue;
                };
                let meta = item.path().symlink_metadata()?;
                ensure!(meta.is_file() && !link(&meta), "롤백판 파일 형식이 바뀌었다");
                pins.sha256.push(sha256_file(&item.path())?);
                pins.versions.extend(version_pin(&name));
            }
        }
        for session in self.sessions().into_iter().filter(|s| s.state.is_running()) {
            let meta = aaa_session::files::SessionPaths::new(&self.state, &session.id).meta();
            let software = crate::journal::read::<aaa_session::files::MetaFile>(&meta)?.and_then(|meta| meta.software);
            if let Some(software) = software {
                pins.versions.extend(version_pin(&software));
            } else {
                // 구판 세션이 자체 판을 남기지 않았으면 어떤 후보를 쓰는지 확정할 수 없다.
                pins.complete = false;
            }
        }
        Ok(pins)
    }

    pub(crate) fn sweep_deploy_artifacts(
        &self,
        mut pins: DeployArtifactPins,
        deadline: Instant,
    ) -> Result<(u64, Vec<ArtifactStatus>)> {
        self.deployments.artifact_idle(|| {
            let local = self.collect_deploy_pins()?;
            pins.sha256.extend(local.sha256);
            pins.versions.extend(local.versions);
            pins.complete &= local.complete;
            sweep(&self.state.join(REGISTRY), &pins, now_ms(), deadline)
        })
    }
}

#[cfg(all(test, any(target_os = "macos", windows)))]
#[test]
fn deploy_sweep_checks_age_pins_manual_keep_and_registered_tree() {
    let root = std::env::temp_dir().join(format!("aaa-deploy-artifacts-{}", aaa_common::util::new_id()));
    let registry = root.join(REGISTRY);
    fs::create_dir_all(&registry).unwrap();
    let root = root.canonicalize().unwrap();
    let registry = root.join(REGISTRY);
    let now = 2_000_000_000;
    let build = |n: u32, age, preserve| {
        let path = root.join(format!("candidate-{n}"));
        let symbols = path.join("aaa.dSYM");
        fs::create_dir_all(&symbols).unwrap();
        fs::write(symbols.join("symbols"), [n as u8]).unwrap();
        fs::write(path.join("aaa"), n.to_string()).unwrap();
        let sha256 = sha256_file(&path.join("aaa")).unwrap();
        let record = serde_json::json!({
            "deployment_id": format!("{n:032x}"),
            "commit": format!("{n:x}").chars().cycle().take(40).collect::<String>(),
            "sha256": sha256,
            "created_at_ms": now - age,
            "preserve": preserve,
            "files": { "aaa":sha256, "aaa.dSYM":null, "aaa.dSYM/symbols":sha256_file(&symbols.join("symbols")).unwrap() },
        });
        crate::journal::write(&path.join(MANIFEST), &record).unwrap();
        let mut record = record;
        record["path"] = serde_json::json!(path);
        crate::journal::write(&registry.join(format!("{n:032x}.json")), &record).unwrap();
        (path, sha256)
    };
    let (old, _) = build(1, 1_209_600_000, false);
    let (fresh, _) = build(2, 1_209_599_999, false);
    let (manual, _) = build(3, 1_209_600_000, true);
    let (running, _) = build(4, 1_209_600_000, false);
    let (rollback, rollback_sha) = build(5, 1_209_600_000, false);
    let (changed, _) = build(6, 1_209_600_000, false);
    fs::write(changed.join("aaa.dSYM/user-note"), b"manual data").unwrap();
    let unregistered = root.join("old-unregistered");
    fs::create_dir(&unregistered).unwrap();
    let mut pins =
        DeployArtifactPins { sha256: vec![rollback_sha], versions: vec!["444444444444".into()], ..Default::default() };
    let deadline = Instant::now() + std::time::Duration::from_secs(5);
    let (removed, _) = sweep(&registry, &pins, now, deadline).unwrap();
    assert_eq!(removed, 0);
    assert!(old.is_dir());
    pins.complete = true;
    assert!(sweep(&registry, &pins, now, Instant::now()).is_err());
    assert!(old.is_dir(), "유효 시간이 지난 요청은 만료 후보를 회수할 수 없다");
    let (removed, rows) = sweep(&registry, &pins, now, deadline).unwrap();
    assert_eq!(removed, 1);
    assert!(!old.exists());
    assert!([fresh, manual, running, rollback, unregistered].iter().all(|p| p.is_dir()));
    assert_eq!(fs::read(changed.join("aaa.dSYM/user-note")).unwrap(), b"manual data");
    assert!(
        rows.iter().any(|r| r.attempted_at_ms == Some(now) && r.bytes.is_some() && r.reason.contains("등록되지 않은"))
    );
    fs::remove_dir_all(root).unwrap();
}
