//! 큰 문서 diff가 실제 Git 사본·조각 나누기·가짜 Codex app-server를 지나 결과 하나로 돌아오는지 본다.
use super::*;
use std::{fs, os::unix::fs::PermissionsExt as _, process::Command as StdCommand};

/// turn마다 받은 입력 글을 기록하고, 진짜 app-server처럼 userMessage로 입력을 되돌려 싣는다.
const FAKE_CODEX: &str = r#"#!/usr/bin/env python3
import json, os, re, sys
record = sys.argv[0] + ".turns"
def reply(message):
    print(json.dumps(message, ensure_ascii=False), flush=True)
for line in sys.stdin:
    message = json.loads(line)
    method, params = message["method"], message["params"]
    if method == "initialized":
        continue
    if method == "account/login/start":
        response = {"type": "chatgptAuthTokens"}
    elif method == "thread/start":
        response = {"thread": {"id": "t"}, "model": params["model"], "modelProvider": "aaa-review"}
    elif method == "turn/start":
        text = params["input"][0]["text"]
        # 멈춤 kill이 쓰는 도중에 와도 기록에는 빈 파일·반쪽 글이 남지 않게, 기록 밖에서 다 쓰고 옮긴다.
        draft = record + ".draft"
        os.makedirs(record, exist_ok=True)
        os.makedirs(draft, exist_ok=True)
        with open(os.path.join(draft, str(os.getpid())), "w", encoding="utf-8") as out:
            out.write(text)
        os.replace(os.path.join(draft, str(os.getpid())), os.path.join(record, str(os.getpid())))
        item = {"type": "userMessage", "content": [{"type": "text", "text": text}]}
        reply({"method": "item/started", "params": {"threadId": "t", "turnId": "u", "item": item}})
        reply({"id": message["id"], "result": {"turn": {"id": "u"}}})
        path = re.search(r"^diff --git a/(\S+) b/", text, re.M).group(1)
        if path.endswith("hang.md"):
            sys.stdin.read()  # 실행기가 입력을 닫거나 종료할 때까지 답하지 않는다
            sys.exit()
        if path.endswith("fail.md"):
            reply({"method": "turn/completed", "params": {"threadId": "t", "turn": {"id": "u", "status": "failed",
                   "error": {"message": "401 unauthorized"}}}})
            break
        finding = dict(path=path, line=1, severity="P2", title="first file", evidence="e",
                       failure_path="f", confidence=0.5, verification="v")
        reply({"method": "item/completed", "params": {"threadId": "t", "turnId": "u",
               "item": {"type": "agentMessage", "text": json.dumps({"findings": [finding]})}}})
        reply({"method": "turn/completed", "params": {"threadId": "t", "turn": {"id": "u", "status": "completed"}}})
        break
    else:
        response = {}
    reply({"id": message["id"], "result": response})
"#;

struct Lab {
    dir: PathBuf,
    repo: PathBuf,
    home: PathBuf,
    fake: PathBuf,
}

