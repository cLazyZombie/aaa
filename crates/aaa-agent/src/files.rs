//! 파일 보기(웹 터미널의 파일 경로 링크, 결정 20 D7, herdr-web-ui `server/file-view.ts`·`server/files.ts`).
//!
//! - 경로는 사람과 agent가 쓰는 대로 받는다: 절대, `~/…`, pane이 지금 있는 폴더 기준 상대.
//! - 상대 경로가 그대로 없으면 그 폴더 아래에서 끝이 같은 파일을 찾는다(참고 `filesNamed`: 깊이 6, 항목 5000,
//!   `.git`·`node_modules`·`dist`·`target`·`.venv`는 건너뜀, 10개까지). 하나면 그것, 여럿이면 고를 후보다.
//! - 참고는 서버 사용자가 읽을 수 있는 것을 다 연다. aaa는 §6.5대로 허용 폴더(`[agent] file_roots`) 안만 연다.
//!   기본은 집·작업 root·기본 cwd·임시 폴더다. symlink는 따라간 실제 경로로 본다.
//! - 일반 파일만 연다. 종류는 확장자로 정하고, 모르는 확장자는 앞 8KiB에 NUL이 있으면 binary다.
//! - 비밀값 파일(`secret`)은 허용 폴더 안이어도 열지 않는다(t-3706).
//! - 폴더 보기(참고 `server/directories.ts` `listDirectories`): 폴더 한 단계의 폴더와 파일. 허용 폴더 안만 읽는다.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

use aaa_proto::{DirFile, DirListing, FileInfo, FileKind};

/// 찾는 동안 내려가는 깊이·보는 항목 수·돌려주는 후보 수(참고 files.ts)
const WALK_DEPTH: usize = 6;
const WALK_ENTRIES: usize = 5000;
const CANDIDATES: usize = 10;
pub(crate) const SKIP_DIRS: [&str; 5] = [".git", "node_modules", "dist", "target", ".venv"];
/// 종류를 모르는 파일에서 NUL을 찾는 앞부분
pub(crate) const SNIFF_BYTES: usize = 8192;
/// 한 번에 읽는 조각 상한
pub const MAX_CHUNK: u32 = 512 * 1024;
/// 폴더 보기가 보이는 폴더·파일 수(참고 `MAX_DIRECTORY_ENTRIES`)
pub const MAX_DIR_ENTRIES: usize = 500;

/// 열어도 되는 폴더들(실제 경로)
#[derive(Debug, Clone, Default)]
pub struct Roots(Vec<PathBuf>);

impl Roots {
    /// 있는 폴더만 실제 경로로 둔다(macOS `/tmp` → `/private/tmp`)
    pub fn new(paths: impl IntoIterator<Item = PathBuf>) -> Self {
        let mut v: Vec<PathBuf> = paths
            .into_iter()
            .filter_map(|p| {
                p.canonicalize()
                    .inspect_err(|error| {
                        aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                    })
                    .ok()
            })
            .collect();
        v.sort();
        v.dedup();
        Roots(v)
    }

    pub(crate) fn allows(&self, real: &Path) -> bool {
        self.0.iter().any(|r| real.starts_with(r))
    }
}

pub(crate) const SECRET_REFUSED: &str = "비밀값 파일이라 내용을 열지 않는다";

/// 비밀값을 담는 이름인가(대소문자 무시). `.git` 안도 같다. 이름만 보므로 보통 이름의 파일에 적힌 비밀값은 가리지 못한다
pub(crate) fn secret(path: &Path) -> bool {
    if path.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git")) {
        return true;
    }
    let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_lowercase()) else { return false };
    if name == ".env.example" {
        return false;
    }
    matches!(name.as_str(), ".env" | "id_rsa" | "id_ed25519" | ".netrc" | ".npmrc")
        || name.starts_with(".env.")
        || name.starts_with("credentials")
        || [".pem", ".key", ".p12", ".pfx"].iter().any(|e| name.ends_with(e))
}

