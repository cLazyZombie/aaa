//! 종료된 새 격리 홈의 공급자 캐시만 다룬다.
use super::*;
use aaa_proto::ArtifactStatus;
use std::{
    collections::BTreeSet,
    time::{Duration, SystemTime},
};

const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const MAX_BYTES: u64 = 1 << 30;

struct CachedVersion {
    path: PathBuf,
    modified: SystemTime,
    bytes: u64,
    protected: bool,
}

fn scan_version(root: &Path, meta: &Metadata) -> Result<(u64, SystemTime)> {
    let mut pending = vec![root.to_path_buf()];
    let mut bytes = 0u64;
    let mut modified = SystemTime::UNIX_EPOCH;
    while let Some(path) = pending.pop() {
        let m = path.symlink_metadata()?;
        ensure!(!link(&m) && same_device(meta, &m), "격리 캐시의 링크·볼륨 경계");
        modified = modified.max(m.modified()?);
        if m.is_dir() {
            for entry in fs::read_dir(path)? {
                pending.push(entry?.path());
            }
        } else {
            ensure!(m.is_file(), "일반 파일이 아닌 격리 캐시 항목");
            bytes = bytes.saturating_add(m.len());
        }
    }
    Ok((bytes, modified))
}

fn directories(parent: &Path, base: &Metadata) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for item in fs::read_dir(parent)? {
        let path = item?.path();
        let m = path.symlink_metadata()?;
        ensure!(!link(&m) && same_device(base, &m), "격리 캐시의 링크·볼륨 경계");
        if m.is_dir() {
            out.push(path);
        }
    }
    Ok(out)
}

