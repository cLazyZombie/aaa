//! 실제 coordinator·원격 thread CLI와 격리한 Git origin으로 착지 창을 시험한다.
use super::*;

#[test]
fn landing_checks_live_base_and_candidate_before_merging() {
    let mut w = world();
    w.add_remote();
    let repo = path_str(&w.repo);
    w.h.ok(&["project", "set", "demo", "repos.add", &format!("{repo}@labB")]);
    w.h.ok(&["machine", "workspaces", "labB", "--allow", "repo"]);
    let origin = w.lab.root.join("origin.git");
    let base = git(&origin, &["rev-parse", "refs/heads/main"]);
    let started = w.start(&[
        "--title",
        "착지 창 시험",
        "--task-file",
        &w.task("landing.md", "noreport"),
        "--profile",
        "fake",
        "--machine",
        "labB",
        "--repo",
        repo,
    ]);
    let id = started["id"].as_str().unwrap();
    let worker = w.wait_show("원격 착지 thread 준비", id, |v| v["brief"] == "delivered");
    let pane = worker["pane"].as_str().unwrap();
    let cwd = Path::new(worker["cwd"].as_str().unwrap());
    git(cwd, &["commit", "--allow-empty", "-qm", "후보"]);
    let candidate = git(cwd, &["rev-parse", "HEAD"]);
    let coordinator = w.h.ok(&["project", "open", "demo", "--profile", "fake"]);
    let cpane = coordinator["pane"]["id"].as_str().unwrap();
    w.wait_screen(cpane, "fake>");

    let mut n = 0;
    let mut probe = |pane: &str, script: &str| {
        n += 1;
        let marker = format!("landing-probe-{n}-done");
        let output = w.lab.root.join(format!("landing-probe-{n}.json"));
        let status = w.lab.root.join(format!("landing-probe-{n}.exit"));
        let probe = w.task(
            &format!("landing-probe-{n}.sh"),
            &format!("(set -eu\n{script}\n) > {output:?} 2>&1\nprintf '%s' \"$?\" > {status:?}\necho {marker}\n"),
        );
        w.h.ok(&["pane", "run", pane, &format!("post-probe {probe}")]);
        w.h.wait_output(pane, &marker, T);
        (std::fs::read_to_string(status).unwrap(), std::fs::read_to_string(output).unwrap())
    };
    let args = |base: &str, candidate: &str| format!("{id} --repo repo --candidate {candidate} --base {base}");
    let aaa = format!("{:?} --json landing", lab::BIN);
    let grant = |base: &str, candidate: &str| format!("{aaa} grant {}", args(base, candidate));
    let denied =
        w.h.json(&["landing", "grant", id, "--repo", "repo", "--candidate", &candidate, "--base", &base]).unwrap_err();
    assert!(denied.contains("coordinator만"), "{denied}");
    let land = format!(
        r#"
test ! -e "$AAA_STATE_DIR/host/front.sock"
cd {cwd:?}
candidate=$(git rev-parse --verify HEAD)
base=$(git ls-remote --exit-code origin refs/heads/main | cut -f 1)
{aaa} check {id} --repo repo --candidate "$candidate" --base "$base"
git -C {repo:?} fetch -q origin main
git -C {repo:?} checkout -q --detach "$base"
git -C {repo:?} -c user.name=t -c user.email=t@example.com merge -q --no-ff -m '병합: 착지 창 시험' "$candidate"
git -C {repo:?} push -q origin HEAD:refs/heads/main
"#
    );
    let expect_blocked = |(code, output): (String, String), reason: &str, unchanged: &str| {
        assert_eq!(code, "1", "{output}");
        assert!(output.contains(reason), "{output}");
        assert_eq!(git(&origin, &["rev-parse", "refs/heads/main"]), unchanged);
        assert_eq!(git(&w.repo, &["rev-parse", "HEAD"]), base, "거부 시 로컬 병합도 시작하지 않는다");
    };
    let issued = |(code, output): (String, String)| {
        assert_eq!(code, "0", "{output}");
        serde_json::from_str::<Value>(&output).unwrap()
    };

    expect_blocked(probe(pane, &land), "열린 착지 창이 없다", &base);
    let wrong = issued(probe(cpane, &grant(&base, &base)));
    expect_blocked(probe(pane, &land), "후보 SHA가 다르다", &base);
    let first = issued(probe(cpane, &grant(&base, &candidate)));
    assert_ne!(wrong["window"], first["window"]);
    assert_eq!(issued(probe(cpane, &grant(&base, &candidate))), first, "같은 창의 발급을 재요청");
    let (code, output) = probe(pane, &format!("{aaa} check {id} --repo other --candidate {candidate} --base {base}"));
    assert_eq!(code, "1", "{output}");
    assert!(output.contains("저장소가 thread의 저장소와 다르다"), "{output}");

    let seed = w.lab.root.join("seed");
    git(&seed, &["commit", "--allow-empty", "-qm", "먼저 착지한 커밋"]);
    git(&seed, &["push", "-q", path_str(&origin), "HEAD:refs/heads/main"]);
    let moved = git(&origin, &["rev-parse", "refs/heads/main"]);
    assert_eq!(git(cwd, &["rev-parse", "origin/main"]), base, "원격 이동이 추적 ref에 반영되지 않은 상태");
    expect_blocked(probe(pane, &land), "기준 SHA가 다르다", &moved);
    let fresh = issued(probe(cpane, &grant(&moved, &candidate)));
    assert_ne!(fresh["window"], first["window"]);
    assert_eq!(fresh["base"], moved);
    let close = |window: &Value| format!("{aaa} close {id} --window {}", window["window"].as_str().unwrap());
    let (code, output) = probe(cpane, &close(&first));
    assert_eq!(code, "1", "{output}");
    assert!(output.contains("지정한 착지 창이 열려 있지 않다"), "{output}");
    let (code, output) = probe(pane, &land);
    assert_eq!(code, "0", "{output}");
    assert!(output.contains(fresh["window"].as_str().unwrap()), "{output}");
    assert_eq!(git(&origin, &["rev-parse", "refs/heads/main^1"]), moved);
    assert_eq!(git(&origin, &["rev-parse", "refs/heads/main^2"]), candidate);
    issued(probe(cpane, &close(&fresh)));
    let (code, output) = probe(pane, &format!("{aaa} check {}", args(&moved, &candidate)));
    assert_eq!(code, "1", "{output}");
    assert!(output.contains("열린 착지 창이 없다"), "{output}");
}
