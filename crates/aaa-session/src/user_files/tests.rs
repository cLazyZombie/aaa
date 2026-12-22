use super::*;

struct Lab(PathBuf);

impl Lab {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("aaa-finish-{}", aaa_common::util::new_id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("isolated")).unwrap();
        Self(root)
    }

    fn write_source(&self, rel: &str, text: &str) {
        let path = self.0.join("local").join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn refresh(&self, entry: &Entry) -> Result<()> {
        refresh_entry(&self.0.join("isolated"), &self.0.join("local"), entry)
    }

    fn isolated(&self, rel: &str) -> PathBuf {
        self.0.join("isolated").join(rel)
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn replaces_readonly_skill_and_reviewer_and_removes_previous_copies_if_source_disappears() {
    let lab = Lab::new();
    for (entry, file) in [(FINISH_SKILL, "skills/finish/SKILL.md"), (FINISH_REVIEWER, "agents/finish-reviewer.md")] {
        let path = lab.0.join("isolated").join(file);
        lab.write_source(file, "first");
        lab.refresh(&entry).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "first");
        assert!(path.metadata().unwrap().permissions().readonly());

        // 중단된 준비 사본이 남아도 다음 실행에서 새 원본만 배치한다.
        let pending = lab.isolated(entry.owned).join("pending");
        fs::create_dir(&pending).unwrap();
        fs::write(pending.join("partial"), "unfinished").unwrap();
        lab.write_source(file, "next");
        lab.refresh(&entry).unwrap();
        assert!(!pending.exists());
        assert_eq!(fs::read_to_string(&path).unwrap(), "next");
        assert!(path.metadata().unwrap().permissions().readonly());

        fs::remove_file(lab.0.join("local").join(file)).unwrap();
        assert!(lab.refresh(&entry).is_err());
        assert!(!lab.0.join("isolated").join(entry.rel()).exists());
        assert!(!lab.isolated(entry.owned).exists());
    }
}

#[test]
fn preserves_preexisting_unmanaged_destination() {
    let lab = Lab::new();
    lab.write_source("skills/finish/SKILL.md", "local");
    let skills = lab.0.join("isolated/skills");
    fs::create_dir_all(skills.join("finish")).unwrap();
    let existing = skills.join("finish/SKILL.md");
    fs::write(&existing, "existing").unwrap();
    assert!(lab.refresh(&FINISH_SKILL).unwrap_err().to_string().contains("별도 항목"));
    assert_eq!(fs::read_to_string(&existing).unwrap(), "existing");
}

#[cfg(unix)]
#[test]
fn linked_files_and_destination_directories_do_not_expose_unrelated_data() {
    use std::os::unix::fs::symlink;

    let lab = Lab::new();
    lab.write_source("skills/finish/SKILL.md", "local");
    lab.write_source("unrelated.json", "unrelated");
    let unrelated = lab.0.join("local/unrelated.json");
    let outside = lab.0.join("local/skills");
    symlink(&outside, lab.0.join("isolated/skills")).unwrap();
    assert!(lab.refresh(&FINISH_SKILL).unwrap_err().to_string().contains("일반 폴더"));
    assert_eq!(fs::read_to_string(outside.join("finish/SKILL.md")).unwrap(), "local");

    fs::remove_file(lab.0.join("isolated/skills")).unwrap();
    lab.refresh(&FINISH_SKILL).unwrap();
    symlink(&unrelated, outside.join("finish/private.md")).unwrap();
    assert!(lab.refresh(&FINISH_SKILL).is_err());
    assert!(!lab.0.join("isolated/skills/finish").exists());
    assert!(!lab.0.join("isolated/.aaa-finish-skills/pending").exists());
    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "unrelated");
    assert!(!unrelated.metadata().unwrap().permissions().readonly());
}

const RULE_FILES: [(&Entry, &str); 4] = [
    (&CLAUDE_RULES[0], "CLAUDE.md"),
    (&CLAUDE_RULES[1], "rules/nested/style.md"),
    (&CODEX_RULES[0], "AGENTS.override.md"),
    (&CODEX_RULES[1], "AGENTS.md"),
];

#[test]
fn global_rules_are_refreshed_readonly_and_quietly_absent_without_a_source() {
    let lab = Lab::new();
    for (entry, file) in RULE_FILES {
        let path = lab.isolated(file);
        // 원본 홈이나 파일이 없는 것은 정상이다.
        lab.refresh(entry).unwrap();
        assert!(!path.exists());

        for text in ["first", "next"] {
            lab.write_source(file, text);
            lab.refresh(entry).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), text);
            assert!(path.metadata().unwrap().permissions().readonly());
            assert!(!lab.0.join("local").join(file).metadata().unwrap().permissions().readonly());
        }
    }
    // 항목마다 표지가 따로라 하나를 치워도 나머지 사본은 그대로 갱신된다.
    fs::remove_file(lab.0.join("local/CLAUDE.md")).unwrap();
    lab.write_source("rules/nested/style.md", "last");
    for (entry, _) in RULE_FILES {
        lab.refresh(entry).unwrap();
    }
    assert!(!lab.isolated("CLAUDE.md").exists());
    assert_eq!(fs::read_to_string(lab.isolated("rules/nested/style.md")).unwrap(), "last");
    assert_eq!(fs::read_to_string(lab.isolated("AGENTS.md")).unwrap(), "next");
}

#[test]
fn a_rules_copy_does_not_claim_an_unmanaged_neighbour() {
    let lab = Lab::new();
    lab.write_source("CLAUDE.md", "global");
    lab.write_source("rules/style.md", "global");
    fs::create_dir(lab.isolated("rules")).unwrap();
    fs::write(lab.isolated("rules/own.md"), "own").unwrap();
    lab.refresh(&CLAUDE_RULES[0]).unwrap();
    assert!(lab.refresh(&CLAUDE_RULES[1]).unwrap_err().to_string().contains("별도 항목"));
    assert_eq!(fs::read_to_string(lab.isolated("rules/own.md")).unwrap(), "own");
    assert_eq!(fs::read_to_string(lab.isolated("CLAUDE.md")).unwrap(), "global");
}

#[cfg(unix)]
#[test]
fn linked_rules_are_refused_and_the_previous_copy_is_withdrawn() {
    use std::os::unix::fs::symlink;

    let lab = Lab::new();
    lab.write_source("elsewhere.md", "elsewhere");
    let elsewhere = lab.0.join("local/elsewhere.md");
    // 파일 자체가 링크이거나 rules 안의 파일이 링크인 두 경우
    for (entry, file) in [(&CLAUDE_RULES[0], "CLAUDE.md"), (&CLAUDE_RULES[1], "rules/linked.md")] {
        lab.write_source(file, "plain");
        lab.refresh(entry).unwrap();
        assert!(lab.isolated(file).exists());
        let source = lab.0.join("local").join(file);
        fs::remove_file(&source).unwrap();
        symlink(&elsewhere, &source).unwrap();
        assert!(lab.refresh(entry).is_err());
        assert!(!lab.0.join("isolated").join(entry.rel()).exists());
        assert!(!lab.isolated(entry.owned).exists());
        assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "elsewhere");
    }
}
