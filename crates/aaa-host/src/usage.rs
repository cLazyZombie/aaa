//! 구독 사용량(plan 한도). herdr-web-ui `server/usage.ts`(aa624cb)를 옮겼다.
//!
//! host 머신의 CLI가 로그인한 AI 구독의 한도를 그 CLI 자신의 로그인으로 읽는다: 5시간 세션·주·결제 달을 얼마나
//! 썼고 언제 다시 시작하는지. 로그인이 있는 곳과 한도를 말하는 endpoint는 OpenUsage(github.com/robinebers/openusage,
//! MIT, 2d2eabe)를 따른다(참고와 같다).
//!
//! 묻는 구독은 Claude·Codex 둘이다(사용자 요청 10-17, plan §8.49). 참고의 Cursor·Copilot·Grok·Antigravity·OpenCode는
//! 옮기지 않았다(묻지도 보이지도 않는다).
//!
//! 일부러 읽기만 한다: OAuth token을 여기서 refresh하지 않는다. Claude·Codex는 refresh token을 돌려쓰므로
//! CLI가 하지 않은 refresh는 그 CLI를 로그아웃시킨다. 끝난 token은 `expired`로 알리고, CLI가 다음에 돌 때 제 파일을 고친다.
//!
//! client 요청과 ticker가 FRESH_MS에 한 번까지 갱신한다. ticker는 별도 task에서 읽어 판정을 막지 않는다.
//! client가 다시 읽기를 원해도 MIN_REFRESH_MS에 한 번이다. 429로 답한 구독은 그가 말한 때까지 다시 묻지 않는다.
//!
//! 참고와 다른 곳(plan §8.45):
//! - keychain을 로그인(Aqua) 세션 밖에서 못 읽을 때 참고는 launchd 일회 job으로 다시 읽는다. aaa는 하지 않는다:
//!   launchd job을 만드는 일은 사용자 승인이 필요한 시스템 동작이고, aaa host는 로그인 세션의 LaunchAgent로 돈다.
//!   그때는 `locked`로 알린다.
//! - 시험 고리: `AAA_USAGE_HOME`이 있으면 그 폴더를 집으로 보고 keychain·명령(gh)·환경 변수를 쓰지 않는다.
//!   `AAA_USAGE_ORIGIN`(`http://127.0.0.1:<port>`)이 있으면 모든 구독 주소의 scheme·host를 그것으로 바꾼다(가짜 서버).
//!   웹 E2E가 개발자의 실제 로그인·keychain을 건드리지 않게 한다.

pub(crate) mod claude_auth;
mod claude_diagnostic;

use aaa_common::child_process::StdCommandExt as _;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aaa_common::util::{parse_iso, utc_iso};
use aaa_proto::{ProviderUsage, UsageProblem, UsageProviderId, UsageReport, UsageWindow, UsageWindowKind};
use base64::Engine as _;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub const FRESH_MS: u64 = 5 * 60_000;
pub const MIN_REFRESH_MS: u64 = 30_000;

/// `MIN_REFRESH_MS`. `AAA_TEST_USAGE_REFRESH_MS`는 시험에서만 줄인다(웹 E2E 32: 가짜 구독 숫자를 바꾼 뒤 바로 다시 읽는다)
pub(crate) fn min_refresh_ms() -> u64 {
    std::env::var("AAA_TEST_USAGE_REFRESH_MS")
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()
        .and_then(|v| {
            v.parse()
                .inspect_err(|error| {
                    aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                })
                .ok()
        })
        .unwrap_or(MIN_REFRESH_MS)
}
/// 실패나 끝난 로그인 뒤: CLI의 다음 refresh를 곧 알아챌 만큼
pub const RETRY_MS: u64 = 60_000;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
const USER_AGENT: &str = "aaa";
/// 로그인 파일·명령 출력·구독 답의 상한. 넘으면 읽을 수 없는 것으로 본다
pub const MAX_READ_BYTES: usize = 1024 * 1024;

/// 묻는 구독은 Claude·Codex 둘이다(사용자 요청 10-17). 참고는 Cursor·Copilot·Grok·Antigravity·OpenCode도 묻는다.
pub const PROVIDERS: [UsageProviderId; 2] = [UsageProviderId::Claude, UsageProviderId::Codex];

fn pid(id: UsageProviderId) -> &'static str {
    match id {
        UsageProviderId::Claude => "claude",
        UsageProviderId::Codex => "codex",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeychainRead {
    Found(String),
    Missing,
    Locked,
}

type KeychainFn = Arc<dyn Fn(&str, Option<&str>) -> KeychainRead + Send + Sync>;
type RunFn = Arc<dyn Fn(&[&str]) -> Option<String> + Send + Sync>;
type NowFn = Arc<dyn Fn() -> u64 + Send + Sync>;

/// 이 파일 밖에서 닿는 모든 것. 시험은 이것을 바꿔 끼운다.
#[derive(Clone)]
pub struct UsageContext {
    pub home: PathBuf,
    pub env: HashMap<String, String>,
    pub darwin: bool,
    /// 구독 주소의 scheme·host를 바꾼다(시험의 가짜 서버)
    pub origin: Option<String>,
    pub keychain: KeychainFn,
    /// 명령의 다듬은 stdout. 없거나 실패하거나 멈추면 None
    pub run: RunFn,
    pub now: NowFn,
}

impl UsageContext {
    fn env(&self, key: &str) -> Option<&str> {
        self.env.get(key).map(String::as_str).filter(|v| !v.is_empty())
    }

    /// 이 host 머신의 실제 환경. `AAA_USAGE_HOME`이면 시험 고리(모듈 설명).
    pub fn system() -> UsageContext {
        let now: NowFn = Arc::new(aaa_common::util::now_ms);
        let origin = std::env::var("AAA_USAGE_ORIGIN")
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
            .ok()
            .filter(|v| !v.is_empty());
        if let Some(home) = std::env::var_os("AAA_USAGE_HOME").filter(|v| !v.is_empty()) {
            return UsageContext {
                home: PathBuf::from(home),
                env: HashMap::new(),
                darwin: cfg!(target_os = "macos"),
                // 시험 홈만 지정해도 등록 인증을 실제 제공자에게 보내지 않는다.
                origin: Some(origin.unwrap_or_else(|| "http://127.0.0.1:0".into())),
                keychain: Arc::new(|_, _| KeychainRead::Missing),
                run: Arc::new(|_| None),
                now,
            };
        }
        let prompted: Arc<Mutex<HashSet<String>>> = Arc::default();
        UsageContext {
            home: std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default(),
            env: std::env::vars().collect(),
            darwin: cfg!(target_os = "macos"),
            origin,
            keychain: Arc::new(move |service, account| read_keychain(&prompted, service, account)),
            run: Arc::new(run_command),
            now,
        }
    }
}

/// 명령을 돌려 끝나기를 COMMAND_TIMEOUT까지 기다린다. (종료 코드, stdout, 시간 넘김). 넘기면 자기 자식만 끝낸다.
fn spawn_capped(argv: &[&str]) -> Option<(Option<i32>, Option<String>, bool)> {
    let mut child = Command::new(argv[0])
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn_guarded()
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        use std::io::Read as _;
        let mut buf = Vec::new();
        let n = (&mut out)
            .take(MAX_READ_BYTES as u64 + 1)
            .read_to_end(&mut buf)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
            .ok()?;
        (n <= MAX_READ_BYTES).then(|| String::from_utf8_lossy(&buf).to_string())
    });
    let started = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) if started.elapsed() >= COMMAND_TIMEOUT => {
                timed_out = true;
                aaa_common::diagnostic::ignored(child.kill(), "정리 실패가 본 작업의 결과를 덮지 않게 한다");
                break child
                    .wait()
                    .inspect_err(|error| {
                        aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                    })
                    .ok();
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(source_error) => {
                aaa_common::diagnostic::observe(&source_error, "오류 뒤 기존 복구·거부 분기를 따른다");
                break None;
            }
        }
    };
    let output = reader
        .join()
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()
        .flatten();
    Some((status.and_then(|s| s.code()), output, timed_out))
}

