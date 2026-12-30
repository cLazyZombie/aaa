//! 파일 화면 읽기(browse.v1, t-3706). 뿌리는 둘이다.
//! - `Tree`: 저장소 origin 기본 branch의 git 객체(커밋된 파일만, `design.rs`와 같은 통로).
//! - `Dir`: 디스크 폴더(thread 작업 폴더·project 폴더). agent 허용 폴더 안이어야 하고, 실제 경로가 뿌리를 벗어나면 열지 않는다.
//!
//! 비밀값 파일(`files::secret`)은 이름과 크기만 알린다. `.git`은 싣지 않는다.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use aaa_common::child_process::TokioCommandExt as _;
use aaa_proto::{
    AgentResponse, B64, BROWSE_MAX_ENTRIES, BROWSE_MAX_FOUND, BrowseEntry, BrowseFile, BrowseListing, BrowseRoot,
    ErrorBody, ErrorCode, FileInfo, FileKind,
};
use anyhow::{Context, Result, bail};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::design::{self, Missing};
use crate::files::{self, Roots};

const WAIT: Duration = Duration::from_secs(20);
/// 이름 목록(ls-tree -r, ls-files) 상한
const NAMES_MAX: usize = 32 * 1024 * 1024;
/// git이 아닌 폴더에서 이름을 찾을 때 보는 항목 수
const WALK_ENTRIES: usize = 20_000;
/// 저장소 안 링크를 따라가는 횟수
const LINK_HOPS: usize = 5;

fn reply(r: Result<AgentResponse>) -> Result<AgentResponse, ErrorBody> {
    r.map_err(|e| {
        let code = if e.downcast_ref::<Missing>().is_some() { ErrorCode::NotFound } else { ErrorCode::BadRequest };
        ErrorBody::new(code, format!("{e:#}"))
    })
}

fn missing(what: impl Into<String>) -> anyhow::Error {
    Missing(what.into()).into()
}

/// 뿌리 기준 경로를 마디로 나눈다. 절대 경로·`..`·`.git`은 받지 않는다
fn clean(path: &str) -> Result<Vec<String>> {
    let mut parts = Vec::new();
    for c in Path::new(path).components() {
        match c {
            Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => bail!("경로가 잘못됐다"),
        }
    }
    if parts.iter().any(|p| p.eq_ignore_ascii_case(".git")) {
        bail!("git 내부 폴더는 열지 않는다");
    }
    Ok(parts)
}

pub async fn dir(root: BrowseRoot, path: String, ignored: bool, roots: Roots) -> Result<AgentResponse, ErrorBody> {
    let read = async {
        let parts = clean(&path)?;
        let listing = match root {
            BrowseRoot::Tree { repo } => tree_dir(&repo, &parts).await?,
            BrowseRoot::Dir { dir } => disk_dir(dir, parts, ignored, roots).await?,
        };
        Ok(AgentResponse::BrowseListed(listing))
    };
    reply(read.await)
}

pub async fn find(root: BrowseRoot, query: String, roots: Roots) -> Result<AgentResponse, ErrorBody> {
    let read = async {
        let names = match root {
            BrowseRoot::Tree { repo } => {
                let top = design::toplevel(&repo).await?;
                let (_, commit) = design::base(&top).await?;
                split(&git(&top, &["ls-tree", "-r", "-z", "--name-only", "--full-tree", &commit]).await?)
            }
            BrowseRoot::Dir { dir } => {
                let base = blocking(move || disk_root(&dir, &roots)).await?;
                let args = ["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--deduplicate"];
                match git(&base, &args).await {
                    // 지웠지만 아직 index에 있는 이름은 뺀다
                    Ok(out) => {
                        let names = split(&out);
                        let base = base.clone();
                        let (found, more) = best(names, &query, |n| base.join(n).symlink_metadata().is_ok());
                        return Ok(AgentResponse::BrowseFound { paths: found, truncated: more });
                    }
                    Err(_) => {
                        let (names, cut) = blocking(move || Ok(walk(&base, WALK_ENTRIES))).await?;
                        let (paths, more) = best(names, &query, |_| true);
                        return Ok(AgentResponse::BrowseFound { paths, truncated: more || cut });
                    }
                }
            }
        };
        let (paths, truncated) = best(names, &query, |_| true);
        Ok(AgentResponse::BrowseFound { paths, truncated })
    };
    reply(read.await)
}

