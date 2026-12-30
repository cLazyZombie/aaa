//! brief에 채우는 고정 문구와 명령.

/// brief.md에서 그 글을 쓰는 agent가 채우는 자리(plan §8.78). host는 agent가 작업 폴더를 만들기 전에 brief를 짓는다.
/// 작업 폴더(`<cwd>/.aaa/<project>-<thread>`)의 절대 경로
pub const BRIEF_WORK_DIR: &str = "{{aaa:work_dir}}";

/// 그 머신 aaa 실행 파일. 새 brief는 쓰지 않지만 옛 host가 지은 brief에 들어 있다
pub const BRIEF_EXE: &str = "{{aaa:exe}}";

/// memory=true 자동화의 재독 안내. host가 세션 명세에 넣으며 hook 요청의 환경·경로는 믿지 않는다.
pub const AUTOMATION_REENTRY_ENV: &str = "AAA_AUTOMATION_REENTRY";

/// 임무 inbox의 목록 조회 한 명령. agent가 채우는 경로와 allow-list가 같은 quoting을 쓴다.
pub const BRIEF_INBOX_LIST: &str = "{{aaa:inbox_list}}";

pub const BRIEF_GIT_READS: &str = "{{aaa:git_reads}}";

pub fn work_inbox_list_command(work_dir: &str) -> String {
    let path = format!("{}/inbox", work_dir.replace('\\', "/").trim_end_matches('/'));
    format!("ls -1 -- '{}'", path.replace('\'', "'\\''"))
}

/// 자기 worktree와 읽기 옵션을 고정한다. 가변 ref/path는 옵션 종료 표지 뒤에서만 받는다.
pub fn work_git_read_commands(work_dir: &str) -> Vec<String> {
    let path = work_dir.replace('\\', "/");
    let Some((cwd, leaf)) = path.rsplit_once("/.aaa/") else { return vec![] };
    if cwd.is_empty() || leaf.is_empty() || leaf.contains('/') || cwd.contains('*') {
        return vec![];
    }
    let git = format!(
        "git -C '{}' --no-pager --no-optional-locks -c core.fsmonitor=false -c log.showSignature=false",
        cwd.replace('\'', "'\\''")
    );
    vec![
        format!("{git} log --no-ext-diff --no-textconv --oneline --max-count=100 --end-of-options"),
        format!("{git} show --no-ext-diff --no-textconv --format=fuller --end-of-options"),
        format!("{git} status --short --"),
    ]
}

pub fn valid_rule_revision(s: &str) -> bool {
    s.len() == 26 && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

pub fn valid_rule_key(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// brief 자리를 채운다. 실행 파일 경로에 빈칸이 있으면 큰따옴표로 감싼다.
pub fn fill_brief(brief: &str, work_dir: &str, exe: &str) -> String {
    let exe = if exe.contains(char::is_whitespace) { format!("\"{exe}\"") } else { exe.to_string() };
    brief
        .replace(
            BRIEF_GIT_READS,
            &work_git_read_commands(work_dir).iter().map(|s| format!("- `{s}`")).collect::<Vec<_>>().join("\n"),
        )
        .replace(BRIEF_INBOX_LIST, &work_inbox_list_command(work_dir))
        .replace(BRIEF_WORK_DIR, work_dir)
        .replace(BRIEF_EXE, &exe)
}

/// 저장소 상대 경로 하나 또는 폴더 접두사(`src/`, `src/**`).
pub fn rule_matches_path(pattern: &str, path: &str) -> bool {
    let prefix = pattern.strip_suffix("**").unwrap_or(pattern);
    let path = path.strip_prefix("./").unwrap_or(path);
    if prefix.ends_with('/') { path.starts_with(prefix) } else { prefix == path }
}