/// `security find-generic-password`. 응답 없이 멈춘 읽기(아무도 답하지 않은 접근 창)의 service는 다시 묻지 않는다.
fn read_keychain(prompted: &Mutex<HashSet<String>>, service: &str, account: Option<&str>) -> KeychainRead {
    if prompted.lock().unwrap().contains(service) {
        return KeychainRead::Locked;
    }
    let mut argv = vec!["security", "find-generic-password", "-s", service];
    if let Some(a) = account {
        argv.extend(["-a", a]);
    }
    argv.push("-w");
    let Some((code, output, timed_out)) = spawn_capped(&argv) else {
        return KeychainRead::Missing;
    };
    if timed_out {
        prompted.lock().unwrap().insert(service.to_string());
        return KeychainRead::Locked;
    }
    match (code, output) {
        (Some(0), Some(v)) => KeychainRead::Found(v.trim().to_string()),
        (_, None) => KeychainRead::Missing,
        // 44: errSecItemNotFound. 그 밖(36: 잠긴 keychain 등)은 있는 항목을 읽지 못한 것이다
        (Some(44), _) => KeychainRead::Missing,
        _ => KeychainRead::Locked,
    }
}

fn run_command(argv: &[&str]) -> Option<String> {
    match spawn_capped(argv)? {
        (Some(0), Some(out), false) => Some(out.trim().to_string()),
        _ => None,
    }
}

/// 로그인의 주인: `id`가 계정을 가르고 `label`은 주인이 아는 이름(email, login)
#[derive(Debug, Clone, PartialEq, Eq)]
struct Account {
    id: String,
    label: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct SignIn {
    token: String,
    /// epoch ms. 로그인이 말하지 않으면 None
    expires_at: Option<u64>,
    plan: Option<String>,
    /// Codex가 묻는 ChatGPT workspace
    chatgpt_account: Option<String>,
    account: Option<Account>,
}

/// 찾은 곳의 로그인. `source`는 그 곳(폴더, keychain 항목)의 이름이다. `sign_in`이 None이면 이 세션이 못 읽는 keychain 항목.
#[derive(Debug, Clone)]
struct Found {
    source: String,
    sign_in: Option<SignIn>,
    account: Option<Account>,
}

impl Found {
    fn new(source: impl Into<String>, mut sign_in: SignIn, fallback: Option<Account>) -> Found {
        let account = sign_in.account.take().or(fallback);
        Found { source: source.into(), sign_in: Some(sign_in), account }
    }
}

struct Reading {
    plan: Option<String>,
    windows: Vec<UsageWindow>,
    /// 로그인이 말하지 않았는데 답이 말한 주인
    account: Option<Account>,
}

#[derive(Debug)]
enum ReadError {
    Http { status: u16, retry_after_ms: Option<u64> },
    Other(String),
}

type Json = Map<String, Value>;

fn record(v: Option<&Value>) -> Json {
    match v {
        Some(Value::Object(m)) => m.clone(),
        _ => Json::new(),
    }
}
fn rec(m: &Json, key: &str) -> Json {
    record(m.get(key))
}
fn text(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    }
}
/// 숫자, 또는 proto-JSON int64(글로 온다)
fn number(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64().filter(|f| f.is_finite()),
        Some(Value::String(s)) if !s.trim().is_empty() => s
            .trim()
            .parse::<f64>()
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
            .ok()
            .filter(|f| f.is_finite()),
        _ => None,
    }
}
fn percent(v: f64) -> f64 {
    (v.clamp(0.0, 100.0) * 10.0).round() / 10.0
}
fn parse_json(source: Option<String>) -> Option<Value> {
    serde_json::from_str(&source?)
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()
}
fn json_record(source: Option<String>) -> Json {
    record(parse_json(source).as_ref())
}

/// 파일 글. 없거나 MAX_READ_BYTES를 넘으면 None
fn read_text(path: &Path) -> Option<String> {
    use std::io::Read as _;
    let f = std::fs::File::open(path)
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()?;
    let mut buf = Vec::new();
    f.take(MAX_READ_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()?;
    (buf.len() <= MAX_READ_BYTES).then(|| String::from_utf8_lossy(&buf).to_string())
}

/// `home` 안 이름이 `prefix`(".codex-")로 시작하는 폴더들(이름 순)
fn sibling_dirs(home: &Path, prefix: &str) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(home)
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료 실패 뒤 기존 복구·거부를 따른다"))
    else {
        return vec![];
    };
    let mut v: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| {
            e.file_type()
                .inspect_err(|error| aaa_common::diagnostic::observe(error, "성공 여부만 쓰는 분기의 하위 오류"))
                .is_ok_and(|t| t.is_dir())
                && e.file_name().to_string_lossy().starts_with(prefix)
        })
        .map(|e| e.path())
        .collect();
    v.sort();
    v
}

/// ISO 글이나 epoch 초·ms → ISO 8601
fn iso_time(v: Option<&Value>) -> Option<String> {
    if let Some(n) = number(v)
        && n > 0.0
    {
        let ms = if n < 1e12 { n * 1000.0 } else { n };
        return Some(utc_iso(ms as u64));
    }
    parse_iso(&text(v)?).map(utc_iso)
}