pub async fn open(root: BrowseRoot, path: String, roots: Roots) -> Result<AgentResponse, ErrorBody> {
    let read = async {
        let parts = clean(&path)?;
        if parts.is_empty() {
            return Err(missing("파일 경로가 없다"));
        }
        let file = match root {
            BrowseRoot::Tree { repo } => tree_open(&repo, &parts.join("/")).await?,
            BrowseRoot::Dir { dir } => blocking(move || disk_open(&dir, &parts, &roots)).await?,
        };
        Ok(AgentResponse::BrowseOpened(file))
    };
    reply(read.await)
}

/// main 파일의 한 조각. commit은 읽는 기본 branch의 판이어야 하고, 비밀값 파일은 여기서도 읽지 않는다
pub async fn read(repo: &str, commit: &str, path: &str, offset: u64, len: u32) -> Result<AgentResponse, ErrorBody> {
    let read = async {
        let path = clean(path)?.join("/");
        let top = design::toplevel(repo).await?;
        let commit = design::checked_commit(&top, commit, None).await?;
        let Some(At::File { path, sha, size }) = follow(&top, &commit, &path).await? else {
            return Err(missing(format!("그 판에 없는 파일이다: {path}")));
        };
        if files::secret(Path::new(&path)) {
            bail!(files::SECRET_REFUSED);
        }
        if offset > size {
            bail!("파일 범위 밖이다");
        }
        let want = u64::from(len.min(files::MAX_CHUNK)).min(size - offset);
        let data = if want == 0 { Vec::new() } else { design::blob_slice(&top, &sha, offset, want as usize).await? };
        if data.len() as u64 != want {
            bail!("파일을 다 읽지 못했다({}/{want}바이트)", data.len());
        }
        Ok(AgentResponse::DesignChunk { data: B64(data), total: size })
    };
    reply(match tokio::time::timeout(WAIT, read).await {
        Ok(r) => r,
        Err(_) => Err(anyhow::anyhow!("파일 읽기 시간 상한이다")),
    })
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f).await.context("파일 읽기 작업")?
}

async fn git(dir: &Path, args: &[&str]) -> Result<Vec<u8>> {
    tokio::time::timeout(WAIT, design::git(dir, args, NAMES_MAX)).await.context("git 시간 상한이다")?
}

fn split(out: &[u8]) -> Vec<String> {
    out.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| String::from_utf8_lossy(p).into_owned()).collect()
}

/// 빈칸으로 나눈 말이 모두 든 경로. 파일 이름에 든 것, 짧은 것을 먼저 싣는다
fn best(names: Vec<String>, query: &str, keep: impl Fn(&str) -> bool) -> (Vec<String>, bool) {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_string).collect();
    let Some(last) = words.last() else { return (Vec::new(), false) };
    let mut hits: Vec<(bool, usize, String)> = names
        .into_iter()
        .filter_map(|n| {
            let low = n.to_lowercase();
            if !words.iter().all(|w| low.contains(w.as_str())) {
                return None;
            }
            let leaf = low.rsplit('/').next().unwrap_or(&low).contains(last.as_str());
            Some((!leaf, n.len(), n))
        })
        .collect();
    hits.sort();
    let mut found: Vec<String> = hits.into_iter().map(|h| h.2).filter(|n| keep(n)).take(BROWSE_MAX_FOUND + 1).collect();
    let more = found.len() > BROWSE_MAX_FOUND;
    found.truncate(BROWSE_MAX_FOUND);
    (found, more)
}

fn finish(mut entries: Vec<BrowseEntry>) -> (Vec<BrowseEntry>, bool) {
    entries.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| files::natural_cmp(&a.name, &b.name)));
    let more = entries.len() > BROWSE_MAX_ENTRIES;
    entries.truncate(BROWSE_MAX_ENTRIES);
    (entries, more)
}

