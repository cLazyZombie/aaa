use super::*;
use crate::db::LibraryReportRow;
use aaa_common::file_space::file_key;
use aaa_proto::{FrontResponse, Role, ThreadKind};
use std::{path::PathBuf, sync::Arc};

const BIG: usize = 300_000;

struct Lab {
    h: Arc<Host>,
    root: PathBuf,
    big: usize,
}

impl Lab {
    fn new(versions: u64, limit_mb: u64) -> Self {
        let root = std::env::temp_dir().join(format!("aaa-lstore-{}", aaa_common::util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = root.join("projects").to_string_lossy().into();
        cfg.projects.library_max_mb = limit_mb;
        cfg.projects.library_thread_versions = versions;
        cfg.notify.web_push = false;
        let h = Host::open(cfg, root.join("state")).unwrap();
        h.project_create("demo", Default::default(), "test").unwrap();
        // 시험 머신의 실제 여유와 상관없이 기준 위로 둔다.
        *h.library_free_override.lock().unwrap() = Some(1 << 50);
        Self { h, root, big: BIG }
    }

    fn dir(&self) -> PathBuf {
        self.h.project_dir("demo").unwrap()
    }

    /// index.html은 판마다 바꾸고 big.bin은 그대로 둔다.
    fn publish(&self, name: &str, text: &str) -> Result<String, ErrorBody> {
        let source = self.root.join("source");
        std::fs::create_dir_all(source.join("media")).unwrap();
        std::fs::write(source.join("index.html"), text).unwrap();
        std::fs::write(source.join("media/big.bin"), vec![b'Z'; self.big]).unwrap();
        match self.h.library_publish("demo", name, source.to_str().unwrap(), false, None, None, "test")? {
            FrontResponse::LibraryLink(v) => Ok(v.report_id.unwrap()),
            other => panic!("{other:?}"),
        }
    }

    fn key(&self, name: &str, rel: &str) -> aaa_common::file_space::FileKey {
        file_key(&self.dir().join("library").join(name).join(rel)).unwrap()
    }

    async fn file(&self, name: &str, path: &str) -> Vec<u8> {
        use futures_util::TryStreamExt;
        let v = self.h.report_library("demo", name, None, false).unwrap();
        let cap = v.base.trim_start_matches("/v/").trim_end_matches('/');
        let source = self.h.view_source(cap, path).await.unwrap().source;
        let size = source.size();
        source.open(0, size).await.unwrap().try_concat().await.unwrap()
    }

    fn usage(&self) -> (u64, u64) {
        let FrontResponse::LibraryUsage { size, protected_size, .. } = self.h.library_usage().unwrap() else {
            panic!()
        };
        (size, protected_size)
    }

    /// 옛 host가 만든 판처럼 링크를 풀어 따로 복사한 파일로 만든다.
    fn unlink_copy(&self, name: &str, rel: &str) {
        let path = self.dir().join("library").join(name).join(rel);
        let bytes = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, bytes).unwrap();
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(reaper) = self.h.library_reaper.get() {
            reaper.flush();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn new_versions_link_unchanged_files_and_usage_and_prune_count_shared_bytes_once() {
    let lab = Lab::new(20, 20 * 1024);
    let first = lab.publish("week", "a").unwrap();
    let second = lab.publish("week", "bb").unwrap();
    // 같은 바이트는 앞 판과 inode를 나누고 바뀐 파일은 따로 쓴다. 최신 이름(바뀌는 사본)과는 나누지 않는다.
    assert_eq!(lab.key(&first, "media/big.bin"), lab.key(&second, "media/big.bin"));
    assert_ne!(lab.key(&first, "index.html"), lab.key(&second, "index.html"));
    assert_ne!(lab.key("week", "media/big.bin"), lab.key(&second, "media/big.bin"));
    assert_eq!(lab.file(&first, "index.html").await, b"a");
    assert_eq!(lab.file(&second, "index.html").await, b"bb");
    assert_eq!(lab.file(&first, "media/big.bin").await, vec![b'Z'; BIG]);
    // 최신 이름(2+BIG) + 첫 판(1+BIG) + 둘째 판의 바뀐 파일(2). 예전 셈은 3×BIG였다.
    assert_eq!(lab.usage().0, (2 + BIG as u64) + (1 + BIG as u64) + 2);
    // 오래된 판 하나를 지워도 나눈 파일은 남는다: 실제로 풀리는 것은 그 판에만 있는 1바이트다.
    // 바뀌지 않는 파일 600,000바이트 ×2(최신 이름·판)가 상한 1MiB를 넘는다.
    let mut tight = Lab::new(20, 1);
    tight.big = 600_000;
    let old = tight.publish("week", "a").unwrap();
    tight.publish("week", "bb").unwrap();
    tight.publish("week", "ccc").unwrap();
    let plan = tight.h.library_prune_preview(None, None, aaa_common::util::now_ms()).unwrap();
    let entry = plan.candidates.iter().find(|c| c.name == old).unwrap();
    assert_eq!((entry.size, entry.reason.as_str()), (1, "용량"));
    // 같은 묶음이 모두 지워지면 마지막 사본에서 나눈 바이트가 풀린다.
    assert_eq!(plan.candidates.iter().map(|c| c.size).sum::<u64>(), plan.size - plan.remaining_size);
    assert_eq!(plan.size, (3 + 600_000) + (1 + 600_000) + 2 + 3);
}

#[tokio::test]
async fn compact_links_old_duplicate_versions_without_changing_bytes_and_dry_run_writes_nothing() {
    let lab = Lab::new(20, 20 * 1024);
    let ids: Vec<_> = ["a", "bb", "ccc"].iter().map(|t| lab.publish("week", t).unwrap()).collect();
    for id in &ids[1..] {
        lab.unlink_copy(id, "media/big.bin");
    }
    let before = lab.usage().0;
    let dry = lab.h.library_compact(Some("demo"), true).unwrap();
    assert_eq!((dry.versions, dry.linked_files, dry.linked_bytes), (3, 2, 2 * BIG as u64));
    assert_ne!(lab.key(&ids[0], "media/big.bin"), lab.key(&ids[1], "media/big.bin"), "미리 보기는 쓰지 않는다");
    assert_eq!(lab.usage().0, before);
    let done = lab.h.library_compact(None, false).unwrap();
    assert_eq!((done.linked_files, done.shared_files), (2, 0));
    assert_eq!(lab.key(&ids[0], "media/big.bin"), lab.key(&ids[2], "media/big.bin"));
    assert_eq!(lab.usage().0, before - 2 * BIG as u64);
    for (id, text) in ids.iter().zip(["a", "bb", "ccc"]) {
        assert_eq!(lab.file(id, "index.html").await, text.as_bytes());
        assert_eq!(lab.file(id, "media/big.bin").await, vec![b'Z'; BIG]);
    }
    // 임시 링크 이름이 남지 않고, 다시 돌리면 이미 나눈 것으로 센다.
    let names: Vec<_> = std::fs::read_dir(lab.dir().join("library").join(&ids[1]).join("media"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names, vec!["big.bin"]);
    let again = lab.h.library_compact(None, false).unwrap();
    assert_eq!((again.linked_files, again.shared_files), (0, 2));
}

/// 되돌리기는 프로세스에 하나만 돈다(`library_restore`의 `RUNNING`). 되돌리기를 부르는 시험끼리는 차례로 돈다
static RESTORE_TESTS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn restore_brings_moved_versions_back_linked_and_leaves_the_source_untouched() {
    let _one = RESTORE_TESTS.lock().await;
    let lab = Lab::new(20, 20 * 1024);
    let ids: Vec<_> = ["a", "bb", "ccc"].iter().map(|t| lab.publish("week", t).unwrap()).collect();
    let overflow = lab.root.join("overflow");
    std::fs::create_dir(&overflow).unwrap();
    for id in &ids[..2] {
        std::fs::rename(lab.dir().join("library").join(id), overflow.join(id)).unwrap();
    }
    std::fs::create_dir(overflow.join("r-9999")).unwrap();
    // 끊긴 되돌리기가 남긴 임시 폴더는 다음 되돌리기가 치운다.
    std::fs::create_dir_all(lab.dir().join("library/.restore-r-0001-old/media")).unwrap();
    std::fs::create_dir(overflow.join("notes")).unwrap();
    let source = overflow.to_str().unwrap();
    let dry = lab.h.library_restore("demo", source, true).unwrap();
    assert_eq!(dry.restored, ids[..2].to_vec());
    assert_eq!((dry.linked_files, dry.copied_bytes), (2, 1 + 2));
    assert!(!lab.dir().join("library").join(&ids[0]).exists(), "미리 보기는 쓰지 않는다");
    crate::library_files::tests::assert_counts_match_a_recount(&lab.h, "되돌리기 앞");
    let done = lab.h.library_restore("demo", source, false).unwrap();
    assert_eq!(done.restored, ids[..2].to_vec());
    crate::library_files::tests::assert_counts_match_a_recount(&lab.h, "되돌리기");
    assert_eq!(done.skipped.len(), 1);
    assert_eq!(done.skipped[0].name, "r-9999");
    assert_eq!((done.linked_files, done.copied_bytes), (2, 1 + 2));
    // 가까운 판과 같은 파일은 하나로 나눈다. 바뀐 파일만 복사한다.
    assert_eq!(lab.key(&ids[0], "media/big.bin"), lab.key(&ids[2], "media/big.bin"));
    assert_eq!(lab.key(&ids[1], "media/big.bin"), lab.key(&ids[2], "media/big.bin"));
    assert_eq!(lab.file(&ids[0], "index.html").await, b"a");
    assert_eq!(lab.file(&ids[1], "index.html").await, b"bb");
    assert!(overflow.join(&ids[0]).join("index.html").is_file(), "원본은 지우지 않는다");
    let again = lab.h.library_restore("demo", source, false).unwrap();
    assert!(again.restored.is_empty());
    assert!(again.skipped.iter().any(|s| s.name == ids[0] && s.reason.contains("이미")));
    // 원장과 크기가 다른 판은 통째로 건너뛴다.
    std::fs::rename(lab.dir().join("library").join(&ids[0]), lab.root.join("gone")).unwrap();
    std::fs::write(overflow.join(&ids[0]).join("index.html"), "changed").unwrap();
    let bad = lab.h.library_restore("demo", source, false).unwrap();
    assert!(bad.restored.is_empty());
    assert!(bad.skipped.iter().any(|s| s.name == ids[0] && s.reason.contains("크기")));
    assert!(!lab.dir().join("library").join(&ids[0]).exists());
    let leftovers: Vec<_> = std::fs::read_dir(lab.dir().join("library"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.starts_with('.'))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn low_space_warns_once_per_drop_and_stop_line_refuses_new_copies() {
    let lab = Lab::new(20, 20 * 1024);
    let gib = 1u64 << 30;
    let alerts = || {
        lab.h
            .db
            .inbox_list(Some("demo"), true)
            .unwrap()
            .into_iter()
            .filter(|i| i.event.starts_with("space-"))
            .map(|i| i.event)
            .collect::<Vec<_>>()
    };
    *lab.h.library_free_override.lock().unwrap() = Some(10 * gib);
    lab.publish("week", "a").unwrap();
    lab.publish("week", "bb").unwrap();
    assert_eq!(alerts(), vec!["space-low"], "경고선 아래는 한 번만 알리고 쓰기는 계속한다");
    *lab.h.library_free_override.lock().unwrap() = Some(4 * gib);
    let refused = lab.publish("week", "ccc").unwrap_err();
    assert!(refused.message.contains("정지선"), "{}", refused.message);
    assert_eq!(lab.h.report_version_names("demo", "week").len(), 2, "정지선 아래에서는 새 판을 만들지 않는다");
    assert_eq!(alerts().len(), 2);
    // 판 보존만 부를 때도 번호를 예약하기 전에 멈춘다.
    let root = lab.dir().join("library/week");
    let files = lab.h.manifest(&lab.dir(), "week");
    let meta = LibraryReportRow { project: "demo".into(), name: "week".into(), ..Default::default() };
    assert!(lab.h.snapshot_report_version("demo", "week", "x", &root, &files, None, &meta).is_err());
    assert!(!lab.h.db.report_reserved("demo", "r-0003").unwrap());
    *lab.h.library_free_override.lock().unwrap() = Some(100 * gib);
    lab.publish("week", "dddd").unwrap();
    assert_eq!(alerts().len(), 2, "회복은 알리지 않는다");
    *lab.h.library_free_override.lock().unwrap() = Some(10 * gib);
    lab.publish("week", "eeeee").unwrap();
    assert_eq!(alerts().len(), 3, "회복 뒤 다시 내려가면 다시 알린다");
}

#[tokio::test]
async fn active_thread_keeps_newest_and_referenced_versions_even_past_the_size_limit() {
    let lab = Lab::new(2, 1);
    let h = &lab.h;
    let dir = lab.dir();
    let source = dir.join("library/t-0001");
    std::fs::create_dir_all(&source).unwrap();
    let mut rec = crate::orch::ThreadRec::starting("demo", "결과", "mac-a", "fake", Role::Worker, ThreadKind::Dir, 1);
    rec.id = "t-0001".into();
    h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
    let files = vec![LibraryFile {
        path: "result.md".into(),
        size: BIG as u64,
        on_agent: false,
        mime: String::new(),
        kind: Default::default(),
    }];
    let mut ids = Vec::new();
    for (i, byte) in b"ABCDEF".iter().copied().enumerate() {
        std::fs::write(source.join("result.md"), vec![byte; BIG]).unwrap();
        let meta = LibraryReportRow {
            project: "demo".into(),
            name: rec.id.clone(),
            updated: 1 + i as u64,
            from_thread: Some(rec.id.clone()),
            ..Default::default()
        };
        ids.push(h.snapshot_report_version("demo", &rec.id, &format!("rev{i}"), &source, &files, None, &meta).unwrap());
    }
    std::fs::write(manifest_path(&dir, &rec.id), serde_json::to_vec(&files).unwrap()).unwrap();
    // 첫 판은 답한 질문 카드가, 둘째 판은 공유 링크가 가리킨다. 셋째 판의 링크는 폐기했다.
    let mut ask: aaa_proto::AskRecord = serde_json::from_value(serde_json::json!({
        "id":"ask-1","kind":"question","subject":"t-0001","title":"질문","asked_ms":1,"done_ms":2,"by":"사용자",
        "summary":"1A","items":[]
    }))
    .unwrap();
    ask.report_id = Some(ids[0].clone());
    h.ask_save("demo", &ask);
    h.library_link("demo", &ids[1], None, "test").unwrap();
    let revoked = h.library_link("demo", &ids[2], None, "test").unwrap();
    h.db.library_link_revoke(&revoked.id).unwrap();
    // 넷째 판은 열린 할 일이 링크한다.
    std::fs::write(dir.join("TASKS.md"), format!("## Backlog\n- [ ] 다시 보기 [결과](library/{}/result.md)\n", ids[3]))
        .unwrap();
    let now = aaa_common::util::now_ms();
    let plan = h.library_prune_preview(None, None, now).unwrap();
    // 최신 2판(ids[5]·ids[4])·답 카드(ids[0])·공유 링크(ids[1])·열린 할 일(ids[3])·최신 사본은 남는다. 보호분이 상한을 넘어도
    // 나머지 과거 판은 「판 수」로 정리한다.
    assert!(plan.protected_size > plan.max_size);
    let mut names: Vec<_> = plan.candidates.iter().map(|c| (c.name.clone(), c.reason.clone())).collect();
    names.sort();
    assert_eq!(names, vec![(ids[2].clone(), "판 수".to_string())]);
    let FrontResponse::LibraryPruned { removed } = h.library_retention_pass_at(now).unwrap() else { panic!() };
    assert_eq!(removed.len(), 1);
    for id in [&ids[0], &ids[1], &ids[3], &ids[4], &ids[5]] {
        assert_eq!(lab.file(id, "result.md").await.len(), BIG);
    }
    assert!(h.report_library("demo", &ids[2], None, false).is_err());
    assert!(
        h.db.inbox_list(Some("demo"), true).unwrap().iter().any(|i| i.event == "protected-overflow"),
        "보호분 초과는 경고한다"
    );
    // 0이면 예전처럼 진행 중 thread의 판을 모두 남긴다.
    let keep_all = Lab::new(0, 1);
    keep_all.publish("week", "a").unwrap();
    assert!(keep_all.h.library_prune_preview(None, None, now).unwrap().candidates.iter().all(|c| c.reason != "판 수"));
}

#[test]
fn repeated_path_in_one_version_never_rewrites_the_inode_shared_with_older_versions() {
    let lab = Lab::new(20, 0);
    let first = lab.publish("week", "a").unwrap();
    let old = lab.dir().join("library").join(&first).join("media/big.bin");
    let before = std::fs::metadata(&old).unwrap().modified().unwrap();
    // 대소문자만 다른 경로처럼 한 판 안에서 같은 이름이 두 번 오면 둘째는 링크가 EEXIST로 실패해 복사로 간다.
    let source = lab.root.join("source");
    let mut files = lab.h.manifest(&lab.dir(), &first);
    let big = files.iter().find(|f| f.path == "media/big.bin").unwrap().clone();
    files.push(big);
    let meta = LibraryReportRow { project: "demo".into(), name: "week".into(), ..Default::default() };
    let next = lab.h.snapshot_report_version("demo", "week", "dup", &source, &files, None, &meta).unwrap();
    assert_eq!(
        std::fs::metadata(&old).unwrap().modified().unwrap(),
        before,
        "앞 판의 파일을 제자리에서 다시 쓰지 않는다"
    );
    assert_ne!(lab.key(&first, "media/big.bin"), lab.key(&next, "media/big.bin"));
    assert_eq!(std::fs::read(&old).unwrap().len(), lab.big);
}

/// 배포 시점처럼 원장에는 살아 있고 폴더만 보관함 밖에 있는 판이 있어도 사용량·미리 보기·정리 회차가 멈추지 않는다.
/// 판 수 상한이 켜져 있으면 되돌리기 전에 상한 밖 판의 원장·목록이 지워지고, 되돌리기는 남은 판만 가져온다.
#[tokio::test]
async fn moved_out_versions_do_not_break_usage_or_retention_and_cap_zero_keeps_them_for_restore() {
    let _one = RESTORE_TESTS.lock().await;
    for cap in [2u64, 0] {
        let lab = Lab::new(cap, 20 * 1024);
        let h = &lab.h;
        let dir = lab.dir();
        let source = dir.join("library/t-0001");
        std::fs::create_dir_all(&source).unwrap();
        let mut rec =
            crate::orch::ThreadRec::starting("demo", "결과", "mac-a", "fake", Role::Worker, ThreadKind::Dir, 1);
        rec.id = "t-0001".into();
        h.db.thread_import("demo", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
        let files = vec![LibraryFile {
            path: "result.md".into(),
            size: 4,
            on_agent: false,
            mime: String::new(),
            kind: Default::default(),
        }];
        let mut ids = Vec::new();
        for (i, byte) in b"ABCDE".iter().copied().enumerate() {
            std::fs::write(source.join("result.md"), vec![byte; 4]).unwrap();
            let meta = LibraryReportRow {
                project: "demo".into(),
                name: rec.id.clone(),
                updated: 1 + i as u64,
                from_thread: Some(rec.id.clone()),
                ..Default::default()
            };
            ids.push(
                h.snapshot_report_version("demo", &rec.id, &format!("rev{i}"), &source, &files, None, &meta).unwrap(),
            );
        }
        std::fs::write(manifest_path(&dir, &rec.id), serde_json::to_vec(&files).unwrap()).unwrap();
        // 최신 판 하나만 남기고 옮긴다(t-2872 overflow와 같은 꼴).
        let overflow = lab.root.join("overflow");
        std::fs::create_dir(&overflow).unwrap();
        for id in &ids[..4] {
            std::fs::rename(dir.join("library").join(id), overflow.join(id)).unwrap();
        }
        let now = aaa_common::util::now_ms();
        h.library_usage().unwrap();
        h.library_prune_preview(None, None, now).unwrap();
        let FrontResponse::LibraryPruned { removed } = h.library_retention_pass_at(now).unwrap() else { panic!() };
        let done = h.library_restore("demo", overflow.to_str().unwrap(), false).unwrap();
        if cap == 2 {
            // 최신 2판(ids[4]·ids[3]) 밖의 옮긴 판은 회차가 지워 되돌리지 않는다.
            assert_eq!(removed.len(), 3, "{removed:?}");
            assert_eq!(done.restored, vec![ids[3].clone()]);
            assert!(!manifest_path(&dir, &ids[0]).exists());
        } else {
            assert!(removed.is_empty(), "{removed:?}");
            assert_eq!(done.restored, ids[..4].to_vec());
        }
        assert!(overflow.join(&ids[0]).join("result.md").is_file(), "원본은 지우지 않는다");
    }
}