fn jwt_claims(token: &str) -> Json {
    let Some(payload) = token.split('.').nth(1) else { return Json::new() };
    let raw = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload.trim_end_matches('='));
    raw.inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()
        .and_then(|b| {
            serde_json::from_slice::<Value>(&b)
                .inspect_err(|error| {
                    aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다")
                })
                .ok()
        })
        .map(|v| record(Some(&v)))
        .unwrap_or_default()
}
fn jwt_expiry(token: &str) -> Option<u64> {
    number(jwt_claims(token).get("exp")).map(|s| (s * 1000.0) as u64)
}

/// 한도가 세는 기간: 길이(초)로 정한다
fn kind_of(seconds: Option<f64>, fallback: UsageWindowKind) -> UsageWindowKind {
    match seconds {
        Some(s) if s > 0.0 => {
            if s <= 6.0 * 3600.0 {
                UsageWindowKind::Session
            } else if s <= 36.0 * 3600.0 {
                UsageWindowKind::Day
            } else if s <= 8.0 * 86400.0 {
                UsageWindowKind::Week
            } else {
                UsageWindowKind::Month
            }
        }
        _ => fallback,
    }
}

const FIVE_HOURS: f64 = 5.0 * 3600.0;
const SEVEN_DAYS: f64 = 7.0 * 86400.0;

/// `seconds` 길이의 창이 `resets_at`에 다시 시작하면 언제 시작했나
fn start_of(resets_at: &Option<String>, seconds: Option<f64>) -> Option<String> {
    let r = parse_iso(resets_at.as_deref()?)?;
    let s = seconds.filter(|s| *s > 0.0)?;
    r.checked_sub((s * 1000.0) as u64).map(utc_iso)
}

fn retry_after(header: Option<&str>, now: u64) -> Option<u64> {
    let h = header?.trim();
    if let Ok(secs) = h.parse::<f64>() {
        return Some((secs.max(0.0) * 1000.0) as u64);
    }
    let at = httpdate::parse_http_date(h)
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()?;
    let at = at
        .duration_since(std::time::UNIX_EPOCH)
        .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()?
        .as_millis() as u64;
    Some(at.saturating_sub(now))
}

/// 주소의 scheme·host를 시험 고리 origin으로 바꾼다
fn target(ctx: &UsageContext, url: &str) -> String {
    match (&ctx.origin, url.strip_prefix("https://")) {
        (Some(origin), Some(rest)) => {
            let path = rest.find('/').map(|i| &rest[i..]).unwrap_or("/");
            format!("{}{path}", origin.trim_end_matches('/'))
        }
        _ => url.to_string(),
    }
}

async fn request_json(
    ctx: &UsageContext,
    method: &str,
    url: &str,
    headers: &[(&str, String)],
    body: &[u8],
) -> Result<Json, ReadError> {
    let host = url.trim_start_matches("https://").split('/').next().unwrap_or("").to_string();
    let answer = tokio::time::timeout(
        REQUEST_TIMEOUT,
        crate::http::request(method, &target(ctx, url), headers, body, MAX_READ_BYTES),
    )
    .await
    .map_err(|_| ReadError::Other(format!("{host}: {}초 안에 답이 없다", REQUEST_TIMEOUT.as_secs())))?
    .map_err(|e| ReadError::Other(format!("{host}: {e}")))?;
    if !(200..300).contains(&answer.status) {
        return Err(ReadError::Http {
            status: answer.status,
            retry_after_ms: retry_after(answer.header("retry-after"), (ctx.now)()),
        });
    }
    let v: Value = serde_json::from_slice(&answer.body)
        .map_err(|e| ReadError::Other(aaa_common::diagnostic::context(e, format!("{host}: JSON이 아니다"))))?;
    Ok(record(Some(&v)))
}

/// keychain 항목에서 로그인을 처음 내는 것. 있는데 못 읽으면 Err(())(locked).
async fn from_keychain(
    ctx: &UsageContext,
    service: &str,
    accounts: &[Option<String>],
    parse: fn(&str) -> Option<SignIn>,
) -> Result<Option<SignIn>, ()> {
    if !ctx.darwin {
        return Ok(None);
    }
    for account in accounts {
        let (kc, svc, acct) = (ctx.keychain.clone(), service.to_string(), account.clone());
        let found =
            tokio::task::spawn_blocking(move || kc(&svc, acct.as_deref())).await.unwrap_or(KeychainRead::Missing);
        match found {
            KeychainRead::Locked => return Err(()),
            KeychainRead::Found(v) => {
                if let Some(s) = parse(&v) {
                    return Ok(Some(s));
                }
            }
            KeychainRead::Missing => {}
        }
    }
    Ok(None)
}

fn keychain_found(result: Result<Option<SignIn>, ()>, source: &str, account: Option<Account>) -> Vec<Found> {
    match result {
        Ok(None) => vec![],
        Err(()) => vec![Found { source: source.into(), sign_in: None, account }],
        Ok(Some(s)) => vec![Found::new(source, s, account)],
    }
}

