//! 설치 앱 배지에는 host의 처리 전 사용자 결정을 센다.
use std::collections::HashSet;

use crate::{Host, orch::internal};
use aaa_proto::{ErrorBody, ReportAttention, ThreadGroup, ThreadStatus};

impl Host {
    pub(crate) fn app_badge_count(&self) -> Result<u32, ErrorBody> {
        // 같은 pane의 확인 필요 상태·미처리 결정 보고·열린 질문은 한 자리다.
        let mut panes = HashSet::new();
        for t in self.unresolved_threads_of(None, None)? {
            if t.status != ThreadStatus::Resolved
                && (t.group == ThreadGroup::WaitingOnYou
                    || (t.report_attention == Some(ReportAttention::NeedsUser) && t.report_hash != t.acked_hash)
                    || t.questions.as_ref().is_some_and(|q| q.answer.is_none()))
            {
                panes.insert(t.pane.unwrap_or_else(|| format!("{}/{}", t.project, t.id)));
            }
        }
        panes.extend(self.questions(false).into_iter().map(|q| q.pane));
        let posts = self
            .db
            .inbox_list(None, false)
            .map_err(internal)?
            .into_iter()
            .filter(crate::asks::is_user_request)
            .filter(|i| !self.request_has_open_question(i))
            .count();
        Ok((panes.len() as u32).saturating_add(posts as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::LibraryReportRow, orch::ThreadRec};
    use aaa_proto::{BriefState, InboxItem, QuestionState, QuestionView, Role, ThreadKind};

    #[test]
    fn excludes_unseen_reports_and_counts_open_decisions_once_per_pane() {
        let path = std::env::temp_dir().join(format!("aaa-badge-{}", aaa_common::util::new_id()));
        let mut cfg = aaa_config::HostConfig::default();
        cfg.projects.root = path.join("projects").to_string_lossy().into();
        cfg.notify.web_push = false;
        let h = Host::open(cfg, path.clone()).unwrap();
        h.project_create("demo", Default::default(), "test").unwrap();
        assert_eq!(h.app_badge_count().unwrap(), 0);
        for (name, to_user, seen_at) in [("unseen", true, None), ("seen", true, Some(20)), ("work", false, None)] {
            h.db.library_report_put(&LibraryReportRow {
                project: "demo".into(),
                name: name.into(),
                to_user,
                sent_at: Some(10),
                seen_at,
                ..Default::default()
            })
            .unwrap();
        }
        assert_eq!(h.db.library_unseen_count().unwrap(), 1);
        assert_eq!(h.app_badge_count().unwrap(), 0, "안 본 보고서만으로는 배지가 생기지 않는다");
        let mut t = ThreadRec::starting("demo", "decision", "mac-a", "fake", Role::Worker, ThreadKind::Dir, 1);
        t.id = "t-0001".into();
        t.pane = Some("p1".into());
        t.status = ThreadStatus::Open;
        t.brief = BriefState::Delivered;
        h.db.thread_import("demo", &t.id, "open", &serde_json::to_string(&t).unwrap()).unwrap(); // pane이 없어 확인 필요
        let mut q = QuestionView {
            short_id: None,
            id: "q1".into(),
            pane: "p1".into(),
            machine: "mac-a".into(),
            project: Some("demo".into()),
            thread: Some(t.id.clone()),
            question_kind: "approval".into(),
            text: "approve?".into(),
            options: vec![],
            state: QuestionState::Open,
            answer: None,
            written_answer: None,
            withdrawal: None,
            created_at_ms: 1,
            menu: None,
        };
        h.save_question(&q);
        let mut item = InboxItem {
            short_id: None,
            id: "i1".into(),
            project: "demo".into(),
            item_kind: "post".into(),
            subject: "coordinator".into(),
            event: "post request for user".into(),
            summary: "decision".into(),
            body: String::new(),
            done: false,
            seen: true,
            created_at_ms: 1,
            done_at_ms: None,
        };
        h.db.inbox_put(&item).unwrap();
        assert_eq!(h.app_badge_count().unwrap(), 2, "같은 pane 1 + 요청 1");
        h.db.library_opened_at("demo", "unseen", 30).unwrap();
        assert_eq!(h.db.library_unseen_count().unwrap(), 0);
        assert_eq!(h.app_badge_count().unwrap(), 2, "보고서를 열어도 결정 수는 같다");
        item.done = true;
        h.db.inbox_put(&item).unwrap();
        assert_eq!(h.app_badge_count().unwrap(), 1, "확인 요청을 처리해 한 건 줄었다");
        t.status = ThreadStatus::Resolved;
        h.save(&mut t);
        q.state = QuestionState::Answered;
        h.save_question(&q);
        assert_eq!(h.app_badge_count().unwrap(), 0);
        // pane이 닫혀도 보고가 사용자 결정을 요청하는지 확인한다.
        use sha2::{Digest, Sha256};
        let report_path = h.project_dir("demo").unwrap().join("threads").join("t-0001.md");
        std::fs::create_dir_all(report_path.parent().unwrap()).unwrap();
        t.status = ThreadStatus::Open;
        for (report, count) in [("[완료] 설치 끝\n", 0), ("[결정 필요] 설치 방식 선택\n", 1)] {
            std::fs::write(&report_path, report).unwrap();
            t.report_hash = Some(hex::encode(Sha256::digest(report.as_bytes())));
            h.save(&mut t);
            assert_eq!(h.app_badge_count().unwrap(), count, "{report}");
        }
        t.acked_hash = t.report_hash.clone();
        h.save(&mut t);
        assert_eq!(h.app_badge_count().unwrap(), 0, "처리한 결정 보고");
        drop(h);
        std::fs::remove_dir_all(path).unwrap();
    }
}