impl Lab {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("aaa-review-big-{}", util::new_id()));
        let (repo, home) = (dir.join("repo"), dir.join("home"));
        fs::create_dir_all(repo.join("docs")).unwrap();
        fs::create_dir_all(&home).unwrap();
        let fake = dir.join("fake-codex");
        fs::write(&fake, FAKE_CODEX).unwrap();
        fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
        let lab = Self { dir, repo, home, fake };
        lab.git(&["init", "-q"]);
        lab.write("docs/base.md", 1);
        lab.commit("base");
        lab
    }

    /// 검수 사본처럼 사용자 Git 설정 없이 돈다.
    fn git(&self, args: &[&str]) -> String {
        let out = StdCommand::new("git")
            .current_dir(&self.repo)
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    /// 한글 문단 `lines`줄(한 줄 112바이트)
    fn write(&self, path: &str, lines: usize) {
        let text: String = (0..lines)
            .map(|n| format!("{n:06} 검수 상한 시험 문단이다. 큰 문서 diff도 손으로 나누지 않고 검수한다. 가나다\n"))
            .collect();
        fs::write(self.repo.join(path), text).unwrap();
    }

    fn commit(&self, message: &str) -> String {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", message]);
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    fn run(&self, base: &str, commit: &str) -> ReviewRun {
        let repo = self.repo.canonicalize().unwrap().display().to_string();
        ReviewRun {
            id: "01KREVIEWBIGDIFFTEST000000".into(),
            repo: repo.clone(),
            thread_cwd: repo.clone(),
            requested_cwd: repo,
            target: ReviewTarget {
                base: base.into(),
                commit: commit.into(),
                tree: self.git(&["rev-parse", &format!("{commit}^{{tree}}")]).trim().into(),
            },
            model: "review-codex-model".into(),
            effort: String::new(),
            auth: ReviewAuth::Codex {
                access_token: SecretText(aaa_test_support::token("review-big-access")),
                account_id: SecretText(aaa_test_support::token("review-big-account")),
                plan: None,
            },
        }
    }

    fn patch(&self, base: &str, commit: &str) -> String {
        let range = format!("{base}...{commit}");
        self.git(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--unified=24",
            &range,
            "--",
        ])
    }

    async fn review(&self, base: &str, commit: &str) -> (Result<ReviewResult>, bool) {
        let _ = fs::remove_dir_all(self.fake.with_extension("turns"));
        let (_stop, cancel) = watch::channel(false);
        let mut runner = Runner::new(cancel);
        let result = runner.review(&self.dir.join("state"), &self.run(base, commit), &self.fake).await;
        (result, runner.used)
    }

    /// 실행기가 받은 patch 조각들(조각 번호 순서)
    fn received(&self) -> Vec<String> {
        let Ok(turns) = fs::read_dir(self.fake.with_extension("turns")) else { return Vec::new() };
        let mut parts: Vec<(usize, String)> = turns
            .map(|entry| {
                let text = fs::read_to_string(entry.unwrap().path()).unwrap();
                if let Some((_, patch)) = text.split_once("\n\nGit patch:\n") {
                    return (1, patch.to_string());
                }
                let (head, patch) = text.split_once(":\n").unwrap();
                let at = head.rfind("Git patch part ").unwrap() + "Git patch part ".len();
                let index = head[at..].split(' ').next().unwrap().parse().unwrap();
                (index, patch.to_string())
            })
            .collect();
        parts.sort();
        parts.into_iter().map(|(_, patch)| patch).collect()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.dir).unwrap();
    }
}