/// 같은 로그인의 keychain 항목과 로그인 파일. CLI가 keychain에 못 쓰면(데스크톱 세션 밖) 파일만 고친다:
/// 늦은 것이 이긴다. 끝나는 때를 말하지 않는 항목은 더 오래됐다고 알 수 없으니 그대로 둔다.
fn keychain_or_file(
    keychain: Result<Option<SignIn>, ()>,
    file: Option<SignIn>,
    source: &str,
    account: Option<Account>,
) -> Vec<Found> {
    let item = keychain
        .as_ref()
        .inspect_err(|error| aaa_common::diagnostic::observe(*error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
        .ok()
        .and_then(|o| o.clone());
    let file_is_later = matches!((&file, &item), (Some(f), Some(i)) if matches!((f.expires_at, i.expires_at), (Some(a), Some(b)) if a > b));
    if let Some(i) = item
        && !file_is_later
    {
        return vec![Found::new(source, i, account)];
    }
    match file {
        Some(f) => vec![Found::new(source, f, account)],
        None => keychain_found(keychain, source, account),
    }
}

// ---- Claude Code: macOS keychain `Claude Code-credentials`, 아니면 ~/.claude/.credentials.json ----

/// Claude Code 설정 파일이 말하는 로그인 계정: .claude.json의 `oauthAccount`
fn claude_account(path: &Path) -> Option<Account> {
    let oauth = rec(&json_record(read_text(path)), "oauthAccount");
    let id = text(oauth.get("accountUuid"))?;
    Some(Account { id, label: text(oauth.get("emailAddress")) })
}

struct ClaudeHome {
    source: String,
    service: String,
    dir: PathBuf,
    config: PathBuf,
}

/// Claude Code가 로그인마다 두는 곳: 기본, 그리고 가리킨 설정 폴더마다(CLAUDE_CONFIG_DIR, 둘째 계정에 흔한 ~/.claude-*).
/// 그런 폴더는 keychain 항목 이름을 폴더 hash로 짓고 .claude.json을 그 안에 둔다.
fn claude_homes(ctx: &UsageContext) -> Vec<ClaudeHome> {
    let mut homes = vec![ClaudeHome {
        source: "default".into(),
        service: "Claude Code-credentials".into(),
        dir: ctx.home.join(".claude"),
        config: ctx.home.join(".claude.json"),
    }];
    let mut dirs: Vec<PathBuf> = ctx.env("CLAUDE_CONFIG_DIR").map(PathBuf::from).into_iter().collect();
    dirs.extend(sibling_dirs(&ctx.home, ".claude-"));
    let mut seen = HashSet::new();
    for dir in dirs {
        let s = dir.to_string_lossy().to_string();
        if !seen.insert(s.clone()) {
            continue;
        }
        let hash = hex::encode(Sha256::digest(s.as_bytes()));
        homes.push(ClaudeHome {
            source: s,
            service: format!("Claude Code-credentials-{}", &hash[..8]),
            config: dir.join(".claude.json"),
            dir,
        });
    }
    homes
}

fn claude_sign_in(source: &str) -> Option<SignIn> {
    let oauth = rec(&json_record(Some(source.to_string())), "claudeAiOauth");
    let token = text(oauth.get("accessToken"))?;
    Some(SignIn {
        token,
        expires_at: number(oauth.get("expiresAt")).map(|n| n as u64),
        plan: text(oauth.get("subscriptionType")),
        ..Default::default()
    })
}

/// `seconds`: 창의 길이. Claude는 열쇠 이름에 담는다(`five_hour`, `seven_day`)
fn claude_window(v: Option<&Value>, kind: UsageWindowKind, scope: Option<&str>, seconds: f64) -> Option<UsageWindow> {
    let w = record(v);
    let used = number(w.get("utilization"))?;
    let resets_at = iso_time(w.get("resets_at"));
    Some(UsageWindow {
        observed_at: None,
        problem: None,
        kind,
        scope: scope.map(String::from),
        used_percent: percent(used),
        starts_at: start_of(&resets_at, Some(seconds)),
        resets_at,
    })
}

async fn claude_sign_ins(ctx: &UsageContext) -> Vec<Found> {
    let user = ctx.env("USER").map(String::from);
    let accounts: Vec<Option<String>> = match user {
        Some(u) => vec![Some(u), None],
        None => vec![None],
    };
    let mut out = vec![];
    for home in claude_homes(ctx) {
        let account = claude_account(&home.config);
        let keychain = from_keychain(ctx, &home.service, &accounts, claude_sign_in).await;
        let file = read_text(&home.dir.join(".credentials.json")).and_then(|s| claude_sign_in(&s));
        out.extend(keychain_or_file(keychain, file, &home.source, account));
    }
    out
}

async fn claude_read(ctx: &UsageContext, s: &SignIn) -> Result<Option<Reading>, ReadError> {
    let body = request_json(
        ctx,
        "GET",
        "https://api.anthropic.com/api/oauth/usage",
        &[
            ("Authorization", format!("Bearer {}", s.token)),
            ("Accept", "application/json".into()),
            ("anthropic-beta", "oauth-2025-04-20".into()),
            ("User-Agent", USER_AGENT.into()),
        ],
        b"",
    )
    .await?;
    let mut windows: Vec<UsageWindow> = [
        claude_window(body.get("five_hour"), UsageWindowKind::Session, None, FIVE_HOURS),
        claude_window(body.get("seven_day"), UsageWindowKind::Week, None, SEVEN_DAYS),
        claude_window(body.get("seven_day_opus"), UsageWindowKind::Week, Some("Opus"), SEVEN_DAYS),
        claude_window(body.get("seven_day_sonnet"), UsageWindowKind::Week, Some("Sonnet"), SEVEN_DAYS),
    ]
    .into_iter()
    .flatten()
    .collect();
    // 제 주간 한도가 있는 모델(Fable)은 `limits`에만 있다. 평평한 필드가 이긴다
    for limit in body.get("limits").and_then(Value::as_array).into_iter().flatten() {
        let limit = record(Some(limit));
        let model = text(rec(&rec(&limit, "scope"), "model").get("display_name"));
        let used = number(limit.get("percent"));
        let (Some(model), Some(used)) = (model, used) else { continue };
        if limit.get("kind").and_then(Value::as_str) != Some("weekly_scoped")
            || windows.iter().any(|w| w.scope.as_deref() == Some(&model))
        {
            continue;
        }
        windows.push(UsageWindow {
            observed_at: None,
            problem: None,
            kind: UsageWindowKind::Week,
            scope: Some(model),
            used_percent: percent(used),
            resets_at: iso_time(limit.get("resets_at")),
            starts_at: None,
        });
    }
    Ok(Some(Reading { plan: None, windows, account: None }))
}

// ---- Codex: CODEX_HOME, ~/.config/codex, ~/.codex의 auth.json. keychain `Codex Auth` ----

fn codex_sign_in(source: &str) -> Option<SignIn> {
    let tokens = rec(&json_record(Some(source.to_string())), "tokens");
    let token = text(tokens.get("access_token"))?;
    let claims = jwt_claims(&token);
    let auth = rec(&claims, "https://api.openai.com/auth");
    let workspace = text(tokens.get("account_id")).or_else(|| text(auth.get("chatgpt_account_id")));
    let email = text(rec(&claims, "https://api.openai.com/profile").get("email"))
        .or_else(|| text(jwt_claims(&text(tokens.get("id_token")).unwrap_or_default()).get("email")));
    // 한도는 workspace 안 사람마다다: 같은 email도 팀 workspace면 다른 plan이다
    let user = text(auth.get("chatgpt_user_id")).or_else(|| text(auth.get("user_id")));
    let id = text(auth.get("chatgpt_account_user_id")).or_else(|| {
        if user.is_some() || workspace.is_some() {
            Some([user.clone(), workspace.clone()].into_iter().flatten().collect::<Vec<_>>().join("__"))
        } else {
            email.clone()
        }
    });
    Some(SignIn {
        expires_at: jwt_expiry(&token),
        plan: text(auth.get("chatgpt_plan_type")),
        chatgpt_account: workspace,
        account: id.map(|id| Account { id, label: email }),
        token,
    })
}

pub(crate) fn review_codex_auth(source: &str) -> anyhow::Result<aaa_proto::ReviewAuth> {
    let auth = codex_sign_in(source).ok_or_else(|| anyhow::anyhow!("Codex 검수의 ChatGPT 인증을 확인한다"))?;
    let account_id = auth.chatgpt_account.ok_or_else(|| anyhow::anyhow!("Codex 검수의 ChatGPT 계정 ID가 없다"))?;
    anyhow::ensure!(auth.expires_at.is_none_or(|ms| ms > aaa_common::util::now_ms()), "Codex 검수 인증이 만료됐다");
    // refresh token·ID token은 thread 머신의 일회 실행기에 전달할 필요가 없다.
    Ok(aaa_proto::ReviewAuth::Codex {
        access_token: aaa_proto::SecretText(auth.token),
        account_id: aaa_proto::SecretText(account_id),
        plan: auth.plan,
    })
}

fn codex_window(v: Option<&Value>, now: u64) -> Option<UsageWindow> {
    let w = record(v);
    let used = number(w.get("used_percent"))?;
    let after = number(w.get("reset_after_seconds"));
    let seconds = number(w.get("limit_window_seconds"));
    let resets_at = iso_time(w.get("reset_at")).or_else(|| after.map(|a| utc_iso(now + (a * 1000.0) as u64)));
    Some(UsageWindow {
        observed_at: None,
        problem: None,
        kind: kind_of(seconds, UsageWindowKind::Session),
        scope: None,
        used_percent: percent(used),
        starts_at: start_of(&resets_at, seconds),
        resets_at,
    })
}

async fn codex_sign_ins(ctx: &UsageContext) -> Vec<Found> {
    // CODEX_HOME은 Codex를 다른 곳으로 보낸다. ~/.codex-*는 둘째 계정이 흔히 사는 곳이다
    let mut homes: Vec<PathBuf> = ctx.env("CODEX_HOME").map(PathBuf::from).into_iter().collect();
    homes.extend([ctx.home.join(".config").join("codex"), ctx.home.join(".codex")]);
    homes.extend(sibling_dirs(&ctx.home, ".codex-"));
    let mut seen = HashSet::new();
    let mut found = vec![];
    for home in homes {
        if !seen.insert(home.clone()) {
            continue;
        }
        if let Some(s) = read_text(&home.join("auth.json")).and_then(|t| codex_sign_in(&t)) {
            found.push(Found::new(home.to_string_lossy(), s, None));
        }
    }
    if !found.is_empty() {
        return found;
    }
    keychain_found(from_keychain(ctx, "Codex Auth", &[None], codex_sign_in).await, "keychain", None)
}

async fn codex_read(ctx: &UsageContext, s: &SignIn) -> Result<Option<Reading>, ReadError> {
    let mut headers = vec![
        ("Authorization", format!("Bearer {}", s.token)),
        ("Accept", "application/json".into()),
        ("User-Agent", USER_AGENT.into()),
    ];
    if let Some(a) = &s.chatgpt_account {
        headers.push(("chatgpt-account-id", a.clone()));
    }
    let body = request_json(ctx, "GET", "https://chatgpt.com/backend-api/wham/usage", &headers, b"").await?;
    let limits = rec(&body, "rate_limit");
    let now = (ctx.now)();
    let windows = [codex_window(limits.get("primary_window"), now), codex_window(limits.get("secondary_window"), now)]
        .into_iter()
        .flatten()
        .collect();
    Ok(Some(Reading { plan: text(body.get("plan_type")), windows, account: None }))
}

async fn sign_ins(id: UsageProviderId, ctx: &UsageContext) -> Vec<Found> {
    match id {
        UsageProviderId::Claude => claude_sign_ins(ctx).await,
        UsageProviderId::Codex => codex_sign_ins(ctx).await,
    }
}

async fn provider_read(id: UsageProviderId, ctx: &UsageContext, s: &SignIn) -> Result<Option<Reading>, ReadError> {
    match id {
        UsageProviderId::Claude => claude_read(ctx, s).await,
        UsageProviderId::Codex => codex_read(ctx, s).await,
    }
}

/// 로그인 하나의 마지막 읽기
#[derive(Clone)]
struct Entry {
    /// None: 이 plan 없이 로그인했다
    usage: Option<ProviderUsage>,
    next_at: u64,
}

/// 구독의 로그인을 마지막으로 찾은 때와 그때 찾은 곳들
struct Search {
    read_at: u64,
    next_at: u64,
    sources: Vec<String>,
}

#[derive(Default)]
struct State {
    searches: HashMap<UsageProviderId, Search>,
    /// 구독과 찾은 곳으로
    entries: HashMap<String, Entry>,
    /// 429 뒤 계정마다 다시 물어도 되는 때(다음에 어디서 찾든)
    backoffs: HashMap<String, u64>,
}

enum Backoff {
    Keep,
    Remove(String),
    Set(String, u64),
}

/// 새로 읽은 곳마다 (곳, 기록, 429 기록 바꿈)과 다음에 찾을 때
type Fresh = (Vec<(String, Entry, Backoff)>, u64);

struct ProviderPass {
    id: UsageProviderId,
    /// None이면 저장된 것을 그대로 쓴다
    fresh: Option<Fresh>,
    cached_sources: Vec<String>,
}

pub struct UsageService {
    ctx: UsageContext,
    /// 한 번에 한 바퀴. 동시에 물은 client는 앞 바퀴가 끝난 뒤 그 결과(아직 새 것)를 받는다
    state: tokio::sync::Mutex<State>,
    /// 갱신 중에도 ticker는 마지막 완료된 보고를 즉시 읽는다.
    snapshot: Mutex<UsageReport>,
}

fn hash12(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))[..12].to_string()
}

