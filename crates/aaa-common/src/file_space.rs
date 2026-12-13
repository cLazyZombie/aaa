//! 볼륨 여유 공간과 파일 식별. 하드링크로 공유한 파일을 한 번만 세고, 쓰기 전에 남은 공간을 본다.
use std::io::Read;
use std::path::Path;

/// 같은 볼륨 안의 파일 하나(하드링크는 같은 값). Unix는 (dev, inode), Windows는 (볼륨 serial, file index)다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileKey {
    pub volume: u64,
    pub index: u64,
}

/// 권한 없는 사용자가 쓸 수 있는 남은 바이트(statvfs f_bavail·GetDiskFreeSpaceExW의 호출자 몫).
#[cfg(unix)]
pub fn available_bytes(path: &Path) -> std::io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let text = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    // SAFETY: zeroed statvfs는 syscall이 채울 평범한 구조체다.
    let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: text는 NUL로 끝나고 stat은 쓸 수 있는 statvfs다. 조회만 한다.
    if unsafe { libc::statvfs(text.as_ptr(), &mut stat) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    #[allow(clippy::unnecessary_cast)]
    let bytes = u128::from(stat.f_bavail as u64) * u128::from(stat.f_frsize as u64);
    Ok(u64::try_from(bytes).unwrap_or(u64::MAX))
}

#[cfg(windows)]
pub fn available_bytes(path: &Path) -> std::io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY: wide는 NUL로 끝나고 free는 쓸 수 있는 숫자다. 나머지 출력은 받지 않는다.
    if unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(free)
}

/// symlink는 따라가지 않는다(호출자가 일반 파일만 넘긴다).
#[cfg(unix)]
pub fn file_key(path: &Path) -> std::io::Result<FileKey> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path)?;
    Ok(FileKey { volume: meta.dev(), index: meta.ino() })
}

#[cfg(windows)]
pub fn file_key(path: &Path) -> std::io::Result<FileKey> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle};
    let file = std::fs::File::open(path)?;
    // SAFETY: zeroed 정보 구조체는 API가 채울 평범한 구조체다.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: 살아 있는 File의 handle과 쓸 수 있는 정보 구조체를 넘긴다.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle() as _, &mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(FileKey {
        volume: u64::from(info.dwVolumeSerialNumber),
        index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    })
}

/// `a`의 앞 `size` 바이트가 `b` 파일 전체와 같은가. 크기가 다르면 읽지 않는다.
pub fn same_bytes(a: &mut impl Read, size: u64, b: &Path) -> std::io::Result<bool> {
    let mut other = std::fs::File::open(b)?;
    if other.metadata()?.len() != size {
        return Ok(false);
    }
    let mut a = a.take(size);
    let mut left = vec![0u8; 64 * 1024];
    let mut right = vec![0u8; 64 * 1024];
    let mut seen = 0u64;
    loop {
        let n = fill(&mut a, &mut left)?;
        if n == 0 {
            break;
        }
        if fill(&mut other, &mut right[..n])? != n || left[..n] != right[..n] {
            return Ok(false);
        }
        seen += n as u64;
    }
    // 원본이 그사이 줄었으면 같지 않다. 비교 대상의 남은 꼬리도 없어야 한다.
    Ok(seen == size && other.read(&mut right[..1])? == 0)
}

fn fill(input: &mut impl Read, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match input.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_links_share_one_key_and_byte_compare_reads_whole_file() {
        let dir = std::env::temp_dir().join(format!("aaa-file-space-{}", crate::util::new_id()));
        std::fs::create_dir(&dir).unwrap();
        let a = dir.join("a");
        let b = dir.join("b");
        let c = dir.join("c");
        let body = vec![7u8; 200 * 1024];
        std::fs::write(&a, &body).unwrap();
        std::fs::hard_link(&a, &b).unwrap();
        let mut other = body.clone();
        *other.last_mut().unwrap() = 8;
        std::fs::write(&c, &other).unwrap();
        assert_eq!(file_key(&a).unwrap(), file_key(&b).unwrap());
        assert_ne!(file_key(&a).unwrap(), file_key(&c).unwrap());
        assert!(same_bytes(&mut body.as_slice(), body.len() as u64, &b).unwrap());
        // 마지막 바이트만 달라도 다르다. 크기가 다르면 다르다.
        assert!(!same_bytes(&mut body.as_slice(), body.len() as u64, &c).unwrap());
        assert!(!same_bytes(&mut &body[..10], 10, &a).unwrap());
        // 원본이 약속한 크기보다 짧으면 같지 않다.
        assert!(!same_bytes(&mut &body[..1000], body.len() as u64, &a).unwrap());
        assert!(available_bytes(&dir).unwrap() > 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
