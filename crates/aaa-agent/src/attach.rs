//! 붙여 넣은 그림(§8.20, M1-4). host가 조각으로 보낸 파일을 세션 폴더 `attachments/`에 쓴다.
//!
//! - 이름은 host가 정한다(`<hex>.<png|jpg|gif|webp|mp4|webm|mov>`, task 첨부 문서는 `md|html`). 다른 이름·경로는 받지 않는다.
//! - `.part`에 이어 쓰고 마지막 조각에서 이름을 바꾼다. 폴더 0700, 파일 0600(unix).
//! - 세션 기록을 지우면(`forget`) 폴더와 함께 사라진다.
//! - task 첨부(plan §8.327)는 thread 작업 폴더 `attachments/`에 같은 꼴로 쓴다(`write_work`). 이름이 내용 hash라 다시 시작하면
//!   같은 이름을 덮어쓴다.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

/// 첨부 한 개 상한(영상은 `VIDEO_MAX_BYTES`)
pub const MAX_BYTES: u64 = 16 << 20;
/// 한 폴더에 남기는 첨부 합계 상한
const MAX_TOTAL: u64 = 1 << 30;
/// 끊기거나 취소한 전송이 남긴 조각을 지우는 때. 살아 있는 전송은 조각마다 시한(15초) 안에 쓴다
const PART_AGE: std::time::Duration = std::time::Duration::from_secs(10 * 60);
/// 세션 하나에 남기는 첨부 수 상한
const MAX_FILES: usize = 64;

fn valid_att(att: &str) -> bool {
    let Some((stem, ext)) = att.split_once('.') else { return false };
    stem.len() == 16
        && stem.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        && matches!(ext, "png" | "jpg" | "gif" | "webp" | "mp4" | "webm" | "mov" | "md" | "html")
}

fn private_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// 한 조각을 쓴다. 마지막 조각이면 (절대 경로, sha256)을 돌려준다.
pub fn write(session_dir: &Path, att: &str, offset: u64, data: &[u8], eof: bool) -> Result<Option<(String, String)>> {
    write_in(&session_dir.join("attachments"), att, offset, data, eof, false)
}

/// task 첨부 한 조각을 thread 작업 폴더 `attachments/`에 쓴다(`AgentRequest::WorkAttachWrite`). 같은 이름은 덮어쓴다
pub fn write_work(work_dir: &Path, att: &str, offset: u64, data: &[u8], eof: bool) -> Result<Option<(String, String)>> {
    let dir = work_dir.join("attachments");
    if dir
        .symlink_metadata()
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "성공 여부만 쓰는 분기의 하위 오류"))
        .is_ok_and(|m| !m.is_dir())
    {
        bail!("attachments가 폴더가 아니다(symlink 등)");
    }
    write_in(&dir, att, offset, data, eof, true)
}