#[tokio::test]
async fn big_document_diffs_are_reviewed_whole_or_in_parts() {
    let lab = Lab::new();
    let base = lab.git(&["rev-parse", "HEAD"]).trim().to_string();

    // t-3115와 같은 크기의 문서 diff: 옛 상한 120,000바이트를 넘지만 한 turn에 통째로 간다.
    lab.write("docs/big.md", 2_100);
    let one = lab.commit("big");
    let patch = lab.patch(&base, &one);
    assert!((235_000..=262_144).contains(&patch.len()), "{}", patch.len());
    let (result, used) = lab.review(&base, &one).await;
    let result = result.unwrap();
    assert!(used);
    assert_eq!(lab.received(), [patch]);
    assert_eq!(result.model, "review-codex-model");
    assert_eq!(result.findings.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["docs/big.md"]);

    // 조각 상한 262,144바이트를 조금 넘으면 파일 경계에서 두 조각으로 함께 돌고 결과는 하나다.
    lab.git(&["rm", "-q", "docs/big.md"]);
    lab.write("docs/b0.md", 1_200);
    lab.write("docs/b1.md", 1_200);
    let two = lab.commit("two");
    let patch = lab.patch(&base, &two);
    assert!((262_145..=300_000).contains(&patch.len()), "{}", patch.len());
    let (result, used) = lab.review(&base, &two).await;
    let result = result.unwrap();
    assert!(used);
    let received = lab.received();
    assert_eq!(received.len(), 2);
    assert!(received.iter().all(|part| part.len() <= 262_144));
    assert_eq!(received.concat(), patch);
    let mut paths: Vec<_> = result.findings.iter().map(|f| f.path.as_str()).collect();
    paths.sort();
    assert_eq!(paths, ["docs/b0.md", "docs/b1.md"]);

    // 조각보다 큰 새 파일 하나(3,000줄 × 113바이트)는 줄 경계에서 나뉘고, 뒤 조각의 hunk 머리가 그 첫 줄 번호다.
    lab.git(&["rm", "-q", "docs/b0.md", "docs/b1.md"]);
    lab.write("docs/one.md", 3_000);
    let single = lab.commit("one big file");
    let patch = lab.patch(&base, &single);
    assert!((262_145..=400_000).contains(&patch.len()), "{}", patch.len());
    let (result, _) = lab.review(&base, &single).await;
    assert_eq!(result.unwrap().findings.len(), 2);
    let received = lab.received();
    assert_eq!(received.len(), 2);
    assert!(received.iter().all(|part| part.len() <= 262_144 && part.starts_with("diff --git a/docs/one.md ")));
    let first = received[0].lines().filter(|line| line.starts_with('+') && !line.starts_with("+++")).count();
    let second = &received[1][received[1].find("\n@@ ").unwrap() + 1..];
    let (hunk, body) = second.split_once('\n').unwrap();
    assert_eq!(hunk, format!("@@ -0,0 +{},{} @@", first + 1, 3_000 - first));
    assert!(body.starts_with(&format!("+{first:06} ")), "{}", &body[..20]);

    // 다섯 조각이 되면 실행기를 하나도 시작하지 않고 크기와 조각 수를 알린다.
    lab.git(&["rm", "-q", "docs/one.md"]);
    for n in 0..5 {
        lab.write(&format!("docs/c{n}.md"), 1_200);
    }
    let five = lab.commit("five");
    let (result, used) = lab.review(&base, &five).await;
    let error = result.unwrap_err().to_string();
    assert!(error.contains("5개") && error.contains("4개"), "{error}");
    assert!(!used);
    assert!(lab.received().is_empty());
    assert_eq!(fs::read_dir(lab.dir.join("state/review-work")).unwrap().count(), 0);
}

/// 먼저 실패한 조각이 나머지를 멈춘다: 1,800초를 기다리지 않고 그 조각의 실패 사유로 끝난다.
#[tokio::test]
async fn a_failed_part_stops_the_others_and_keeps_its_reason() {
    let lab = Lab::new();
    let base = lab.git(&["rev-parse", "HEAD"]).trim().to_string();
    lab.write("docs/fail.md", 1_200);
    lab.write("docs/hang.md", 1_200);
    let commit = lab.commit("fail and hang");
    // 멈춤이 없으면 1,800초 마감까지 돈다. 60초는 그때 멈추는 안전 상한이다.
    let (result, used) =
        tokio::time::timeout(std::time::Duration::from_secs(60), lab.review(&base, &commit)).await.unwrap();
    let error = format!("{:#}", result.unwrap_err());
    assert!(error.contains("검수 조각 1/2") && error.contains("인증"), "{error}");
    assert!(!error.contains("시간"), "{error}");
    assert!(used);
    // 멈추는 조각은 입력을 보내기 전이나 뒤 어느 때든 멈춘다: 실패 조각이 받은 것만 확인한다.
    assert!(lab.received()[0].contains("b/docs/fail.md"));
    assert_eq!(fs::read_dir(lab.dir.join("state/review-work")).unwrap().count(), 0);
}

#[test]
fn unconfirmed_child_exit_outranks_cancel_and_the_first_failure() {
    let cancelled = || Err::<(), _>(anyhow::Error::new(Cancelled));
    let stop = || Err::<(), _>(anyhow::Error::new(StopError(std::io::Error::other("kill"))));
    let failed = || Err::<(), _>(anyhow::anyhow!("401"));
    // 취소 중 한 조각만 종료를 확인하지 못하면 결과 불명(단일 실행과 같게)
    assert_eq!(chosen_failure(&[cancelled(), stop()], Some(0)), Some(1));
    // 처음 실패한 조각이 멈춤으로 끝난 뒤 조각의 취소보다 앞선다
    assert_eq!(chosen_failure(&[cancelled(), failed()], Some(1)), Some(1));
    assert_eq!(chosen_failure(&[Ok(()), Ok(())], None), None);
}

