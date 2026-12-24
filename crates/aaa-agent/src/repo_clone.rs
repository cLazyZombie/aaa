//! 등록된 checkout의 origin 조회와 지정한 루트 아래 독립 checkout 만들기.
use std::{io, path::Path, process::Stdio};

use aaa_common::child_process::TokioCommandExt as _;
use anyhow::{Context, Result, bail};
use tokio::{io::AsyncReadExt, process::Command};

// 끊긴 연결의 clone도 같은 agent에서 끝날 수 있다. 새 요청은 완료된 checkout을 확인한 뒤 이어간다.
static CLONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn valid_origin(origin: &str) -> bool {
    if origin.len() > 2048 || origin.starts_with('-') || origin.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let host_char = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    let user = |s: &str| !s.is_empty() && !s.starts_with('-') && s.chars().all(host_char);
    if let Some((scheme, rest)) = origin.split_once("://") {
        let Some((authority, path)) = rest.split_once('/') else { return false };
        if path.is_empty() || path.contains(['?', '#', '\\']) {
            return false;
        }
        let host = match authority.split_once('@') {
            Some((login, host)) if scheme == "ssh" && user(login) => host,
            Some(_) => return false,
            None => authority,
        };
        matches!(scheme, "https" | "http" | "ssh" | "git")
            && !host.is_empty()
            && !host.starts_with('-')
            && host.chars().all(|c| host_char(c) || matches!(c, ':' | '[' | ']'))
    } else {
        let Some((authority, path)) = origin.split_once(':') else { return false };
        let host = match authority.split_once('@') {
            Some((login, host)) if user(login) => host,
            Some(_) => return false,
            None => authority,
        };
        !host.is_empty() && !host.starts_with('-') && host.chars().all(host_char)
            && !path.is_empty() && !path.starts_with(':') && !path.contains('\\')
            // C:/… 같은 디스크 경로를 scp 원격으로 받아들이지 않는다.
            && !(host.len() == 1 && path.starts_with('/'))
    }
}

async fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let mut child = Command::new("git")
        .arg("-c")
        .arg(format!("core.hooksPath={}", dir.join(".aaa-hooks-disabled").display()))
        .args(args)
        .current_dir(dir)
        .env("GIT_ALLOW_PROTOCOL", "ssh:https:http:git")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        // URL, 자격 증명과 서버 출력은 알림·로그에 옮기지 않는다.
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn_guarded()
        .context("Git 실행 실패")?;
    let mut output = Vec::new();
    child.stdout.take().context("Git 출력 채널이 없다")?.take(8193).read_to_end(&mut output).await?;
    if output.len() > 8192 {
        bail!("Git 출력이 8 KiB를 넘었다");
    }
    let status = child.wait().await?;
    if !status.success() {
        bail!("Git {} 실패 (종료 코드 {:?})", args[0], status.code());
    }
    String::from_utf8(output).context("Git 출력이 UTF-8이 아니다")
}

pub(crate) async fn origin(path: &Path) -> Result<String> {
    if !path.is_absolute()
        || !path.join(".git").exists()
        || git(path, &["rev-parse", "--is-inside-work-tree", "--show-prefix"]).await?.replace("\r\n", "\n")
            != "true\n\n"
    {
        bail!("등록 경로가 Git checkout의 최상위 폴더가 아니다");
    }
    let output = git(path, &["config", "--local", "--null", "--get-all", "remote.origin.url"]).await?;
    let value = output
        .strip_suffix('\0')
        .filter(|value| valid_origin(value))
        .context("origin에 자격 증명 없는 SSH·HTTPS·HTTP·Git 원격 주소 하나가 필요하다")?;
    Ok(value.to_owned())
}

struct Stage(std::path::PathBuf);

impl Drop for Stage {
    fn drop(&mut self) {
        aaa_common::diagnostic::ignored(std::fs::remove_dir_all(&self.0), "저장소 복제 임시 폴더 정리");
    }
}