// ── 저장소 main ──

/// `ls-tree` 한 항목이 가리키는 것
enum At {
    File { path: String, sha: String, size: u64 },
    Outside { size: u64 },
}

/// 링크 글이 가리키는 저장소 기준 경로. 저장소 밖이면 None
fn link_target(from: &str, target: &str) -> Option<String> {
    let mut at: Vec<&str> = from.split('/').collect();
    at.pop();
    if target.starts_with('/') || target.contains('\\') || target.contains(':') {
        return None;
    }
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                at.pop()?;
            }
            p => at.push(p),
        }
    }
    Some(at.join("/"))
}

async fn entry(top: &Path, commit: &str, path: &str) -> Result<Option<design::Entry>> {
    let spec = format!(":(literal){path}");
    let out = git(top, &["ls-tree", "-z", "-l", "--full-tree", commit, "--", &spec]).await;
    // ls-tree는 literal 표지를 모르는 판이 있다: 그때는 경로를 그대로 준다(ls-tree 경로는 glob을 풀지 않는다)
    let out = match out {
        Ok(out) if !out.is_empty() => out,
        _ => git(top, &["ls-tree", "-z", "-l", "--full-tree", commit, "--", path]).await?,
    };
    Ok(design::entries(&out)?.into_iter().find(|e| e.path == path))
}

async fn follow(top: &Path, commit: &str, path: &str) -> Result<Option<At>> {
    let mut path = path.to_string();
    for _ in 0..LINK_HOPS {
        let Some(e) = entry(top, commit, &path).await? else { return Ok(None) };
        if e.regular() {
            return Ok(Some(At::File { path, sha: e.sha, size: e.size }));
        }
        if !e.link() {
            return Ok(None);
        }
        let target = git(top, &["cat-file", "blob", &e.sha]).await?;
        match link_target(&path, &String::from_utf8_lossy(&target)) {
            Some(next) => path = next,
            None => return Ok(Some(At::Outside { size: e.size })),
        }
    }
    Ok(None)
}

async fn tree_dir(repo: &str, parts: &[String]) -> Result<BrowseListing> {
    let top = design::toplevel(repo).await?;
    if parts.is_empty()
        && let Err(e) = design::fetch(&top).await
    {
        tracing::warn!(repo, "파일 화면: origin을 받지 못했다(가진 ref로 읽는다): {e:#}");
    }
    let (_, commit) = design::base(&top).await?;
    let at = if parts.is_empty() { commit.clone() } else { format!("{commit}:{}", parts.join("/")) };
    let out =
        git(&top, &["ls-tree", "-z", "-l", "--full-tree", &at]).await.map_err(|_| missing("그 폴더가 main에 없다"))?;
    let mut list = Vec::new();
    for e in design::entries(&out)? {
        let path = parts.iter().map(String::as_str).chain([e.path.as_str()]).collect::<Vec<_>>().join("/");
        let outside = if e.link() {
            let target = git(&top, &["cat-file", "blob", &e.sha]).await?;
            link_target(&path, &String::from_utf8_lossy(&target)).is_none()
        } else {
            // submodule의 내용은 이 저장소에 없다
            !e.regular() && !e.folder()
        };
        list.push(BrowseEntry {
            dir: e.folder(),
            size: e.size,
            secret: !e.folder() && files::secret(Path::new(&path)),
            outside,
            ignored: false,
            name: e.path,
        });
    }
    let (entries, truncated) = finish(list);
    let committed_ms = Some(design::committed_ms(&top, &commit).await?);
    Ok(BrowseListing { entries, truncated, commit: Some(commit), committed_ms, prefix: None })
}

