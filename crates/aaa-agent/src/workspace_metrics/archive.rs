//! 종료 원장을 push된 main에 귀속한다. 같은 tree의 두 부모 병합은 검증한 둘째 부모도 인정한다.
use super::*;
use std::{
    collections::{BTreeSet, HashSet},
    path::PathBuf,
};

/// 한 차례에 입력 판을 확인하는 원장 수. 넘으면 최신 것만 본다.
const SCAN_LIMIT: usize = 4096;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// 이미 거둔 원장은 7일, 최신 1024개까지 둔다. 개수를 넘어도 하루가 안 된 것은 두고, 한 차례에 256개까지만 지운다.
const KEEP_MS: u64 = 7 * DAY_MS;
const KEEP_RUNS: usize = 1024;
const KEEP_MIN_MS: u64 = DAY_MS;
const PRUNE_BATCH: usize = 256;
const PRUNING: &str = ".pruning-";

/// 원장 이름 `run-<시작 ms>-<ID>`의 시작 시각.
fn started(name: &str) -> Option<u64> {
    name.strip_prefix("run-")?.split_once('-')?.0.parse().ok()
}

/// 저장 목록에 없으면 저장되지 않았다고 볼 수 있는 시작 시각. 목록(종료 시각의 최신순)이 가득 찼으면 끝에서 잘린
/// 옛 실행을 다시 보내지 않게, 시작·종료 순서 차이를 넉넉히 덮는 하루를 더한다.
fn saved_since(saved: &[String]) -> u64 {
    match saved.last() {
        Some(last) if saved.len() >= aaa_proto::SAVED_RUNS_LIMIT => started(last).map_or(u64::MAX, |at| at + DAY_MS),
        _ => 0,
    }
}

/// 완성된 원장 폴더를 최신순으로 돌려준다. 시각은 writer가 이름에 넣은 시작 ms이며, 다른 꼴의 이름은 맨 뒤다.
pub(super) fn run_dirs(store: &Path) -> Result<Vec<(Option<u64>, PathBuf)>> {
    let mut dirs = Vec::new();
    let entries = match fs::read_dir(store) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(dirs),
        Err(e) => return Err(e.into()),
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_type()?.is_dir()
            && let name = entry.file_name()
            && let name = name.to_string_lossy()
            && name.starts_with("run-")
        {
            dirs.push((started(&name), entry.path()));
        }
    }
    dirs.sort_by(|a, b| b.cmp(a));
    Ok(dirs)
}

/// 온전히 읽어 확정한 원장인가. 표시가 없는 것은 옛 agent가 확정했다. 옛 agent는 상한에 걸린 상세 보고를 빠뜨린 채
/// 확정할 수 있었으므로, 파일 하나를 통째로 읽거나 실패하는 공통 원장(`metrics.json`)만 온전하다고 본다.
fn removable(cache: &Cache, id: &str, dir: &Path) -> bool {
    cache.removable.get(id).copied().unwrap_or_else(|| dir.join("metrics.json").is_file())
}

/// 거둔 원장(최신순) 가운데 지울 것을 오래된 것부터 고른다. 시작 시각을 모르는 이름은 고르지 않는다.
fn expired(collected: &[(Option<u64>, PathBuf)], now: u64) -> Vec<&Path> {
    let old = |index: usize, at: Option<u64>| {
        at.is_some_and(|at| {
            let age = now.saturating_sub(at);
            age > KEEP_MS || (index >= KEEP_RUNS && age > KEEP_MIN_MS)
        })
    };
    let runs = collected.iter().enumerate().rev();
    runs.filter(|(index, (at, _))| old(*index, *at)).map(|(_, (_, dir))| dir.as_path()).take(PRUNE_BATCH).collect()
}