/// 경로를 찾은 결과
#[derive(Debug, PartialEq)]
pub enum Located {
    Found(FileInfo),
    /// 끝이 같은 파일이 여럿이다(실제 경로)
    Candidates(Vec<String>),
    /// 읽을 수 있는 일반 파일이 없다
    Missing,
    /// 있지만 허용 폴더 밖이다
    Outside,
    /// 비밀값 파일이다(`secret`)
    Secret,
}

/// 사람이 쓴 경로를 절대 경로로(참고 `resolveFilePath`). 상대 경로인데 폴더를 모르면 None.
pub fn resolve(input: &str, cwd: Option<&Path>, home: &Path) -> Option<PathBuf> {
    let path = input.trim();
    if path.is_empty() {
        return None;
    }
    if path == "~" {
        return Some(home.to_path_buf());
    }
    if let Some(rest) = path.strip_prefix("~/") {
        return Some(home.join(rest));
    }
    let p = Path::new(path);
    if p.is_absolute() {
        return Some(p.to_path_buf());
    }
    cwd.map(|c| c.join(p))
}

/// 경로가 뜻하는 파일(참고 `locateFile`): 그대로, 아니면 상대 경로면 폴더 아래 끝이 같은 파일
pub fn locate(input: &str, cwd: Option<&Path>, home: &Path, roots: &Roots) -> Located {
    let mut outside = false;
    if let Some(path) = resolve(input, cwd, home) {
        match checked(&path, roots) {
            Some(Ok(info)) if secret(&path) || secret(Path::new(&info.path)) => return Located::Secret,
            Some(Ok(info)) => return Located::Found(info),
            Some(Err(())) => outside = true,
            None => {}
        }
    }
    let rel = input.trim();
    let relative = !rel.is_empty() && !Path::new(rel).is_absolute() && !rel.starts_with('~') && !rel.starts_with("../");
    if let (Some(cwd), true, false) = (cwd, relative, outside) {
        let found: Vec<PathBuf> = files_named(cwd, rel)
            .into_iter()
            .filter_map(|p| {
                p.canonicalize()
                    .inspect_err(|error| {
                        aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                    })
                    .ok()
            })
            .filter(|p| roots.allows(p) && !secret(p))
            .collect();
        match found.as_slice() {
            [one] => {
                if let Some(Ok(info)) = checked(one, roots) {
                    return Located::Found(info);
                }
            }
            [] => {}
            many => return Located::Candidates(many.iter().map(|p| p.to_string_lossy().into_owned()).collect()),
        }
    }
    if outside { Located::Outside } else { Located::Missing }
}

/// 폴더 한 단계를 읽은 결과
#[derive(Debug, PartialEq)]
pub enum Listed {
    Dir(DirListing),
    /// 읽을 수 있는 폴더가 없다
    Missing,
    /// 있지만 허용 폴더 밖이다
    Outside,
}

/// 폴더 한 단계(참고 `listDirectories`). 빈 경로와 `~`는 집, 그 밖은 `resolve`대로 읽는다. 숨은 이름(`.`로 시작)은
/// `hidden`일 때만 넣는다. symlink는 가리키는 것으로 본다(끊어졌거나 도는 것은 빼다). 이름순(대소문자 무시, 숫자는 값으로).
/// 참고와 다른 것: 실제 경로로 허용 폴더 안만 읽고, 위 폴더(`parent`)도 허용 폴더 안일 때만 준다.
pub fn list_dir(input: &str, cwd: Option<&Path>, home: &Path, roots: &Roots, hidden: bool) -> Listed {
    let target = if input.trim().is_empty() { Some(home.to_path_buf()) } else { resolve(input, cwd, home) };
    let Some(real) = target.and_then(|p| {
        p.canonicalize()
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
            .ok()
    }) else {
        return Listed::Missing;
    };
    if !real.is_dir() {
        return Listed::Missing;
    }
    if !roots.allows(&real) {
        return Listed::Outside;
    }
    let Ok(entries) = std::fs::read_dir(&real)
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료 실패 뒤 기존 복구·거부를 따른다"))
    else {
        return Listed::Missing;
    };
    let (mut directories, mut files) = (Vec::new(), Vec::new());
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !hidden && name.starts_with('.') {
            continue;
        }
        let Ok(meta) = std::fs::metadata(entry.path())
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료 실패 뒤 기존 복구·거부를 따른다"))
        else {
            continue;
        };
        if meta.is_dir() {
            directories.push(name);
        } else if meta.is_file() && files.len() <= MAX_DIR_ENTRIES {
            files.push(DirFile { name, size: meta.len() });
        }
    }
    directories.sort_by(|a, b| natural_cmp(a, b));
    files.sort_by(|a, b| natural_cmp(&a.name, &b.name));
    let truncated = directories.len() > MAX_DIR_ENTRIES || files.len() > MAX_DIR_ENTRIES;
    directories.truncate(MAX_DIR_ENTRIES);
    files.truncate(MAX_DIR_ENTRIES);
    let text = |p: &Path| p.to_string_lossy().into_owned();
    Listed::Dir(DirListing {
        path: text(&real),
        parent: real.parent().filter(|p| roots.allows(p)).map(text),
        home: text(&home.canonicalize().unwrap_or_else(|_| home.to_path_buf())),
        directories,
        files,
        truncated,
    })
}