pub(crate) async fn clone(root: &str, name: &str, url: &str) -> Result<String> {
    if root.is_empty()
        || !valid_origin(url)
        || Path::new(name).file_name() != Some(std::ffi::OsStr::new(name))
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
    {
        bail!("복제할 이름 또는 Git origin이 올바르지 않다");
    }
    // Windows는 확장자가 있는 예약 장치 이름도 파일이나 폴더로 쓸 수 없다.
    #[cfg(windows)]
    if windows_reserved(name) || name.ends_with(['.', ' ']) || name.contains([':', '*', '?', '"', '<', '>', '|']) {
        bail!("Windows에서 저장소 폴더 이름으로 쓸 수 없다");
    }
    let root = aaa_config::work_root::resolve(root, &aaa_config::paths::home()).map_err(anyhow::Error::msg)?;
    let _lock = CLONE.lock().await;
    // 돌려준 경로는 project.toml에 적히고 Git의 작업 폴더가 된다.
    let root = crate::work_root::external(&crate::work_root::check(&root, None)?).to_path_buf();
    if !root.is_dir() {
        bail!("복제 기준 폴더가 없다: {}", root.display());
    }
    let path = root.join(name);
    let result = path.to_str().context("복제 경로가 UTF-8이 아니다")?;
    match path.symlink_metadata() {
        Ok(meta) => {
            if meta.is_dir() && origin(&path).await.is_ok_and(|existing| existing == url) {
                return Ok(result.to_owned());
            }
            bail!("대상 경로에 같은 origin의 Git checkout이 아닌 폴더 또는 파일이 있다: {}", path.display());
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).with_context(|| format!("복제 대상 경로를 읽지 못했다: {}", path.display())),
    }
    let temp = root.join(format!(".aaa-clone-{}", aaa_common::util::new_id()));
    std::fs::create_dir(&temp).context("복제 임시 폴더를 만들지 못했다")?;
    let stage = Stage(temp);
    git(
        &stage.0,
        &["clone", "--quiet", "--origin=origin", "--template=", "--no-recurse-submodules", "--", url, "checkout"],
    )
    .await?;
    publish(&stage.0.join("checkout"), &path)
        .with_context(|| format!("복제한 폴더를 옮기지 못했다: {}", path.display()))?;
    Ok(result.to_owned())
}

#[cfg(windows)]
fn windows_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|suffix| matches!(suffix.as_bytes(), [b'0'..=b'9']))
}

// 준비가 끝난 checkout만 보이게 한다. rename 사이에 생긴 빈 폴더까지 보존한다.
#[cfg(unix)]
fn publish(from: &Path, to: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt as _};
    let from = CString::new(from.as_os_str().as_bytes())?;
    let to = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: 두 경로는 이 호출 동안 살아 있는 NUL 종료 문자열이다.
    #[cfg(target_os = "macos")]
    let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    // musl에 renameat2 래퍼가 없어도 같은 커널 연산을 쓴다. 미지원이면 오류를 돌려준다.
    // SAFETY: 두 경로는 호출 중 유효한 NUL 종료 문자열이고 인자 순서는 Linux renameat2와 같다.
    #[cfg(target_os = "linux")]
    let result = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(windows)]
fn publish(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain(std::iter::once(0)).collect::<Vec<_>>();
    let (from, to) = (wide(from), wide(to));
    // SAFETY: 두 경로는 이 호출 동안 살아 있는 NUL 종료 UTF-16 문자열이다.
    let result = unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileW(from.as_ptr(), to.as_ptr()) };
    if result != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_accepts_network_git_but_not_embedded_credentials_or_local_paths() {
        for url in [
            "git@example.com:team/app.git",
            "ssh://git@example.com:2222/team/app.git",
            "https://example.com/team/app.git",
            "git://example.com/team/app.git",
        ] {
            assert!(valid_origin(url), "{url}");
        }
        for url in [
            "https://user@example.com/team/app.git",
            "https://example.com/team/app.git?key=sensitive",
            "ssh://git:secret@example.com/team/app.git",
            "file:///example/app.git",
            "/example/app.git",
            "C:/example/app.git",
            "ext::git example",
        ] {
            assert!(!valid_origin(url), "{url}");
        }
    }

    #[test]
    fn publish_keeps_a_directory_created_during_clone_even_when_empty() {
        let root = std::env::temp_dir().join(format!("aaa-clone-test-{}", aaa_common::util::new_id()));
        std::fs::create_dir(&root).unwrap();
        let stage = Stage(root);
        let prepared = stage.0.join("prepared");
        let destination = stage.0.join("checkout");
        std::fs::create_dir(&prepared).unwrap();
        std::fs::write(prepared.join("content"), b"checkout").unwrap();
        std::fs::create_dir(&destination).unwrap();
        let error = publish(&prepared, &destination).unwrap_err();
        if cfg!(target_os = "linux") {
            assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        }
        assert_eq!(std::fs::read_dir(&destination).unwrap().count(), 0);
        assert_eq!(std::fs::read(prepared.join("content")).unwrap(), b"checkout");
        std::fs::remove_dir(&destination).unwrap();
        publish(&prepared, &destination).unwrap();
        assert_eq!(std::fs::read(destination.join("content")).unwrap(), b"checkout");
    }
}