/// 이름을 먼저 바꿔 다른 독자가 반쯤 지워진 원장을 읽지 않게 한다. 실패해도 회수 결과는 그대로다.
fn prune(root: &Path, collected: &[(Option<u64>, PathBuf)], now: u64) {
    let remove = |dir: &Path| match fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            tracing::warn!(error=%e, "거둔 검증 원장 정리 실패");
            false
        }
        _ => true,
    };
    // 지난 정리가 중간에 멈췄으면 이어서 지운다.
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(PRUNING) && entry.file_type().is_ok_and(|t| t.is_dir()) {
            remove(&entry.path());
        }
    }
    let mut removed = 0;
    for dir in expired(collected, now) {
        let Some(name) = dir.file_name() else { continue };
        let moved = root.join(format!("{PRUNING}{}", name.to_string_lossy()));
        match fs::rename(dir, &moved) {
            Ok(()) => removed += usize::from(remove(&moved)),
            Err(e) => tracing::warn!(error=%e, "거둔 검증 원장 정리 실패"),
        }
    }
    if removed > 0 {
        tracing::info!(removed, "거둔 지 오래된 검증 원장 정리");
    }
}

struct MainHistory {
    direct: BTreeMap<String, String>,
    landings: BTreeMap<(String, String), String>,
}
impl MainHistory {
    fn read(cwd: &Path, commit: &str) -> Result<Self> {
        // tree·부모를 한 번에 읽는다. 다른 조상·같은 tree의 무관한 커밋은 인정하지 않는다.
        let text = lines::text(cwd, &["log", "--first-parent", "--max-count=4096", "--format=%H %T %P", commit])?;
        let mut history = Self { direct: BTreeMap::new(), landings: BTreeMap::new() };
        // 후보를 여러 번 병합했으면 처음 본선에 반영한 병합에 고정한다.
        for row in text.lines().rev() {
            let fields: Vec<_> = row.split_whitespace().collect();
            anyhow::ensure!(fields.len() >= 2, "main 커밋·tree 목록 형식 오류");
            history.direct.insert(fields[0].into(), fields[1].into());
            if fields.len() == 4 {
                history.landings.entry((fields[3].into(), fields[1].into())).or_insert_with(|| fields[0].into());
            }
        }
        Ok(history)
    }

    fn resolve(&self, source: &Provenance) -> Result<Option<&str>> {
        if let Some((commit, tree)) = self.direct.get_key_value(&source.commit) {
            anyhow::ensure!(*tree == source.tree, "CI 실행 tree 불일치");
            return Ok(Some(commit));
        }
        Ok(self.landings.get(&(source.commit.clone(), source.tree.clone())).map(String::as_str))
    }
}

#[derive(Deserialize)]
struct Provenance {
    format: u32,
    commit: String,
    tree: String,
    remote: String,
    clean: bool,
    started_at_ms: u64,
    ended_at_ms: u64,
    #[serde(default)]
    artifact_bytes: Option<u64>,
    #[serde(default)]
    runner: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    profile: Option<String>,
}

#[derive(Default)]
pub(super) struct Collected {
    pub runs: Vec<MetricRun>,
    /// host에 저장됐는지 모르는 실행 ID. 전송 상한에서 먼저 싣는다.
    pub unsaved: BTreeSet<String>,
    pub notes: Vec<String>,
}