/// 참고 `localeCompare(…, { sensitivity: "base", numeric: true })`에 가까운 순서: 대소문자를 무시하고 숫자 덩이는 값으로
pub(crate) fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let run = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.next_if(|c| c.is_ascii_digit()) {
                        s.push(c);
                    }
                    s
                };
                let (m, n) = (run(&mut x), run(&mut y));
                let (m, n) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                match m.len().cmp(&n.len()).then_with(|| m.cmp(n)) {
                    Ordering::Equal => {}
                    o => return o,
                }
            }
            (Some(c), Some(d)) => {
                let (c, d) = (c.to_lowercase().next().unwrap_or(c), d.to_lowercase().next().unwrap_or(d));
                match c.cmp(&d) {
                    Ordering::Equal => {
                        x.next();
                        y.next();
                    }
                    o => return o,
                }
            }
        }
    }
}

/// 있는 일반 파일이면 허용 폴더 안인지까지 본다. 없으면 None, 밖이면 Err.
fn checked(path: &Path, roots: &Roots) -> Option<Result<FileInfo, ()>> {
    let real = path
        .canonicalize()
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()?;
    let meta = std::fs::metadata(&real)
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()?;
    if !meta.is_file() {
        return None;
    }
    if !roots.allows(&real) {
        return Some(Err(()));
    }
    Some(Ok(info(&real, &meta)))
}

pub(crate) fn info(real: &Path, meta: &std::fs::Metadata) -> FileInfo {
    let name = real.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mime = mime_of(&name);
    let kind = match mime {
        Some(m) => FileKind::of_mime(m),
        None if sniff_binary(real) => FileKind::Binary,
        None => FileKind::Text,
    };
    let modified_ms = meta
        .modified()
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()
        .and_then(|t| {
            t.duration_since(std::time::UNIX_EPOCH)
                .inspect_err(|error| {
                    aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                })
                .ok()
        })
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    FileInfo {
        path: real.to_string_lossy().into_owned(),
        name,
        size: meta.len(),
        modified_ms,
        mime: mime.unwrap_or(if kind == FileKind::Text { "text/plain" } else { "application/octet-stream" }).into(),
        kind,
    }
}

pub(crate) use aaa_proto::mime_of;

fn sniff_binary(path: &Path) -> bool {
    let Ok(mut f) = File::open(path)
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료 실패 뒤 기존 복구·거부를 따른다"))
    else {
        return true;
    };
    let mut buf = vec![0u8; SNIFF_BYTES];
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(source_error) => {
                aaa_common::diagnostic::observe(&source_error, "오류 뒤 기존 복구·거부 분기를 따른다");
                return true;
            }
        }
    }
    buf[..n].contains(&0)
}

