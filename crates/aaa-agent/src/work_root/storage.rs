//! 작업 볼륨의 이름이 달라도 시스템과 같은 물리 디스크일 수 있다.
use std::path::Path;

use anyhow::{Context, Result, ensure};

pub(crate) fn check_temp_disk(root: &Path) -> Result<()> {
    let (work, system) = disks(root)?;
    ensure!(
        !work.is_empty() && !system.is_empty() && work.iter().all(|disk| !system.contains(disk)),
        "임시 작업 디스크가 시스템 디스크와 분리되지 않았다: {}",
        root.display()
    );
    Ok(())
}

#[cfg(all(test, any(target_os = "macos", windows)))]
#[test]
fn thread_temp_system_disk_is_rejected_and_registered_disk_can_be_probed() {
    #[cfg(target_os = "macos")]
    let system = Path::new("/private/var");
    #[cfg(windows)]
    let system_path = std::env::var_os("SystemRoot").unwrap();
    #[cfg(windows)]
    let system = Path::new(&system_path);
    let rejected = check_temp_disk(system).unwrap_err().to_string();
    assert!(rejected.contains("시스템"), "{rejected}");
    if let Some(root) = std::env::var_os("AAA_TEST_THREAD_TEMP_WORK_DISK") {
        check_temp_disk(Path::new(&root)).unwrap();
    }
}

#[cfg(target_os = "macos")]
fn disks(root: &Path) -> Result<(Vec<String>, Vec<String>)> {
    let work = super::mount_point(root)?;
    // APFS의 읽기 전용 부팅 쪽과 쓰기 볼륨은 같은 물리 저장 장치를 쓸 수 있다.
    let system = super::mount_point(Path::new("/"))?;
    ensure!(work != system, "작업 볼륨이 시스템 볼륨이다: {}", root.display());
    Ok((mac_disks(&work)?, mac_disks(&system)?))
}

#[cfg(target_os = "macos")]
fn mac_disks(mount: &Path) -> Result<Vec<String>> {
    let volume = disk_info(mount)?;
    let stores = volume["APFSPhysicalStores"].as_array();
    let physical = match stores {
        Some(stores) => {
            let mut disks = Vec::new();
            for store in stores {
                let id = store["APFSPhysicalStore"].as_str().context("APFS 물리 장치 이름이 없다")?;
                disks.push(whole_disk(&disk_info(Path::new(id))?)?);
            }
            disks
        }
        None => vec![whole_disk(&volume)?],
    };
    Ok(physical)
}

#[cfg(target_os = "macos")]
fn whole_disk(info: &serde_json::Value) -> Result<String> {
    let disk = info["ParentWholeDisk"].as_str().context("물리 장치 식별자가 없다")?;
    let whole = disk_info(Path::new(disk))?;
    let apple_storage = whole["VirtualOrPhysical"] == "Unknown"
        && whole["Internal"] == true
        && whole["BusProtocol"] == "Apple Fabric"
        && whole["DeviceTreePath"].as_str().is_some_and(|p| p.starts_with("IODeviceTree:"));
    ensure!(whole["VirtualOrPhysical"] == "Physical" || apple_storage, "작업 볼륨의 물리 장치를 확인할 수 없다");
    Ok(disk.into())
}

#[cfg(target_os = "macos")]
fn disk_info(path: &Path) -> Result<serde_json::Value> {
    use aaa_common::child_process::StdCommandExt as _;
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    let out = Command::new("/usr/sbin/diskutil").args(["info", "-plist"]).arg(path).capture_output()?;
    ensure!(
        out.status.success(),
        "diskutil info 실패: {} ({}): {}",
        path.display(),
        out.status,
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let mut child = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn_guarded()?;
    let write = child.stdin.take().context("plutil 입력 파이프가 없다")?.write_all(&out.stdout);
    let json = child.wait_with_output()?;
    ensure!(
        json.status.success(),
        "볼륨 정보 변환 실패: {}: {}",
        json.status,
        String::from_utf8_lossy(&json.stderr).trim()
    );
    write?;
    Ok(serde_json::from_slice(&json.stdout)?)
}

#[cfg(windows)]
fn disks(root: &Path) -> Result<(Vec<u32>, Vec<u32>)> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt as _;
    use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

    let mut system = [0; 260];
    // SAFETY: 버퍼는 전달한 길이만큼 쓸 수 있다.
    let len = unsafe { GetSystemWindowsDirectoryW(system.as_mut_ptr(), system.len() as u32) } as usize;
    ensure!(len > 0 && len < system.len(), "Windows 시스템 디스크 확인: {}", std::io::Error::last_os_error());
    let system = OsString::from_wide(&system[..len]);
    Ok((windows_disk(root)?, windows_disk(Path::new(&system))?))
}