fn write_in(
    dir: &Path,
    att: &str,
    offset: u64,
    data: &[u8],
    eof: bool,
    replace: bool,
) -> Result<Option<(String, String)>> {
    if !valid_att(att) {
        bail!("첨부 이름 형식이 아니다");
    }
    let max = if aaa_common::util::is_video_name(att) { aaa_proto::VIDEO_MAX_BYTES } else { MAX_BYTES };
    if offset + data.len() as u64 > max {
        bail!("첨부가 {}MiB를 넘는다", max >> 20);
    }
    let part = dir.join(format!("{att}.part"));
    let mut f = if offset == 0 {
        private_dir(dir)?;
        if dir.join(att).exists() && !replace {
            bail!("같은 이름의 첨부가 있다");
        }
        // 끊긴 앞 전송의 조각은 버린다
        aaa_common::diagnostic::ignored(std::fs::remove_file(&part), "정리 실패가 본 작업의 결과를 덮지 않게 한다");
        // 이름이 내용 hash라 덮어쓰면 늘지 않는다: 다시 시작한 thread가 합계 상한에 막히지 않게 한다
        let same = replace && dir.join(att).exists();
        let (mut n, mut total) = (0, 0);
        for entry in std::fs::read_dir(dir)?.flatten() {
            let Ok(meta) = entry
                .metadata()
                .inspect_err(|error| aaa_common::diagnostic::observe(error, "성공 여부만 쓰는 분기의 하위 오류"))
            else {
                continue;
            };
            let name = entry.file_name();
            // 우리가 만든 이름의 조각만 조각으로 본다. 작업 폴더에는 다른 프로그램의 `.part`가 있을 수 있다
            let ours = name.to_str().and_then(|n| n.strip_suffix(".part")).is_some_and(valid_att);
            if !ours {
                n += 1;
                total += meta.len();
            } else if meta.is_file() && meta.modified().is_ok_and(|m| m.elapsed().is_ok_and(|age| age > PART_AGE)) {
                aaa_common::diagnostic::ignored(
                    std::fs::remove_file(entry.path()),
                    "정리 실패가 본 작업의 결과를 덮지 않게 한다",
                );
            } else {
                total += meta.len();
            }
        }
        if !same && total >= MAX_TOTAL {
            bail!("이 세션의 첨부가 합계 {}MiB를 넘었다(세션 기록을 지우면 함께 지워진다)", MAX_TOTAL >> 20);
        }
        if !same && n >= MAX_FILES {
            bail!("이 세션의 첨부가 {MAX_FILES}개를 넘었다(세션 기록을 지우면 함께 지워진다)");
        }
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        o.open(&part)?
    } else {
        let f = std::fs::OpenOptions::new().append(true).open(&part)?;
        let have = f.metadata()?.len();
        if have != offset {
            bail!("조각 위치가 맞지 않다(쓴 길이 {have}, 받은 위치 {offset})");
        }
        f
    };
    f.write_all(data)?;
    if !eof {
        return Ok(None);
    }
    f.sync_all()?;
    drop(f);
    let sha = aaa_common::util::sha256_file(&part)?;
    let done = dir.join(att);
    std::fs::rename(&part, &done)?;
    let abs: PathBuf = std::path::absolute(&done)?;
    Ok(Some((abs.to_string_lossy().into_owned(), sha)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    #[test]
    fn chunks_and_names() {
        let root = std::env::temp_dir().join(format!("aaa-attach-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let s = root.join("sessions").join("s1");
        for bad in ["../x.png", "0123456789abcdef.exe", "0123456789ABCDEF.png", "x.png"] {
            assert!(write(&s, bad, 0, b"a", true).is_err(), "{bad}");
        }
        let att = "0123456789abcdef.png";
        assert!(write(&s, att, 0, b"ab", false).unwrap().is_none());
        assert!(write(&s, att, 5, b"cd", true).is_err(), "건너뛴 위치");
        let (path, sha) = write(&s, att, 2, b"cd", true).unwrap().unwrap();
        // 경로 구분자는 OS마다 다르다(Windows는 `\`)
        let p = Path::new(&path);
        assert!(p.is_absolute() && p.ends_with(Path::new("attachments").join(att)), "{path}");
        assert_eq!(std::fs::read(&path).unwrap(), b"abcd");
        assert_eq!(sha, hex::encode(Sha256::digest(b"abcd")));
        assert!(write(&s, att, 0, b"x", true).is_err(), "같은 이름을 다시 만들지 않는다");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!((mode(&s.join("attachments")), mode(Path::new(&path))), (0o700, 0o600));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn videos_have_their_own_limit() {
        let root = std::env::temp_dir().join(format!("aaa-attach-video-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let too_big = |name: &str, max: u64| {
            write(&root, name, max, b"x", true).unwrap_err().to_string().contains("MiB를 넘는다")
        };
        assert!(too_big("0123456789abcdef.png", MAX_BYTES));
        for name in ["0123456789abcdef.mp4", "0123456789abcdef.mov", "0123456789abcdef.webm"] {
            assert!(!too_big(name, MAX_BYTES), "{name}");
            assert!(too_big(name, aaa_proto::VIDEO_MAX_BYTES), "{name}");
        }
        let (path, sha) = write(&root, "0123456789abcdef.mov", 0, b"abcd", true).unwrap().unwrap();
        assert!(path.ends_with(".mov"));
        assert_eq!(sha, hex::encode(Sha256::digest(b"abcd")));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_total_limit_counts_live_parts_and_lets_a_restart_replace() {
        let root = std::env::temp_dir().join(format!("aaa-attach-total-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("attachments");
        std::fs::create_dir_all(&dir).unwrap();
        // 내용 없는 희소 파일이라 자리를 쓰지 않는다
        let sparse = |name: &str, len: u64, age: std::time::Duration| {
            let f = std::fs::File::create(dir.join(name)).unwrap();
            f.set_len(len).unwrap();
            f.set_modified(std::time::SystemTime::now() - age).unwrap();
        };
        let now = std::time::Duration::ZERO;
        let (first, part) = ("0000000000000001.mp4", "0000000000000002.mp4.part");
        sparse(first, MAX_TOTAL - 1, now);
        sparse(part, 1, now);
        sparse("받는 중.part", 0, PART_AGE * 100);
        let fresh = "0000000000000003.png";
        assert!(write_work(&root, fresh, 0, b"x", true).is_err(), "옮기는 중인 조각도 합계에 든다");
        assert!(write_work(&root, first, 0, b"x", false).is_ok(), "같은 이름을 다시 쓰는 것은 막지 않는다");
        sparse(part, 1, PART_AGE * 2);
        write_work(&root, fresh, 0, b"x", true).unwrap_err();
        assert!(!dir.join(part).exists(), "버려진 조각은 지운다");
        assert!(dir.join("받는 중.part").exists(), "우리 것이 아닌 파일은 남긴다");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn work_attachments_replace_same_name() {
        let root = std::env::temp_dir().join(format!("aaa-work-attach-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let w = root.join(".aaa").join("t-0001");
        std::fs::create_dir_all(&w).unwrap();
        let att = "0123456789abcdef.png";
        assert!(write_work(&w, att, 0, b"ab", false).unwrap().is_none());
        // 끊긴 전송 뒤 다시 시작해도 처음부터 쓴다
        let (path, _) = write_work(&w, att, 0, b"xy", true).unwrap().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"xy");
        let (path, _) = write_work(&w, att, 0, b"zz", true).unwrap().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"zz", "다시 시작하면 덮어쓴다");
        assert!(write_work(&w, "../x.png", 0, b"a", true).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
