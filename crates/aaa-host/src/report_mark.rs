//! 보고 첫 줄의 알림 의도·작업 단계. thread 묶음과 진행률은 기존 규칙으로 셈한다.
use crate::{Host, orch::ThreadRec};
use aaa_proto::{ReportAttention, ThreadQuestion};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use pulldown_cmark::{Event, Parser, Tag};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::sync::Arc;

pub(crate) fn marker(report: &str) -> Option<&'static str> {
    let first = report.trim_start_matches('\u{feff}').lines().next()?;
    // 새 안내는 [확인 필요]를 쓴다. 이미 회수한 보고의 옛 표지는 입력 호환용으로만 받는다.
    [
        "[완료]",
        ALERT,
        "[결정 필요]",
        "[검수 대기]",
        "[확인 필요]",
        "[사람 필요]",
        "[병합 준비됨]",
        "[착지]",
        "[진행 중]",
        crate::park::READY,
    ]
    .into_iter()
    .find(|m| first == *m || first.strip_prefix(m).is_some_and(|rest| rest.starts_with(char::is_whitespace)))
}

/// 자동화 thread가 새 결함을 찾았을 때 쓰는 완료 표지다. 끝남은 `[완료]`와 같고 「내 보고서」로 올라간다.
pub(crate) const ALERT: &str = "[알림]";

/// 끝난 보고인가(`[완료]`·`[알림]`)
pub(crate) fn done(mark: Option<&str>) -> bool {
    matches!(mark, Some("[완료]" | ALERT))
}

/// 자동화 thread의 끝난 보고를 「내 보고서」에 올릴 일인가: `[알림]` 표지나 질문 카드가 있을 때다
pub(crate) fn notable(report: &str) -> bool {
    marker(report) == Some(ALERT) || has_questions(report) || !questions(report).is_empty()
}

fn has_questions(report: &str) -> bool {
    report.lines().any(|l| l.trim() == "## Questions")
}

/// 단계는 첫 줄의 단독 표지만 인정한다. 완료 등 여러 표지를 겹쳐 쓰면 보수적으로 작업으로 센다.
pub(crate) fn stage(report: &str) -> Option<aaa_proto::ThreadStage> {
    let first = report.trim_start_matches('\u{feff}').lines().next()?;
    let tag = marker(report)?;
    let rest = first.strip_prefix(tag)?.trim_start();
    if rest.starts_with('[') {
        return None;
    }
    match tag {
        "[병합 준비됨]" => Some(aaa_proto::ThreadStage::MergeReady),
        "[착지]" => Some(aaa_proto::ThreadStage::Landing),
        _ => None,
    }
}

/// 사람을 기다리는 표지인가(알림 의도 「확인 필요」).
pub(crate) fn needs_user(report: &str) -> bool {
    matches!(marker(report), Some("[결정 필요]" | "[검수 대기]" | "[확인 필요]" | "[사람 필요]"))
}

pub(crate) fn attention(report: &str) -> Option<ReportAttention> {
    if needs_user(report) {
        return Some(ReportAttention::NeedsUser);
    }
    done(marker(report)).then_some(ReportAttention::Completed)
}

/// 여러 묶음을 착지하는 thread가 첫 줄에 쓴 결과. 끝난 보고의 [완료] 표지는 별도로 읽는다.
pub(crate) fn landing_success(report: &str, repo: &str) -> bool {
    let Some(result) = report.trim_start_matches('\u{feff}').lines().next().and_then(|l| l.strip_prefix("착지: "))
    else {
        return false;
    };
    let main =
        result.strip_prefix(repo).and_then(|rest| rest.strip_prefix(" main ")).or_else(|| result.strip_prefix("main "));
    let Some((sha, "push함 · 실패 없음")) = main.and_then(|line| line.trim_end().split_once(" · ")) else {
        return false;
    };
    (7..=64).contains(&sha.len()) && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 진행 보고의 독립 문단 하나만 선행 착지 조건으로 읽는다.
pub(crate) fn landing_dependency(report: &str) -> Option<&str> {
    if marker(report) != Some("[진행 중]") || !report.contains("대기: ") {
        return None;
    }
    let mut dependency = None;
    let mut depth = 0;
    for (event, span) in Parser::new(report).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                if depth == 0
                    && matches!(tag, Tag::Paragraph)
                    && let Some(condition) = report[span].trim_end().strip_prefix("대기: ")
                {
                    let id = condition.strip_suffix(" main 착지")?;
                    if dependency.is_some() || !aaa_proto::valid_thread(id) {
                        return None;
                    }
                    dependency = Some(id);
                }
                depth += 1;
            }
            Event::End(_) => depth -= 1,
            _ => {}
        }
    }
    dependency
}

