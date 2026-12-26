//! 기억한 크기로 셈한 값이 늘 처음부터 다시 센 값과 같은지 본다(t-3499).
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use aaa_proto::{FrontResponse, LibraryRef};

use super::*;

/// 목록·용량·재고를 기억한 채 셈하고, 기억을 모두 버린 뒤 다시 센 값과 맞춘다. 용량 답을 돌려준다.
pub(crate) fn assert_counts_match_a_recount(h: &Host, after: &str) -> (u64, u32) {
    let count = || {
        let copies: Vec<_> = h
            .library_inventory()
            .unwrap()
            .into_iter()
            .map(|c| (c.project, c.name, c.size, c.files, c.updated_at_ms, c.protected, c.archived, c.over_cap))
            .collect();
        (h.library_usage().unwrap(), h.library_reports(None, true).unwrap(), copies)
    };
    let remembered = count();
    for (project, _) in h.project_directories() {
        h.library_files.forget(&project);
    }
    let fresh = count();
    assert_eq!(serde_json::to_value(&remembered.0).unwrap(), serde_json::to_value(&fresh.0).unwrap(), "{after}: 용량");
    assert_eq!(serde_json::to_value(&remembered.1).unwrap(), serde_json::to_value(&fresh.1).unwrap(), "{after}: 목록");
    assert_eq!(remembered.2, fresh.2, "{after}: 사본");
    match fresh.0 {
        FrontResponse::LibraryUsage { size, reports, .. } => (size, reports),
        other => panic!("{other:?}"),
    }
}

struct Lab {
    h: Arc<Host>,
    root: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("aaa-lfiles-{}", aaa_common::util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = root.join("projects").to_string_lossy().into();
        cfg.notify.web_push = false;
        let h = Host::open(cfg, root.join("state")).unwrap();
        h.project_create("demo", Default::default(), "test").unwrap();
        // 시험 머신의 실제 여유와 상관없이 기준 위로 둔다.
        *h.library_free_override.lock().unwrap() = Some(1 << 50);
        Self { h, root }
    }

    fn source(&self, text: &str) -> String {
        let source = self.root.join("source");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::write(source.join("index.html"), text).unwrap();
        std::fs::write(source.join("same.bin"), vec![b'Z'; 5_000]).unwrap();
        source.to_str().unwrap().into()
    }

    fn publish(&self, name: &str, text: &str) -> String {
        match self.h.library_publish("demo", name, &self.source(text), false, None, None, "test").unwrap() {
            FrontResponse::LibraryLink(v) => v.report_id.unwrap(),
            other => panic!("{other:?}"),
        }
    }