pub(super) fn collect(
    state: &Path,
    cwd: &Path,
    remote: &str,
    commit: &str,
    saved_runs: Option<&[String]>,
) -> Result<Collected> {
    let common = lines::text(cwd, &["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let root = Path::new(&common).join("aaa-workspace-runs");
    if !root.exists() {
        return Ok(Collected::default());
    }
    let key = hex::encode(Sha256::digest(format!("{remote}:{common}:archive").as_bytes()));
    let store = state.join("workspace-metrics-v2").join(key);
    fs::create_dir_all(&store)?;
    let _lock = CollectionLock(aaa_common::private_file::lock(&store.join("collect.lock"))?);
    let path = store.join("runs.json");
    let mut cache: Cache = match fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Cache::default(),
        Err(e) => return Err(e.into()),
    };
    let saved: Option<HashSet<&str>> = saved_runs.map(|runs| runs.iter().map(String::as_str).collect());
    let since = saved_runs.map_or(0, saved_since);
    let missing = |id: &str| {
        saved.as_ref().is_some_and(|saved| !saved.contains(id))
            && (since == 0 || started(id).is_some_and(|at| at > since))
    };
    let history = MainHistory::read(cwd, commit)?;
    let all = run_dirs(&root)?;
    // 원본이 사라진 원장의 입력 판·오류는 더 비교할 일이 없다. 확정한 runs는 남긴다.
    let present: HashSet<_> = all.iter().filter_map(|(_, dir)| dir.file_name()?.to_str()).collect();
    cache.versions.retain(|id, _| present.contains(id.as_str()));
    cache.errors.retain(|id, _| present.contains(id.as_str()));
    cache.removable.retain(|id, _| present.contains(id.as_str()));
    let mut dirs: Vec<_> = all
        .iter()
        .take(SCAN_LIMIT)
        .filter_map(|run| version(&run.1.join("provenance.json")).map(|(v, at)| (run, v, at)))
        .collect();
    dirs.sort_by_key(|(_, _, at)| std::cmp::Reverse(*at));
    let mut notes = Vec::new();
    if all.len() > SCAN_LIMIT {
        notes.push(format!("검증 원장 {}개 가운데 최신 {SCAN_LIMIT}개만 확인함", all.len()));
    }
    let mut pending = 0;
    let mut collected = 0;
    let mut fresh = BTreeSet::new();
    let mut settled = Vec::new();
    for (run, v, _) in &dirs {
        let dir = &run.1;
        // 구형 parser가 새 runner를 CI로 오인했거나 format 2를 거부한 캐시도 재해석한다.
        // runs는 그대로 두어 이미 원본이 지워진 확정 기록을 잃지 않는다.
        let v = match inputs::fingerprint(dir, v) {
            Ok(version) => version,
            Err(error) => {
                notes.push(format!("CI 부속 입력 판 미수집: {error}"));
                continue;
            }
        };
        if BUDGET_EXHAUSTED.with(|flag| flag.get()) {
            notes.push("읽기 비용 상한으로 CI 일부 미수집".into());
            break;
        }
        let id = dir.file_name().unwrap().to_string_lossy().into_owned();
        if cache.versions.get(&id) == Some(&v) {
            // host가 저장했다고 알린 것만 정리 후보다. 대기·오류 원장은 남긴다.
            if cache.errors.contains_key(&id) {
                continue;
            }
            if saved.as_ref().is_some_and(|saved| saved.contains(id.as_str())) && removable(&cache, &id, dir) {
                settled.push((*run).clone());
            }
            // 보내기 전에 캐시에서 밀려났거나 전송이 실패한 확정 원장은 다시 읽어 보낸다.
            if !missing(&id) || cache.runs.contains_key(&id) {
                continue;
            }
        }
        if collected == 32 {
            notes.push("이번 CI 회수는 새 종료 입력 32개까지".into());
            break;
        }
        let parse = || -> Result<Option<MetricRun>> {
            let source: Provenance = serde_json::from_str(&read(&dir.join("provenance.json"))?)?;
            anyhow::ensure!(
                (matches!(source.format, 1 | 2)
                    || (source.format == 3 && source.runner.as_deref() == Some("aaa-verify")))
                    && source.clean
                    && source.remote == remote,
                "CI 실행 출처 불일치"
            );
            anyhow::ensure!(
                source.commit.len() == 40
                    && source.commit.bytes().all(|b| b.is_ascii_hexdigit())
                    && source.started_at_ms <= source.ended_at_ms,
                "CI 커밋·시각 형식 오류"
            );
            let Some(main_commit) = history.resolve(&source)? else {
                return Ok(None);
            };
            anyhow::ensure!(
                lines::text(cwd, &["rev-parse", &format!("{}^{{tree}}", source.commit)])? == source.tree,
                "CI 실행 tree 불일치"
            );
            let runner = source.runner.as_deref().unwrap_or("ci-local");
            let names: &[&str] = match runner {
                "ci-local" | "aaa-verify" => &[],
                "pt" => &["pt-tests"],
                "rc" => &["default-tests", "workspace-tests"],
                "engine" => &["workspace-tests", "automation-tests", "2d-tests", "3d-tests"],
                _ => bail!("검증 runner 미지원: {runner}"),
            };
            let mut run = if runner == "aaa-verify" {
                anyhow::ensure!(source.format == 3, "공통 검증 원장 판 불일치");
                let mut run: MetricRun = serde_json::from_str(&read(&dir.join("metrics.json"))?)?;
                anyhow::ensure!(
                    matches!(run.outcome.as_str(), "succeeded" | "failed") && run.verification_ms.is_some(),
                    "공통 검증 종료 결과 없음"
                );
                run.run_id = id.clone();
                run.observed_at_ms = source.ended_at_ms;
                run.machine.clear();
                run
            } else if runner == "ci-local" {
                ci_run(dir, source.ended_at_ms, id.clone())?
            } else {
                summary_run(dir, source.ended_at_ms, id.clone())?
            };
            if !names.is_empty() {
                runtime_reports(
                    &mut run,
                    &dir.join("verification"),
                    source.started_at_ms,
                    source.ended_at_ms,
                    names,
                    &dir.join("e2e.json"),
                );
            }
            run.commit = main_commit.to_string();
            run.source = format!("{runner} 종료 원장 (main 반영 확인)");
            if main_commit != source.commit {
                run.notes.push(format!(
                    "검증 커밋 {} · tree {} · 같은 tree의 둘째 부모를 main 병합 {}에 귀속",
                    source.commit, source.tree, main_commit
                ));
            }
            run.profile = source.profile;
            if let Some(mode) = source.mode {
                run.notes.push(format!("검증 모드 {mode} · Cargo profile과 별도"));
            }
            if let Some(scope) = source.scope {
                run.notes.push(format!("검증 범위 {scope}"));
            }
            run.artifact_bytes = source.artifact_bytes;
            run.artifact_name = source.artifact_bytes.map(|_| "aaa".into());
            Ok(Some(run))
        };
        UNREADABLE.with(|flag| flag.set(false));
        let mut parsed = parse();
        // 앞선 구형 결과·대기 원장이 쓴 상한 때문에 값이 빠진 채 확정하지 않게, 이 원장만 새 상한으로 한 번 더 읽는다.
        // 그 뒤에도 넘으면 이 원장 자체가 큰 것이다. 어느 쪽이든 이번 회수는 여기까지라 뒤의 원장도 다음에 나아간다.
        let retried = BUDGET_EXHAUSTED.with(|flag| flag.replace(false));
        if retried {
            READ_BYTES.with(|bytes| bytes.set(0));
            parsed = parse();
        }
        let partial = BUDGET_EXHAUSTED.with(|flag| flag.get()) || UNREADABLE.with(|flag| flag.get());
        match parsed {
            Ok(Some(mut run)) => {
                collected += 1;
                if partial {
                    run.notes.push("읽기 상한·오류로 부속 결과 일부 미수집".into());
                }
                // 저장 목록은 ID만 알린다. 이미 저장된 실행을 다시 읽어 보강했으면 그 값까지 저장됐는지 알 수 없다.
                let resaved = match &saved {
                    Some(saved) => saved.contains(id.as_str()),
                    None => cache.versions.contains_key(&id),
                };
                cache.removable.insert(id.clone(), !partial && !resaved);
                let run = if let Some(old) = cache.runs.get(&id) {
                    match aaa_common::workspace_metrics::enrich(old, run) {
                        Ok(run) => run,
                        Err(error) => {
                            tracing::warn!(%error, run=%id, "workspace 동일 ID 보강 거부");
                            cache.errors.insert(id.clone(), error.to_string());
                            cache.versions.insert(id, v.clone());
                            continue;
                        }
                    }
                } else {
                    run
                };
                fresh.insert(id.clone());
                cache.runs.insert(id.clone(), run);
                cache.versions.insert(id.clone(), v.clone());
                cache.errors.remove(&id);
            }
            Ok(None) => {
                // push 전 부정 결과는 입력 판 캐시에 넣지 않는다. 같은 파일이 push 후 유효해진다.
                pending += 1;
            }
            Err(error) => {
                tracing::warn!(%error, run=%id, "workspace CI 종료 요약 미수집");
                cache.errors.insert(id.clone(), format!("CI 종료 요약 미수집: {error}"));
                cache.versions.insert(id, v.clone());
            }
        }
        if retried {
            notes.push("읽기 비용 상한으로 CI 일부 미수집".into());
            break;
        }
    }
    if pending > 0 {
        notes.push(format!("main 본선 반영 대기 CI 실행 {pending}개"));
    }
    notes.extend(cache.errors.values().cloned());
    // host에 저장됐는지 모르는 실행은 상한을 넘어도 캐시에서 빼지 않는다. 늦게 착지한 옛 실행도 보낸 뒤에 뺀다.
    let mut unsaved = fresh;
    unsaved.extend(cache.runs.keys().filter(|id| missing(id)).cloned());
    while cache.runs.len() > 256 {
        let old = cache.runs.iter().filter(|(id, _)| !unsaved.contains(*id)).min_by_key(|(_, r)| r.observed_at_ms);
        let Some(id) = old.map(|(id, _)| id.clone()) else { break };
        cache.runs.remove(&id);
    }
    anyhow::ensure!(mainline::pushed(cwd)? == (remote.to_string(), commit.to_string()), "CI 수집 중 main 변경");
    aaa_common::util::write_private(&path, &serde_json::to_vec(&cache)?)?;
    settled.sort_by(|a, b| b.cmp(a));
    prune(&root, &settled, aaa_common::util::now_ms());
    Ok(Collected { runs: cache.runs.into_values().collect(), unsaved, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_uses_seven_days_then_the_newest_1024_but_never_the_last_day() {
        const HOUR: u64 = 3_600_000;
        let now = 1_700_000_000_000u64;
        let run = |hours: u64| (Some(now - hours * HOUR), PathBuf::from(format!("run-{hours}")));
        let runs = [run(1), run(167), run(169), (None, PathBuf::from("run-unknown"))];
        assert_eq!(expired(&runs, now), [Path::new("run-169")]);
        // 1시간 안에 몰린 1,024개 뒤에서는 하루가 지난 것만 고른다.
        let mut runs: Vec<_> = (0..1024).map(|_| run(1)).collect();
        runs.extend([run(23), run(25), run(26)]);
        assert_eq!(expired(&runs, now), [Path::new("run-26"), Path::new("run-25")]);
        assert!(expired(&runs[3..], now).is_empty());
        // 한 차례에 256개, 오래된 것부터.
        let runs: Vec<_> = (0..300).map(|i| run(200 + i)).collect();
        let picked = expired(&runs, now);
        assert_eq!((picked.len(), picked[0], picked[255]), (256, Path::new("run-499"), Path::new("run-244")));
        // 시계가 뒤로 가도 지우지 않는다.
        assert!(expired(&[run(0)], now - HOUR).is_empty());
    }

    #[test]
    fn a_full_saved_list_does_not_mark_older_runs_as_unsaved() {
        let mut saved: Vec<_> = (0..8191u64).map(|i| format!("run-{}-x", 1_700_000_009_000 - i)).collect();
        assert_eq!(saved_since(&saved), 0);
        saved.push("run-1700000000000-x".into());
        assert_eq!(saved_since(&saved), 1_700_086_400_000);
        assert_eq!(saved_since(&[]), 0);
    }
}