/// 착지 보고의 Questions는 앞 보고의 미답 카드를 이어 갈 후보로만 읽는다.
pub(crate) fn carries_questions(report: &str) -> bool {
    stage(report) == Some(aaa_proto::ThreadStage::Landing)
}

/// 회수기가 모두 답한 카드에만 답을 이어 붙인다. 미답 카드가 남거나 카드 없는 요청이면 답 칸은 비어 있다.
pub(crate) fn pending_attention(r: &ThreadRec, attention: Option<ReportAttention>) -> Option<ReportAttention> {
    attention.filter(|&kind| {
        kind != ReportAttention::NeedsUser
            || (!r.questions_closed
                && r.question_answer.is_none()
                && (r.withdrawn_questions.is_empty() || !r.questions.is_empty()))
    })
}

/// 검수 결과를 보고도 채팅으로 따로 답하지 않게 한다. 명시한 Questions는 그대로 정본이다.
pub(crate) fn default_review(report: &str) -> bool {
    marker(report) == Some("[검수 대기]") && !has_questions(report)
}
pub(crate) fn questions(report: &str) -> Vec<aaa_proto::ThreadQuestion> {
    if !needs_user(report) && !carries_questions(report) {
        return Vec::new();
    }
    let parsed = aaa_proto::report_questions(report);
    if !parsed.is_empty() || !default_review(report) {
        return parsed;
    }
    aaa_proto::report_questions(
        "## Questions\n### 1. 검수\n보고서 열기에서 결과를 확인하고 답한다. 고칠 점이 있으면 아래에 글로 적는다.\n\n- A 좋음, 진행\n- B 고칠 점 있음(글로)\n",
    )
}

/// 본문 순서로 처음 만나는 그림과 영상 한 편씩을 불변 판의 manifest에서 고른다.
fn append_review_media(host: &Host, dir: &Path, version: &str, report: &str, item: &mut ThreadQuestion) {
    const PATH_ENCODING: &AsciiSet = &NON_ALPHANUMERIC.remove(b'/').remove(b'.').remove(b'-').remove(b'_');
    let files = host.manifest(dir, version);
    // 답한 카드에도 아래 자료를 같은 바이트로 보존할 수 있어야 한다.
    let mut remaining = crate::asks::SNAPSHOT_MAX;
    let mut image = false;
    let mut video = false;
    for event in Parser::new(report) {
        let Event::Start(Tag::Image { dest_url, .. } | Tag::Link { dest_url, .. }) = event else { continue };
        let path = dest_url.trim_start_matches("./").split(['?', '#']).next().unwrap_or_default();
        let Some(path) = path.strip_prefix("library/") else { continue };
        let Ok(path) = percent_decode_str(path).decode_utf8() else { continue };
        let (seen, label) = match crate::library::content_type(&path) {
            mime if mime.starts_with("image/") => (&mut image, "대표 그림"),
            mime if mime.starts_with("video/") => (&mut video, "대표 영상"),
            _ => continue,
        };
        if *seen || !crate::library::safe_rel(&path) {
            continue;
        }
        let Some(file) = files.iter().find(|file| {
            !file.on_agent
                && file.path == path
                && file.size <= remaining
                && crate::library::local_file(dir, version, &path).is_ok_and(|(_, size)| size == file.size)
        }) else {
            continue;
        };
        let target = utf8_percent_encode(&path, PATH_ENCODING);
        item.body.get_or_insert_with(String::new).push_str(&format!("\n\n![{label}](library/{target})"));
        *seen = true;
        remaining -= file.size;
        if image && video {
            break;
        }
    }
}

// 회수 중 같은 본문의 새 사본을 보존하지 못했으면 해당 본문의 앞 판은 대표 근거로 쓰지 않는다.
pub(crate) const VERSION_COPY_FAILED: &str = "보고 판 보존 실패";