    fn reads(&self) -> u64 {
        self.h.library_files.reads.load(Ordering::Relaxed)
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

fn at(name: &str) -> LibraryRef {
    LibraryRef { project: "demo".into(), name: name.into() }
}

#[tokio::test]
async fn remembered_counts_match_a_recount_after_every_kind_of_change() {
    let lab = Lab::new();
    let h = &lab.h;
    let check = |after: &str| assert_counts_match_a_recount(h, after);
    let empty = check("빈 프로젝트");
    let first = lab.publish("week", "a");
    let one = check("올리기");
    assert!(one.0 > empty.0 && one.1 > empty.1, "{empty:?} → {one:?}");
    let second = lab.publish("week", "더 긴 둘째 판");
    let other = lab.publish("other", "b");
    check("같은 이름에 다시 올리기");
    h.library_archive(&[at(&first)], true, "test").unwrap();
    check("보관");
    h.library_archive(&[at(&first)], false, "test").unwrap();
    check("보관 풀기");

    // 옛 host가 만든 판처럼 따로 복사한 파일로 만든 뒤 합친다.
    let copied = h.project_dir("demo").unwrap().join("library").join(&second).join("same.bin");
    {
        let _change = h.library_change("demo", [second.as_str()]);
        std::fs::remove_file(&copied).unwrap();
        std::fs::write(&copied, vec![b'Z'; 5_000]).unwrap();
    }
    let split = check("따로 복사한 판");
    assert_eq!(h.library_compact(None, true).unwrap().linked_files, 1);
    assert_eq!(check("합치기 미리 보기"), split);
    h.library_compact(None, false).unwrap();
    assert_eq!(check("합치기").0, split.0 - 5_000);

    h.library_delete(&[at("other")], "test").unwrap();
    let deleted = check("지우기");
    assert!(h.library_reports(None, false).unwrap().iter().all(|r| r.name != "other" && r.name != other));

    let live = lab.root.join("live");
    std::fs::create_dir_all(&live).unwrap();
    std::fs::write(live.join("index.html"), "live").unwrap();
    h.library_publish("demo", "live", live.to_str().unwrap(), true, None, None, "test").unwrap();
    assert_eq!(check("live 등록").0, deleted.0 + 4, "외부 원본은 세지 않고 그때 남긴 판(4바이트)만 센다");
    lab.publish("live", "이제 사본");
    check("live를 사본으로");

    h.project_rename("demo", "moved", false, "test").await.unwrap();
    check("프로젝트 이름 바꾸기");
    h.project_rename("moved", "demo", false, "test").await.unwrap();
    check("이름 되돌리기");

    let later = aaa_common::util::now_ms() + 90 * 86_400_000;
    h.library_prune_at(None, 30, later, "test").unwrap();
    let pruned = check("기한 정리");
    assert!(pruned.0 < deleted.0, "{deleted:?} → {pruned:?}");
}

#[test]
fn only_changed_copies_are_read_again() {
    let lab = Lab::new();
    for i in 0..10 {
        lab.publish(&format!("report-{i}"), "a");
    }
    lab.h.library_usage().unwrap();
    let counted = lab.reads();
    lab.h.library_usage().unwrap();
    lab.h.library_reports(None, true).unwrap();
    assert_eq!(lab.reads(), counted, "바뀐 것이 없으면 사본을 읽지 않는다");
    lab.publish("report-3", "b");
    lab.h.library_usage().unwrap();
    // 최신 이름, 새 판. 올리기 안의 셈까지 포함해도 다른 아홉은 읽지 않는다.
    assert!(lab.reads() - counted <= 4, "{}", lab.reads() - counted);
}

/// 지울 것을 고를 때는 기억을 믿지 않는다: aaa 밖에서 바뀐 파일도 새로 읽은 크기로 판정한다.
#[test]
fn pruning_reads_every_copy_again() {
    let lab = Lab::new();
    let id = lab.publish("week", "a");
    lab.h.library_usage().unwrap();
    std::fs::write(lab.h.project_dir("demo").unwrap().join("library").join(&id).join("index.html"), "aaaaaa").unwrap();
    let later = aaa_common::util::now_ms() + 90 * 86_400_000;
    let plan = lab.h.library_prune_preview(None, Some(30), later).unwrap();
    let usage = lab.h.library_usage().unwrap();
    let FrontResponse::LibraryUsage { size, .. } = usage else { panic!() };
    assert_eq!(plan.size, size, "새로 읽은 값이 기억도 고친다");
    assert_eq!(assert_counts_match_a_recount(&lab.h, "밖에서 바뀜").0, size);
}

#[test]
fn a_copy_changed_while_it_was_read_is_not_remembered() {
    let lab = Lab::new();
    lab.publish("week", "a");
    let dir = lab.h.project_dir("demo").unwrap();
    let files = &lab.h.library_files;
    let names = HashSet::from(["week"]);
    let change = lab.h.library_change("demo", ["week"]);
    let middle = files.read("demo", &dir, &names, false)["week"].clone();
    std::fs::write(dir.join("library/week/index.html"), "다 바꾼 본문").unwrap();
    drop(change);
    let after = files.read("demo", &dir, &names, false)["week"].clone();
    assert_ne!(middle, after);
    let reads = lab.reads();
    assert_eq!(files.read("demo", &dir, &names, false)["week"], after);
    assert_eq!(lab.reads(), reads, "끝난 뒤 읽은 것은 기억한다");
}

/// 고치기 전에는 이 잠금 하나를 async 일꾼이 모두 기다려 상관없는 요청까지 멈췄다.
#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn waiting_for_the_library_lock_leaves_the_async_worker_free() {
    let lab = Lab::new();
    lab.publish("week", "a");
    let h = lab.h.clone();
    let (locked, ready) = tokio::sync::oneshot::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn({
        let h = h.clone();
        move || {
            let _ops = h.library_ops.lock().unwrap();
            locked.send(()).unwrap();
            held.recv().unwrap();
        }
    });
    ready.await.unwrap();
    let archive = tokio::spawn({
        let h = h.clone();
        async move { h.library_task(|h| h.library_archive(&[at("week")], true, "test")).await }
    });
    tokio::task::yield_now().await;
    // 용량과 목록은 잠금이 잡혀 있어도 답한다.
    tokio::spawn({
        let h = h.clone();
        async move {
            h.library_usage_shared().await.unwrap();
            h.library_reports_shared(None, true).await.unwrap();
        }
    })
    .await
    .unwrap();
    assert!(!archive.is_finished());
    release.send(()).unwrap();
    holder.join().unwrap();
    archive.await.unwrap().unwrap();
}

/// 읽지 못한 사본 하나 때문에 목록까지 비지 않는다. 틀린 합계로 정리하지도 않는다.
#[cfg(unix)]
#[test]
fn an_unreadable_copy_keeps_the_list_but_fails_the_count() {
    use std::os::unix::fs::PermissionsExt;
    let lab = Lab::new();
    lab.publish("week", "a");
    lab.publish("other", "b");
    let before = lab.h.library_reports(None, false).unwrap();
    let dir = lab.h.project_dir("demo").unwrap().join("library/week");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    // root는 권한과 상관없이 읽는다.
    let blocked = std::fs::read_dir(&dir).is_err();
    drop(lab.h.library_change("demo", ["week"]));
    let list = lab.h.library_reports(None, false);
    let usage = lab.h.library_usage();
    let plan = lab.h.library_prune_preview(None, Some(1), aaa_common::util::now_ms() + 90 * 86_400_000);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    if blocked {
        assert_eq!(serde_json::to_value(list.unwrap()).unwrap(), serde_json::to_value(&before).unwrap());
        assert!(usage.unwrap_err().message.contains("week"));
        assert!(plan.unwrap_err().message.contains("week"));
    }
    assert_counts_match_a_recount(&lab.h, "다시 읽을 수 있음");
}