impl UsageService {
    pub fn new(ctx: UsageContext) -> UsageService {
        UsageService { ctx, state: Default::default(), snapshot: Default::default() }
    }

    /// 등록 계정 금고의 인증만 쓴다. 로컬 로그인 탐색이나 token 갱신은 하지 않는다.
    pub(crate) async fn claude_account_quota(
        &self,
        generation: String,
        token: &str,
        now: u64,
    ) -> (aaa_proto::QuotaSnapshot, Option<u16>) {
        use aaa_proto::{QuotaProblem, QuotaSnapshot, QuotaSource, QuotaWindow};
        let mut snapshot = QuotaSnapshot {
            input_missing: None,
            generation,
            source: QuotaSource::ClaudeOauth,
            sampled_at_ms: now,
            windows: vec![],
            problem: None,
            retry_at_ms: None,
        };
        let body = request_json(
            &self.ctx,
            "GET",
            "https://api.anthropic.com/api/oauth/usage",
            &[
                ("Authorization", format!("Bearer {token}")),
                ("Accept", "application/json".into()),
                ("anthropic-beta", "oauth-2025-04-20".into()),
                ("User-Agent", USER_AGENT.into()),
            ],
            b"",
        )
        .await;
        let http_status = match &body {
            Err(ReadError::Http { status, .. }) => Some(*status),
            _ => None,
        };
        match body {
            Ok(body) => {
                claude_diagnostic::record(&body);
                snapshot.input_missing = Some(Vec::new());
                for (key, duration) in [("five_hour", 300), ("seven_day", 10080)] {
                    let value = body.get(key);
                    let Some(used) = value.and_then(|v| v.get("utilization")).and_then(Value::as_f64) else {
                        snapshot.input_missing.as_mut().unwrap().push(duration);
                        continue;
                    };
                    let value = value.unwrap();
                    let window = QuotaWindow {
                        limit_id: "claude".into(),
                        window_id: key.into(),
                        scope: None,
                        duration_mins: Some(duration),
                        used_percent: used,
                        observed_at_ms: now,
                        resets_at_ms: value.get("resets_at").and_then(Value::as_str).and_then(parse_iso),
                    };
                    if aaa_common::quota::valid(&window) {
                        snapshot.windows.push(window);
                    }
                }
                if snapshot.windows.is_empty() {
                    snapshot.problem = Some(QuotaProblem::Unknown);
                }
            }
            Err(error) => {
                // setup-token은 실행 권한만 있을 수 있다. 조회 거부를 계정 인증 고장으로 취급하지 않는다.
                snapshot.problem = Some(match &error {
                    ReadError::Http { status: 401 | 403, .. } => QuotaProblem::Unsupported,
                    _ => QuotaProblem::Failed,
                });
                if let ReadError::Http { status: 429, retry_after_ms } = &error {
                    // 조회 endpoint의 429는 모델 사용 한도가 아니다. 재조회만 미룬다.
                    snapshot.retry_at_ms = Some(now.saturating_add(RETRY_MS.max(retry_after_ms.unwrap_or(RETRY_MS))));
                }
                let reason = match http_status {
                    Some(401) => "authentication_failed",
                    Some(403) => "access_denied",
                    Some(429) => "query_rate_limited",
                    Some(_) => "http_failed",
                    None => "request_failed",
                };
                tracing::warn!(source = "claude_oauth", http_status, reason, ?error, "등록 계정 사용량 조회 실패");
            }
        }
        (snapshot, http_status)
    }

