//! backend 설정(TOML). 기획서 §7.1~7.2.
//!
//! - `host.toml`(host 머신), `agent.toml`(모든 agent 머신). 같은 폴더의 `*.local.toml`이 머신별로 덮어쓴다.
//! - 맨 위 `schema = 1`. 모르는 미래 schema는 명시 오류다.
//! - 잘못된 값은 `파일:줄:열`과 이유를 보이고 시작을 거부한다. 모르는 key는 경고한다.
//! - 사용자 파일을 자동으로 다시 쓰지 않는다. 사람이 터미널에서 내린 명령(`aaa profile`·`aaa safety`)만 toml_edit로 그
//!   key만 고친다(주석·차례는 그대로).

pub mod install;
pub mod models;
pub mod paths;
pub mod profile_edit;
pub mod safety;
pub mod work_root;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// 이 판이 쓰는 schema
pub const SCHEMA: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

/// 설정 진단 한 건. 위치를 모르면 줄·열은 0이다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diag {
    pub severity: Severity,
    pub file: PathBuf,
    pub line: usize,
    pub col: usize,
    pub message: String,
}

impl std::fmt::Display for Diag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sev = match self.severity {
            Severity::Error => "오류",
            Severity::Warning => "경고",
        };
        if self.line > 0 {
            write!(f, "{}:{}:{}: {sev}: {}", self.file.display(), self.line, self.col, self.message)
        } else {
            write!(f, "{}: {sev}: {}", self.file.display(), self.message)
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("설정 오류 {}건", .0.iter().filter(|d| d.severity == Severity::Error).count())]
pub struct ConfigErrors(pub Vec<Diag>);

impl ConfigErrors {
    pub fn render(&self) -> String {
        self.0.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("\n")
    }
}

#[derive(Debug, Clone)]
pub struct Loaded<T> {
    pub config: T,
    pub warnings: Vec<Diag>,
    /// 실제로 읽은 파일(없으면 기본값만 쓴 것)
    pub files: Vec<PathBuf>,
}

// ───────────────────────── host.toml ─────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostConfig {
    pub schema: u32,
    pub logs: LogsSection,
    pub host: HostSection,
    pub web: WebSection,
    pub local_agent: LocalAgentSection,
    pub terminal: TerminalSection,
    pub projects: ProjectsSection,
    pub notify: NotifySection,
    pub post: PostSection,
    pub question_guard: QuestionGuardSection,
    pub session: SessionSection,
    /// profile 정의의 정본(참고 herdr-projects config.toml).
    pub profiles: std::collections::BTreeMap<String, Profile>,
    /// `[models.<harness>]` 끈 모델(t-1509). profile model 칸만 막는다([`models`])
    pub models: std::collections::BTreeMap<String, models::ProviderModels>,
    /// `[safety.default]`(모든 프로젝트)·`[safety."<프로젝트>"]`(herdr-projects 0.2.35 `[safety]`, plan §8.163)와 `[safety]` 표
    /// 하나의 값([`safety::ONE_TABLE`] 열쇠, plan §8.288). host는 쓸 때마다 [`safety::read`]로 다시 읽는다. 여기서는 시작 때
    /// 값이 맞는지만 본다.
    #[serde(with = "safety::tables")]
    pub safety: std::collections::BTreeMap<String, safety::SafetyLayer>,
    pub defaults: DefaultsSection,
    pub update: UpdateSection,
    pub backup: BackupSection,
    pub file_backup: FileBackupSection,
}

/// 이미 발행된 카드와 연결되지 않는 완료 답에만 적용한다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct QuestionGuardSection {
    pub enabled: bool,
    pub model: String,
    pub effort: String,
}

impl Default for QuestionGuardSection {
    fn default() -> Self {
        Self { enabled: true, model: "claude-haiku-5-5".into(), effort: "low".into() }
    }
}

/// AAA가 소유한 역할 로그의 회전·보관 정책.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogsSection {
    pub max_file_mib: u32,
    /// 활성 파일을 제외한 사본 수.
    pub keep_files: u32,
    /// 회전 시각부터 센다. 0이면 개수로만 정리한다.
    pub keep_days: u32,
}

impl Default for LogsSection {
    fn default() -> Self {
        Self { max_file_mib: 64, keep_files: 4, keep_days: 60 }
    }
}

/// 첨부 파일 백업. 목적지·공개키는 `[backup]`에서 가져온다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FileBackupSection {
    pub enabled: bool,
    pub daily_utc: String,
    pub keep: u32,
}
impl Default for FileBackupSection {
    fn default() -> Self {
        Self { enabled: false, daily_utc: "19:45".into(), keep: 30 }
    }
}
impl FileBackupSection {
    pub fn effective(&self, shared: &BackupSection) -> BackupSection {
        BackupSection {
            enabled: self.enabled,
            daily_utc: self.daily_utc.clone(),
            keep: self.keep,
            directory: shared.directory.clone(),
            recipient: shared.recipient.clone(),
        }
    }
}

/// host DB 전체의 암호화 백업. 목적지와 공개키를 명시하기 전에는 실행하지 않는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct BackupSection {
    pub enabled: bool,
    pub directory: String,
    pub recipient: String,
    /// UTC HH:MM. 시간대·서머타임과 무관한 하루 한 차례다.
    pub daily_utc: String,
    pub keep: u32,
}

impl Default for BackupSection {
    fn default() -> Self {
        Self { enabled: false, directory: String::new(), recipient: String::new(), daily_utc: "19:45".into(), keep: 7 }
    }
}

impl BackupSection {
    pub fn time(&self) -> Option<(u32, u32)> {
        let bytes = self.daily_utc.as_bytes();
        if bytes.len() != 5
            || bytes[2] != b':'
            || ![bytes[0], bytes[1], bytes[3], bytes[4]].iter().all(u8::is_ascii_digit)
        {
            return None;
        }
        let h = self.daily_utc[..2].parse().ok()?;
        let m = self.daily_utc[3..].parse().ok()?;
        (h < 24 && m < 60).then_some((h, m))
    }
}

/// post 한도(시간 판정은 host 시각, agent outbox 상한은 별도 고정값).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PostSection {
    pub burst: u32,
    pub burst_secs: u64,
    pub hourly: u32,
    pub daily: u32,
    pub pair_hourly: u32,
    pub mute_after: u32,
}
impl Default for PostSection {
    fn default() -> Self {
        Self { burst: 30, burst_secs: 60, hourly: 200, daily: 2000, pair_hourly: 100, mute_after: 20 }
    }
}

/// 실행 파일 바꾸기(`aaa update`, plan §11·§8.180). 그 Mac의 host.toml·agent.toml 어느 쪽에 둬도 되고 둘 다 적으면 둘 다
/// 지킨다(agent만 도는 Mac에는 host.toml이 없다). `aaa update`가 쓸 때 읽는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSection {
    /// 고정한 version(`x.y.z`): 새 실행 파일이 이 version이어야 바꾼다. 비면 고정하지 않는다(major는 고정해야만 바뀐다)
    pub version: String,
    /// 보관하는 옛 실행 파일 수(`aaa update rollback`이 고른다, 1~100)
    pub keep: u32,
}