async fn tree_open(repo: &str, path: &str) -> Result<BrowseFile> {
    let top = design::toplevel(repo).await?;
    let (_, commit) = design::base(&top).await?;
    let modified_ms = design::committed_ms(&top, &commit).await?;
    let name = path.rsplit('/').next().unwrap_or(path).to_string();
    let (at, sha, size, outside) = match follow(&top, &commit, path).await? {
        Some(At::File { path, sha, size }) => (path, sha, size, false),
        Some(At::Outside { size }) => (path.to_string(), String::new(), size, true),
        None => return Err(missing(format!("main에 없는 파일이다: {path}"))),
    };
    let secret = files::secret(Path::new(path)) || files::secret(Path::new(&at));
    let (mime, kind) = if secret || outside {
        ("application/octet-stream".to_string(), FileKind::Binary)
    } else {
        match files::mime_of(&name) {
            Some(m) => (m.to_string(), FileKind::of_mime(m)),
            None => {
                let head = design::blob_slice(&top, &sha, 0, size.min(files::SNIFF_BYTES as u64) as usize).await?;
                if head.contains(&0) {
                    ("application/octet-stream".into(), FileKind::Binary)
                } else {
                    ("text/plain".into(), FileKind::Text)
                }
            }
        }
    };
    let info = FileInfo { path: path.to_string(), name, size, modified_ms, mime, kind };
    Ok(BrowseFile { info, secret, outside, commit: Some(commit) })
}

// ── 디스크 폴더 ──

fn disk_root(dir: &str, roots: &Roots) -> Result<PathBuf> {
    let real = Path::new(dir).canonicalize().map_err(|_| missing("폴더가 없다"))?;
    if !Path::new(dir).is_absolute() || !real.is_dir() {
        return Err(missing("폴더가 없다"));
    }
    if !roots.allows(&real) {
        bail!("허용한 폴더 밖이라 열지 않는다(그 머신 agent.toml [agent] file_roots)");
    }
    Ok(real)
}

async fn disk_dir(dir: String, parts: Vec<String>, ignored: bool, roots: Roots) -> Result<BrowseListing> {
    let top = parts.is_empty();
    let (folder, mut entries) = blocking(move || {
        let base = disk_root(&dir, &roots)?;
        let folder = base.join(parts.iter().collect::<PathBuf>());
        let folder = folder.canonicalize().map_err(|_| missing("그 폴더가 없다"))?;
        if !folder.starts_with(&base) {
            bail!("고른 폴더 밖을 가리키는 링크라 열지 않는다");
        }
        // 보통 이름의 링크가 git 내부 폴더를 가리킬 수 있다
        if folder.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git")) {
            bail!("git 내부 폴더는 열지 않는다");
        }
        let mut list = Vec::new();
        for e in std::fs::read_dir(&folder).map_err(|_| missing("읽을 수 있는 폴더가 아니다"))?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case(".git") {
                continue;
            }
            let path = e.path();
            let Ok(kind) = e.file_type() else { continue };
            // 끊어진 링크는 가리키는 것이 없으므로 이름만 보인다
            let real = if kind.is_symlink() { path.canonicalize().ok() } else { Some(path.clone()) };
            let outside = !real.as_ref().is_some_and(|r| r.starts_with(&base));
            let meta = if outside { path.symlink_metadata() } else { path.metadata() };
            let Ok(meta) = meta else { continue };
            let dir = !outside && meta.is_dir();
            if !outside && !dir && !meta.is_file() {
                continue;
            }
            let secret = !dir && (files::secret(&path) || real.as_deref().is_some_and(files::secret));
            list.push(BrowseEntry {
                name,
                dir,
                size: if dir { 0 } else { meta.len() },
                ignored: false,
                secret,
                outside,
            });
        }
        Ok((folder, list))
    })
    .await?;
    let (skipped, prefix) =
        tokio::join!(ignored_names(&folder, &entries), async { if top { repo_prefix(&folder).await } else { None } });
    for e in &mut entries {
        e.ignored = skipped.contains(&e.name);
    }
    if !ignored {
        entries.retain(|e| !e.ignored);
    }
    let (entries, truncated) = finish(entries);
    Ok(BrowseListing { entries, truncated, commit: None, committed_ms: None, prefix })
}