    /// 마지막으로 읽기를 끝낸 숫자만 쓴다. 외부 서비스의 응답을 기다리지 않는다.
    pub(crate) async fn cached(&self) -> UsageReport {
        self.snapshot.lock().unwrap().clone()
    }

    /// `refresh`는 FRESH_MS보다 일찍 다시 묻는다(MIN_REFRESH_MS에 한 번까지).
    pub async fn report(&self, refresh: bool) -> UsageReport {
        let mut st = self.state.lock().await;
        let now = (self.ctx.now)();
        let passes =
            futures_util::future::join_all(PROVIDERS.iter().map(|&id| self.provider_pass(id, &st, now, refresh))).await;
        let mut usages: Vec<ProviderUsage> = vec![];
        for p in passes {
            let sources = match p.fresh {
                None => p.cached_sources,
                Some((read, next_at)) => {
                    let old = st.searches.get(&p.id).map(|s| s.sources.clone()).unwrap_or_default();
                    for s in old {
                        if !read.iter().any(|(found, _, _)| *found == s) {
                            st.entries.remove(&s);
                        }
                    }
                    let mut sources = vec![];
                    for (source, entry, backoff) in read {
                        match backoff {
                            Backoff::Keep => {}
                            Backoff::Remove(k) => {
                                st.backoffs.remove(&k);
                            }
                            Backoff::Set(k, until) => {
                                st.backoffs.insert(k, until);
                            }
                        }
                        st.entries.insert(source.clone(), entry);
                        sources.push(source);
                    }
                    st.searches.insert(p.id, Search { read_at: now, next_at, sources: sources.clone() });
                    sources
                }
            };
            usages.extend(sources.iter().filter_map(|s| st.entries.get(s).and_then(|e| e.usage.clone())));
        }
        // 두 곳에서 찾은 한 계정은 한 번: 문제 없는 읽기, 아니면 처음 것
        let mut by_key: Vec<ProviderUsage> = vec![];
        for u in usages {
            match by_key.iter_mut().find(|h| h.key == u.key) {
                Some(held) => {
                    if held.problem.is_some() && u.problem.is_none() {
                        *held = u;
                    }
                }
                None => by_key.push(u),
            }
        }
        // 계정을 말하지 않는 한 구독의 로그인 둘 이상은 key 순서대로 번호로 가른다
        for id in PROVIDERS {
            let mut group: Vec<usize> =
                (0..by_key.len()).filter(|&i| by_key[i].id == id && by_key[i].account.is_none()).collect();
            if group.len() < 2 {
                continue;
            }
            group.sort_by(|&a, &b| by_key[a].key.cmp(&by_key[b].key));
            for (n, i) in group.into_iter().enumerate() {
                by_key[i].account = Some(format!("#{}", n + 1));
            }
        }
        for usage in &mut by_key {
            let harness = if usage.id == UsageProviderId::Claude { "claude" } else { "codex" };
            usage.session_limit =
                crate::account_plan::resolve(harness, None, usage.plan.as_deref()).and_then(|p| p.session_limit);
        }
        let report = UsageReport { providers: by_key, ..Default::default() };
        *self.snapshot.lock().unwrap() = report.clone();
        report
    }

    async fn provider_pass(&self, id: UsageProviderId, st: &State, now: u64, refresh: bool) -> ProviderPass {
        let search = st.searches.get(&id);
        // 계정의 read_at은 구독의 것보다 늦지 않다: 억지 찾기는 계정마다 다시 물어도 된다
        let forced = refresh && search.is_some_and(|s| now.saturating_sub(s.read_at) >= min_refresh_ms());
        if let Some(s) = search
            && now < s.next_at
            && !forced
        {
            return ProviderPass { id, fresh: None, cached_sources: s.sources.clone() };
        }
        let mut found = sign_ins(id, &self.ctx).await;
        // 두 곳의 같은 token은 한 로그인이다
        let mut tokens = HashSet::new();
        found.retain(|f| f.sign_in.as_ref().is_none_or(|s| tokens.insert(s.token.clone())));
        let read = futures_util::future::join_all(found.into_iter().map(|f| async move {
            let source = format!("{}|{}", pid(id), f.source);
            let entry = st.entries.get(&source);
            let current = entry.is_some_and(|e| {
                now < e.next_at
                    && !(forced && e.usage.as_ref().and_then(|u| u.problem) != Some(UsageProblem::RateLimited))
            });
            if current {
                return (source, entry.unwrap().clone(), Backoff::Keep);
            }
            let previous = entry.and_then(|e| e.usage.clone());
            let (e, b) = self.read(id, &f, previous, now, &st.backoffs).await;
            (source, e, b)
        }))
        .await;
        let next_at = read.iter().map(|(_, e, _)| e.next_at).fold(now + FRESH_MS, u64::min);
        ProviderPass { id, fresh: Some((read, next_at)), cached_sources: vec![] }
    }