impl Default for UpdateSection {
    fn default() -> Self {
        UpdateSection { version: String::new(), keep: 3 }
    }
}

/// `x.y.z`(숫자 셋)
pub fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut it = v
        .split('.')
        .map(|p| if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) { p.parse().ok() } else { None });
    let parsed = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(parsed)
}

fn validate_update(u: &UpdateSection, out: &mut Vec<Invalid>) {
    if !u.version.is_empty() && parse_version(&u.version).is_none() {
        out.push(Invalid {
            path: key(&["update", "version"]),
            message: format!("x.y.z(숫자 셋) 형식이어야 한다: {:?}", u.version),
        });
    }
    if !(1..=100).contains(&u.keep) {
        out.push(Invalid { path: key(&["update", "keep"]), message: "1~100이어야 한다".into() });
    }
}

/// 정해지지 않았을 때 쓰는 값(herdr-projects `[defaults]`). host는 쓸 때마다 다시 읽는다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct DefaultsSection {
    /// thread start에 profile이 없고 project.toml `thread_profile`도 없을 때 쓰는 profile(`aaa profile default threads`)
    pub thread_profile: String,
    /// `aaa project open`에 profile이 없고 project.toml `coordinator_profile`도 없을 때 쓰는 profile
    /// (`aaa profile default coordinator`)
    pub coordinator_profile: String,
}

/// 새 pane(새 탭·나누기). 이름과 값은 herdr 0.9.5 `[terminal] new_cwd`를 따른다(plan §8.76).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalSection {
    /// 새 pane을 띄울 폴더: `"follow"`(원래 pane이 지금 있는 폴더, 같은 머신일 때), `"home"`(그 머신 기본 위치),
    /// 또는 절대 경로. 명령에 cwd를 주면 그것이 먼저다. herdr의 `"current"`(서버 프로세스 위치)는 원격 머신과 맞지 않아 받지 않는다.
    pub new_cwd: String,
}

impl Default for TerminalSection {
    fn default() -> Self {
        TerminalSection { new_cwd: "follow".into() }
    }
}

/// 재부팅 뒤 복원(herdr 0.9.5 `[session]`, src/config/model.rs `SessionConfig`). 이름·기본값이 herdr와 같다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionSection {
    /// 재부팅 뒤 Claude·Codex pane과 thread를 저장한 대화로 이어 띄운다. 기본 켬(herdr와 같고, 결정 8-5 「꺼짐」을
    /// 결정 20 D12가 바꿨다). 꺼도 셸 pane은 되살린다.
    pub resume_agents_on_restore: bool,
    /// 이어 띄우기 사이 간격(ms). 0이면 간격 없이.
    pub startup_per_agent_delay_ms: u32,
}

impl Default for SessionSection {
    fn default() -> Self {
        SessionSection { resume_agents_on_restore: true, startup_per_agent_delay_ms: 100 }
    }
}

/// 알림 webhook(§8.7). 봇 token 같은 비밀값이 주소에 들어갈 수 있으니 `host.local.toml`(커밋하지 않는 파일)에 둔다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifySection {
    /// 보낼 주소(비우면 끈다). https만 받는다(시험용 loopback http 예외). 로그·오류에는 주소를 남기지 않는다.
    pub webhook: String,
    /// `json`(기본, 항목 목록과 글) 또는 `telegram`(Bot API sendMessage 본문)
    pub format: String,
    /// format이 telegram일 때 받을 chat
    pub telegram_chat_id: String,
    /// 알림 종류 허용 목록(`item_kinds`가 옛 이름을 바꿔 읽는다). 외부 푸시는 검증된 coordinator 사용자 post만이며,
    /// `post`를 빼면 끈다. 다른 종류를 추가해도 외부 푸시 범위는 넓어지지 않는다. 앱 안 알림의 기존 thread-state 선택은 유지한다
    pub kinds: Vec<String>,
    /// 이 시간(초) 동안 모아 프로젝트마다 한 번에 보낸다(질문이 몰려도 한 통)
    pub debounce_secs: u64,
    /// 웹에서 「알림 켜기」한 기기에 Web Push로도 보낸다(§8.26)
    pub web_push: bool,
    /// Web Push 구독 주소로 받는 push 서비스 호스트(그 이름이거나 그 아래 이름). https만. 시험용 loopback(127.0.0.1 등)은 적었을 때만 http도 받는다
    pub push_hosts: Vec<String>,
    /// VAPID `sub`(push 서비스가 문제 때 연락할 곳). 비우면 프로젝트 저장소 주소(herdr-web-ui와 같다). 공개 주소는 보내지 않는다
    pub push_subject: String,
}

impl NotifySection {
    /// 알릴 inbox 종류. 옛 thread 항목 종류(report·question·delivery·thread)는 `thread-state`로 읽는다: thread 항목을
    /// 묶음 전이 하나로 합쳤다(plan §8.85). 이미 쓴 host.toml이 알림을 잃지 않게 한다.
    pub fn item_kinds(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for k in &self.kinds {
            let k = match k.as_str() {
                "report" | "question" | "delivery" | "thread" => "thread-state",
                other => other,
            };
            if !out.iter().any(|x| x == k) {
                out.push(k.to_string());
            }
        }
        out
    }
}

impl Default for NotifySection {
    fn default() -> Self {
        NotifySection {
            webhook: String::new(),
            format: "json".into(),
            telegram_chat_id: String::new(),
            kinds: ["thread-state", "session", "outage", "health", "routine-approval", "post"]
                .map(String::from)
                .to_vec(),
            debounce_secs: 15,
            web_push: true,
            push_hosts: ["fcm.googleapis.com", "push.apple.com", "push.services.mozilla.com", "notify.windows.com"]
                .map(String::from)
                .to_vec(),
            push_subject: String::new(),
        }
    }
}

impl Default for HostConfig {
    fn default() -> Self {
        HostConfig {
            schema: SCHEMA,
            logs: LogsSection::default(),
            host: HostSection::default(),
            web: WebSection::default(),
            local_agent: LocalAgentSection::default(),
            terminal: TerminalSection::default(),
            projects: ProjectsSection::default(),
            notify: NotifySection::default(),
            post: PostSection::default(),
            question_guard: QuestionGuardSection::default(),
            session: SessionSection::default(),
            profiles: Default::default(),
            models: Default::default(),
            safety: Default::default(),
            defaults: DefaultsSection::default(),
            update: UpdateSection::default(),
            backup: BackupSection::default(),
            file_backup: FileBackupSection::default(),
        }
    }
}

/// TOML에는 null이 없으므로 빈 문자열을 명시적인 꺼짐으로 받는다. key 생략은 기본값이다.
fn retention_limit<'de, D: serde::Deserializer<'de>>(de: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Limit {
        Number(u64),
        Empty(String),
    }
    match Limit::deserialize(de)? {
        Limit::Number(n) => Ok(n),
        Limit::Empty(s) if s.is_empty() => Ok(0),
        _ => Err(serde::de::Error::custom("0 이상의 정수 또는 빈 문자열이어야 한다")),
    }
}

