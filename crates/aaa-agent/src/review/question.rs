//! 후보 사본과 검수 슬롯을 만들지 않고 빈 작업 폴더에서 구조화 응답 한 건만 읽는다.
use super::*;

impl Agent {
    pub(crate) async fn judge_question(&self, run: QuestionJudge) -> Result<QuestionVerdict, ErrorBody> {
        let _slot = self.question_judge.try_lock().map_err(|_| ErrorBody::new(ErrorCode::Unavailable, "판정 중"))?;
        let (_stop, cancel) = watch::channel(false);
        let mut runner = Runner::new(cancel);
        runner.deadline = tokio::time::Instant::now() + Duration::from_secs(QUESTION_JUDGE_SECS);
        // 실행기 오류에는 사용자 글이 섞일 수 있다. 전용 요청에서는 고정 사유만 돌려준다.
        runner.question(&self.state, &run).await.map_err(|e| {
            if e.is::<RunTimeout>() {
                ErrorBody::new(ErrorCode::Timeout, "판정 시간 초과")
            } else {
                ErrorBody::new(ErrorCode::Unavailable, "판정 실패")
            }
        })
    }
}

impl Runner {
    async fn question(&mut self, state: &Path, run: &QuestionJudge) -> Result<QuestionVerdict> {
        ensure!(QuestionJudge::valid_settings(&run.model, &run.effort), "판정 설정 오류");
        aaa_common::redact::remember(&run.token.0);
        ensure!(
            !run.text.0.is_empty() && run.text.0.len() <= 64_000 && aaa_common::redact::text(&run.text.0) == run.text.0,
            "판정 자료 오류"
        );
        let exe = Self::harness_executable("claude", "AAA_TEST_REVIEW_CLAUDE")?;
        self.question_turn(state, run, &exe).await
    }

    pub(super) async fn question_turn(
        &mut self,
        state: &Path,
        run: &QuestionJudge,
        exe: &Path,
    ) -> Result<QuestionVerdict> {
        let ws = workspace::Workspace::new(state)?;
        let input = json!({"id":1,"text":run.text.0}).to_string();
        let reasons: Vec<_> = QuestionVerdict::YES.into_iter().chain(QuestionVerdict::NO).collect();
        let schema = json!({"type":"object","additionalProperties":false,"required":["id","yes","reason"],
            "properties":{"id":{"type":"integer","enum":[1]},"yes":{"type":"boolean"},
            "reason":{"type":"string","enum":reasons}}});
        let turn = ClaudeTurn {
            token: &run.token,
            model: &run.model,
            effort: &run.effort,
            tools: "",
            instructions: include_str!("judge.md"),
            schema,
            input: &input,
        };
        self.timeline.advance(ReviewStage::StartHarness);
        let (model, mut envelope) = self.claude(&ws.tree, &ws.home, exe, turn).await?;
        ensure!(model == run.model, "판정 모델 불일치");
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Answer {
            id: u8,
            yes: bool,
            reason: String,
        }
        let answer: Answer = serde_json::from_value(envelope["structured_output"].take())?;
        let usage = &envelope["usage"];
        let input_tokens = usage["input_tokens"]
            .as_u64()
            .and_then(|n| n.checked_add(usage["cache_read_input_tokens"].as_u64().unwrap_or(0)))
            .and_then(|n| n.checked_add(usage["cache_creation_input_tokens"].as_u64().unwrap_or(0)));
        let verdict = QuestionVerdict {
            yes: answer.yes,
            reason: answer.reason,
            input_tokens,
            output_tokens: usage["output_tokens"].as_u64(),
        };
        ensure!(answer.id == 1 && verdict.valid(), "판정 형식 오류");
        Ok(verdict)
    }
}