pub(crate) fn report_version_pending(rec: &ThreadRec) -> bool {
    rec.copy_notes.iter().any(|note| note.starts_with(VERSION_COPY_FAILED))
}

pub(crate) fn question_warning(report: &str) -> Option<String> {
    (needs_user(report) || carries_questions(report))
        .then(|| aaa_proto::parse_report_questions(report).warning)
        .flatten()
}

/// 새 판에 유효한 대체가 없으면 철회 표시 없이 기존 카드를 없앨 수 없다.
pub(crate) fn omitted_questions<'a>(rec: &'a ThreadRec, report: &str, previous_default_review: bool) -> Vec<&'a str> {
    let mut new = if question_warning(report).is_none() && (!default_review(report) || previous_default_review) {
        questions(report)
    } else {
        Vec::new()
    };
    crate::question_withdraw::suppress_withdrawn(rec, &mut new);
    let withdrawn = aaa_proto::section_lines(report, "질문 철회");
    let omitted: Vec<_> = rec
        .questions
        .iter()
        .filter_map(|old| {
            if let Some(i) = new.iter().position(|q| crate::question_repeat::same_question(old, q)) {
                new.remove(i);
                return None;
            }
            old.id.as_deref()
        })
        .filter(|id| !withdrawn.iter().any(|value| value == id))
        .collect();
    if !omitted.is_empty() && !carries_questions(report) && !new.is_empty() {
        let refs = crate::question_guard::report_answer_ids(report);
        return omitted.into_iter().filter(|id| refs.iter().any(|value| value == id)).collect();
    }
    omitted
}

/// 근거가 질문 칸 밖에만 있는가. 사람을 기다리는 보고가 직접 쓴 Questions만 본다(host 기본 검수 카드는 제외).
pub(crate) fn question_evidence(report: &str) -> Option<aaa_proto::QuestionEvidenceGap> {
    (needs_user(report) && has_questions(report)).then(|| aaa_proto::question_evidence_gap(report)).flatten()
}