/// 저장소의 아래 폴더면 저장소 기준 경로(`web/`). 저장소 맨 위거나 git 폴더가 아니면 없다
async fn repo_prefix(folder: &Path) -> Option<String> {
    let out = git(folder, &["rev-parse", "--show-prefix"]).await.ok()?;
    let text = String::from_utf8_lossy(&out);
    let prefix = text.trim_end_matches(['\n', '\r']);
    (!prefix.is_empty()).then(|| prefix.to_string())
}

/// `.gitignore`에 걸린 이름. git 저장소가 아니면 비어 있다
async fn ignored_names(folder: &Path, entries: &[BrowseEntry]) -> HashSet<String> {
    let ask = async {
        let mut child = design::command(folder, &["check-ignore", "-z", "--stdin"])
            .stdin(std::process::Stdio::piped())
            .spawn_guarded()
            .context("git 실행 실패")?;
        let mut stdin = child.stdin.take().context("git 입력이 없다")?;
        let mut stdout = child.stdout.take().context("git 출력이 없다")?;
        // `./`를 붙여 `:`로 시작하는 이름이 pathspec 표지로 읽히지 않게 한다
        let input: String = entries.iter().map(|e| format!("./{}\0", e.name)).collect();
        let write = async {
            // 저장소가 아니면 git이 입력을 읽지 않고 끝난다
            aaa_common::diagnostic::ignored(stdin.write_all(input.as_bytes()).await, "git이 먼저 끝났다");
            drop(stdin);
        };
        let mut out = Vec::new();
        let (_, read) = tokio::join!(write, stdout.read_to_end(&mut out));
        read?;
        child.wait().await?;
        Ok::<_, anyhow::Error>(split(&out).into_iter().map(|n| n.trim_start_matches("./").to_string()).collect())
    };
    match tokio::time::timeout(WAIT, ask).await {
        Ok(Ok(names)) => names,
        Ok(Err(e)) => {
            tracing::warn!("파일 화면: 무시 규칙을 읽지 못했다: {e:#}");
            HashSet::new()
        }
        Err(_) => {
            tracing::warn!("파일 화면: 무시 규칙 읽기가 시간 상한을 넘었다");
            HashSet::new()
        }
    }
}

fn disk_open(dir: &str, parts: &[String], roots: &Roots) -> Result<BrowseFile> {
    let base = disk_root(dir, roots)?;
    let path = base.join(parts.iter().collect::<PathBuf>());
    // 밖을 가리키는 폴더 링크 아래는 있는지도 크기도 알리지 않는다
    let above = path.parent().and_then(|p| p.canonicalize().ok()).ok_or_else(|| missing("이 경로에 파일이 없다"))?;
    if !above.starts_with(&base) {
        bail!("고른 폴더 밖을 가리키는 링크라 열지 않는다");
    }
    let link = path.symlink_metadata().map_err(|_| missing("이 경로에 파일이 없다"))?;
    let shut = |secret: bool, outside: bool, size: u64| BrowseFile {
        info: FileInfo {
            path: parts.join("/"),
            name: parts.last().cloned().unwrap_or_default(),
            size,
            modified_ms: 0,
            mime: "application/octet-stream".into(),
            kind: FileKind::Binary,
        },
        secret,
        outside,
        commit: None,
    };
    let Ok(real) = path.canonicalize() else { return Ok(shut(false, true, link.len())) };
    if !real.starts_with(&base) {
        return Ok(shut(false, true, link.len()));
    }
    let meta = std::fs::metadata(&real)?;
    if !meta.is_file() {
        return Err(missing("파일이 아니다"));
    }
    if files::secret(&path) || files::secret(&real) {
        return Ok(shut(true, false, meta.len()));
    }
    Ok(BrowseFile { info: files::info(&real, &meta), secret: false, outside: false, commit: None })
}