#[derive(Deserialize)]
struct ClaudeInstalls {
    version: u32,
    plugins: std::collections::BTreeMap<String, Vec<ClaudeInstall>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeInstall {
    install_path: PathBuf,
}

fn claude_active(home: &Path) -> Result<BTreeSet<PathBuf>> {
    let path = home.join("plugins").join("installed_plugins.json");
    let installs = crate::journal::read::<ClaudeInstalls>(&path)?.context("Claude 플러그인 설치 목록 미확인")?;
    ensure!(installs.version == 2, "Claude 플러그인 설치 목록 형식을 모른다");
    let mut paths = BTreeSet::new();
    for install in installs.plugins.into_values().flatten() {
        ensure!(install.install_path.is_absolute(), "Claude 플러그인 설치 경로 형식이 다르다");
        paths.insert(install.install_path.canonicalize().context("Claude 활성 플러그인 경로 미확인")?);
    }
    Ok(paths)
}

fn prune_home(home: &Path, claude: bool, now: SystemTime) -> Result<(u64, Option<String>)> {
    let meta = home.symlink_metadata()?;
    let plugins = home.join("plugins");
    let cache = plugins.join("cache");
    if !on_work_volume(&plugins, home)? || !on_work_volume(&cache, home)? {
        return Ok((0, None));
    }
    let active = if claude { claude_active(home)? } else { BTreeSet::new() };
    let mut versions = Vec::new();
    for market in directories(&cache, &meta)? {
        let managed_remote = market.file_name().is_some_and(|s| s == "openai-curated-remote");
        for plugin in directories(&market, &meta)? {
            for path in directories(&plugin, &meta)? {
                let (bytes, modified) = scan_version(&path, &meta)?;
                // Claude의 설치 인덱스가 가리키는 디렉터리는 재개 때 직접 쓰인다.
                // Codex는 기본 원격 마켓만 재동기화한다. 로컬·사용자 마켓의 유일한 사본은 보존한다.
                let protected = if claude {
                    let canonical = path.canonicalize()?;
                    active.iter().any(|p| p.starts_with(&canonical) || canonical.starts_with(p))
                } else {
                    !managed_remote
                };
                versions.push(CachedVersion { path, bytes, modified, protected });
            }
        }
    }
    versions.sort_by(|a, b| (a.modified, &a.path).cmp(&(b.modified, &b.path)));
    let mut total =
        versions.iter().filter(|item| !item.protected).fold(0u64, |sum, entry| sum.saturating_add(entry.bytes));
    let mut failure = None;
    for item in versions {
        let old = now.duration_since(item.modified).is_ok_and(|age| age >= MAX_AGE);
        if item.protected || (!old && total <= MAX_BYTES) {
            continue;
        }
        let result = (|| -> Result<()> {
            check_tree(&item.path, &meta)?;
            unused(&item.path)?;
            fs::remove_dir_all(&item.path)?;
            Ok(())
        })();
        match result {
            Ok(()) => total = total.saturating_sub(item.bytes),
            Err(e) => failure = Some(format!("{e:#}")),
        }
    }
    Ok((total, failure))
}

pub(super) fn prune(state: &Path, run: &str) -> Result<Vec<ArtifactStatus>> {
    let home = aaa_session::files::account_home(state, run)?;
    let now = SystemTime::now();
    let mut remaining = Vec::new();
    for (claude, name) in [(false, "codex-home"), (true, "claude-home")] {
        let home = home.with_file_name(name);
        // 등록된 계정 홈 아래 모든 부모 경계를 확인한다. 옛 홈에는 소유 표지가 없다.
        let mut parent = state.to_path_buf();
        for part in home.strip_prefix(state)?.components() {
            parent.push(part);
            if !on_work_volume(&parent, state)? {
                break;
            }
        }
        if parent != home
            || dir(&home)?.is_none()
            || crate::journal::read::<String>(&home.join(aaa_session::files::ACCOUNT_CACHE_OWNER))?.as_deref()
                != Some(run)
        {
            continue;
        }
        let (bytes, reason) = match prune_home(&home, claude, now) {
            Ok((_, None)) => continue,
            Ok((bytes, Some(reason))) => (Some(bytes), reason),
            Err(e) => {
                let plugins = home.join("plugins");
                let cache = plugins.join("cache");
                let before = on_work_volume(&plugins, &home).is_ok_and(|valid| valid)
                    && on_work_volume(&cache, &home).is_ok_and(|valid| valid);
                (before.then(|| artifacts::size(&cache).ok()).flatten(), format!("{e:#}"))
            }
        };
        remaining.push(ArtifactStatus {
            name: if claude { "Claude 캐시".into() } else { "Codex 캐시".into() },
            reason,
            bytes,
            attempted_at_ms: Some(aaa_common::util::now_ms()),
            expires_at_ms: None,
        });
    }
    Ok(remaining)
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn cache_expiry_and_budget_keep_active_config_and_unregistered_homes() {
    let state = std::env::temp_dir().join(format!("aaa-cache-{}", aaa_common::util::new_id()));
    let run = "demo/t-0001";
    let home = aaa_session::files::account_home(&state, run).unwrap();
    let versions = home.join("plugins/cache/openai-curated-remote/plugin");
    let now = SystemTime::now();
    let cache_version = |path: &Path, at: SystemTime, len| {
        fs::create_dir_all(path).unwrap();
        let file = fs::File::create(path.join("cache")).unwrap();
        file.set_len(len).unwrap();
        file.set_times(fs::FileTimes::new().set_modified(at)).unwrap();
        fs::File::open(path).unwrap().set_times(fs::FileTimes::new().set_modified(at)).unwrap();
    };
    let old = versions.join("old");
    let young = versions.join("young");
    let current = versions.join("current");
    cache_version(&old, now - Duration::from_secs(30 * 24 * 60 * 60), 2);
    cache_version(&young, now - Duration::from_secs(24 * 60 * 60), 1u64 << 30);
    cache_version(&current, now, 1);
    let sessions = home.join("sessions");
    fs::create_dir(&sessions).unwrap();
    fs::write(sessions.join("saved.jsonl"), b"resume").unwrap();
    let external = home.join("plugins/cache/custom/plugin/version");
    cache_version(&external, now - Duration::from_secs(31 * 24 * 60 * 60), 1);
    assert!(prune(&state, run).unwrap().is_empty());
    assert!(old.exists() && young.exists());
    crate::journal::write(&home.join(aaa_session::files::ACCOUNT_CACHE_OWNER), &run).unwrap();
    assert_eq!(prune_home(&home, false, now).unwrap(), (1, None));
    assert!(!old.exists() && !young.exists());
    assert!(current.is_dir() && external.is_dir());
    assert_eq!(fs::read(sessions.join("saved.jsonl")).unwrap(), b"resume");

    let claude = home.with_file_name("claude-home");
    let active = claude.join("plugins/cache/vendor/plugin/1");
    let stale = claude.join("plugins/cache/vendor/plugin/0");
    cache_version(&active, now - Duration::from_secs(31 * 24 * 60 * 60), 5);
    cache_version(&stale, now - Duration::from_secs(31 * 24 * 60 * 60), 3);
    let alias = active.parent().unwrap().join("1").join("..").join("1");
    crate::journal::write(
        &claude.join("plugins/installed_plugins.json"),
        &serde_json::json!({
            "version": 2, "plugins":{"plugin@vendor": [{"installPath":alias}]},
        }),
    )
    .unwrap();
    assert_eq!(prune_home(&claude, true, now).unwrap(), (0, None));
    assert!(active.is_dir() && !stale.exists());
    assert!(claude.join("plugins/installed_plugins.json").is_file());
    assert_eq!(prune_home(&claude, true, now).unwrap(), (0, None));
    fs::remove_dir_all(state).unwrap();
}