    async fn read(
        &self,
        id: UsageProviderId,
        found: &Found,
        previous: Option<ProviderUsage>,
        now: u64,
        backoffs: &HashMap<String, u64>,
    ) -> (Entry, Backoff) {
        let settle = |usage: Option<ProviderUsage>, wait: u64| Entry { usage, next_at: now + wait };
        // 계정은 id로 안다. 로그인이 말하지 않는 계정은 찾은 곳으로(hash: key는 브라우저로 가고, 로그인의 경로는 가면 안 된다)
        let identity = |account: Option<&Account>| -> (String, Option<String>) {
            match account.or(found.account.as_ref()) {
                Some(a) => (format!("{}:{}", pid(id), a.id), a.label.clone()),
                None => (format!("{}@{}", pid(id), hash12(&found.source)), None),
            }
        };
        // 마지막 숫자는 남고 그 뒤 잘못된 것이 이름으로 붙는다. 다만 그 곳이 이제 다른 계정의 로그인이면 그 숫자와 이름은 남의 것이었다
        let kept = previous.filter(|p| found.account.is_none() || p.key == identity(None).0);
        let keep = |problem: UsageProblem, plan: Option<String>, wait: u64| {
            let (key, account) = match &kept {
                Some(k) => (k.key.clone(), k.account.clone()),
                None => identity(None),
            };
            settle(
                Some(ProviderUsage {
                    session_limit: None,
                    input_missing: None,
                    query_status: None,
                    id,
                    key,
                    account,
                    plan: kept.as_ref().and_then(|k| k.plan.clone()).or(plan),
                    windows: kept.as_ref().map(|k| k.windows.clone()).unwrap_or_default(),
                    problem: Some(problem),
                    checked_at: kept.as_ref().and_then(|k| k.checked_at.clone()),
                }),
                wait,
            )
        };
        let Some(sign_in) = &found.sign_in else {
            return (keep(UsageProblem::Locked, None, FRESH_MS), Backoff::Keep);
        };
        if sign_in.expires_at.is_some_and(|t| t <= now) {
            return (keep(UsageProblem::Expired, sign_in.plan.clone(), RETRY_MS), Backoff::Keep);
        }
        // 429는 곳이 아니라 계정에 걸린다: 다른 곳으로 옮기거나 베낀 로그인도 기다린다
        let backoff = match &found.account {
            Some(a) => format!("{}:{}", pid(id), a.id),
            None => format!("{}#{}", pid(id), hex::encode(Sha256::digest(sign_in.token.as_bytes()))),
        };
        if let Some(&until) = backoffs.get(&backoff)
            && now < until
        {
            return (keep(UsageProblem::RateLimited, sign_in.plan.clone(), until - now), Backoff::Keep);
        }
        let cleared = if backoffs.contains_key(&backoff) { Backoff::Remove(backoff.clone()) } else { Backoff::Keep };
        match provider_read(id, &self.ctx, sign_in).await {
            Ok(None) => (settle(None, FRESH_MS), cleared),
            Ok(Some(r)) => {
                let (key, account) = identity(r.account.as_ref());
                let usage = ProviderUsage {
                    session_limit: None,
                    input_missing: None,
                    query_status: None,
                    id,
                    key,
                    account,
                    plan: r.plan.or(sign_in.plan.clone()),
                    windows: r.windows,
                    problem: None,
                    checked_at: Some(utc_iso(now)),
                };
                (settle(Some(usage), FRESH_MS), cleared)
            }
            Err(ReadError::Http { status: 403, .. }) if id == UsageProviderId::Claude => {
                (keep(UsageProblem::Denied, sign_in.plan.clone(), RETRY_MS), cleared)
            }
            Err(ReadError::Http { status: 401 | 403, .. }) => {
                (keep(UsageProblem::Expired, sign_in.plan.clone(), RETRY_MS), cleared)
            }
            Err(ReadError::Http { status: 429, retry_after_ms }) => {
                let wait = RETRY_MS.max(retry_after_ms.unwrap_or(FRESH_MS));
                (keep(UsageProblem::RateLimited, sign_in.plan.clone(), wait), Backoff::Set(backoff, now + wait))
            }
            Err(e) => {
                let why = match e {
                    ReadError::Http { status, .. } => format!("HTTP {status}"),
                    ReadError::Other(m) => m,
                };
                tracing::warn!("usage: {}를 읽지 못했다: {why}", pid(id));
                (keep(UsageProblem::Failed, sign_in.plan.clone(), RETRY_MS), cleared)
            }
        }
    }
}

#[cfg(test)]
mod tests;

/// A2가 검증한 로그인 세대·계정 귀속을 그대로 쓴다. 다른 계정·기본 홈의 수치를 섞지 않는다.
fn registered_claude_usage(name: &str, plan: Option<String>, quota: Option<&aaa_proto::AccountQuota>) -> ProviderUsage {
    registered_usage(name, plan, quota, UsageProviderId::Claude)
}