/// 프로젝트 폴더(§7.1)와 thread 정책(§8)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectsSection {
    /// 프로젝트 폴더 root(비우면 `~/.aaa/projects`)
    pub root: String,
    /// thread에 쓸 수 있는 profile 이름(agent.toml이 정의하고 host가 허용한다). `"*"`는 모두. 옛 자리다: `[safety.*]
    /// thread_profiles`가 있으면 그것이 먼저다(`aaa profile allow threads`).
    pub allow_profiles: Vec<String>,
    /// thread 보고와 함께 host로 복사할 library 상한(MB). 넘는 파일은 agent에 남긴다.
    pub library_copy_mb: u64,
    /// host 사본의 최대 보관 일수. 0 또는 빈 문자열이면 기한 정리를 끈다.
    #[serde(deserialize_with = "retention_limit")]
    pub library_max_days: u64,
    /// host 사본의 합계 상한(MiB). 실시간 원본 제외. 0 또는 빈 문자열이면 용량 정리를 끈다.
    #[serde(deserialize_with = "retention_limit")]
    pub library_max_mb: u64,
    /// 진행 중 thread가 남기는 최신 보고 판 수. 답한 질문·살아 있는 공유 링크·완료 첨부·보관함이 가리키는 판은 따로 남긴다.
    /// 0 또는 빈 문자열이면 진행 중 thread의 판을 모두 남긴다(사용자 12-14 q-7645 A: 20판).
    #[serde(deserialize_with = "retention_limit")]
    pub library_thread_versions: u64,
    /// 보관함 볼륨의 여유가 이만큼(MiB) 아래면 inbox에 경고한다. 0 또는 빈 문자열이면 끈다(q-7646 A: 20GiB).
    #[serde(deserialize_with = "retention_limit")]
    pub library_free_warn_mb: u64,
    /// 보관함 볼륨의 여유가 이만큼(MiB) 아래면 새 보고 판·첨부 사본을 쓰지 않는다. 0 또는 빈 문자열이면 끈다(q-7646 A: 5GiB).
    #[serde(deserialize_with = "retention_limit")]
    pub library_free_stop_mb: u64,
    /// brief에 넣을 memory 본문 글자 수 상한(조회용 색인 제외)
    pub brief_memory_chars: usize,
    /// host ticker 주기(초). 사건이 오면 주기를 기다리지 않고 바로 돈다.
    pub tick_secs: u64,
    /// coordinator가 이만큼(초) 입력 대기 상태로 머물러야 inbox 알림(nudge)을 보낸다. herdr-projects `NUDGE_IDLE_SECS`는 60초였고
    /// 턴 끝 뒤 바로 처리되게 3초로 줄였다(사용자 11-08, t-1627)
    pub nudge_idle_secs: u64,
    /// coordinator 입력창이 이만큼(초) 비어 있는 것을 두 번 보아야 nudge를 보낸다. 사람이 치는 글과 섞이지 않게 한다
    /// (herdr-projects `NUDGE_QUIET_SECS` 10초, t-1627에서 2초).
    pub nudge_quiet_secs: u64,
    /// 머신이 이만큼(초) 끊기거나 CI·Git 조회가 계속 실패하면 inbox에 outage 항목을 만든다.
    pub outage_secs: u64,
    /// CI 조건부 조회 간격(최소 30초). 조회는 host 머신 agent가 기본이다.
    pub ci_poll_secs: u64,
    /// Git head 조회 주기(기본 60초, 운영 최소 30초).
    pub git_poll_secs: u64,
    /// 새 저장소를 자동 복제할 머신 이름(또는 ID)과 각 머신의 복제 기준 폴더.
    pub repo_clone_roots: std::collections::BTreeMap<String, String>,
    /// 끝나지 않은 push run을 ci_stuck으로 알릴 분 수.
    pub ci_stuck_mins: u64,
    /// CI 조회 머신. 비우면 host 머신의 agent이며 repo와 임무 머신과 독립이다.
    pub ci_machine: Option<String>,
    /// brief 안내·메시지를 입력한 때부터 harness가 받았다고 알리기(hook이 없으면 Enter 뒤 화면 변화)까지 기다리는 시간
    /// (밀리초). 입력 상자를 그리는 harness는 이 안에서 친 글이 화면에 보이기를 기다린 뒤 Enter한다. 넘으면 전달
    /// 불명(unknown)이고 다시 보내지 않는다.
    pub accept_wait_ms: u64,
    /// interrupt 메시지: Esc 뒤 harness가 멈췄다고 알리기(턴 끝 hook이나 화면의 「Interrupted」)를 기다리는 상한(밀리초).
    /// 넘으면 그대로 보낸다.
    pub stop_wait_ms: u64,
    /// brief를 보낸 뒤 새 보고가 오기 전까지 thread를 작업 중으로 치는 시간(초). 방금 일을 받은 agent는 아직 쉼으로 읽혀서다
    /// (herdr-projects ticker는 안내를 보낸 tick을 작업 중으로 두고 다음 tick(`TICK` 15초)에 센다, plan §8.85). 시험에서 줄인다.
    pub delivered_working_secs: u64,
    /// 작업 의도가 남은 idle thread를 멈춤으로 알릴 시간(초). 0이면 감시·자동 재개를 끈다.
    pub thread_stall_secs: u64,
    /// project.toml `auto_resolve_days`의 하루 길이(초). 시험에서 줄인다.
    pub auto_resolve_day_secs: u64,
    /// inbox에서 끝낸(done) 항목을 지우기까지 날짜
    pub inbox_done_days: u64,
    /// routine 명령을 실행해도 되는 프로젝트(`"*"`는 모두). 프로젝트 폴더는 agent가 고칠 수 있으므로 여기(host.toml)에 둔다.
    /// 옛 자리다: `[safety.*] routine_commands`가 있으면 그것이 먼저다(`aaa safety set`).
    pub routine_commands: Vec<String>,
    /// 자동 시작으로 열린 thread 상한. 생략·0은 무제한이다.
    pub max_auto_threads: u32,
    /// 기획 대화 thread가 이만큼(초) 쉬면 조용히 보류한다(t-1260 결정 20). 다시 말하면 잇는다. 시험에서 줄인다.
    /// 옛 이름 `idea_rest_secs`도 읽는다(t-1959).
    #[serde(alias = "idea_rest_secs")]
    pub chat_rest_secs: u64,
    /// 옛 칸(t-1894 기획 branch 쉼 뒤 올리기): t-2002부터 기획 저장은 바로 main에 올라가 읽기만 하고 쓰지 않는다.
    pub design_push_secs: u64,
    /// 옛 칸(t-1894 기획 branch 「쉼」): t-2002부터 쉼이 없어 읽기만 하고 쓰지 않는다.
    pub design_rest_secs: u64,
    /// 최종 통합 worktree에서 실행할 저장소별 문서 검사 인자. `{base}`는 착지 시작 main, `{head}`는 통합 SHA다.
    /// host 설정을 작업 brief에 전달한다.
    pub design_check: std::collections::BTreeMap<String, Vec<String>>,
}

