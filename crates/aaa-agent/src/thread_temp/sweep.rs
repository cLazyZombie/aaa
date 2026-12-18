//! 작업 root의 `.t/` 칸을 agent 기록과 host의 thread 목록에 대조한다. 어느 thread에도 속하지 않는 칸만 지운다.
use super::*;
use aaa_common::util::now_ms;
use aaa_proto::{TempSlot, TempSlotState, ThreadTempSweep};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::UNIX_EPOCH;

struct Owner {
    run: String,
    journal: PathBuf,
}

/// 칸 경로 → 기록한 thread. 기록 하나라도 읽지 못하면 판정을 멈춘다(산 칸을 주인 없음으로 오판하지 않는다).
fn owners(cfg: &ThreadsConfig) -> Result<HashMap<PathBuf, Owner>> {
    let mut out = HashMap::new();
    let Some(state) = cfg.state_dir.as_deref() else { return Ok(out) };
    let base = state.join("thread-temp");
    if dir(&base)?.is_none() {
        return Ok(out);
    }
    for project in fs::read_dir(&base)? {
        let project = project?;
        if !project.file_type()?.is_dir() {
            continue;
        }
        let name = project.file_name().into_string().map_err(|_| anyhow::anyhow!("임시 공간 기록 폴더 이름"))?;
        for file in fs::read_dir(project.path())? {
            let journal = file?.path();
            let Some(id) = journal.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            let run = format!("{name}/{id}");
            let slots: Vec<Slot> = crate::journal::read(&journal)
                .with_context(|| format!("임시 공간 기록을 읽을 수 없다: {}", journal.display()))?
                .unwrap_or_default();
            for slot in slots {
                out.insert(slot.root.join(AREA).join(&slot.key), Owner { run: run.clone(), journal: journal.clone() });
            }
        }
    }
    Ok(out)
}

/// 링크를 따라가지 않고 같은 볼륨 안의 크기와 가장 늦은 변경 시각을 잰다.
fn measure(path: &Path) -> Result<(u64, u64)> {
    let base = path.symlink_metadata()?;
    let mut bytes = 0u64;
    let mut newest = 0u64;
    let mut pending = vec![path.to_path_buf()];
    while let Some(item) = pending.pop() {
        let m = item.symlink_metadata()?;
        if !same_device(&base, &m) {
            continue;
        }
        if let Ok(ms) = m.modified().map(|t| t.duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64) {
            newest = newest.max(ms);
        }
        if link(&m) {
            continue;
        }
        if m.is_dir() {
            for e in fs::read_dir(&item)? {
                pending.push(e?.path());
            }
        } else if m.is_file() {
            bytes = bytes.saturating_add(m.len());
        }
    }
    Ok((bytes, newest))
}

/// agent 기록은 있지만 host가 모르는 thread의 칸(예: 이름을 바꾼 프로젝트의 끝난 thread)은 명령으로 바로 지울 때도
/// 끝난 thread의 보존 기한(3일)만큼 둔다.
const RECORDED_MIN_IDLE_MS: u64 = 3 * 24 * 60 * 60 * 1000;

fn remove_orphan(path: &Path, root: &Path) -> Result<()> {
    let volume = root.metadata().with_context(|| format!("작업 root를 열 수 없다: {}", root.display()))?;
    let m = path.symlink_metadata()?;
    ensure!(same_device(&volume, &m), "주인 없는 칸이 다른 볼륨이다: {}", path.display());
    if m.is_dir() && !link(&m) {
        check_tree(path, &m)?;
    }
    if !link(&m) {
        unused(path)?;
    }
    remove_entry(path, &m).with_context(|| format!("주인 없는 칸 정리: {}", path.display()))
}