fn registered_usage(
    name: &str,
    plan: Option<String>,
    quota: Option<&aaa_proto::AccountQuota>,
    id: UsageProviderId,
) -> ProviderUsage {
    use aaa_proto::{QuotaFreshness, QuotaProblem, QuotaSource};
    let harness = if id == UsageProviderId::Claude { "claude" } else { "codex" };
    let mut usage = ProviderUsage {
        session_limit: None,
        input_missing: None,
        query_status: None,
        id,
        key: format!("{harness}:registered:{name}"),
        account: Some(name.into()),
        plan,
        windows: vec![],
        problem: None,
        checked_at: None,
    };
    let Some(quota) = quota.filter(|q| q.account == name && q.harness == harness) else {
        usage.problem = Some(UsageProblem::Failed);
        return usage;
    };
    let problem = |p| match p {
        QuotaProblem::Expired => UsageProblem::Expired,
        QuotaProblem::RateLimited => UsageProblem::RateLimited,
        QuotaProblem::Locked => UsageProblem::Locked,
        QuotaProblem::Disconnected => UsageProblem::Disconnected,
        QuotaProblem::Unsupported => UsageProblem::Unsupported,
        QuotaProblem::Unknown => UsageProblem::Unobserved,
        QuotaProblem::Failed | QuotaProblem::ClockSkew => UsageProblem::Failed,
    };
    usage.problem = quota.problem.map(problem);
    usage.session_limit = quota.session_limit;
    usage.query_status = quota.query_status;
    usage.input_missing = quota.input_missing.as_ref().map(|durations| {
        durations
            .iter()
            .filter_map(|duration| match duration {
                300 => Some(UsageWindowKind::Session),
                10080 => Some(UsageWindowKind::Week),
                _ => None,
            })
            .collect()
    });
    let mut observed_at = None::<u64>;
    for item in &quota.windows {
        let w = &item.window;
        if (id == UsageProviderId::Claude
            && (!matches!(item.source, QuotaSource::ClaudeStatusline | QuotaSource::ClaudeOauth)
                || w.limit_id != "claude"
                || w.scope.is_some()))
            || (id == UsageProviderId::Codex && item.source != QuotaSource::CodexRpc)
            || item.conflict
            || !aaa_common::quota::valid(w)
        {
            usage.problem.get_or_insert(UsageProblem::Failed);
            continue;
        }
        let (kind, duration) = match w.duration_mins {
            Some(300) => (UsageWindowKind::Session, FIVE_HOURS),
            Some(10080) => (UsageWindowKind::Week, SEVEN_DAYS),
            Some(1440) => (UsageWindowKind::Day, 86400.0),
            Some(43200) => (UsageWindowKind::Month, 30.0 * 86400.0),
            _ => continue,
        };
        let resets_at = w.resets_at_ms.map(utc_iso);
        let window_problem = item
            .problem
            .map(problem)
            .or_else(|| (item.freshness != QuotaFreshness::Fresh).then_some(UsageProblem::Stale));
        usage.windows.push(UsageWindow {
            observed_at: Some(utc_iso(w.observed_at_ms)),
            problem: window_problem,
            kind,
            scope: w.scope.clone(),
            used_percent: w.used_percent,
            starts_at: start_of(&resets_at, Some(duration)),
            resets_at,
        });
        observed_at = Some(observed_at.map_or(w.observed_at_ms, |old| old.max(w.observed_at_ms)));
    }
    // 오래된 창 하나로 지금도 갱신되는 다른 창까지 관측 중단으로 표시하지 않는다.
    if !usage.windows.is_empty()
        && usage.windows.iter().all(|w| w.problem.is_some())
        && (usage.problem.is_none() || usage.problem == Some(UsageProblem::Unobserved))
    {
        usage.problem = usage.windows.iter().find_map(|w| w.problem);
    }
    usage.windows.sort_by_key(|w| if w.kind == UsageWindowKind::Session { 0 } else { 1 });
    usage.checked_at = observed_at.map(utc_iso);
    if usage.windows.is_empty() {
        usage.problem.get_or_insert(UsageProblem::Unobserved);
    }
    usage
}

pub(crate) fn active_window(usage: &ProviderUsage, window: &UsageWindow) -> bool {
    !(window.kind == UsageWindowKind::Session && usage.session_limit == Some(false))
        && !usage.input_missing.as_ref().is_some_and(|missing| missing.contains(&window.kind))
        && window.problem.is_none()
}

impl crate::Host {
    /// 등록 계정은 그 계정에 결속된 관측을 쓴다. 기본 홈의 로그인과는 별도 인증이다.
    /// 로컬 사용량 캐시는 자동화의 기존 의미를 유지하고, 웹 응답에서만 자료원을 고른다.
    pub(crate) async fn sidebar_usage(self: &Arc<Self>, refresh: bool) -> UsageReport {
        let (agy_machines, mut report) =
            tokio::join!(self.refresh_agy_usage(refresh), self.sidebar_provider_usage(refresh));
        let legacy: Vec<_> = self
            .agy_usage()
            .into_iter()
            .filter(|sample| {
                !agy_machines
                    .iter()
                    .any(|usage| usage.machine == sample.machine && usage.subscription == sample.subscription)
            })
            .collect();
        report.agy_machines = crate::agy_usage::newest_per_account(agy_machines);
        report.agy = (!legacy.is_empty()).then_some(legacy);
        report
    }

    async fn sidebar_provider_usage(self: &Arc<Self>, refresh: bool) -> UsageReport {
        let accounts = match self.account_views(true) {
            Ok(accounts) => accounts,
            Err(error) => {
                tracing::warn!(?error, "하단 사용량의 등록 계정 목록을 읽지 못했다");
                return self.usage.report(refresh).await;
            }
        };
        if accounts.is_empty() {
            return self.usage.report(refresh).await;
        }
        let (mut report, quotas) = tokio::join!(self.usage.report(refresh), self.quota_report(refresh));
        if let Err(error) = &quotas {
            tracing::warn!(?error, "하단 사용량의 등록 계정 관측을 읽지 못했다");
        }
        // 등록 계정이 있는 공급자는 그 목록을 따른다. 무관한 기본 로그인으로 채우지 않는다.
        report.providers.retain(|p| {
            !accounts.iter().any(|a| a.harness == if p.id == UsageProviderId::Claude { "claude" } else { "codex" })
        });
        let mut registered = accounts
            .into_iter()
            .map(|account| {
                let quota = quotas.as_ref().ok().and_then(|r| r.accounts.iter().find(|q| q.account == account.name));
                if account.harness == "claude" {
                    registered_claude_usage(&account.name, account.plan, quota)
                } else {
                    registered_usage(&account.name, account.plan, quota, UsageProviderId::Codex)
                }
            })
            .collect::<Vec<_>>();
        registered.extend(report.providers);
        UsageReport { providers: registered, ..Default::default() }
    }

    /// 웹이 없어도 캐시를 갱신한다. 서비스 자체의 TTL·429 backoff를 그대로 쓴다.
    pub(crate) fn refresh_usage(self: &Arc<Self>) {
        if !self.watch_claim("usage", "", Duration::ZERO) {
            return;
        }
        let host = self.clone();
        tokio::spawn(async move {
            let inner = host.clone();
            let _ = tokio::join!(host.quota_report(false), host.refresh_agy_usage(false));
            let before = host.usage.cached().await;
            let changed = match tokio::spawn(async move { inner.usage.report(false).await }).await {
                Ok(report) => report != before,
                Err(_) => {
                    tracing::error!("사용량 갱신 task panic");
                    false
                }
            };
            host.watch_finished("usage", "");
            if changed {
                host.tick_wake.notify_one();
            }
        });
    }
}
