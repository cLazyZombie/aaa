//! 착지 창은 coordinator가 발급하고, 착지 실행기가 실제 Git의 후보와 기준을 대조한다.
use crate::{Host, db::LandingTarget, err, orch::internal};
use aaa_proto::{ErrorBody, ErrorCode, FrontResponse, ThreadStatus};

fn full_oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        && s.bytes().any(|c| c != b'0')
}

impl Host {
    fn validate_landing_target(&self, target: &LandingTarget<'_>) -> Result<(), ErrorBody> {
        if !full_oid(target.candidate) || !full_oid(target.base) || target.candidate.len() != target.base.len() {
            return Err(err(ErrorCode::BadRequest, "후보와 기준은 같은 Git 형식의 전체 커밋 SHA여야 한다"));
        }
        let rec = self.load(target.project, target.thread)?;
        if rec.status != ThreadStatus::Open {
            return Err(err(ErrorCode::Conflict, "열린 thread에서만 착지 창을 쓸 수 있다"));
        }
        if target.repo.is_empty() || rec.repo.as_deref().map(crate::brief_text::repo_leaf) != Some(target.repo) {
            return Err(err(ErrorCode::Conflict, "착지 저장소가 thread의 저장소와 다르다"));
        }
        Ok(())
    }

    pub(crate) fn landing_grant(&self, target: &LandingTarget<'_>, actor: &str) -> Result<FrontResponse, ErrorBody> {
        if self.coordinator_project_of_actor(actor).as_deref() != Some(target.project) {
            return Err(err(ErrorCode::Forbidden, "착지 창은 해당 프로젝트의 coordinator만 발급한다"));
        }
        self.validate_landing_target(target)?;
        let window = self.db.grant_landing_window(target, actor).map_err(internal)?;
        Ok(window.response(target.project, target.thread))
    }

    pub(crate) fn landing_check(&self, target: &LandingTarget<'_>, actor: &str) -> Result<FrontResponse, ErrorBody> {
        let pane = actor.strip_prefix("worker:").or_else(|| actor.strip_prefix("evaluator:"));
        let own = pane.is_some_and(|pane| {
            !pane.contains('@')
                && self.thread_of_pane(pane).is_some_and(|r| r.project == target.project && r.id == target.thread)
        });
        if !own && self.coordinator_project_of_actor(actor).as_deref() != Some(target.project) {
            return Err(err(ErrorCode::Forbidden, "해당 thread 세션이나 프로젝트 coordinator에서 착지 창을 확인한다"));
        }
        self.validate_landing_target(target)?;
        let window = self.db.landing_window(target.project, target.thread).map_err(internal)?.ok_or_else(|| {
            err(ErrorCode::NotFound, "열린 착지 창이 없다. coordinator가 창을 발급할 때까지 기다린다")
        })?;
        if target.repo != window.repo || target.candidate != window.candidate {
            return Err(err(
                ErrorCode::Conflict,
                "착지 창의 저장소 또는 후보 SHA가 다르다. coordinator에게 다시 확인한다",
            ));
        }
        if target.base != window.base {
            return Err(err(ErrorCode::Conflict, "착지 창의 기준 SHA가 다르다. 최신 main 기준으로 창을 다시 받는다"));
        }
        Ok(window.response(target.project, target.thread))
    }

    pub(crate) fn landing_close(
        &self,
        project: &str,
        thread: &str,
        window: &str,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        if self.coordinator_project_of_actor(actor).as_deref() != Some(project) {
            return Err(err(ErrorCode::Forbidden, "착지 창은 해당 프로젝트의 coordinator만 닫는다"));
        }
        if !self.db.close_landing_window(project, thread, window).map_err(internal)? {
            return Err(err(ErrorCode::Conflict, "지정한 착지 창이 열려 있지 않다"));
        }
        Ok(FrontResponse::Done)
    }
}
