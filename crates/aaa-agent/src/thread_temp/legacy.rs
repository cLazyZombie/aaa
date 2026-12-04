//! 과거 공유 임시 폴더에는 사용자 자료도 섞여 있다. 좁게 대조한 프레임 파일만 하나씩 지운다.
use super::*;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read};
use std::time::{SystemTime, UNIX_EPOCH};

struct Frames {
    dir: PathBuf,
    prefix: String,
    width: usize,
    started: u64,
    ended: u64,
}

impl Frames {
    fn from_command(command: &str, base: &Path, started: u64) -> Option<Self> {
        // 실행하지 않는다. shell 확장·여러 명령·입출력 전환이 없는 한 줄의 끝 인자만 인정한다.
        if command.contains(['\n', '\r', ';', '|', '&', '>', '<', '$', '`']) {
            return None;
        }
        let words: Vec<_> = command.split_ascii_whitespace().collect();
        if !matches!(words.first(), Some(&("ffmpeg" | "ffmpeg.exe"))) || !words.contains(&"-i") {
            return None;
        }
        let word = *words.last()?;
        let output = Path::new(
            word.strip_prefix('"')
                .and_then(|w| w.strip_suffix('"'))
                .or_else(|| word.strip_prefix('\'').and_then(|w| w.strip_suffix('\'')))
                .unwrap_or(word),
        );
        let relative = output.strip_prefix(base).ok()?;
        if !relative.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
            return None;
        }
        let (prefix, counter) = output.file_name()?.to_str()?.strip_suffix(".ppm")?.split_once('%')?;
        if !prefix.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.')) {
            return None;
        }
        let width = match counter.strip_suffix('d')? {
            "" => 1,
            n => n.strip_prefix('0')?.parse::<usize>().ok().filter(|w| (1..=9).contains(w))?,
        };
        Some(Self { dir: output.parent()?.into(), prefix: prefix.into(), width, started, ended: 0 })
    }

    fn has_name(&self, name: &str) -> bool {
        let Some(number) = name.strip_prefix(&self.prefix).and_then(|s| s.strip_suffix(".ppm")) else { return false };
        number.len() >= self.width && number.len() <= 10 && number.bytes().all(|c| c.is_ascii_digit())
    }

    fn has_time(&self, metadata: &Metadata) -> bool {
        let in_range = |time: Option<SystemTime>| {
            time.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .is_some_and(|since| (u128::from(self.started)..=u128::from(self.ended)).contains(&since.as_millis()))
        };
        // 생성·수정을 함께 확인한다. 옛 파일을 덮어쓰거나 나중에 같은 이름을 쓴 파일은 보존한다.
        in_range(metadata.created().ok()) && in_range(metadata.modified().ok())
    }
}