impl Default for ProjectsSection {
    fn default() -> Self {
        ProjectsSection {
            root: String::new(),
            allow_profiles: vec!["*".into()],
            library_copy_mb: 200,
            library_max_days: 30,
            library_max_mb: 20 * 1024,
            library_thread_versions: 20,
            library_free_warn_mb: 20 * 1024,
            library_free_stop_mb: 5 * 1024,
            brief_memory_chars: 32_000,
            tick_secs: 15,
            nudge_idle_secs: 3,
            nudge_quiet_secs: 2,
            outage_secs: 600,
            ci_poll_secs: 60,
            git_poll_secs: 60,
            repo_clone_roots: Default::default(),
            ci_stuck_mins: 60,
            ci_machine: None,
            accept_wait_ms: 10_000,
            stop_wait_ms: 15_000,
            delivered_working_secs: 15,
            thread_stall_secs: 90,
            auto_resolve_day_secs: 86_400,
            inbox_done_days: 30,
            routine_commands: Vec::new(),
            max_auto_threads: 0,
            chat_rest_secs: 1800,
            design_push_secs: 60,
            design_rest_secs: 14 * 86_400,
            design_check: Default::default(),
        }
    }
}

/// 어느 OS 머신의 절대 경로인가(`/…`, `C:\…`·`C:/…`, `\\server\…`). 새 pane은 다른 OS 머신에 뜰 수 있다.
fn is_absolute_anywhere(p: &str) -> bool {
    let b = p.as_bytes();
    p.starts_with('/')
        || p.starts_with("\\\\")
        || (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostSection {
    /// Agent link(TCP+TLS) listen 주소. 빈 문자열이면 원격 agent를 받지 않는다.
    pub agent_listen: String,
    /// thread 자리 준비 요청의 상한(초). 큰 checkout·LFS를 기다린다.
    pub thread_prepare_timeout_secs: u64,
    /// thread 정리 요청의 상한(초).
    pub thread_cleanup_timeout_secs: u64,
    /// 보고 목록·파일 조각 읽기 요청의 상한(초).
    pub file_request_timeout_secs: u64,
    /// SSH 머신 추가(plan §8.384)가 `ssh -F`로 줄 설정 파일. 비우면 ssh 기본(그 사용자의 ~/.ssh/config)이다.
    pub ssh_config: String,
}

impl Default for HostSection {
    fn default() -> Self {
        HostSection {
            agent_listen: "0.0.0.0:7430".into(),
            thread_prepare_timeout_secs: 600,
            thread_cleanup_timeout_secs: 600,
            file_request_timeout_secs: 120,
            ssh_config: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebSection {
    /// host 웹 listen 주소. loopback만 허용한다(TLS는 tailscale serve가 맡는다). 빈 문자열이면 끈다.
    pub listen: String,
    /// `aaa web publish` 후보 HTTPS 포트(앞에서부터, 이미 쓰는 포트는 건너뛴다)
    pub publish_ports: Vec<u16>,
}

impl Default for WebSection {
    fn default() -> Self {
        WebSection { listen: "127.0.0.1:7431".into(), publish_ports: vec![443, 8443, 7443, 17443] }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalAgentMode {
    /// 개발 모드: host가 로컬 agent backend를 분리된 자식으로 띄운다(결정 3 MVP 허용). doctor가 「개발 모드」로 표시한다.
    Child,
    /// 운영 모드: OS 감독자(LaunchAgent)가 띄운다. host는 띄우지 않는다.
    Launchd,
    /// 운영 모드: Windows SCM이 같은 사용자 계정의 agent를 감독한다.
    WindowsScm,
    /// 로컬 agent를 쓰지 않는다
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalAgentSection {
    pub mode: LocalAgentMode,
    /// 로컬 agent 머신 이름(기본: 이 머신 hostname)
    pub name: String,
}

impl Default for LocalAgentSection {
    fn default() -> Self {
        LocalAgentSection { mode: LocalAgentMode::Child, name: String::new() }
    }
}

// ───────────────────────── agent.toml ─────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentConfig {
    pub schema: u32,
    pub logs: LogsSection,
    pub agent: AgentSection,
    pub reconnect: ReconnectSection,
    pub selfcheck: SelfcheckSection,
    pub health: HealthSection,
    /// 옛 agent 설정 호환용. 새 host는 쓰지 않으며 시작 때 host로 옮기라는 경고를 낸다.
    pub profiles: std::collections::BTreeMap<String, Profile>,
    pub update: UpdateSection,
    /// 머신별 실행 파일·환경만 덮어쓴다. model·effort·args는 host 정본을 따른다.
    pub harnesses: std::collections::BTreeMap<String, HarnessOverride>,
    /// 로컬 agy 로그인과 여러 머신에서 함께 쓰는 구독 별칭.
    pub agy: Option<AgyAccount>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgyAccount {
    pub subscription: String,
    /// 소문자로 접은 로그인 주소의 SHA-256. agent 밖으로 보내지 않는다.
    pub login_sha256: String,
}

impl std::fmt::Debug for AgyAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgyAccount").field("subscription", &self.subscription).finish_non_exhaustive()
    }
}

impl AgyAccount {
    pub fn hash_login(login: &str) -> String {
        use sha2::{Digest as _, Sha256};
        hex::encode(Sha256::digest(login.trim().to_ascii_lowercase().as_bytes()))
    }
}

/// Debug는 env 값을 찍지 않는다([`EnvNames`])
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct HarnessOverride {
    pub command: Vec<String>,
    pub env: std::collections::BTreeMap<String, String>,
}

impl std::fmt::Debug for HarnessOverride {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let HarnessOverride { command, env } = self;
        f.debug_struct("HarnessOverride").field("command", command).field("env", &EnvNames(env)).finish()
    }
}

/// 설정의 env를 Debug로 찍을 때 값 없이 「«env N개: 이름…»」만(키 관리자 K0, plan §8.307)
struct EnvNames<'a>(&'a std::collections::BTreeMap<String, String>);

impl std::fmt::Debug for EnvNames<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = self.0.keys().map(String::as_str).collect();
        write!(f, "«env {}개: {}»", names.len(), names.join(", "))
    }
}

impl Default for AgentConfig {
    fn default() -> Self {
        AgentConfig {
            schema: SCHEMA,
            logs: LogsSection::default(),
            agent: AgentSection::default(),
            reconnect: ReconnectSection::default(),
            selfcheck: SelfcheckSection::default(),
            health: HealthSection::default(),
            profiles: Default::default(),
            update: UpdateSection::default(),
            harnesses: Default::default(),
            agy: None,
        }
    }
}

/// agent harness 실행 방법. model·effort는 harness별 플래그로 바뀐다. Debug는 env 값을 찍지 않는다([`EnvNames`]).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Profile {
    /// claude·codex·agy·shell·custom
    #[serde(rename = "agent", alias = "harness")]
    pub harness: String,
    pub model: String,
    pub effort: String,
    /// 뒤에 붙일 인자(권한·daemon 금지 인자 등). resume에도 그대로 붙는다.
    pub args: Vec<String>,
    /// 더할 환경 변수. resume에도 그대로 쓴다.
    pub env: std::collections::BTreeMap<String, String>,
    /// harness 실행 파일(비우면 harness 이름). custom은 필수이고 앞부분 argv 전체다.
    pub command: Vec<String>,
    pub description: String,
}

impl std::fmt::Debug for Profile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Profile { harness, model, effort, args, env, command, description } = self;
        f.debug_struct("Profile")
            .field("harness", harness)
            .field("model", model)
            .field("effort", effort)
            .field("args", args)
            .field("env", &EnvNames(env))
            .field("command", command)
            .field("description", description)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AgentSection {
    /// 머신 이름(기본: hostname)
    pub name: String,
    /// host 주소 `<이름 또는 주소>:<포트>`. 같은 머신 host면 "local"(UDS). 이름은 OS resolver로 푼다.
    pub host: String,
    /// 새 세션 기본 작업 폴더(기본: HOME)
    pub default_cwd: String,
    /// thread worktree·작업 폴더를 만드는 root(기본: `~/aaa-work`)
    pub work_root: String,
    /// 반드시 연결되어 있어야 하는 작업 볼륨의 mount 지점. macOS /Volumes 아래는 생략해도 검사한다.
    pub work_mount: String,
    /// 웹 파일 보기(터미널의 파일 경로 링크)가 열 수 있는 폴더(§6.5 허용 폴더). 비우면 집·`work_root`·`default_cwd`·
    /// 임시 폴더다. 그 아래도 symlink를 따라간 실제 경로로 본다(plan §8.125)
    pub file_roots: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReconnectSection {
    /// 재연결 backoff 상한(초)
    pub max_backoff_s: u64,
}

impl Default for ReconnectSection {
    fn default() -> Self {
        ReconnectSection { max_backoff_s: 60 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SelfcheckSection {
    /// 시작 때 첫 실행 지연 표본 수(macOS). 0이면 하지 않는다.
    pub first_exec_samples: u32,
    /// 실제로 읽어 볼 키체인 generic password 항목의 service 이름(없으면 잠금 bit만 본다)
    pub keychain_service: String,
    /// 읽기·쓰기를 확인할 외장 볼륨 폴더(선택)
    pub volume_dir: String,
}

impl Default for SelfcheckSection {
    fn default() -> Self {
        SelfcheckSection { first_exec_samples: 5, keychain_service: String::new(), volume_dir: String::new() }
    }
}

/// 머신 건강 보고(§8.10)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HealthSection {
    /// 점검 주기(초)
    pub every_s: u64,
    /// 작업 root가 있는 디스크의 여유가 이보다 적으면 새 세션을 거부한다(GB, 0이면 보지 않는다)
    pub min_free_gb: u64,
    /// toolchain 점검 명령(이름 = argv). 실패하면 새 세션을 거부한다. 출력 첫 줄을 버전으로 보인다.
    pub toolchain: std::collections::BTreeMap<String, Vec<String>>,
}

impl Default for HealthSection {
    fn default() -> Self {
        HealthSection { every_s: 60, min_free_gb: 5, toolchain: Default::default() }
    }
}

// ───────────────────────── 읽기 ─────────────────────────

/// 프로젝트 홈의 설정 파일(plan §8.288): `aaa.toml`이 있으면 그것, 없으면 옛 `project.toml`(없어도 그 자리). 되돌리기(옛 binary는
/// project.toml만 읽는다)를 위해 aaa는 둘 중 어느 것도 스스로 만들거나 지우지 않는다(`project create`는 project.toml을 쓴다).
pub fn project_settings_file(dir: &Path) -> PathBuf {
    let new = dir.join("aaa.toml");
    if new.is_file() { new } else { dir.join("project.toml") }
}

pub fn load_host(dir: &Path) -> Result<Loaded<HostConfig>, ConfigErrors> {
    let mut loaded = load(dir, "host", validate_host)?;
    let texts: Vec<(PathBuf, String)> =
        loaded.files.iter().filter_map(|f| Some((f.clone(), std::fs::read_to_string(f).ok()?))).collect();
    for (profile, p) in &loaded.config.profiles {
        for (name, value) in &p.env {
            if value.is_empty() || !secret_like(name) {
                continue;
            }
            // 값을 마지막으로 정한 파일(local 우선)의 자리. 경고에는 이름만 쓴다
            let parts = ["profiles", profile.as_str(), "env", name.as_str()];
            let (file, (line, col)) = texts
                .iter()
                .rev()
                .find(|(_, t)| defines(t, &parts))
                .and_then(|(f, t)| locate(t, &parts).map(|lc| (f.clone(), lc)))
                .unwrap_or_else(|| (dir.join("host.toml"), (0, 0)));
            loaded.warnings.push(diag(
                Severity::Warning,
                &file,
                line,
                col,
                format!("`profiles.{profile}.env.{name}`에 평문 비밀 값이 있다: 설정 파일·백업에 그대로 남는다. 키 관리자로 옮긴다"),
            ));
        }
    }
    Ok(loaded)
}

/// 그 파일이 key 경로 끝까지 정하는가([`locate`]는 가장 깊이 찾은 key의 자리를 돌려준다)
fn defines(text: &str, path: &[&str]) -> bool {
    let Ok(doc) = toml_edit::Document::parse(text) else { return false };
    let mut item = doc.as_item();
    for key in path {
        match item.get(key) {
            Some(next) => item = next,
            None => return false,
        }
    }
    true
}

/// 이름에 KEY·TOKEN·SECRET·PASSWORD가 든 env(대소문자 무관). 평문 값이면 경고한다(키 관리자 K0, plan §8.307)
pub fn secret_like(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    ["KEY", "TOKEN", "SECRET", "PASSWORD"].iter().any(|w| upper.contains(w))
}

pub fn load_agent(dir: &Path) -> Result<Loaded<AgentConfig>, ConfigErrors> {
    let mut loaded: Loaded<AgentConfig> = load(dir, "agent", validate_agent)?;
    if !loaded.config.profiles.is_empty() {
        loaded.warnings.push(diag(
            Severity::Warning,
            &dir.join("agent.toml"),
            0,
            0,
            "옛 agent.toml [profiles]가 있다: host.toml [profiles]로 옮기라. 새 host는 이 정의를 쓰지 않는다".into(),
        ));
    }
    Ok(loaded)
}

/// 디스크에 쓰기 전 agent.toml 후보와 현재 agent.local.toml을 함께 검사한다.
pub fn check_agent_edit(dir: &Path, base: &str) -> Result<(), ConfigErrors> {
    load_with_base(dir, "agent", validate_agent, Some(base)).map(|_| ())
}

/// 검증 실패 한 건: 문제 key 경로와 이유
pub struct Invalid {
    pub path: Vec<String>,
    pub message: String,
}

fn key(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

fn validate_host(c: &HostConfig) -> Vec<Invalid> {
    let mut out = Vec::new();
    validate_logs(c.logs, &mut out);
    for (machine, root) in &c.projects.repo_clone_roots {
        if machine.trim().is_empty() || root.is_empty() || work_root::validate(root, false).is_err() {
            out.push(Invalid {
                path: key(&["projects", "repo_clone_roots", machine]),
                message: "머신 이름 또는 ID와 그 머신의 절대 경로 또는 ~/…가 필요하다".into(),
            });
        }
    }
    if c.backup.time().is_none() {
        out.push(Invalid {
            path: key(&["backup", "daily_utc"]), message: "UTC HH:MM(00:00~23:59)이어야 한다".into()
        });
    }
    if !(1..=365).contains(&c.backup.keep) {
        out.push(Invalid { path: key(&["backup", "keep"]), message: "1~365개여야 한다".into() });
    }
    if c.file_backup.effective(&c.backup).time().is_none() {
        out.push(Invalid {
            path: key(&["file_backup", "daily_utc"]),
            message: "UTC HH:MM(00:00~23:59)이어야 한다".into(),
        });
    }
    if !(1..=365).contains(&c.file_backup.keep) {
        out.push(Invalid { path: key(&["file_backup", "keep"]), message: "1~365개여야 한다".into() });
    }
    if c.backup.enabled || c.file_backup.enabled {
        if !is_absolute_anywhere(&c.backup.directory) {
            out.push(Invalid {
                path: key(&["backup", "directory"]),
                message: "미리 만든 백업 폴더의 절대 경로가 필요하다".into(),
            });
        }
        if !c.backup.recipient.starts_with("age1") {
            out.push(Invalid {
                path: key(&["backup", "recipient"]),
                message: "age X25519 공개키가 필요하다(개인키는 넣지 않는다)".into(),
            });
        }
    }
    for (name, value) in [
        ("thread_prepare_timeout_secs", c.host.thread_prepare_timeout_secs),
        ("thread_cleanup_timeout_secs", c.host.thread_cleanup_timeout_secs),
        ("file_request_timeout_secs", c.host.file_request_timeout_secs),
    ] {
        if !(1..=86_400).contains(&value) {
            out.push(Invalid { path: key(&["host", name]), message: "1~86400초(하루)여야 한다".into() });
        }
    }
    for (k, v) in [
        ("burst", u64::from(c.post.burst)),
        ("burst_secs", c.post.burst_secs),
        ("hourly", u64::from(c.post.hourly)),
        ("daily", u64::from(c.post.daily)),
        ("pair_hourly", u64::from(c.post.pair_hourly)),
        ("mute_after", u64::from(c.post.mute_after)),
    ] {
        if v == 0 {
            out.push(Invalid { path: key(&["post", k]), message: "1 이상이어야 한다".into() });
        }
    }
    let cwd = &c.terminal.new_cwd;
    if !matches!(cwd.as_str(), "follow" | "home") && !is_absolute_anywhere(cwd) {
        out.push(Invalid {
            path: key(&["terminal", "new_cwd"]),
            message: format!("\"follow\", \"home\" 또는 절대 경로여야 한다: {cwd:?}"),
        });
    }
    if !c.host.agent_listen.is_empty() && c.host.agent_listen.parse::<SocketAddr>().is_err() {
        out.push(Invalid {
            path: key(&["host", "agent_listen"]),
            message: format!("주소:포트 형식이 아니다: {:?}", c.host.agent_listen),
        });
    }
    if !c.web.listen.is_empty() {
        match c.web.listen.parse::<SocketAddr>() {
            Ok(a) if !a.ip().is_loopback() => out.push(Invalid {
                path: key(&["web", "listen"]),
                message: format!("웹은 loopback에서만 연다(외부 공개는 `aaa web publish`): {a}"),
            }),
            Ok(_) => {}
            Err(_) => out.push(Invalid {
                path: key(&["web", "listen"]),
                message: format!("주소:포트 형식이 아니다: {:?}", c.web.listen),
            }),
        }
    }
    if c.web.publish_ports.is_empty() || c.web.publish_ports.contains(&0) {
        out.push(Invalid {
            path: key(&["web", "publish_ports"]), message: "1~65535 포트를 하나 이상 적는다".into()
        });
    }
    for (name, value, unit) in [
        ("library_max_days", c.projects.library_max_days, 86_400_000u64),
        ("library_max_mb", c.projects.library_max_mb, 1024 * 1024u64),
        ("library_free_warn_mb", c.projects.library_free_warn_mb, 1024 * 1024u64),
        ("library_free_stop_mb", c.projects.library_free_stop_mb, 1024 * 1024u64),
    ] {
        if value.checked_mul(unit).is_none() {
            out.push(Invalid {
                path: key(&["projects", name]), message: "바이트·밀리초로 바꾸기에 너무 크다".into()
            });
        }
    }
    if c.projects.tick_secs == 0 {
        out.push(Invalid { path: key(&["projects", "tick_secs"]), message: "1초 이상이어야 한다".into() });
    }
    if c.projects.auto_resolve_day_secs == 0 {
        out.push(Invalid {
            path: key(&["projects", "auto_resolve_day_secs"]), message: "1초 이상이어야 한다".into()
        });
    }
    if c.projects.design_rest_secs == 0 {
        out.push(Invalid {
            path: key(&["projects", "design_rest_secs"]), message: "1초 이상이어야 한다".into()
        });
    }
    if c.projects.chat_rest_secs == 0 {
        out.push(Invalid { path: key(&["projects", "chat_rest_secs"]), message: "1초 이상이어야 한다".into() });
    }
    if c.projects.delivered_working_secs == 0 {
        out.push(Invalid {
            path: key(&["projects", "delivered_working_secs"]), message: "1초 이상이어야 한다".into()
        });
    }
    for (name, v) in [("accept_wait_ms", c.projects.accept_wait_ms), ("stop_wait_ms", c.projects.stop_wait_ms)] {
        if v == 0 {
            out.push(Invalid { path: key(&["projects", name]), message: "1밀리초 이상이어야 한다".into() });
        }
    }
    let n = &c.notify;
    if !n.webhook.is_empty() {
        let loopback =
            ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"].iter().any(|p| n.webhook.starts_with(p));
        if !n.webhook.starts_with("https://") && !loopback {
            out.push(Invalid {
                path: key(&["notify", "webhook"]),
                message: "https 주소여야 한다(http는 이 머신 loopback 시험만)".into(),
            });
        }
    }
    for h in &n.push_hosts {
        if h.is_empty() || h.contains(['/', ':', ' ']) && !h.starts_with('[') {
            out.push(Invalid {
                path: key(&["notify", "push_hosts"]),
                message: format!("호스트 이름만 적는다(scheme·경로·port 없이): {h:?}"),
            });
        }
    }
    if !n.push_subject.is_empty() && !n.push_subject.starts_with("mailto:") && !n.push_subject.starts_with("https://") {
        out.push(Invalid {
            path: key(&["notify", "push_subject"]),
            message: "mailto: 또는 https:// 주소여야 한다".into(),
        });
    }
    match n.format.as_str() {
        "json" => {}
        "telegram" if !n.telegram_chat_id.is_empty() => {}
        "telegram" => out.push(Invalid {
            path: key(&["notify", "telegram_chat_id"]),
            message: "format = \"telegram\"이면 chat ID가 필요하다".into(),
        }),
        other => out.push(Invalid {
            path: key(&["notify", "format"]),
            message: format!("json 또는 telegram이어야 한다: {other:?}"),
        }),
    }
    for (table, l) in &c.safety {
        let mut bad = |k: &str, message: String| {
            let path = if table.is_empty() { key(&["safety", k]) } else { key(&["safety", table, k]) };
            out.push(Invalid { path, message })
        };
        if let Some(v) = l.start_threads.as_deref().filter(|v| !matches!(*v, "propose" | "auto")) {
            bad("start_threads", format!("\"propose\" 또는 \"auto\"여야 한다: {v:?}"));
        }
        if let Some(v) = l.trust_screens.as_deref().filter(|v| !matches!(*v, "coordinator" | "user")) {
            bad("trust_screens", format!("\"coordinator\" 또는 \"user\"여야 한다: {v:?}"));
        }
        for (key, list) in [("thread_profiles", &l.thread_profiles), ("coordinator_profiles", &l.coordinator_profiles)]
        {
            for name in list.iter().flatten() {
                if let Err(e) = profile_edit::validate_name(name) {
                    bad(key, e);
                }
            }
        }
    }
    for (name, d) in
        [("thread_profile", &c.defaults.thread_profile), ("coordinator_profile", &c.defaults.coordinator_profile)]
    {
        if !d.is_empty()
            && let Err(e) = profile_edit::validate_name(d)
        {
            out.push(Invalid { path: key(&["defaults", name]), message: e });
        }
    }
    for (name, profile) in &c.profiles {
        if let Err(message) = profile_edit::validate_profile(name, profile) {
            out.push(Invalid { path: key(&["profiles", name]), message });
        }
    }
    validate_update(&c.update, &mut out);
    out
}

fn validate_agent(c: &AgentConfig) -> Vec<Invalid> {
    let mut out = Vec::new();
    validate_logs(c.logs, &mut out);
    if let Some(account) = &c.agy {
        if let Err(message) = profile_edit::validate_name(&account.subscription) {
            out.push(Invalid { path: key(&["agy", "subscription"]), message });
        }
        if account.login_sha256.len() != 64 || !account.login_sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            out.push(Invalid {
                path: key(&["agy", "login_sha256"]),
                message: "로그인 주소의 SHA-256은 64자리 16진수여야 한다".into(),
            });
        }
        if !c.harnesses.contains_key("agy") {
            out.push(Invalid {
                path: key(&["agy"]), message: "[harnesses.agy]의 공식 실행 경로가 필요하다".into()
            });
        }
    }
    for (name, value, allow_root) in
        [("work_root", &c.agent.work_root, false), ("work_mount", &c.agent.work_mount, true)]
    {
        if let Err(message) = work_root::validate(value, allow_root) {
            out.push(Invalid { path: key(&["agent", name]), message });
        }
    }
    let h = &c.agent.host;
    if !h.is_empty() && h != "local" {
        let ok =
            h.rsplit_once(':').is_some_and(|(name, port)| !name.is_empty() && port.parse::<u16>().is_ok_and(|p| p > 0));
        if !ok {
            out.push(Invalid {
                path: key(&["agent", "host"]),
                message: format!("\"local\" 또는 <이름 또는 주소>:<포트> 형식이어야 한다: {h:?}"),
            });
        }
    }
    if !(1..=3600).contains(&c.reconnect.max_backoff_s) {
        out.push(Invalid { path: key(&["reconnect", "max_backoff_s"]), message: "1~3600초여야 한다".into() });
    }
    if c.selfcheck.first_exec_samples > 200 {
        out.push(Invalid { path: key(&["selfcheck", "first_exec_samples"]), message: "0~200이어야 한다".into() });
    }
    if !(1..=3600).contains(&c.health.every_s) {
        out.push(Invalid { path: key(&["health", "every_s"]), message: "1~3600초여야 한다".into() });
    }
    for (name, argv) in &c.health.toolchain {
        if argv.is_empty() || argv[0].is_empty() {
            out.push(Invalid {
                path: key(&["health", "toolchain", name]), message: "실행할 argv가 비었다".into()
            });
        }
    }
    for (name, h) in &c.harnesses {
        if !matches!(name.as_str(), "claude" | "codex" | "agy" | "shell" | "custom") {
            out.push(Invalid { path: key(&["harnesses", name]), message: "모르는 harness다".into() });
        }
        if name == "agy" {
            if let Err(message) = profile_edit::validate_agy_command(&h.command) {
                out.push(Invalid { path: key(&["harnesses", name, "command"]), message });
            }
            if !h.env.is_empty() {
                out.push(Invalid {
                    path: key(&["harnesses", name, "env"]),
                    message: "agy의 개인 로그인 환경을 덮어쓸 수 없다".into(),
                });
            }
        }
        if h.command.first().is_some_and(|v| v.is_empty()) {
            out.push(Invalid {
                path: key(&["harnesses", name, "command"]), message: "실행 파일이 비었다".into()
            });
        }
    }
    for (name, p) in &c.profiles {
        let leak = name.as_str();
        if let Err(message) = profile_edit::validate_name(name) {
            out.push(Invalid { path: key(&["profiles", leak]), message });
        }
        match p.harness.as_str() {
            "claude" | "codex" | "shell" => {}
            "custom" if !p.command.is_empty() => {}
            "custom" => out.push(Invalid {
                path: key(&["profiles", leak, "command"]),
                message: "custom harness는 command(실행할 argv)가 있어야 한다".into(),
            }),
            other => out.push(Invalid {
                path: key(&["profiles", leak, "harness"]),
                message: format!(
                    "claude·codex·shell·custom 중 하나여야 한다. agy profile은 host에 지정한다: {other:?}"
                ),
            }),
        }
    }
    validate_update(&c.update, &mut out);
    out
}

fn validate_logs(logs: LogsSection, out: &mut Vec<Invalid>) {
    if logs.max_file_mib == 0 {
        out.push(Invalid { path: key(&["logs", "max_file_mib"]), message: "1 MiB 이상이어야 한다".into() });
    }
}

struct Source {
    path: PathBuf,
    text: String,
}

fn load<T>(dir: &Path, stem: &str, validate: fn(&T) -> Vec<Invalid>) -> Result<Loaded<T>, ConfigErrors>
where
    T: DeserializeOwned + Default + Serialize,
{
    load_with_base(dir, stem, validate, None)
}

fn load_with_base<T>(
    dir: &Path,
    stem: &str,
    validate: fn(&T) -> Vec<Invalid>,
    base: Option<&str>,
) -> Result<Loaded<T>, ConfigErrors>
where
    T: DeserializeOwned + Default + Serialize,
{
    let mut sources = Vec::new();
    let mut diags = Vec::new();
    for (name, edited) in [(format!("{stem}.toml"), base), (format!("{stem}.local.toml"), None)] {
        let path = dir.join(name);
        match edited.map_or_else(|| std::fs::read_to_string(&path), |text| Ok(text.to_owned())) {
            Ok(text) => sources.push(Source { path, text }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => diags.push(diag(Severity::Error, &path, 0, 0, format!("읽을 수 없다: {e}"))),
        }
    }

    // 1) 파일마다 따로 schema·형식·모르는 key를 본다(오류 위치를 파일 기준으로 보이기 위해).
    let mut merged = serde_json::to_value(T::default()).expect("기본 설정 직렬화");
    for src in &sources {
        if let Err(d) = check_schema(src) {
            diags.push(d);
            continue;
        }
        let de = match toml_edit::de::Deserializer::parse(&src.text) {
            Ok(de) => de,
            Err(e) => {
                diags.push(toml_error(src, &e.to_string(), e.span()));
                continue;
            }
        };
        let mut unknown = Vec::new();
        let checked: Result<T, toml_edit::de::Error> = serde_ignored::deserialize(de, |p| unknown.push(p.to_string()));
        let typed = checked.and_then(|_| toml_edit::de::from_str::<serde_json::Value>(&src.text));
        match typed {
            Ok(v) => merge(&mut merged, v),
            Err(e) => diags.push(toml_error(src, e.message(), e.span())),
        }
        for key in unknown {
            let parts: Vec<&str> = key.split('.').collect();
            let (line, col) = locate(&src.text, &parts).unwrap_or((0, 0));
            diags.push(diag(Severity::Warning, &src.path, line, col, format!("모르는 key `{key}`는 무시한다")));
        }
    }
    if diags.iter().any(|d| d.severity == Severity::Error) {
        return Err(ConfigErrors(diags));
    }

    // 2) 겹친 결과를 최종 타입으로 바꾸고 값의 의미를 검증한다.
    let config: T = match serde_json::from_value(merged) {
        Ok(c) => c,
        Err(e) => {
            let file = sources.last().map(|s| s.path.clone()).unwrap_or_else(|| dir.join(format!("{stem}.toml")));
            diags.push(diag(Severity::Error, &file, 0, 0, format!("겹친 설정이 잘못됐다: {e}")));
            return Err(ConfigErrors(diags));
        }
    };
    for inv in validate(&config) {
        // 값을 마지막으로 정한 파일(local 우선)에서 위치를 찾는다.
        let parts: Vec<&str> = inv.path.iter().map(String::as_str).collect();
        let found = sources.iter().rev().find_map(|s| locate(&s.text, &parts).map(|lc| (s, lc)));
        let (file, (line, col)) = match found {
            Some((s, lc)) => (s.path.clone(), lc),
            None => (dir.join(format!("{stem}.toml")), (0, 0)),
        };
        diags.push(diag(Severity::Error, &file, line, col, format!("`{}`: {}", inv.path.join("."), inv.message)));
    }
    if diags.iter().any(|d| d.severity == Severity::Error) {
        return Err(ConfigErrors(diags));
    }
    Ok(Loaded { config, warnings: diags, files: sources.into_iter().map(|s| s.path).collect() })
}

fn check_schema(src: &Source) -> Result<(), Diag> {
    let doc = toml_edit::Document::parse(src.text.as_str()).map_err(|e| toml_error(src, e.message(), e.span()))?;
    let item = doc.get("schema");
    let Some(item) = item else {
        return Err(diag(Severity::Error, &src.path, 1, 1, format!("맨 위에 `schema = {SCHEMA}`이 있어야 한다")));
    };
    let (line, col) = item.span().map(|s| line_col(&src.text, s.start)).unwrap_or((1, 1));
    match item.as_integer() {
        Some(v) if v == SCHEMA as i64 => Ok(()),
        Some(v) if v > SCHEMA as i64 => Err(diag(
            Severity::Error,
            &src.path,
            line,
            col,
            format!("schema {v}은 이 aaa({SCHEMA})보다 새롭다. aaa를 갱신한다"),
        )),
        Some(v) => {
            Err(diag(Severity::Error, &src.path, line, col, format!("schema {v}은 지원하지 않는다(지원: {SCHEMA})")))
        }
        None => Err(diag(Severity::Error, &src.path, line, col, "schema는 정수여야 한다".into())),
    }
}

fn toml_error(src: &Source, message: &str, span: Option<std::ops::Range<usize>>) -> Diag {
    let (line, col) = span.map(|s| line_col(&src.text, s.start)).unwrap_or((0, 0));
    diag(Severity::Error, &src.path, line, col, message.trim().to_string())
}

fn diag(severity: Severity, file: &Path, line: usize, col: usize, message: String) -> Diag {
    Diag { severity, file: file.to_path_buf(), line, col, message }
}

/// byte 위치 → 1부터 세는 줄·열(열은 글자 수)
fn line_col(text: &str, pos: usize) -> (usize, usize) {
    let pos = pos.min(text.len());
    let before = &text[..pos];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().map(|l| l.chars().count()).unwrap_or(0) + 1;
    (line, col)
}

/// key 경로(`["web","listen"]`)의 값 위치. 값이 없으면 가장 가까운 상위 table 위치.
fn locate(text: &str, path: &[&str]) -> Option<(usize, usize)> {
    let doc = toml_edit::Document::parse(text).ok()?;
    let mut item = doc.as_item();
    let mut best = None;
    for key in path {
        let Some(next) = item.get(key) else { break };
        if let Some(span) = next.span() {
            best = Some(span.start);
        }
        item = next;
    }
    best.map(|p| line_col(text, p))
}

fn merge(base: &mut serde_json::Value, over: serde_json::Value) {
    match (base, over) {
        (serde_json::Value::Object(b), serde_json::Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(&k) {
                    Some(slot) => merge(slot, v),
                    None => {
                        b.insert(k, v);
                    }
                }
            }
        }
        (slot, v) => *slot = v,
    }
}

/// `aaa config migrate`: 지금은 schema 1뿐이라 바꿀 것이 없다. 이전 schema가 생기면 여기서 백업 뒤 toml_edit로 바꾼다.
pub fn migrate_plan(dir: &Path, stem: &str) -> Result<String, ConfigErrors> {
    let path = dir.join(format!("{stem}.toml"));
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => return Ok(format!("{}: 파일이 없다(기본값 사용)", path.display())),
    };
    let src = Source { path: path.clone(), text };
    check_schema(&src).map_err(|d| ConfigErrors(vec![d]))?;
    Ok(format!("{}: 이미 최신 schema {SCHEMA}이다", path.display()))
}

/// 예시 설정 파일(주석 포함). `aaa config init`이 쓴다.
pub fn example(stem: &str) -> &'static str {
    match stem {
        "host" => include_str!("../examples/host.toml"),
        _ => include_str!("../examples/agent.toml"),
    }
}

#[cfg(test)]
mod tests;