/// 폴더 아래에서 상대 경로가 같거나 `/<경로>`로 끝나는 파일(참고 `filesNamed`)
fn files_named(cwd: &Path, rel: &str) -> Vec<PathBuf> {
    let suffix: PathBuf = Path::new(rel.trim_start_matches("./")).components().collect();
    if suffix.as_os_str().is_empty() || suffix.components().any(|c| !matches!(c, Component::Normal(_))) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen = 0usize;
    let mut stack = vec![(cwd.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료 실패 뒤 기존 복구·거부를 따른다"))
        else {
            continue;
        };
        let mut entries: Vec<_> = entries
            .filter_map(|e| {
                e.inspect_err(|error| {
                    aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                })
                .ok()
            })
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            seen += 1;
            if seen > WALK_ENTRIES {
                out.sort();
                return out;
            }
            let Ok(t) = e.file_type().inspect_err(|error| {
                aaa_common::diagnostic::observe(error, "선택 자료 실패 뒤 기존 복구·거부를 따른다")
            }) else {
                continue;
            };
            let path = e.path();
            if t.is_dir() {
                let name = e.file_name();
                if depth + 1 < WALK_DEPTH && !SKIP_DIRS.iter().any(|s| name == *s) {
                    stack.push((path, depth + 1));
                }
            } else if t.is_file()
                && path
                    .strip_prefix(cwd)
                    .inspect_err(|error| aaa_common::diagnostic::observe(error, "성공 여부만 쓰는 분기의 하위 오류"))
                    .is_ok_and(|r| r.ends_with(&suffix))
            {
                out.push(path);
                if out.len() >= CANDIDATES {
                    break;
                }
            }
        }
        if out.len() >= CANDIDATES {
            break;
        }
    }
    out.sort();
    out
}

/// 찾은 파일을 연다. 그 사이 바뀌었으면(실제 경로가 다르거나 허용 폴더 밖·일반 파일 아님) 열지 않는다.
fn opened(path: &str, roots: &Roots) -> anyhow::Result<(File, std::fs::Metadata)> {
    let p = Path::new(path);
    anyhow::ensure!(p.is_absolute(), "절대 경로가 아니다");
    let real = p.canonicalize()?;
    anyhow::ensure!(real == p, "실제 경로가 바뀌었다");
    anyhow::ensure!(roots.allows(&real), "허용 폴더 밖이다");
    anyhow::ensure!(!secret(&real), SECRET_REFUSED);
    let f = File::open(&real)?;
    let meta = f.metadata()?;
    anyhow::ensure!(meta.is_file(), "일반 파일이 아니다");
    Ok((f, meta))
}

/// 페이지로 그릴 HTML 파일(`read`와 같은 확인)의 크기·고친 시각: 그린 페이지를 다시 쓸지 정하는 열쇠
pub fn page_key(path: &str, roots: &Roots) -> anyhow::Result<(u64, std::time::SystemTime)> {
    anyhow::ensure!(mime_of(path) == Some("text/html"), "HTML 파일이 아니다");
    let (_, meta) = opened(path, roots)?;
    Ok((meta.len(), meta.modified()?))
}