/// git이 아닌 폴더의 파일 이름(링크는 따라가지 않는다)과, 상한에서 멈춰 다 보지 못했는지
fn walk(base: &Path, limit: usize) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut seen = 0;
    let mut stack = vec![base.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            seen += 1;
            if seen > limit {
                return (out, true);
            }
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() {
                if !files::SKIP_DIRS.iter().any(|s| e.file_name() == *s) {
                    stack.push(e.path());
                }
            } else if let Ok(rel) = e.path().strip_prefix(base) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    (out, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::tests::{Lab, sh};

    fn names(l: &BrowseListing) -> Vec<&str> {
        l.entries.iter().map(|e| e.name.as_str()).collect()
    }
    fn one<'a>(l: &'a BrowseListing, name: &str) -> &'a BrowseEntry {
        l.entries.iter().find(|e| e.name == name).unwrap_or_else(|| panic!("{name}이 없다: {:?}", names(l)))
    }
    async fn list(root: &BrowseRoot, path: &str, ignored: bool, roots: &Roots) -> Result<BrowseListing, ErrorBody> {
        match dir(root.clone(), path.into(), ignored, roots.clone()).await? {
            AgentResponse::BrowseListed(l) => Ok(l),
            other => panic!("{other:?}"),
        }
    }
    async fn opened(root: &BrowseRoot, path: &str, roots: &Roots) -> Result<BrowseFile, ErrorBody> {
        match open(root.clone(), path.into(), roots.clone()).await? {
            AgentResponse::BrowseOpened(f) => Ok(f),
            other => panic!("{other:?}"),
        }
    }
    async fn search(root: &BrowseRoot, query: &str, roots: &Roots) -> Vec<String> {
        match find(root.clone(), query.into(), roots.clone()).await.unwrap() {
            AgentResponse::BrowseFound { paths, .. } => paths,
            other => panic!("{other:?}"),
        }
    }

    /// 저장소 하나(커밋된 비밀 파일과 링크 포함)와 그 바깥 파일. `work`에는 커밋하지 않은 것도 있다
    async fn lab() -> (Lab, PathBuf, Roots) {
        let t = Lab::new("aaa-browse");
        let base = t.path().canonicalize().unwrap();
        let work = base.join("work");
        sh(&base, &["init", "-q", work.to_str().unwrap()]).await;
        for (path, text) in [
            (".gitignore", "target/\n.env\n"),
            ("README.md", "# 견본\n"),
            ("src/order10.rs", "ten\n"),
            ("src/order9.rs", "nine\n"),
            ("deploy.pem", "견본\n"),
            ("credentials.json", "{}\n"),
        ] {
            std::fs::create_dir_all(work.join(path).parent().unwrap()).unwrap();
            std::fs::write(work.join(path), text).unwrap();
        }
        std::fs::write(base.join("밖.txt"), "밖\n").unwrap();
        std::fs::create_dir_all(base.join("밖")).unwrap();
        std::fs::write(base.join("밖/hosts"), "밖\n").unwrap();
        #[cfg(unix)]
        for (to, at) in [
            ("README.md", "안.md"),
            ("deploy.pem", "보통이름.txt"),
            ("../밖.txt", "밖링크"),
            ("../밖", "밖폴더"),
            (".git", "속"),
        ] {
            std::os::unix::fs::symlink(to, work.join(at)).unwrap();
        }
        sh(&work, &["add", "."]).await;
        sh(&work, &["commit", "-q", "-m", "a"]).await;
        std::fs::write(work.join(".env"), "A=1\n").unwrap();
        std::fs::write(work.join("새 파일.txt"), "아직\n").unwrap();
        std::fs::create_dir_all(work.join("target/debug")).unwrap();
        std::fs::write(work.join("target/order.log"), "log\n").unwrap();
        (t, work, Roots::new([base]))
    }

    #[tokio::test]
    async fn disk_folder_hides_ignored_names_and_git_and_marks_secrets() {
        let (_t, work, roots) = lab().await;
        let root = BrowseRoot::Dir { dir: work.to_string_lossy().into_owned() };
        let top = list(&root, "", false, &roots).await.unwrap();
        assert!(["src", "README.md", "새 파일.txt", "deploy.pem"].iter().all(|n| names(&top).contains(n)), "{top:?}");
        assert!(![".git", "target", ".env"].iter().any(|n| names(&top).contains(n)), "{top:?}");
        assert!(
            one(&top, "deploy.pem").secret && one(&top, "credentials.json").secret && !one(&top, "README.md").secret
        );
        let all = list(&root, "", true, &roots).await.unwrap();
        assert!(one(&all, "target").ignored && one(&all, ".env").ignored && one(&all, ".env").secret);
        assert!(!names(&all).contains(&".git"), "켜도 git 내부는 보이지 않는다");
        // 숫자는 값으로 견준다
        assert_eq!(names(&list(&root, "src", false, &roots).await.unwrap()), ["order9.rs", "order10.rs"]);
        // 이름 찾기: 커밋 안 한 파일은 나오고 무시된 파일은 나오지 않는다
        assert_eq!(search(&root, "order", &roots).await, ["src/order9.rs", "src/order10.rs"]);
        assert_eq!(search(&root, "새", &roots).await, ["새 파일.txt"]);
    }

    #[tokio::test]
    async fn disk_open_shuts_secrets_and_refuses_paths_outside() {
        let (t, work, roots) = lab().await;
        let root = BrowseRoot::Dir { dir: work.to_string_lossy().into_owned() };
        let ok = opened(&root, "README.md", &roots).await.unwrap();
        assert!(!ok.secret && !ok.outside && ok.info.mime == "text/markdown");
        for path in [".env", "deploy.pem", "credentials.json"] {
            let f = opened(&root, path, &roots).await.unwrap();
            assert!(f.secret && f.info.path == path, "{path}: 이름만 알리고 실제 경로를 주지 않는다");
        }
        let outside = work.parent().unwrap().join("밖.txt");
        for path in ["../밖.txt", outside.to_str().unwrap(), ".git/config", "src/../../밖.txt", "src/.GIT/x"] {
            assert!(opened(&root, path, &roots).await.is_err(), "{path}");
            assert!(list(&root, path, true, &roots).await.is_err(), "{path}");
        }
        assert_eq!(opened(&root, "없음.txt", &roots).await.unwrap_err().code, ErrorCode::NotFound);
        // 허용 폴더가 아니면 뿌리부터 열지 않는다
        let other = Roots::new([t.path().join("work/src")]);
        assert!(list(&root, "", false, &other).await.is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn links_are_judged_by_what_they_point_at() {
        let (_t, work, roots) = lab().await;
        let repo = work.to_string_lossy().into_owned();
        for root in [BrowseRoot::Dir { dir: repo.clone() }, BrowseRoot::Tree { repo: repo.clone() }] {
            let top = list(&root, "", true, &roots).await.unwrap();
            assert!(
                one(&top, "밖링크").outside && one(&top, "밖폴더").outside && !one(&top, "안.md").outside,
                "{root:?}"
            );
            assert!(!opened(&root, "안.md", &roots).await.unwrap().outside);
            let out = opened(&root, "밖링크", &roots).await.unwrap();
            assert!(out.outside && out.info.path == "밖링크", "가리키는 경로를 알리지 않는다");
            assert!(
                opened(&root, "보통이름.txt", &roots).await.unwrap().secret,
                "보통 이름의 링크도 가리키는 파일로 본다"
            );
            // 링크가 가리키는 폴더와 파일은 실제로 있고 허용 폴더 안이다: 고른 폴더 밖이라서 거절한다
            let (dir, file) = (list(&root, "밖폴더", true, &roots).await, opened(&root, "밖폴더/hosts", &roots).await);
            for e in [dir.unwrap_err(), file.unwrap_err()] {
                let expected = if matches!(root, BrowseRoot::Dir { .. }) { "고른 폴더 밖" } else { "main에 없" };
                assert!(e.message.contains(expected), "{e:?}");
            }
            assert!(list(&root, "속", true, &roots).await.is_err(), "git 내부를 가리키는 링크");
        }
    }

    #[tokio::test]
    async fn main_shows_committed_files_and_reads_only_that_branch() {
        let (_t, work, roots) = lab().await;
        let repo = work.to_string_lossy().into_owned();
        let root = BrowseRoot::Tree { repo: repo.clone() };
        let top = list(&root, "", true, &roots).await.unwrap();
        assert!(!names(&top).contains(&"새 파일.txt") && !names(&top).contains(&"target"), "커밋된 것만");
        assert_eq!(search(&root, "order", &roots).await, ["src/order9.rs", "src/order10.rs"]);
        let file = opened(&root, "README.md", &roots).await.unwrap();
        let commit = file.commit.unwrap();
        // 작업 파일을 고쳐도 main의 글이다. 조각과 전체 크기
        std::fs::write(work.join("README.md"), "바뀜\n").unwrap();
        let Ok(AgentResponse::DesignChunk { data, total }) = read(&repo, &commit, "README.md", 2, 100).await else {
            panic!("읽기")
        };
        assert_eq!((data.0.as_slice(), total), ("견본\n".as_bytes(), "# 견본\n".len() as u64));
        assert!(opened(&root, "deploy.pem", &roots).await.unwrap().secret);
        // 주소를 안다고 비밀 파일이나 다른 branch의 판을 읽을 수 없다
        assert!(read(&repo, &commit, "deploy.pem", 0, 10).await.is_err());
        sh(&work, &["switch", "-qc", "side"]).await;
        sh(&work, &["commit", "-qam", "b"]).await;
        let side = crate::design::tests::out(&work, &["rev-parse", "HEAD"], b"").await;
        sh(&work, &["switch", "-q", "main"]).await;
        assert!(read(&repo, &side, "README.md", 0, 10).await.is_err());
    }

    #[test]
    fn search_puts_file_names_and_short_paths_first() {
        let names = ["pay/order/mod.rs", "docs/pay-order.md", "pay/order.rs", "other.rs"].map(String::from).to_vec();
        let (got, more) = best(names.clone(), "Pay ORDER", |_| true);
        assert_eq!(
            (got, more),
            (vec!["pay/order.rs".into(), "docs/pay-order.md".into(), "pay/order/mod.rs".into()], false)
        );
        assert!(best(names, "  ", |_| true).0.is_empty());
        let many = (0..BROWSE_MAX_FOUND + 1).map(|i| format!("a{i}")).collect();
        let (got, more) = best(many, "a", |_| true);
        assert_eq!((got.len(), more), (BROWSE_MAX_FOUND, true));
    }

    #[tokio::test]
    async fn folder_without_git_is_listed_and_searched() {
        let t = Lab::new("aaa-browse-plain");
        std::fs::create_dir_all(t.path().join("uploads")).unwrap();
        std::fs::write(t.path().join("uploads/메모.md"), "x\n").unwrap();
        let root = BrowseRoot::Dir { dir: t.path().to_string_lossy().into_owned() };
        let roots = Roots::new([t.path().to_path_buf()]);
        assert_eq!(names(&list(&root, "", false, &roots).await.unwrap()), ["uploads"]);
        assert_eq!(search(&root, "메모", &roots).await, ["uploads/메모.md"]);
        // 다 보지 못하고 멈췄으면 알린다
        assert_eq!(walk(t.path(), 2), (vec!["uploads/메모.md".to_string()], false));
        assert_eq!(walk(t.path(), 1), (vec![], true));
    }

    #[tokio::test]
    async fn folder_inside_a_repository_tells_where_it_is() {
        let (_t, work, roots) = lab().await;
        let at = |dir: PathBuf| BrowseRoot::Dir { dir: dir.to_string_lossy().into_owned() };
        assert_eq!(list(&at(work.clone()), "", false, &roots).await.unwrap().prefix, None);
        assert_eq!(list(&at(work.clone()), "src", false, &roots).await.unwrap().prefix, None, "맨 위 단계에만");
        assert_eq!(list(&at(work.join("src")), "", false, &roots).await.unwrap().prefix.as_deref(), Some("src/"));
    }
}