impl Agent {
    pub(crate) fn sweep_thread_temp(&self, req: &ThreadTempSweep) -> Result<Vec<TempSlot>> {
        let _ops = OPERATIONS.lock().unwrap();
        let cfg = self.threads_cfg.lock().unwrap().clone();
        let _lease = cfg.lease()?;
        let owners = owners(&cfg)?;
        let known: HashSet<&str> = req.known.iter().map(String::as_str).collect();
        let mut open: HashSet<String> = req.open.iter().cloned().collect();
        open.extend(self.sessions().into_iter().filter(|s| s.state.is_running()).map(|s| s.name));
        let now = now_ms();
        let mut out = Vec::new();
        let mut forget: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for root in cfg.known_roots()? {
            let base = root.real_path.join(AREA);
            // 꺼낸 디스크, 바뀐 root·mount, 다른 agent가 소유한 root는 건너뛴다.
            if crate::work_root::check_owned(cfg.state_dir.as_deref(), &root).is_err()
                || !matches!(on_work_volume(&base, &root.real_path), Ok(true))
            {
                continue;
            }
            for entry in fs::read_dir(&base)? {
                let path = entry?.path();
                let owner = owners.get(&path);
                let run = owner.map(|o| o.run.clone());
                let state = match &run {
                    Some(run) if open.contains(run) => TempSlotState::Open,
                    Some(run) if known.contains(run.as_str()) => TempSlotState::Ended,
                    _ => TempSlotState::Orphan,
                };
                let measured = measure(&path);
                let mut slot = TempSlot {
                    path: path.to_string_lossy().into_owned(),
                    run,
                    state,
                    bytes: measured.as_ref().ok().map(|m| m.0),
                    changed_ms: measured.as_ref().ok().map(|m| m.1),
                    expires_at_ms: None,
                    removed: false,
                    note: None,
                };
                if state == TempSlotState::Orphan && req.apply {
                    let min_idle =
                        if owner.is_some() { req.min_idle_ms.max(RECORDED_MIN_IDLE_MS) } else { req.min_idle_ms };
                    match &measured {
                        Ok((_, changed)) if now.saturating_sub(*changed) < min_idle => {
                            slot.note = Some("최근에 바뀌어 남긴다".into());
                        }
                        Ok(_) => match remove_orphan(&path, &root.real_path) {
                            Ok(()) => {
                                slot.removed = true;
                                if let Some(owner) = owner {
                                    forget.entry(owner.journal.clone()).or_default().push(path.clone());
                                }
                            }
                            Err(e) => slot.note = Some(format!("{e:#}")),
                        },
                        Err(e) => slot.note = Some(format!("크기 확인 실패: {e:#}")),
                    }
                }
                out.push(slot);
            }
        }
        for (journal, removed) in forget {
            let mut slots: Vec<Slot> = crate::journal::read(&journal)?.unwrap_or_default();
            slots.retain(|slot| !removed.contains(&slot.root.join(AREA).join(&slot.key)));
            crate::journal::write(&journal, &slots)?;
        }
        Ok(out)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn spec(cwd: &Path, id: &str) -> SpawnSpec {
        SpawnSpec {
            name: format!("demo/{id}"),
            argv: Vec::new(),
            cwd: Some(cwd.to_str().unwrap().into()),
            env: vec![("AAA_PROJECT".into(), "demo".into()), ("AAA_THREAD".into(), id.into())],
            cols: 80,
            rows: 24,
            role: Some(aaa_proto::Role::Worker),
            harness: Some("custom".into()),
            profile: None,
            resolved_profile: None,
        }
    }

    /// 칸 안 모든 항목(링크 제외)의 수정 시각을 `ago_ms` 전으로 돌린다.
    fn age(path: &Path, ago_ms: u64) {
        let when = std::time::SystemTime::now() - std::time::Duration::from_millis(ago_ms);
        let mut pending = vec![path.to_path_buf()];
        while let Some(item) = pending.pop() {
            let m = item.symlink_metadata().unwrap();
            if m.file_type().is_symlink() {
                continue;
            }
            if m.is_dir() {
                pending.extend(fs::read_dir(&item).unwrap().map(|e| e.unwrap().path()));
            }
            fs::File::open(&item).unwrap().set_modified(when).unwrap();
        }
    }

    fn tmp_of(spec: &SpawnSpec) -> PathBuf {
        PathBuf::from(&spec.env.iter().find(|(k, _)| k == ENV).unwrap().1)
    }

    #[test]
    fn sweep_removes_only_unowned_idle_slots_and_keeps_open_and_ended_threads() {
        let base = std::env::temp_dir().join(format!("aaa-sweep-{}", aaa_common::util::new_id()));
        let root = base.join("work");
        let cfg = ThreadsConfig { work_root: root.clone(), state_dir: Some(base.join("state")), ..Default::default() };
        let mut specs = Vec::new();
        for id in ["t-0001", "t-0002", "t-0003"] {
            let cwd = root.join("demo").join(id);
            fs::create_dir_all(&cwd).unwrap();
            let mut s = spec(&cwd, id);
            prepare(&cfg, &mut s, false).unwrap();
            fs::write(tmp_of(&s).join("frame.bin"), "x").unwrap();
            specs.push(s);
        }
        // 기록 없는 옛 이름 폴더, 칸 밖 파일을 가리키는 링크가 든 폴더
        let area = root.canonicalize().unwrap().join(AREA);
        let old = area.join("t-2641-old");
        fs::create_dir_all(old.join("frames")).unwrap();
        fs::write(old.join("frames/0001.ppm"), "frame").unwrap();
        let outside = base.join("transcript.jsonl");
        fs::write(&outside, "keep").unwrap();
        std::os::unix::fs::symlink(&outside, old.join("frames/agent.output")).unwrap();
        let fresh = area.join("fresh");
        fs::create_dir_all(&fresh).unwrap();
        let agent = Agent::new(base.join("state"), "m".into(), "mac-a".into(), true, None).unwrap();
        agent.configure_threads(cfg.clone());
        let mut req = ThreadTempSweep {
            known: vec!["demo/t-0001".into(), "demo/t-0002".into()],
            open: vec!["demo/t-0001".into()],
            apply: false,
            min_idle_ms: 0,
        };
        let state_of = |slots: &[TempSlot], path: &Path| {
            slots.iter().find(|s| Path::new(&s.path) == path).map(|s| (s.state, s.removed)).unwrap()
        };
        let listed = agent.sweep_thread_temp(&req).unwrap();
        assert_eq!(listed.len(), 5);
        let slot = |i: usize| tmp_of(&specs[i]).parent().unwrap().to_path_buf();
        assert_eq!(state_of(&listed, &slot(0)), (TempSlotState::Open, false));
        assert_eq!(state_of(&listed, &slot(1)), (TempSlotState::Ended, false));
        // host가 모르는 thread의 칸도 주인 없음이다
        assert_eq!(state_of(&listed, &slot(2)), (TempSlotState::Orphan, false));
        assert!(old.exists() && slot(2).exists());
        // 최근에 바뀐 칸은 남긴다
        req.apply = true;
        req.min_idle_ms = 3_600_000;
        let kept = agent.sweep_thread_temp(&req).unwrap();
        assert!(kept.iter().all(|s| !s.removed));
        assert!(old.exists());
        req.min_idle_ms = 0;
        let swept = agent.sweep_thread_temp(&req).unwrap();
        assert_eq!(state_of(&swept, &old), (TempSlotState::Orphan, true));
        assert_eq!(state_of(&swept, &fresh), (TempSlotState::Orphan, true));
        // agent 기록이 있는 칸(예: 이름을 바꾼 프로젝트)은 명령으로 지울 때도 3일 동안 둔다
        assert_eq!(state_of(&swept, &slot(2)), (TempSlotState::Orphan, false));
        age(&slot(2), 259_100_000);
        assert!(!agent.sweep_thread_temp(&req).unwrap().iter().any(|s| s.removed));
        age(&slot(2), 259_300_000);
        let swept = agent.sweep_thread_temp(&req).unwrap();
        assert_eq!(state_of(&swept, &slot(2)), (TempSlotState::Orphan, true));
        assert!(!old.exists() && !fresh.exists() && !slot(2).exists());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "keep");
        // 열린 thread와 끝난 thread의 칸은 그대로다
        assert!(tmp_of(&specs[0]).join("frame.bin").is_file());
        assert!(tmp_of(&specs[1]).join("frame.bin").is_file());
        let journal = base.join("state/thread-temp/demo/t-0003.json");
        assert!(crate::journal::read::<Vec<Slot>>(&journal).unwrap().unwrap().is_empty());
        // 지운 thread가 다시 시작하면 새 칸을 받는다
        let mut again = specs[2].clone();
        prepare(&cfg, &mut again, false).unwrap();
        assert!(tmp_of(&again).is_dir());
        // 다른 agent가 소유 표지를 남긴 root(같은 mount로 옮겨 꽂은 디스크 등)는 보지도 지우지도 않는다
        crate::journal::write(&root.join(".aaa-root-owner.json"), &serde_json::json!({"schema": 1, "owner": "other"}))
            .unwrap();
        fs::create_dir_all(area.join("theirs")).unwrap();
        age(&area.join("theirs"), 300_000_000);
        assert!(agent.sweep_thread_temp(&req).unwrap().is_empty());
        assert!(area.join("theirs").is_dir());
        fs::remove_dir_all(base).unwrap();
    }
}