#[cfg(windows)]
fn windows_disk(path: &Path) -> Result<Vec<u32>> {
    use std::ffi::OsString;
    use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
    use std::os::windows::fs::OpenOptionsExt as _;
    use std::os::windows::io::AsRawHandle as _;
    use windows_sys::Win32::Storage::FileSystem::GetVolumeNameForVolumeMountPointW;
    use windows_sys::Win32::System::{IO::DeviceIoControl, Ioctl::VOLUME_DISK_EXTENTS};

    let mount = super::mount_point(path)?;
    let mount: Vec<_> = mount.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut name = [0; 260];
    // SAFETY: mount는 NUL로 끝나고 name은 전달한 길이만큼 쓸 수 있다.
    if unsafe { GetVolumeNameForVolumeMountPointW(mount.as_ptr(), name.as_mut_ptr(), name.len() as u32) } == 0 {
        return Err(std::io::Error::last_os_error()).context("Windows 볼륨 GUID 확인");
    }
    let end = name.iter().position(|c| *c == 0).context("Windows 볼륨 이름에 끝이 없다")?;
    ensure!(end > 0 && name[end - 1] == u16::from(b'\\'), "Windows 볼륨 이름 형식이 다르다");
    // 끝의 슬래시를 빼서 디렉터리 대신 볼륨 자체를 열고, 권한 없이 장치 번호만 조회한다.
    let handle = std::fs::OpenOptions::new()
        .access_mode(0)
        .share_mode(7)
        .open(OsString::from_wide(&name[..end - 1]))
        .context("물리 디스크 번호를 조회할 Windows 볼륨 열기")?;
    // SAFETY: 출력 전용 C 구조체를 0으로 초기화한다.
    let mut extents: VOLUME_DISK_EXTENTS = unsafe { std::mem::zeroed() };
    let mut written = 0;
    // IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS. 여러 물리 디스크에 걸치면 버퍼 부족으로 거부한다.
    // SAFETY: 살아 있는 handle과 명시한 크기만큼 쓸 수 있는 출력 버퍼를 동기 호출에 전달한다.
    let ok = unsafe {
        DeviceIoControl(
            handle.as_raw_handle().cast(),
            0x0056_0000,
            std::ptr::null(),
            0,
            (&mut extents as *mut VOLUME_DISK_EXTENTS).cast(),
            std::mem::size_of_val(&extents) as u32,
            &mut written,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error()).context("Windows 볼륨의 물리 디스크 번호 확인");
    }
    ensure!(
        extents.NumberOfDiskExtents == 1 && written as usize == std::mem::size_of_val(&extents),
        "Windows 볼륨이 물리 디스크 하나에 있음을 확인하지 못했다"
    );
    Ok(vec![extents.Extents[0].DiskNumber])
}

#[cfg(target_os = "linux")]
fn disks(root: &Path) -> Result<(Vec<std::path::PathBuf>, Vec<std::path::PathBuf>)> {
    use std::os::unix::fs::MetadataExt as _;
    let physical = |path: &Path| -> Result<std::path::PathBuf> {
        let device = path.metadata()?.dev();
        let block = std::fs::canonicalize(format!("/sys/dev/block/{}:{}", libc::major(device), libc::minor(device)))
            .with_context(|| format!("블록 장치를 확인할 수 없다: {}", path.display()))?;
        let disk = if block.join("partition").is_file() {
            block.parent().context("파티션의 디스크를 찾지 못했다")?.to_path_buf()
        } else {
            block
        };
        ensure!(!disk.starts_with("/sys/devices/virtual"), "가상 블록 장치의 실제 디스크를 확인할 수 없다");
        Ok(disk)
    };
    Ok((vec![physical(root)?], vec![physical(Path::new("/"))?]))
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn disks(_: &Path) -> Result<(Vec<String>, Vec<String>)> {
    anyhow::bail!("이 OS에서 시스템 디스크를 확인할 수 없다")
}
