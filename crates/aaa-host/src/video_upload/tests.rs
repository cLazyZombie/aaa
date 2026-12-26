use super::*;
use std::time::SystemTime;

struct Lab {
    h: Arc<Host>,
    _root: Cleanup,
}
struct Cleanup(PathBuf, std::sync::Weak<Host>);
impl Drop for Cleanup {
    fn drop(&mut self) {
        assert!(self.1.upgrade().is_none(), "Host와 DB를 닫은 뒤 지운다");
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
fn lab() -> Lab {
    let root = std::env::temp_dir().join(format!("aaa-video-upload-{}", aaa_common::util::new_id()));
    let mut cfg = aaa_config::HostConfig::default();
    cfg.projects.root = root.join("projects").to_string_lossy().into();
    cfg.notify.web_push = false;
    let h = Host::open(cfg, root.join("host")).unwrap();
    h.project_create("demo", Default::default(), "local:cli").unwrap();
    let weak = Arc::downgrade(&h);
    Lab { h, _root: Cleanup(root, weak) }
}
fn mp4(len: usize) -> Vec<u8> {
    let mut bytes = b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom".to_vec();
    bytes.resize(len, 7);
    bytes
}
fn create(h: &Host, size: u64) -> Result<Arc<Upload>, ErrorBody> {
    let body = Create { pane: None, project: Some("demo".into()), insert: false, size };
    h.video_create(DeviceRole::Controller, "phone", body)
}
async fn put(h: &Host, id: &str, offset: u64, bytes: &[u8]) -> Result<View, ErrorBody> {
    h.video_put("phone", id, offset, bytes.to_vec().into()).await
}
async fn finish(h: &Arc<Host>, id: &str) -> Stage {
    loop {
        let view = h.video_finish("phone", id).await.unwrap();
        if !matches!(view.stage, Stage::Moving { .. }) {
            return view.stage;
        }
    }
}

#[tokio::test]
async fn a_video_resumes_where_the_host_stopped_and_lands_in_uploads() {
    let lab = lab();
    let video = mp4(3000);
    let up = create(&lab.h, 3000).unwrap();
    assert_eq!(put(&lab.h, up.id(), 0, &video[..1000]).await.unwrap().received, 1000);
    // 답을 못 받아 같은 조각을 다시 보내거나 건너뛰어도 쓰지 않고 받은 위치를 답한다
    assert_eq!(put(&lab.h, up.id(), 0, &[9; 1000]).await.unwrap().received, 1000);
    assert_eq!(put(&lab.h, up.id(), 2000, &video[2000..]).await.unwrap().received, 1000);
    assert_eq!(finish(&lab.h, up.id()).await, Stage::Receiving, "덜 받은 것은 옮기지 않는다");
    assert_eq!(put(&lab.h, up.id(), 1000, &video[1000..]).await.unwrap().received, 3000);
    let Stage::Done { path, .. } = finish(&lab.h, up.id()).await else { panic!("옮기지 못했다") };
    let dir = lab.h.project_dir("demo").unwrap();
    assert_eq!(std::fs::read(dir.join(&path)).unwrap(), video);
    assert_eq!(std::fs::read_dir(lab.h.videos_dir()).unwrap().count(), 0, "임시 파일이 남았다");
}

#[tokio::test]
async fn position_and_size_cannot_exceed_the_declared_length() {
    let lab = lab();
    for size in [0, VIDEO_MAX_BYTES + 1, u64::MAX] {
        assert_eq!(create(&lab.h, size).err().unwrap().code, ErrorCode::TooLarge, "{size}");
    }
    let up = create(&lab.h, 100).unwrap();
    assert!(put(&lab.h, up.id(), 0, &mp4(101)).await.is_err(), "말한 길이를 넘는 조각");
    assert!(!up.file.exists());
    put(&lab.h, up.id(), 0, &mp4(100)).await.unwrap();
    for offset in [1, 100, u64::MAX] {
        assert_eq!(put(&lab.h, up.id(), offset, &[1; 50]).await.map_or(100, |v| v.received), 100, "{offset}");
    }
    assert_eq!(up.file.metadata().unwrap().len(), 100);
}

#[tokio::test]
async fn another_device_a_path_or_a_non_video_is_refused() {
    let lab = lab();
    let up = create(&lab.h, 100).unwrap();
    let other = lab.h.video_put("laptop", up.id(), 0, mp4(100).into()).await;
    assert_eq!(other.unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(lab.h.video_finish("laptop", up.id()).await.unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(lab.h.video_cancel("laptop", up.id()).await.unwrap_err().code, ErrorCode::NotFound);
    for id in ["../aaa.db", "", "/etc/hosts"] {
        assert_eq!(put(&lab.h, id, 0, &mp4(100)).await.unwrap_err().code, ErrorCode::NotFound, "{id}");
    }
    assert_eq!(put(&lab.h, up.id(), 0, &[b'x'; 100]).await.unwrap_err().code, ErrorCode::BadRequest);
    let body = Create { pane: None, project: Some("demo".into()), insert: false, size: 1 };
    assert_eq!(lab.h.video_create(DeviceRole::Reader, "phone", body).err().unwrap().code, ErrorCode::Forbidden);
}

#[tokio::test]
async fn cancel_removes_the_partial_file() {
    let lab = lab();
    let up = create(&lab.h, 200).unwrap();
    put(&lab.h, up.id(), 0, &mp4(100)).await.unwrap();
    assert!(up.file.exists());
    lab.h.video_cancel("phone", up.id()).await.unwrap();
    assert!(!up.file.exists());
    assert_eq!(put(&lab.h, up.id(), 100, &[7; 100]).await.unwrap_err().code, ErrorCode::NotFound);
}

#[tokio::test]
async fn abandoned_uploads_give_up_their_place_only_when_full() {
    let lab = lab();
    let ups: Vec<_> = (0..MAX_ACTIVE).map(|_| create(&lab.h, 100).unwrap()).collect();
    put(&lab.h, ups[0].id(), 0, &mp4(50)).await.unwrap();
    assert!(create(&lab.h, 100).is_err(), "살아 있는 올리기를 밀어내지 않는다");
    ups[0].touched_ms.store(now_ms() - IDLE_MS - 1000, Ordering::Relaxed);
    create(&lab.h, 100).unwrap();
    assert!(!ups[0].file.exists());
    assert_eq!(lab.h.video_uploads.lock().unwrap().len(), MAX_ACTIVE);
}

#[tokio::test]
async fn a_lost_agent_keeps_the_received_file_for_another_move() {
    let lab = lab();
    std::fs::create_dir_all(lab.h.videos_dir()).unwrap();
    let up = Arc::new(Upload {
        id: "a".into(),
        device: "phone".into(),
        target: Target::Pane { pane: "p".into(), machine: "없는 머신".into() },
        insert: true,
        size: 100,
        file: lab.h.videos_dir().join("a"),
        received: tokio::sync::Mutex::new(0),
        stage: watch::Sender::new(Stage::Receiving),
        started: AtomicBool::new(false),
        cancelled: AtomicBool::new(false),
        touched_ms: AtomicU64::new(now_ms()),
    });
    lab.h.video_uploads.lock().unwrap().insert("a".into(), up.clone());
    put(&lab.h, "a", 0, &mp4(100)).await.unwrap();
    for _ in 0..2 {
        assert!(matches!(finish(&lab.h, "a").await, Stage::Failed { retry: true, .. }));
        assert!(up.file.exists());
    }
    lab.h.video_cancel("phone", "a").await.unwrap();
    assert!(!up.file.exists());
}

#[tokio::test]
async fn a_cancelled_upload_never_reaches_the_project() {
    let lab = lab();
    let up = create(&lab.h, 100).unwrap();
    put(&lab.h, up.id(), 0, &mp4(100)).await.unwrap();
    up.cancelled.store(true, Ordering::Relaxed);
    assert!(matches!(finish(&lab.h, up.id()).await, Stage::Failed { retry: false, .. }));
    assert!(!up.file.exists());
    // 검사를 지난 뒤 이름을 바꾸기 전에 취소해도 남기지 않는다
    std::fs::write(&up.file, mp4(100)).unwrap();
    assert!(lab.h.video_store("demo", &up).await.is_err());
    let uploads = lab.h.project_dir("demo").unwrap().join("uploads");
    assert_eq!(std::fs::read_dir(uploads).unwrap().count(), 0);
}

const DAY: Duration = Duration::from_secs(24 * 3600);
fn aged(path: &Path, days: u32) {
    std::fs::write(path, b"x").unwrap();
    std::fs::File::options().write(true).open(path).unwrap().set_modified(SystemTime::now() - DAY * days).unwrap();
}

#[test]
fn cleanup_takes_only_old_uploaded_videos() {
    let root = std::env::temp_dir().join(format!("aaa-video-sweep-{}", aaa_common::util::new_id()));
    let uploads = root.join("uploads");
    std::fs::create_dir_all(uploads.join("0000000000000010.mp4")).unwrap();
    let now = SystemTime::now();
    let old = VIDEO_KEEP_DAYS as u32 + 1;
    aged(&uploads.join("0000000000000001.mp4"), old);
    aged(&uploads.join("0000000000000002.mp4"), old - 2);
    aged(&uploads.join("0000000000000003.mov"), old); // 열린 할 일
    aged(&uploads.join("0000000000000004.webm"), old); // 끝난 할 일
    aged(&uploads.join("0000000000000005.mov"), old); // 끝난 할 일의 열린 하위 일
    for sub in ["0000000000000009.mp4", "000000000000000a.mp4"] {
        aged(&uploads.join(sub), old); // 파서가 할 일로 읽는 다른 표지, 들여쓰지 않은 설명
    }
    let staged = uploads.join(format!(".{}.part", "0a".repeat(16)));
    aged(&staged, 2);
    aged(&uploads.join(".메모.part"), old);
    for keep in ["0000000000000006.png", "0000000000000007.md", "휴가.mp4", "0000000000000008.mp4.part"] {
        aged(&uploads.join(keep), old);
    }
    assert!(expired_videos(&root, now).is_empty(), "할 일을 읽지 못하면 지우지 않는다");
    std::fs::write(
        root.join("TASKS.md"),
        "## Backlog\n- [ ] 열린 일\n  ![영상](uploads/0000000000000003.mov)\n## Done\n- [x] 끝난 일\n  \
         ![영상](uploads/0000000000000004.webm)\n  - [ ] 남은 일 uploads/0000000000000005.mov\n- [x] 끝난 일 둘\n  - [~] 하는 일 \
         uploads/0000000000000009.mp4\n- [x] 끝난 일 셋\n설명 uploads/000000000000000a.mp4\n",
    )
    .unwrap();
    let mut names = expired_videos(&root, now);
    names.sort();
    assert_eq!(names, ["0000000000000001.mp4", "0000000000000004.webm"]);
    assert_eq!(stale_staged(&root, now), [staged]);
    std::fs::remove_dir_all(&root).unwrap();
}

#[cfg(unix)]
#[test]
fn cleanup_never_follows_links() {
    let root = std::env::temp_dir().join(format!("aaa-video-links-{}", aaa_common::util::new_id()));
    let (project, outside) = (root.join("demo"), root.join("outside"));
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(project.join("TASKS.md"), "").unwrap();
    aged(&outside.join("0000000000000001.mp4"), 90);
    let later = SystemTime::now() + DAY * 90;
    // uploads 자체가 링크
    std::os::unix::fs::symlink(&outside, project.join("uploads")).unwrap();
    assert!(expired_videos(&project, later).is_empty());
    std::fs::remove_file(project.join("uploads")).unwrap();
    // uploads 안의 링크
    std::fs::create_dir(project.join("uploads")).unwrap();
    std::os::unix::fs::symlink(outside.join("0000000000000001.mp4"), project.join("uploads/0000000000000001.mp4"))
        .unwrap();
    assert!(expired_videos(&project, later).is_empty());
    std::fs::remove_dir_all(&root).unwrap();
}

#[tokio::test]
async fn uploading_the_same_video_again_restarts_its_keep_time() {
    let lab = lab();
    let video = mp4(100);
    let mut path = PathBuf::new();
    for _ in 0..2 {
        let up = create(&lab.h, 100).unwrap();
        put(&lab.h, up.id(), 0, &video).await.unwrap();
        let Stage::Done { path: p, .. } = finish(&lab.h, up.id()).await else { panic!("옮기지 못했다") };
        path = lab.h.project_dir("demo").unwrap().join(p);
        let age = path.metadata().unwrap().modified().unwrap().elapsed().unwrap_or_default();
        assert!(age < DAY, "{age:?}");
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(SystemTime::now() - DAY * 29).unwrap();
    }
    assert!(path.exists());
}