/// 찾은 파일(실제 경로) 한 조각. 그 사이 바뀌었으면(실제 경로가 다르거나 허용 폴더 밖·일반 파일 아님) 읽지 않는다.
pub fn read(path: &str, offset: u64, len: u32, roots: &Roots) -> anyhow::Result<(Vec<u8>, bool)> {
    let (mut f, meta) = opened(path, roots)?;
    f.seek(SeekFrom::Start(offset))?;
    let want = len.min(MAX_CHUNK) as usize;
    let mut buf = vec![0u8; want];
    let mut n = 0;
    while n < want {
        match f.read(&mut buf[n..])? {
            0 => break,
            k => n += k,
        }
    }
    buf.truncate(n);
    Ok((buf, offset + n as u64 >= meta.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 시험 폴더: home(허용) 아래 프로젝트, 허용 밖 폴더 하나
    fn lab(tag: &str) -> (PathBuf, PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("aaa-files-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let proj = home.join("proj");
        let outside = base.join("outside");
        for d in [proj.join("docs/shots"), proj.join("src"), proj.join("node_modules/x/docs"), outside.clone()] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(proj.join("README.md"), "# 제목\n").unwrap();
        std::fs::write(proj.join("docs/demo.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        std::fs::write(proj.join("docs/shots/a.log"), "plain\n").unwrap();
        std::fs::write(proj.join("src/a.log"), "other\n").unwrap();
        std::fs::write(proj.join("node_modules/x/docs/deep.txt"), "skip\n").unwrap();
        std::fs::write(proj.join("blob.dat"), [1u8, 0, 2]).unwrap();
        std::fs::write(outside.join("secret.txt"), "no\n").unwrap();
        (base, home, outside)
    }

    fn found(l: Located) -> FileInfo {
        match l {
            Located::Found(i) => i,
            other => panic!("찾지 못했다: {other:?}"),
        }
    }

    #[test]
    fn locates_like_the_reference() {
        let (base, home, outside) = lab("locate");
        let roots = Roots::new([home.clone()]);
        let proj = home.join("proj");
        let real = |p: &Path| p.canonicalize().unwrap().to_string_lossy().into_owned();
        // 상대(pane 폴더 기준)·절대·~/
        let i = found(locate("README.md", Some(&proj), &home, &roots));
        assert_eq!(
            (i.name.as_str(), i.kind, i.mime.as_str(), i.size),
            ("README.md", FileKind::Text, "text/markdown", 9)
        );
        assert_eq!(i.path, real(&proj.join("README.md")));
        assert_eq!(
            found(locate(&proj.join("docs/demo.png").to_string_lossy(), None, &home, &roots)).kind,
            FileKind::Image
        );
        assert_eq!(found(locate("~/proj/README.md", None, &home, &roots)).path, i.path);
        // 그대로 없는 상대 경로는 아래에서 끝이 같은 파일 하나(참고: agent는 docs/screenshots/를 빼고 쓰곤 한다)
        assert_eq!(found(locate("demo.png", Some(&proj), &home, &roots)).path, real(&proj.join("docs/demo.png")));
        // 여럿이면 후보(node_modules 아래는 보지 않는다)
        assert_eq!(
            locate("a.log", Some(&proj), &home, &roots),
            Located::Candidates(vec![real(&proj.join("docs/shots/a.log")), real(&proj.join("src/a.log"))])
        );
        assert_eq!(locate("deep.txt", Some(&proj), &home, &roots), Located::Missing);
        // 모르는 확장자는 내용으로: NUL이 있으면 binary
        assert_eq!(found(locate("blob.dat", Some(&proj), &home, &roots)).kind, FileKind::Binary);
        // 없는 것·폴더는 없다. `../`로 시작하는 상대 경로는 쓴 대로만 찾고 아래로 찾아 내려가지 않는다
        assert_eq!(locate("nope.md", Some(&proj), &home, &roots), Located::Missing);
        assert_eq!(locate("docs", Some(&proj), &home, &roots), Located::Missing);
        assert_eq!(found(locate("../README.md", Some(&proj.join("src")), &home, &roots)).path, i.path);
        assert_eq!(locate("../demo.png", Some(&proj.join("src")), &home, &roots), Located::Missing);
        // 허용 폴더 밖은 열지 않는다
        assert_eq!(locate(&outside.join("secret.txt").to_string_lossy(), None, &home, &roots), Located::Outside);
        let _ = std::fs::remove_dir_all(base);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_judged_by_their_target() {
        let (base, home, outside) = lab("link");
        let roots = Roots::new([home.clone()]);
        let proj = home.join("proj");
        // 허용 폴더 안 symlink가 밖을 가리키면 밖이다. 찾아 내려갈 때도 걸러 낸다
        std::os::unix::fs::symlink(outside.join("secret.txt"), proj.join("leak.txt")).unwrap();
        std::os::unix::fs::symlink(&outside, proj.join("out")).unwrap();
        assert_eq!(locate("leak.txt", Some(&proj), &home, &roots), Located::Outside);
        assert_eq!(locate("out/secret.txt", Some(&proj), &home, &roots), Located::Outside);
        assert_eq!(locate("secret.txt", Some(&proj), &home, &roots), Located::Missing);
        // 읽기도 실제 경로가 허용 폴더 안이고 찾을 때와 같아야 한다
        let readme = found(locate("README.md", Some(&proj), &home, &roots)).path;
        assert_eq!(read(&readme, 2, 100, &roots).unwrap(), ("제목\n".as_bytes().to_vec(), true));
        assert!(read(&outside.join("secret.txt").to_string_lossy(), 0, 10, &roots).is_err());
        assert!(
            read(&proj.join("leak.txt").to_string_lossy(), 0, 10, &roots).is_err(),
            "symlink 경로 그대로는 읽지 않는다"
        );
        assert!(read("README.md", 0, 10, &roots).is_err(), "상대 경로");
        // 찾은 뒤 바뀐 파일(symlink로 바꿔치기)은 읽지 않는다: 허용 폴더 안의 다른 파일을 가리켜도(읽기 경로는 그 파일 하나다)
        std::fs::write(home.join("private.txt"), "다른 파일").unwrap();
        std::fs::remove_file(proj.join("README.md")).unwrap();
        std::os::unix::fs::symlink(home.join("private.txt"), proj.join("README.md")).unwrap();
        assert!(read(&readme, 0, 10, &roots).is_err(), "허용 폴더 안으로 바꿔치기");
        std::fs::remove_file(proj.join("README.md")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.txt"), proj.join("README.md")).unwrap();
        assert!(read(&readme, 0, 10, &roots).is_err());
        let _ = std::fs::remove_dir_all(base);
    }

    fn listed(l: Listed) -> DirListing {
        match l {
            Listed::Dir(d) => d,
            other => panic!("폴더를 읽지 못했다: {other:?}"),
        }
    }

    /// 참고 `listDirectories`: 폴더와 파일(크기), 숨은 이름은 고를 때만, 이름순(숫자는 값으로), 집·`~`·상대 경로.
    /// 허용 폴더 밖은 읽지 않고, 위 폴더도 허용 폴더 안일 때만 준다
    #[test]
    fn lists_folders_like_the_reference() {
        let (base, home, outside) = lab("dir");
        let roots = Roots::new([home.clone()]);
        let proj = home.join("proj");
        let real = |p: &Path| p.canonicalize().unwrap().to_string_lossy().into_owned();
        std::fs::create_dir_all(proj.join(".hidden")).unwrap();
        std::fs::create_dir_all(proj.join("v10")).unwrap();
        std::fs::create_dir_all(proj.join("V9")).unwrap();
        std::fs::write(proj.join(".env"), "A=1\n").unwrap();
        let d = listed(list_dir("proj", Some(&home), &home, &roots, false));
        assert_eq!(d.path, real(&proj));
        assert_eq!(d.parent.as_deref(), Some(real(&home).as_str()));
        assert_eq!(d.home, real(&home));
        assert_eq!(d.directories, ["docs", "node_modules", "src", "V9", "v10"]);
        let names: Vec<(&str, u64)> = d.files.iter().map(|f| (f.name.as_str(), f.size)).collect();
        assert_eq!(names, [("blob.dat", 3), ("README.md", 9)]);
        assert!(!d.truncated);
        let d = listed(list_dir("~/proj", None, &home, &roots, true));
        assert_eq!(d.directories[0], ".hidden");
        assert_eq!(d.files[0].name, ".env");
        // 빈 경로·~는 집. 집이 허용 폴더의 맨 위라 위 폴더는 없다
        let h = listed(list_dir("", None, &home, &roots, false));
        assert_eq!((h.path.as_str(), h.parent), (real(&home).as_str(), None));
        assert_eq!(listed(list_dir("~", None, &home, &roots, false)).path, h.path);
        // 파일·없는 것·상대인데 폴더를 모름은 없다. 허용 밖은 밖이다
        assert_eq!(list_dir("proj/README.md", Some(&home), &home, &roots, false), Listed::Missing);
        assert_eq!(list_dir("nope", Some(&home), &home, &roots, false), Listed::Missing);
        assert_eq!(list_dir("proj", None, &home, &roots, false), Listed::Missing);
        assert_eq!(list_dir(&outside.to_string_lossy(), None, &home, &roots, false), Listed::Outside);
        let _ = std::fs::remove_dir_all(base);
    }

    /// symlink는 가리키는 것으로 보고(밖을 가리키는 폴더는 이름만 보이고 열면 밖이다), 끊어진 것은 뺀다. 500개가 넘으면 자른다
    #[cfg(unix)]
    #[test]
    fn lists_links_by_their_target_and_cuts_long_folders() {
        let (base, home, outside) = lab("dirlink");
        let roots = Roots::new([home.clone()]);
        let proj = home.join("proj");
        std::os::unix::fs::symlink(&outside, proj.join("out")).unwrap();
        std::os::unix::fs::symlink(proj.join("README.md"), proj.join("readme-link.md")).unwrap();
        std::os::unix::fs::symlink(proj.join("gone"), proj.join("dangling")).unwrap();
        let d = listed(list_dir(&proj.to_string_lossy(), None, &home, &roots, false));
        assert!(d.directories.iter().any(|n| n == "out"), "{:?}", d.directories);
        assert!(d.files.iter().any(|f| f.name == "readme-link.md" && f.size == 9), "{:?}", d.files);
        assert!(!d.directories.iter().chain(d.files.iter().map(|f| &f.name)).any(|n| n == "dangling"));
        assert_eq!(list_dir("out", Some(&proj), &home, &roots, false), Listed::Outside);
        let many = proj.join("many");
        std::fs::create_dir_all(&many).unwrap();
        for i in 0..=MAX_DIR_ENTRIES {
            std::fs::write(many.join(format!("f{i}.txt")), "").unwrap();
        }
        let d = listed(list_dir("many", Some(&proj), &home, &roots, false));
        assert_eq!((d.files.len(), d.truncated), (MAX_DIR_ENTRIES, true));
        assert_eq!((d.files[0].name.as_str(), d.files[2].name.as_str()), ("f0.txt", "f2.txt"));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn reads_in_chunks() {
        let (base, home, _) = lab("read");
        let roots = Roots::new([home.clone()]);
        let p = home.join("proj/big.txt");
        std::fs::write(&p, vec![b'x'; (MAX_CHUNK as usize) + 10]).unwrap();
        let p = p.canonicalize().unwrap().to_string_lossy().into_owned();
        let (a, eof) = read(&p, 0, u32::MAX, &roots).unwrap();
        assert_eq!((a.len(), eof), (MAX_CHUNK as usize, false));
        let (b, eof) = read(&p, MAX_CHUNK as u64, MAX_CHUNK, &roots).unwrap();
        assert_eq!((b.len(), eof), (10, true));
        let _ = std::fs::remove_dir_all(base);
    }

    /// 비밀값 파일은 이름만 알 수 있다. 보통 이름의 링크로도, 끝이 같은 파일 찾기로도 열리지 않는다
    #[test]
    fn secret_files_are_not_opened() {
        for name in [".env", ".ENV", ".env.local", "a/id_rsa", "x.PEM", "server.key", "credentials.json", ".git/config"]
        {
            assert!(secret(Path::new(name)), "{name}");
        }
        for name in [".env.example", "env.rs", "key.rs", "id_rsa.pub", "keys.md", ".gitignore"] {
            assert!(!secret(Path::new(name)), "{name}");
        }
        let (base, home, _) = lab("secret");
        let roots = Roots::new([home.clone()]);
        let proj = home.join("proj");
        std::fs::write(proj.join("src/.env"), "A=1\n").unwrap();
        assert_eq!(locate("src/.env", Some(&proj), &home, &roots), Located::Secret);
        assert_eq!(locate(".env", Some(&proj), &home, &roots), Located::Missing, "찾기 후보에도 없다");
        let real = proj.join("src/.env").canonicalize().unwrap();
        assert_eq!(read(&real.to_string_lossy(), 0, 10, &roots).unwrap_err().to_string(), SECRET_REFUSED);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&real, proj.join("보통.txt")).unwrap();
            assert_eq!(locate("보통.txt", Some(&proj), &home, &roots), Located::Secret);
        }
        let _ = std::fs::remove_dir_all(base);
    }
}