fn read_frames(reader: impl Read, cwd: &str, id: &str, base: &Path) -> Result<Vec<Frames>> {
    let mut running = HashMap::new();
    let mut finished = Vec::new();
    for line in BufReader::new(reader.take(128 << 20)).lines() {
        let Ok(evt) = serde_json::from_str::<serde_json::Value>(&line?) else { continue };
        if evt["sessionId"] != id || evt["cwd"] != cwd || evt["isSidechain"] == true {
            continue;
        }
        let Some(at) = evt["timestamp"].as_str().and_then(aaa_common::util::parse_iso) else { continue };
        let Some(entries) = evt["message"]["content"].as_array() else { continue };
        for e in entries {
            match (evt["type"].as_str(), e["type"].as_str()) {
                (Some("assistant"), Some("tool_use")) if e["name"] == "Bash" => {
                    if let (Some(key), Some(command)) = (e["id"].as_str(), e["input"]["command"].as_str())
                        && let Some(frames) = Frames::from_command(command, base, at)
                    {
                        running.insert(key.to_string(), frames);
                    }
                }
                (Some("user"), Some("tool_result")) => {
                    if let Some(mut frames) = e["tool_use_id"].as_str().and_then(|key| running.remove(key))
                        && (e["is_error"].is_null() || e["is_error"] == false)
                        && at >= frames.started
                    {
                        frames.ended = at;
                        finished.push(frames);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(finished)
}

fn legacy_root() -> PathBuf {
    #[cfg(target_os = "macos")]
    let base = PathBuf::from("/private/tmp");
    #[cfg(not(target_os = "macos"))]
    let base = std::env::temp_dir();
    #[cfg(unix)]
    // SAFETY: geteuid는 인자 없이 현재 프로세스의 사용자 번호만 읽는다.
    let name = format!("claude-{}", unsafe { libc::geteuid() });
    #[cfg(windows)]
    let name = "claude";
    base.join(name)
}

/// 같은 cwd 표기는 그 자리를 직접 사용하던 다른 세션과 겹칠 수 있다. 세션 ID와 transcript도 함께 맞춘다.
pub(super) fn clean(agent: &Agent, cfg: &ThreadsConfig, target: &ThreadTempTarget) -> Result<u64> {
    let Some(id) = target.claude_session.as_deref().filter(|id| aaa_common::util::harness_session_ok(id)) else {
        return Ok(0);
    };
    let cwd = Path::new(&target.cwd);
    if !crate::threads::owns_placement(cfg, &target.run, cwd)? {
        return Ok(0);
    }
    let slug: String =
        target.cwd.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect();
    let root = legacy_root();
    let base = root.join(&slug).join(id).join("scratchpad");
    if !owned_dirs(&root, &base)? {
        return Ok(0);
    }
    let pooled =
        aaa_session::files::account_home(&agent.state, &target.run)?.with_file_name("claude-home").join("projects");
    let record_name = Path::new(&slug).join(format!("{id}.jsonl"));
    let mut transcript = None;
    for root in [pooled, crate::chat::claude_root()] {
        let path = root.join(&record_name);
        if metadata(&path)?.is_some_and(|m| m.is_file() && !link(&m))
            && let Ok(actual) = crate::chat::inside(&root, &path)
            && transcript.replace(actual).is_some()
        {
            return Ok(0); // 두 계정의 기록이 같은 ID를 주장한다.
        }
    }
    let Some(transcript) = transcript else {
        tracing::info!(thread = %target.run, "기존 임시 폴더의 생성 기록을 찾지 못해 보존");
        return Ok(0);
    };
    let frames = read_frames(fs::File::open(transcript)?, &target.cwd, id, &base)?;
    if frames.is_empty() {
        tracing::info!(thread = %target.run, "기존 임시 폴더에서 확인된 프레임 생성 기록이 없어 보존");
        return Ok(0);
    }
    unused(&base)?;
    let mut removed = 0;
    for batch in frames {
        if !owned_dirs(&root, &batch.dir)? {
            continue;
        }
        let before = removed;
        for entry in fs::read_dir(&batch.dir)? {
            let entry = entry?;
            if entry.file_name().to_str().is_some_and(|name| batch.has_name(name))
                && metadata(&entry.path())?.is_some_and(|m| m.is_file() && !link(&m) && batch.has_time(&m))
                && remove_frame(&batch.dir, &entry.file_name(), &batch)?
            {
                removed += 1;
            }
        }
        if removed != before {
            // 원본이 섞인 폴더에는 remove_dir가 실패한다. 확인한 프레임의 빈 폴더만 정리한다.
            for folder in batch.dir.ancestors().take_while(|path| path.starts_with(&base)) {
                match fs::remove_dir(folder) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::DirectoryNotEmpty => break,
                    Err(e) => return Err(e).with_context(|| format!("빈 프레임 폴더 정리: {}", folder.display())),
                }
            }
        }
    }
    Ok(removed)
}

fn owned_dirs(root: &Path, path: &Path) -> Result<bool> {
    let Some(base) = dir(root)? else { return Ok(false) };
    let mut at = root.to_path_buf();
    let relative = path.strip_prefix(root).context("기존 임시 폴더 경계가 다르다")?;
    for part in relative.components() {
        let std::path::Component::Normal(part) = part else { bail!("기존 임시 폴더에 상대 이동이 있다") };
        at.push(part);
        let Some(m) = dir(&at)? else { return Ok(false) };
        ensure!(same_device(&base, &m) && same_owner(&m), "기존 임시 폴더의 디스크나 소유자가 다르다");
    }
    Ok(same_owner(&base))
}

#[cfg(unix)]
fn same_owner(m: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    // SAFETY: geteuid는 인자 없이 현재 프로세스의 사용자 번호만 읽는다.
    let user = unsafe { libc::geteuid() };
    m.uid() == user && m.mode() & 0o022 == 0
}

#[cfg(windows)]
fn same_owner(_: &Metadata) -> bool {
    // 현재 agent 사용자의 TEMP, 배치 journal, 세션 기록, path reparse 검사와 독점 파일 handle을 함께 쓴다.
    true
}

fn valid_frame(file: &mut fs::File, batch: &Frames) -> Result<bool> {
    let m = file.metadata()?;
    if !m.is_file() || link(&m) || !batch.has_time(&m) || !same_owner(&m) {
        return Ok(false);
    }
    let mut bytes = [0; 3];
    Ok(file.read(&mut bytes)? == bytes.len() && matches!(bytes, [b'P', b'3' | b'6', b'\r' | b'\n' | b' ' | b'\t']))
}

#[cfg(unix)]
fn remove_frame(dir: &Path, name: &std::ffi::OsStr, batch: &Frames) -> Result<bool> {
    use std::os::fd::{AsRawFd as _, FromRawFd as _};
    use std::os::unix::{
        ffi::OsStrExt as _,
        fs::{MetadataExt as _, OpenOptionsExt as _},
    };

    let folder = fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(dir)?;
    let name_c = std::ffi::CString::new(name.as_bytes())?;
    // SAFETY: folder가 열려 있고 name은 NUL로 끝난다. symlink를 따라가지 않는다.
    let fd = unsafe {
        libc::openat(
            folder.as_raw_fd(),
            name_c.as_ptr(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error()).context("이전 프레임 열기");
    }
    // SAFETY: openat이 새로 돌려준 파일 번호를 이 File 하나가 소유한다.
    let mut file = unsafe { fs::File::from_raw_fd(fd) };
    if !valid_frame(&mut file, batch)? {
        return Ok(false);
    }
    let m = file.metadata()?;
    let by_name = dir.join(name).symlink_metadata()?;
    ensure!(
        m.dev() == by_name.dev() && m.ino() == by_name.ino() && m.nlink() == 1,
        "이전 프레임의 이름 또는 링크 수가 바뀌었다"
    );
    // SAFETY: 검사한 부모 파일 번호에 상대적인 한 파일 이름만 제거한다.
    let rc = unsafe { libc::unlinkat(folder.as_raw_fd(), name_c.as_ptr(), 0) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error()).context("이전 프레임 삭제");
    }
    Ok(true)
}

#[cfg(windows)]
fn remove_frame(dir: &Path, name: &std::ffi::OsStr, batch: &Frames) -> Result<bool> {
    use std::os::windows::{fs::OpenOptionsExt as _, io::AsRawHandle as _};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_DISPOSITION_INFO, FileDispositionInfo, SetFileInformationByHandle,
    };

    let mut file = fs::OpenOptions::new()
        .access_mode(0x8000_0000 | 0x0001_0000)
        .share_mode(0)
        .custom_flags(0x0020_0000)
        .open(dir.join(name))
        .context("잠긴 이전 프레임 확인")?;
    if !valid_frame(&mut file, batch)? {
        return Ok(false);
    }
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: 검사한 바로 그 파일 handle을 쓰며, 구조체는 호출 동안 유효하다.
    let rc = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle().cast(),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            std::mem::size_of_val(&info) as u32,
        )
    };
    if rc == 0 {
        return Err(std::io::Error::last_os_error()).context("이전 프레임 삭제");
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thread_temp_legacy_requires_a_successful_direct_ffmpeg_command_from_the_same_thread() {
        let base = Path::new("/legacy/scratchpad");
        let cwd = "/work/demo-t-0001";
        let id = "19b09ba3-fca9-4bb9-92fe-53356c2960d4";
        let use_bash = |key, cwd, session, command| {
            serde_json::json!({
                "type": "assistant", "cwd": cwd, "sessionId": session, "timestamp": "2026-12-04T01:00:00.000Z",
                "message": {"content": [{"type":"tool_use", "name":"Bash", "id":key, "input":{"command":command}}]}
            })
        };
        let result = |key, error| {
            serde_json::json!({
                "type": "user", "cwd": cwd, "sessionId": id, "timestamp": "2026-12-04T01:01:00.000Z",
                "message": {"content": [{"type":"tool_result", "tool_use_id":key, "is_error":error}]}
            })
        };
        let real = "ffmpeg -i video.mp4 /legacy/scratchpad/raw/frame-%04d.ppm";
        let input = [
            use_bash("good", cwd, id, real),
            use_bash("failed", cwd, id, real),
            use_bash("foreign", "/another", id, real),
            use_bash("outside", cwd, id, "ffmpeg -i video /other/frame-%04d.ppm"),
            use_bash("escaped", cwd, id, "ffmpeg -i video /legacy/scratchpad/../frame-%04d.ppm"),
            use_bash("compound", cwd, id, "ffmpeg -i video /legacy/scratchpad/%04d.ppm; true"),
            result("foreign", false),
            result("failed", true),
            result("outside", false),
            result("escaped", false),
            result("compound", false),
            result("good", false),
        ]
        .map(|value| value.to_string())
        .join("\n");
        let frames = read_frames(input.as_bytes(), cwd, id, base).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].dir, base.join("raw"));
        assert!(frames[0].has_name("frame-0012.ppm"));
        assert!(!frames[0].has_name("frame-012.ppm"));
        assert!(!frames[0].has_name("frame-0012.png"));
        assert!(!frames[0].has_name("frame-final.ppm"));
    }

    #[cfg(windows)]
    #[test]
    fn thread_temp_windows_preserves_open_files_and_removes_only_the_verified_frame_handle() {
        let root = std::env::temp_dir().join(format!("aaa-temp-{}", aaa_common::util::new_id()));
        fs::create_dir(&root).unwrap();
        let path = root.join("frame.ppm");
        let ordinary = root.join("ordinary.ppm");
        fs::write(&path, b"P6\n1 1\n255\nabc").unwrap();
        fs::write(&ordinary, b"keep").unwrap();
        let batch = Frames {
            dir: root.clone(),
            prefix: "frame".into(),
            width: 1,
            started: 0,
            ended: aaa_common::util::now_ms(),
        };
        let held = fs::File::open(&path).unwrap();
        assert!(remove_frame(&root, path.file_name().unwrap(), &batch).is_err());
        assert!(path.is_file());
        drop(held);
        assert!(!remove_frame(&root, ordinary.file_name().unwrap(), &batch).unwrap());
        assert!(remove_frame(&root, path.file_name().unwrap(), &batch).unwrap());
        assert!(!path.exists());
        assert_eq!(fs::read(ordinary).unwrap(), b"keep");
        fs::remove_dir_all(&root).unwrap();
    }
}
