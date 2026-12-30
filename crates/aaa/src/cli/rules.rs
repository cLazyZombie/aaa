//! 현재 작업 폴더가 받은 판만 조회한다. host의 최신본이나 다른 작업으로 넘어가지 않는다.
use aaa_common::private_file;
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

pub(super) fn run(json: bool, topic: Option<&str>, path: Option<&str>) -> Result<ExitCode> {
    let dir = PathBuf::from(std::env::var_os("AAA_THREAD_WORK_DIR").context("작업 세션에서 실행하세요")?);
    let (revision, body) = read(&dir, topic, path)?;
    if json {
        println!("{}", serde_json::json!({"revision":revision,"text":body}));
    } else {
        println!("{body}");
    }
    Ok(ExitCode::SUCCESS)
}

fn read(dir: &Path, topic: Option<&str>, path: Option<&str>) -> Result<(String, String)> {
    let brief = String::from_utf8(private_file::read(&dir.join("brief.md"), aaa_proto::MAX_FRAME as u64)?)?;
    let rev = brief
        .lines()
        .find_map(|line| line.strip_prefix("직접 읽기: brief 옆 `rules/")?.split_once("/index.md`").map(|p| p.0))
        .filter(|s| aaa_proto::valid_rule_revision(s))
        .context("이 brief에는 규칙 판이 없습니다")?;
    let root = dir.join("rules");
    private_file::verify_directory(&root)?;
    let folder = root.join(rev);
    private_file::verify_directory(&folder)?;
    let file = |name: &str| -> Result<String> {
        ensure!(aaa_proto::valid_rule_key(name), "규칙 이름은 aaa rules 목록에서 고르세요");
        let bytes = private_file::read(&folder.join(format!("{name}.md")), aaa_proto::MAX_FRAME as u64)
            .with_context(|| format!("규칙 {name}을 읽을 수 없습니다"))?;
        Ok(String::from_utf8(bytes)?)
    };
    let mut out = if path.is_some() { String::new() } else { file(topic.unwrap_or("index"))? };
    if topic.is_some() || path.is_some() {
        let mut seen = std::collections::BTreeSet::new();
        for line in file("scope")?.lines() {
            let mut fields = line.splitn(3, '\t');
            let (Some(key), Some(kind), Some(value)) = (fields.next(), fields.next(), fields.next()) else {
                anyhow::bail!("규칙 색인 오류")
            };
            let selected = match kind {
                "phase" => topic == Some(value),
                "path" => path.is_some_and(|p| aaa_proto::rule_matches_path(value, p)),
                _ => false,
            };
            if selected && seen.insert(key) {
                out.push_str(&format!("\n\n## {key}\n{}", file(key)?));
            }
        }
    }
    if out.is_empty() && path.is_some() {
        out = "해당 경로의 추가 규칙 없음".into()
    }
    Ok((rev.to_string(), out))
}

/// check는 세션의 고정 사본이 아닌 호스트 프로젝트의 저장 직후 상태를 읽는다.
pub(super) fn check(json: bool, project: String, task: Option<String>) -> Result<ExitCode> {
    use aaa_proto::{FrontRequest, FrontResponse};
    let mut cursor = None;
    let mut text = String::new();
    loop {
        match super::front_call(FrontRequest::RulesCheck {
            project: project.clone(),
            task: task.clone(),
            cursor: cursor.clone(),
        })? {
            Ok(FrontResponse::JsonPage { json: chunk, next }) => {
                text.push_str(&chunk);
                let Some(next) = next else { break };
                ensure!(!chunk.is_empty() && cursor.as_ref() != Some(&next), "규칙 검사 페이지가 나아가지 않았다");
                cursor = Some(next);
            }
            Err(e) => return super::front_print(json, Err(e)),
            _ => anyhow::bail!("규칙 검사 응답 형식 오류"),
        }
    }
    let check: aaa_host::RulesCheck = serde_json::from_str(&text)?;
    if json {
        println!("{text}");
    } else {
        println!("memory 본문 상한 {}자", check.cap);
        for e in &check.errors {
            println!("오류 · {e}");
        }
        if let (Some(id), Some(reason)) = (&check.task, &check.why) {
            println!("할 일 {id} · {reason}");
        }
        let sizes = |items: &std::collections::BTreeMap<String, usize>| {
            items.iter().map(|(n, v)| format!("{n}({v}자)")).collect::<Vec<_>>().join(", ")
        };
        for r in check.preview.iter().chain(check.rows.iter()) {
            println!(
                "{} · {} · 처음 {}자 {}",
                r.repo.as_deref().unwrap_or("작업 폴더"),
                r.phase,
                r.chars,
                sizes(&r.selected)
            );
            for (label, values) in
                [("목록만", &r.reference), ("단계가 없어 처음에 안 실림", &r.no_phase), ("중복", &r.duplicate)]
            {
                if !values.is_empty() {
                    println!("  {label} · {}", values.join(", "));
                }
            }
            if !r.overflow.is_empty() {
                println!("  넘침 · {}", sizes(&r.overflow));
            }
        }
    }
    Ok(if check.errors.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}
