use super::*;

#[test]
fn thread_temp_is_used_by_the_agent_and_removed_only_after_complete_resolve() {
    let w = report_shell_world();
    let start = |task| {
        let task = w.task(&format!("{task}.txt"), task);
        let thread = w.start(&["--title", "임시 파일", "--profile", "fake", "--kind", "dir", "--task-file", &task]);
        let id = thread["id"].as_str().unwrap().to_string();
        w.wait_show("임시 프레임을 쓴 뒤 보고 수집", &id, |v| v["report_hash"].is_string());
        let work = Path::new(thread["work_dir"].as_str().unwrap());
        let temp = std::fs::read_to_string(work.join("tmp-path")).unwrap();
        let path = PathBuf::from(temp.trim());
        assert!(path.starts_with(w.lab.root.canonicalize().unwrap()), "{path:?}");
        assert!(!path.starts_with(work));
        assert_eq!(std::fs::read(path.join("frame.ppm")).unwrap(), b"P6\n1 1\n255\nabc");
        (id, path)
    };
    let (complete, complete_tmp) = start("thread-temp");
    let (partial, partial_tmp) = start("thread-temp link");
    assert_ne!(complete_tmp, partial_tmp);
    assert!(complete_tmp.is_dir() && partial_tmp.is_dir());

    w.finish_fixture_followups(&partial);
    assert_eq!(w.h.ok(&["thread", "resolve", &partial])["status"], "resolved");
    assert!(partial_tmp.join("frame.ppm").is_file(), "불완전한 사본에서는 원본을 보존한다");
    assert!(complete_tmp.join("frame.ppm").is_file(), "열린 thread를 같이 지우지 않는다");

    w.finish_fixture_followups(&complete);
    assert_eq!(w.h.ok(&["thread", "resolve", &complete])["status"], "resolved");
    assert!(!complete_tmp.parent().unwrap().exists(), "전용 폴더를 사본 회수 뒤에 정리한다");
    assert!(partial_tmp.join("frame.ppm").is_file());
}
