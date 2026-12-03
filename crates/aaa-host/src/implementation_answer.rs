//! 구현 결정 카드의 모델. 선택지 글은 카드의 모양이며, 승인 근거는 검증된 웹 답이다.

use aaa_proto::{
    AskKind, ErrorBody, ErrorCode, FrontResponse, ImplementationModel, ImplementationQuestion, Role, TaskOp,
    ThreadKind, ThreadQuestion, ThreadStatus,
};

use crate::orch::{ThreadRec, bad, internal};
use crate::{Host, err};

fn indices(item: &ThreadQuestion) -> Option<(u32, u32)> {
    if item.choices.len() != 3 {
        return None;
    }
    let now = item.choice_index("A")?;
    let task = item.choice_index("B")?;
    let discard = item.choice_index("C")?;
    (item.choices[now as usize].label == "지금 구현"
        && item.choices[task as usize].label == "할 일로 만들기"
        && item.choices[discard as usize].label == "폐기")
        .then_some((now, task))
}

pub(crate) fn question(rec: &ThreadRec, items: &[ThreadQuestion]) -> Option<ImplementationQuestion> {
    if rec.status != ThreadStatus::Open
        || rec.role != Role::Worker
        || rec.automation.is_some()
        || rec.kind == ThreadKind::Adopted
        || rec.design.is_some()
        || rec.park.is_some()
        || rec.resolve_pending.is_some()
        || rec.question_warning.is_some()
    {
        return None;
    }
    let harness = &rec.launch.as_ref()?.harness;
    let mut decisions = items.iter().filter_map(|item| {
        let (now, task) = indices(item)?;
        Some(ImplementationQuestion { id: item.id.clone()?, now, task, harness: harness.clone() })
    });
    let selected = decisions.next()?;
    decisions.next().is_none().then_some(selected)
}

impl Host {
    /// true면 같은 대화를 선택한 모델로 재개한다. B 적용은 할 일 등록 때 검증한다.
    pub(crate) async fn check_implementation_model(
        &self,
        rec: &ThreadRec,
        model: &ImplementationModel,
        picks: &[Option<u32>],
        text: Option<&str>,
        comments: &[Option<String>],
    ) -> Result<bool, ErrorBody> {
        let decision = question(rec, &rec.questions)
            .filter(|d| d.id == model.question)
            .ok_or_else(|| bad("현재 보고의 구현 결정 질문을 다시 연다"))?;
        let n = rec.questions.iter().position(|q| q.id.as_deref() == Some(&decision.id)).unwrap();
        if text.is_some_and(|s| !s.trim().is_empty())
            || comments.get(n).and_then(Option::as_deref).is_some_and(|s| !s.trim().is_empty())
        {
            return Err(bad("직접 쓴 답과 모델 선택을 함께 적용할 수 없다"));
        }
        let now = match picks.get(n).copied().flatten() {
            Some(p) if p == decision.now => true,
            Some(p) if p == decision.task => false,
            _ => return Err(bad("모델을 적용할 선택지를 고른다")),
        };
        if now && model.profile == rec.profile {
            return Ok(false);
        }
        let machine = self.machine_name(&rec.machine_id);
        if !self.assignable(&rec.project).await.iter().any(|owner| {
            owner.connected && (!now || owner.machine == machine) && owner.profiles.contains(&model.profile)
        }) {
            return Err(bad("지금 고를 수 있는 모델이 아니다. 목록을 다시 읽는다"));
        }
        if now
            && self.resolved_profile(Some(&rec.project), &rec.machine_id, &model.profile)?.harness != decision.harness
        {
            return Err(bad("같은 실행 도구의 모델을 고른다"));
        }
        Ok(now)
    }

    /// B를 보낸 브라우저의 기록에서 한 번만 새 할 일의 모델을 가져온다.
    pub(crate) async fn task_add_from_answer(
        &self,
        project: &str,
        question: &str,
        mut task: TaskOp,
        actor: &str,
    ) -> Result<FrontResponse, ErrorBody> {
        self.task_writer(project, actor)?;
        let TaskOp::Add {
            title, profile, machine: None, owner: None, person: false, thread: None, review: None, ..
        } = &mut task
        else {
            return Err(bad("새 할 일 한 건의 모델에만 카드 답을 쓴다"));
        };
        if profile.is_some() {
            return Err(bad("모델은 카드에서 고른 값을 쓴다"));
        }
        let title = title.trim().to_string();
        let target = self
            .db
            .question_target(Some(project), question)
            .map_err(internal)?
            .filter(|target| target.kind == "thread")
            .ok_or_else(|| err(ErrorCode::NotFound, "이 프로젝트의 구현 결정 질문을 찾을 수 없다"))?;
        let _guard = self.claim_thread(project, &target.subject)?;
        let (record, selected) = self
            .db
            .implementation_task_answer(project, question)
            .map_err(internal)?
            .filter(|(r, m)| r.kind == AskKind::Question && r.subject == target.subject && m.question == question)
            .ok_or_else(|| bad("웹에서 「할 일로 만들기」와 모델을 함께 고른 답이 필요하다"))?;
        let (n, item) = record
            .items
            .iter()
            .enumerate()
            .find(|(_, item)| item.id.as_deref() == Some(question))
            .ok_or_else(|| bad("답한 질문의 원문이 없다"))?;
        if !indices(item).is_some_and(|(_, b)| record.answer.as_ref().is_some_and(|a| a.picks.get(n) == Some(&Some(b))))
        {
            return Err(bad("웹에서 「할 일로 만들기」를 고른 모델만 쓸 수 있다"));
        }
        *profile = Some(selected.profile.clone());
        self.task_edit_from_answer(project, task, actor, &selected, &title).await
    }
}