#[test]
fn merged_parts_keep_the_most_severe_findings_within_the_result_limit() {
    let finding = |path: &str, severity, confidence| ReviewFinding {
        path: path.into(),
        line: 1,
        severity,
        title: "t".into(),
        evidence: "e".repeat(600),
        failure_path: "f".into(),
        confidence,
        verification: "v".into(),
    };
    let part = |n: usize, severity| ReviewResult {
        model: "m".into(),
        findings: (0..40).map(|i| finding(&format!("p{n}/{i}.rs"), severity, i as f32 / 40.0)).collect(),
    };
    let merged = merge(vec![part(0, ReviewSeverity::P3), part(1, ReviewSeverity::P0)]).unwrap();
    assert!(merged.valid());
    assert!(merged.findings.len() < 50);
    assert!(serde_json::to_vec(&merged).unwrap().len() <= 32 * 1024);
    // P0 40개가 먼저, 그중 확신이 높은 것부터
    assert!(merged.findings[..40].iter().all(|f| f.severity == ReviewSeverity::P0));
    assert_eq!(merged.findings[0].path, "p1/39.rs");

    let other = ReviewResult { model: "n".into(), findings: Vec::new() };
    assert!(merge(vec![part(0, ReviewSeverity::P3), other]).is_err());
}

#[tokio::test]
async fn question_judge_isolated_claude_turn_rejects_failures_and_reaps_on_timeout() {
    let lab = Lab::new();
    let fake = lab.dir.join("fake-judge");
    fs::write(
        &fake,
        r#"#!/usr/bin/env python3
import json, os, signal, sys
def arg(name):
    return sys.argv[sys.argv.index(name)+1]
assert arg('--tools') == '' and arg('--effort') == 'low'
assert '--no-session-persistence' in sys.argv
assert not os.listdir('.') and 'AAA_SESSION_ID' not in os.environ
assert os.environ['CLAUDE_CODE_OAUTH_TOKEN']
assert '판정' in arg('--system-prompt')
assert json.loads(arg('--json-schema'))['additionalProperties'] is False
row = json.load(sys.stdin)
assert row['id'] == 1
if row['text'] == '실패':
    sys.exit(2)
if row['text'] == '무응답':
    signal.pause()
answer = {'id':1,'yes':False,'reason':'안내'}
if row['text'] == '불일치':
    answer['reason'] = '결정 요청'
if row['text'] == '누락':
    del answer['yes']
model = 'other' if row['text'] == '바뀜' else arg('--model')
print(json.dumps(dict(type='result',subtype='success',is_error=False,modelUsage={model:{}},
    usage=dict(input_tokens=43, cache_read_input_tokens=7,cache_creation_input_tokens=3,output_tokens=17),
    structured_output=answer)))
"#,
    )
    .unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    for mode in ["성공", "실패", "불일치", "누락", "바뀜", "무응답"] {
        let request = QuestionJudge {
            token: SecretText(aaa_test_support::token("judge-agent-test")),
            text: SecretText(mode.into()),
            model: "claude-haiku-5-5".into(),
            effort: "low".into(),
        };
        let (_tx, rx) = watch::channel(false);
        let mut runner = Runner::new(rx);
        if mode == "무응답" {
            runner.deadline = tokio::time::Instant::now();
        }
        let result = runner.question_turn(&lab.dir, &request, &fake).await;
        match mode {
            "성공" => assert_eq!(
                result.unwrap(),
                QuestionVerdict {
                    yes: false, reason: "안내".into(), input_tokens: Some(53), output_tokens: Some(17)
                }
            ),
            "무응답" => {
                assert!(result.unwrap_err().is::<RunTimeout>());
                assert!(runner.timeout.unwrap().child_exit_confirmed);
            }
            _ => assert!(result.is_err(), "{mode}"),
        }
        assert_eq!(fs::read_dir(lab.dir.join("review-work")).unwrap().count(), 0);
    }
}