/// 카드에 보일 경고: 형식 경고·근거 위치·빠진 파일을 줄로 나눈다. 근거 줄은 사용자가 어디서 볼지만 적는다.
pub(crate) fn card_warning(r: &ThreadRec) -> Option<String> {
    let evidence = r
        .question_evidence
        .as_ref()
        .map(|g| format!("근거 확인 필요: {}가 질문 칸 밖에만 있다. 위 「보고서 열기」에서 본다.", g.what));
    let missing = (!r.question_missing.is_empty()).then(|| {
        let first = r.question_missing.first().map(|p| format!("library/{p}")).unwrap_or_default();
        let more = r.question_missing.len() - 1;
        format!(
            "파일 확인 필요: 본문이 가리키는 library 파일 {}개가 이 보고 판에 없다({first}{}).",
            r.question_missing.len(),
            if more > 0 { format!(" 외 {more}개") } else { String::new() }
        )
    });
    let lines: Vec<_> = r.question_warning.iter().cloned().chain(evidence).chain(missing).collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

impl Host {
    /// 보고 hash별 한 번: coordinator 알림과 thread 작업 폴더 inbox에 같은 자료를 남긴다.
    /// 형식 경고·근거 위치·빠진 파일을 한 알림으로 묶고, 각각 고칠 방법을 적는다.
    pub(crate) async fn warn_question_format(self: &Arc<Self>, rec: &ThreadRec) {
        let mut fixes = Vec::new();
        if let Some(w) = &rec.question_warning {
            fixes.push(format!(
                "{w}\n지정된 줄을 고쳐 보고를 다시 쓴다. 발행 전 `aaa question check <파일>`로 확인한다."
            ));
        }
        if let Some(g) = &rec.question_evidence {
            fixes.push(format!("{}\n보고를 고쳐 다시 쓴다.", g.message()));
        }
        if !rec.question_missing.is_empty() {
            fixes.push(format!(
                "{}\n파일을 둔 뒤 보고를 고쳐 다시 쓴다(보고 글이 그대로면 다시 회수하지 않는다).",
                crate::asks::missing_files_message(&rec.question_missing, "이 보고 판의 host 사본")
            ));
        }
        // Enter를 처리한 agent가 brief 확정보다 먼저 보고할 수 있다. 준비 전에는 보낸 표시를
        // 남기지 않고, brief 확정 뒤 같은 보고를 점검하는 collect_if_changed에서 전달한다.
        if fixes.is_empty()
            || rec.question_warning_sent == rec.report_hash
            || rec.brief != aaa_proto::BriefState::Delivered
        {
            return;
        }
        let warning = card_warning(rec).unwrap_or_default();
        let warning = warning.as_str();
        let (tag, title) = if rec.question_warning.is_some() {
            ("[aaa 질문 형식 오류]", "질문 형식 확인 필요")
        } else if rec.question_evidence.is_some() {
            ("[aaa 질문 근거 확인]", "질문 근거 위치 확인 필요")
        } else {
            ("[aaa 보고 파일 확인]", "보고가 가리키는 파일 없음")
        };
        let mut claimed = false;
        if let Err(e) = self.update_rec(&rec.project, &rec.id, |r| {
            if r.brief == aaa_proto::BriefState::Delivered
                && r.report_hash == rec.report_hash
                && r.question_warning_sent != rec.report_hash
            {
                r.question_warning_sent = rec.report_hash.clone();
                claimed = true;
            }
        }) {
            tracing::warn!("질문 형식 경고 전달 기록 실패: {}", e.message);
            return;
        }
        if !claimed {
            return;
        }
        let mut body = format!(
            "{}\n보고: threads/{}.md\n보고 판: {}",
            fixes.join("\n"),
            rec.id,
            rec.report_hash.as_deref().unwrap_or_default().chars().take(12).collect::<String>()
        );
        if let Some(work) = &rec.work_dir {
            let result = async {
                let conn = self.live_conn(&rec.machine_id)?;
                let data = serde_json::json!({
                    "kind": "question-format-warning", "thread": rec.id,
                    "report_hash": rec.report_hash, "warning": fixes.join("\n"),
                    "note": "host가 남긴 형식 진단 자료이며 사용자 답이 아니다"
                });
                crate::automation_thread::write_inputs(
                    &conn,
                    work,
                    [(
                        format!(
                            "question-format-{}",
                            rec.report_hash.as_deref().unwrap_or_default().chars().take(40).collect::<String>()
                        ),
                        data.to_string(),
                    )],
                )
                .await
            }
            .await;
            if let Err(e) = result {
                body.push_str(&format!("\nthread inbox 전달 실패: {}", e.message));
            }
        }
        if let Err(e) = Box::pin(self.thread_message(
            &rec.project,
            &rec.id,
            format!("{tag}\n{body}"),
            aaa_proto::MessageMode::Queue,
            "host",
        ))
        .await
        {
            body.push_str(&format!("\npane 알림 전달 실패: {}", e.message));
        }
        // 연결 실패도 coordinator 경고에 남긴다. 보고 복사 성공을 실패로 바꾸지 않는다.
        self.inbox_add_body(
            &rec.project,
            "question-format-warning",
            &rec.id,
            title,
            &format!("{}: {}", rec.id, warning.replace('\n', " ")),
            &body,
        );
    }

    /// 보고의 `## 진행`을 다 받지 못했으면 그 thread에 알린다(말없이 옛 목록에 멈추지 않게, t-3294). 저장한 까닭을 먼저 비워
    /// 같은 판을 두 번 보내지 않고, brief 확정 전이면 남겨 두어 다음 점검(collect_if_changed)이 보낸다.
    pub(crate) async fn warn_progress(self: &Arc<Self>, rec: &ThreadRec) {
        if rec.progress_notes.is_empty() || rec.brief != aaa_proto::BriefState::Delivered {
            return;
        }
        let mut notes = Vec::new();
        if let Err(e) = self.update_rec(&rec.project, &rec.id, |r| {
            if r.report_hash == rec.report_hash {
                notes = std::mem::take(&mut r.progress_notes);
            }
        }) {
            tracing::warn!("진행 목록 확인 알림 기록 실패: {}", e.message);
            return;
        }
        if notes.is_empty() {
            return;
        }
        let text = format!("[aaa 진행 목록 확인]\n{}\n보고의 `## 진행`을 고쳐 다시 쓴다.", notes.join("\n"));
        if let Err(e) =
            Box::pin(self.thread_message(&rec.project, &rec.id, text, aaa_proto::MessageMode::Queue, "host")).await
        {
            tracing::warn!("진행 목록 확인 알림 실패: {}", e.message);
        }
    }

    /// 사람을 기다리는 보고가 가리키는데 host 사본에 없는 library 파일. 사본 일부가 실패한 회수는 판단하지 않는다(None: 기존 값 유지).
    pub(crate) fn report_missing_files(
        &self,
        project: &str,
        id: &str,
        report: &str,
        failures: &[String],
    ) -> Option<Vec<String>> {
        if !needs_user(report) {
            return Some(Vec::new());
        }
        failures.is_empty().then(|| self.missing_thread_library(project, id, report))
    }

    pub(crate) async fn warn_answered_questions(self: &Arc<Self>, rec: &ThreadRec, ids: &[String]) {
        let ids = ids.join(" ");
        let body = format!(
            "[aaa 이미 답한 질문]\n{ids}: 같은 질문의 답과 ID를 유지했다. 답한 질문의 새 카드는 만들지 않았다. 보고의 Questions에서 답한 질문을 빼고 진행한다."
        );
        if let Err(e) =
            Box::pin(self.thread_message(&rec.project, &rec.id, body, aaa_proto::MessageMode::Queue, "host")).await
        {
            self.inbox_add_body(
                &rec.project,
                "question-repeat-warning",
                &rec.id,
                "답한 질문 재보고",
                &format!("{}: 답한 질문을 보고에서 뺀다", rec.id),
                &format!("pane 알림 전달 실패: {}", e.message),
            );
        }
    }

    pub(crate) fn backfill_review_questions(&self) -> Result<(), aaa_proto::ErrorBody> {
        for data in self.db.threads(None).map_err(crate::orch::internal)? {
            let rec: ThreadRec = serde_json::from_str(&data).map_err(crate::orch::internal)?;
            // 구판이 종료하면서 남긴 미답 카드를 입구를 열기 전에 이력으로 옮긴다.
            if rec.status == aaa_proto::ThreadStatus::Resolved
                && rec.question_answer.is_none()
                && (!rec.questions.is_empty() || rec.question_warning.is_some())
            {
                let _guard = self.claim_thread(&rec.project, &rec.id)?;
                self.close_resolved_questions(&rec)?;
                continue;
            }
            if rec.status != aaa_proto::ThreadStatus::Open
                || rec.question_answer.is_some()
                || rec.questions_closed
                || !rec.withdrawn_questions.is_empty()
            {
                continue;
            }
            let Some(report) = self.verified_report(&rec).filter(|r| needs_user(r)) else {
                continue;
            };
            let parsed = questions(&report);
            let repeated = if question_warning(&report).is_none() && !default_review(&report) {
                self.repeated_answer(&rec, &parsed, &self.answers_in_delivery(&rec)?)?
            } else {
                None
            };
            let answer = repeated.as_ref().and_then(|r| r.answer.clone());
            let items = self.identify_questions(
                &rec.project,
                "thread",
                &rec.id,
                rec.report_hash.as_deref().unwrap_or_default(),
                &repeated.map(|r| r.items).unwrap_or(parsed),
            )?;
            let mut old_items = rec.questions.clone();
            let mut new_items = items.clone();
            for q in old_items.iter_mut().chain(new_items.iter_mut()) {
                q.id = None;
                for (i, c) in q.choices.iter_mut().enumerate() {
                    c.letter = Some(c.letter_at(i));
                }
            }
            let changed = old_items != new_items && !default_review(&report);
            let warning = question_warning(&report).or_else(|| {
                changed.then(|| "형식 확인 필요: 이전 host와 질문 해석이 달라졌다. 보고를 고쳐 다시 제출한다.".into())
            });
            if changed {
                self.db
                    .question_clear_drafts(
                        &rec.project,
                        "thread",
                        &rec.id,
                        rec.report_hash.as_deref().unwrap_or_default(),
                    )
                    .map_err(crate::orch::internal)?;
            }
            let evidence = question_evidence(&report);
            let missing = self.missing_thread_library(&rec.project, &rec.id, &report);
            self.update_rec(&rec.project, &rec.id, |r| {
                r.questions = items;
                r.question_answer = answer;
                r.question_warning = warning;
                r.question_evidence = evidence;
                r.question_missing = missing;
            })?;
        }
        Ok(())
    }

    pub(crate) fn default_review_for(&self, r: &ThreadRec) -> bool {
        let version = self.question_report_version(r);
        self.review_card(r, version.as_deref(), &mut [])
    }

    pub(crate) fn question_report_version(&self, r: &ThreadRec) -> Option<String> {
        if report_version_pending(r) {
            return None;
        }
        self.thread_report_id(&r.project, &r.id, r.report_hash.as_deref())
    }

    pub(crate) fn thread_question_revision(&self, r: &ThreadRec) -> Option<String> {
        let version = self.question_report_version(r);
        let review_version = version.as_deref().filter(|id| self.review_card(r, Some(id), &mut []));
        r.question_revision(review_version)
    }

    /// 파일 근거는 표시할 카드에만 붙인다. 질문 ID·답·미답 질문 대조는 고정 질문으로 유지한다.
    pub(crate) fn review_card(&self, r: &ThreadRec, version: Option<&str>, items: &mut [ThreadQuestion]) -> bool {
        if let Some(version) = version
            && let Ok(dir) = self.project_dir(&r.project)
            && let Ok(report) = std::fs::read_to_string(dir.join("threads").join(format!("{version}.md")))
        {
            let review = default_review(&report);
            if review && let [item] = items {
                append_review_media(self, &dir, version, &report, item);
            }
            return review;
        }
        self.verified_report(r).as_deref().is_some_and(default_review)
    }

    /// 이전 host가 회수한 명시 표지도 배포 직후 같은 한도로 센다. 사본이 없거나 hash가 다르면 제외하지 않는다.
    pub(crate) fn backfill_report_stages(&self) -> anyhow::Result<()> {
        for text in self.db.threads(None)? {
            let mut rec: ThreadRec = serde_json::from_str(&text)?;
            let stage = self.verified_report(&rec).as_deref().and_then(stage);
            if rec.report_stage != stage {
                rec.report_stage = stage;
                self.db.thread_save(&rec.project, &rec.id, rec.status.as_str(), &serde_json::to_string(&rec)?)?;
            }
        }
        Ok(())
    }

    /// 사본 교체와 DB 갱신 사이의 다른 보고를 알림 의도로 읽지 않는다.
    pub(crate) fn verified_report(&self, r: &ThreadRec) -> Option<String> {
        let dir = self
            .project_dir(&r.project)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
            .ok()?;
        let bytes = std::fs::read(dir.join("threads").join(format!("{}.md", r.id)))
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
            .ok()?;
        if Some(hex::encode(Sha256::digest(&bytes))).as_ref() != r.report_copy_hash.as_ref().or(r.report_hash.as_ref())
        {
            return None;
        }
        String::from_utf8(bytes)
            .inspect_err(|error| aaa_common::diagnostic::observe(error, "선택 자료를 읽지 못해 기존 fallback을 쓴다"))
            .ok()
    }

    pub(crate) fn report_marker(&self, r: &ThreadRec) -> Option<&'static str> {
        marker(&self.verified_report(r)?)
    }

    /// 사본의 표지 의도. 알림을 낼 때는 현재 카드의 답 상태도 본다.
    pub(crate) fn report_attention(&self, r: &ThreadRec) -> Option<ReportAttention> {
        attention(&self.verified_report(r)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landing_success_requires_an_unambiguous_first_line() {
        for (report, expected) in [
            ("착지: repo main 1a2b3c4d · push함 · 실패 없음\n다음 묶음 대기", true),
            ("\u{feff}착지: main 1a2b3c4d · push함 · 실패 없음\r\n", true),
            ("착지: other main 1a2b3c4d · push함 · 실패 없음", false),
            ("착지: repo main 없음 · push함 · 실패 없음", false),
            ("착지: repo main 1a2b3c4d · push함 · 검증 실패", false),
            ("착지: repo main 1a2b3c4d · push함 · 실패 없음 (확인 전)", false),
            ("[진행 중] 후속 작업\n착지: repo main 1a2b3c4d · push함 · 실패 없음", false),
            ("```text\n착지: repo main 1a2b3c4d · push함 · 실패 없음\n```", false),
        ] {
            assert_eq!(landing_success(report, "repo"), expected, "{report}");
        }
    }

    #[test]
    fn landing_dependency_requires_one_standalone_paragraph_in_a_progress_report() {
        let report = |body: &str| landing_dependency(body).map(str::to_owned);
        for (body, expected) in [
            ("[진행 중] 합본 대기\n\n대기: t-01234 main 착지\n\n## Next\n", Some("t-01234")),
            ("[진행 중] 대기\r\n\r\n대기: t-0001 main 착지\r\n", Some("t-0001")),
            ("[진행 중] 대기\n\n대기: t-001 main 착지\n", None),
            ("[진행 중] 대기\n\n대기: t-0001 dev 착지\n", None),
            ("[진행 중] 대기\n\n대기: t-0001 main 착지\n\n대기: t-0002 main 착지\n", None),
            ("[진행 중] 대기\n대기: t-0001 main 착지\n", None),
            ("[진행 중] 대기\n\n```md\n대기: t-0001 main 착지\n```\n", None),
            ("[진행 중] 대기\n\n> 대기: t-0001 main 착지\n", None),
            ("[진행 중] 대기\n\n- 대기: t-0001 main 착지\n", None),
            ("[진행 중] 대기\n\nt-0001이 main에 착지하길 기다린다.\n", None),
            ("[완료] 대기\n\n대기: t-0001 main 착지\n", None),
        ] {
            assert_eq!(report(body).as_deref(), expected, "{body}");
        }
    }

    #[test]
    fn only_review_without_explicit_questions_gets_an_approval_card() {
        let q = questions("[검수 대기] 시안\n## Report\n검토할 결과\n");
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].choices[0].label, "좋음, 진행");
        assert_eq!(q[0].choices[1].label, "고칠 점 있음(글로)");
        assert!(!q[0].choices.iter().any(|c| c.recommended));
        let explicit = "[검수 대기] 시안\n## Questions\n### 1. 비교\n- A 원래\n- B 새 안\n";
        assert_eq!(questions(explicit), aaa_proto::report_questions(explicit));
        assert!(questions("[완료] 결과").is_empty());
        assert!(questions("[결정 필요] 문법 없는 보고").is_empty());
    }

    #[test]
    fn reparsing_original_reports_clears_false_warning_without_changing_question_ids() {
        for original in [
            include_str!("../../aaa-proto/tests/fixtures/r-1931-questions.md"),
            include_str!("../../aaa-proto/tests/fixtures/r-1994-questions.md"),
        ] {
            let root = std::env::temp_dir().join(format!("aaa-question-upgrade-{}", aaa_common::util::new_id()));
            let mut cfg = aaa_config::HostConfig::default();
            cfg.projects.root = root.join("projects").display().to_string();
            let h = Host::open(cfg, root.join("host")).unwrap();
            h.project_create("p", Default::default(), "test").unwrap();
            let report = format!("[결정 필요] 질문 1개: 원문\n{original}");
            let mut rec =
                ThreadRec::starting("p", "진행", "m", "codex", aaa_proto::Role::Worker, aaa_proto::ThreadKind::Dir, 0);
            rec.id = "t-0001".into();
            rec.status = aaa_proto::ThreadStatus::Open;
            rec.report_hash = Some(hex::encode(Sha256::digest(report.as_bytes())));
            rec.questions = h
                .identify_questions("p", "thread", &rec.id, rec.report_hash.as_deref().unwrap(), &questions(&report))
                .unwrap();
            let id = rec.questions[0].id.clone();
            rec.question_warning = Some("형식 확인 필요: 선택지 3개 중 2개를 읽었다".into());
            h.db.thread_import("p", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
            // 원문이 가리키는 그림은 host 사본에 있다(빠진 파일 경고는 이 시험의 대상이 아니다).
            let lib = h.project_dir("p").unwrap().join("library/t-0001");
            for rel in aaa_proto::library_paths(&report) {
                std::fs::create_dir_all(lib.join(&rel).parent().unwrap()).unwrap();
                std::fs::write(lib.join(&rel), b"png").unwrap();
            }
            std::fs::write(h.project_dir("p").unwrap().join("threads/t-0001.md"), report).unwrap();
            h.backfill_review_questions().unwrap();
            let q = h.thread_show("p", &rec.id).unwrap().questions.unwrap();
            assert!(q.format_warning.is_none());
            assert_eq!(q.items[0].id, id);
            assert_eq!(q.items[0].choices.len(), 2);
            drop(h);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn old_unanswered_cards_are_reparsed_and_stale_warnings_are_cleared() {
        let root = std::env::temp_dir().join(format!("aaa-question-upgrade-{}", aaa_common::util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = root.join("projects").display().to_string();
        let h = Host::open(cfg, root.join("host")).unwrap();
        h.project_create("p", Default::default(), "test").unwrap();
        let report = "[결정 필요] 질문 1개: 진행\n## Questions\n1. 진행\n- **A(추천)** 진행\n- B 보류\n- C 멈춤\n";
        let mut rec =
            ThreadRec::starting("p", "진행", "m", "codex", aaa_proto::Role::Worker, aaa_proto::ThreadKind::Dir, 0);
        rec.id = "t-0001".into();
        rec.status = aaa_proto::ThreadStatus::Open;
        rec.report_hash = Some(hex::encode(Sha256::digest(report.as_bytes())));
        rec.questions = aaa_proto::report_questions("## Questions\n1. 진행\n- B 보류\n- C 멈춤\n");
        h.db.thread_import("p", &rec.id, "open", &serde_json::to_string(&rec).unwrap()).unwrap();
        std::fs::write(h.project_dir("p").unwrap().join("threads/t-0001.md"), report).unwrap();
        h.backfill_review_questions().unwrap();
        let view = h.thread_show("p", "t-0001").unwrap().questions.unwrap();
        assert_eq!(view.items[0].choices.len(), 3);
        assert!(view.format_warning.unwrap().contains("이전 host"));
        h.backfill_review_questions().unwrap();
        assert!(h.thread_show("p", "t-0001").unwrap().questions.unwrap().format_warning.is_none());
        drop(h);
        std::fs::remove_dir_all(root).unwrap();
    }

    use aaa_proto::ThreadStage::{Landing, MergeReady};

    #[test]
    fn only_unambiguous_first_line_stages_release_capacity() {
        for (text, expected) in [
            ("[병합 준비됨] 전체 확인 완료\n## Next\n- 착지", Some(MergeReady)),
            ("\u{feff}[병합 준비됨]\r\n본문", Some(MergeReady)),
            ("[착지] 검증 실패 수리 중", Some(Landing)),
            ("[착지]", Some(Landing)),
            ("[완료] 전체 완료", None),
            ("[진행 중] 다음 단계 구현", None),
            ("[확인 필요] 사용자 결정", None),
            ("옛 보고\n[병합 준비됨]", None),
            ("\n[병합 준비됨]", None),
            (" [착지]", None),
            ("[병합 준비됨]제목", None),
            ("[완료][병합 준비됨]", None),
            ("[완료] [병합 준비됨]", None),
            ("[병합 준비됨][완료]", None),
            ("[병합 준비됨] [완료]", None),
            ("[착지] [진행 중]", None),
        ] {
            assert_eq!(stage(text), expected, "{text}");
        }
        assert!(!needs_user("[병합 준비됨] 착지 창 대기"));
    }

    #[test]
    fn automation_reports_reach_the_user_only_with_alert_or_question_card() {
        for (text, expected) in [
            ("[알림] 새 결함: rc 도구 빌드 실패\n## Report\n", true),
            ("[완료] 결함 없음\n## Report\n", false),
            ("[완료] 정리\n## Questions\n### 1. 지울까\n- A 지움\n- B 둠\n", true),
            ("[검수 대기] 시안\n## Report\n", true),
            ("[진행 중] 분류 중\n", false),
            ("옛 보고\n[알림] 본문 속 표지", false),
        ] {
            assert_eq!(notable(text), expected, "{text}");
        }
        assert!(done(marker("[알림] 새 결함")) && done(marker("[완료]")) && !done(marker("[알림]새 결함")));
        assert!(!needs_user("[알림] 새 결함") && stage("[알림] 새 결함").is_none());
    }
}
